use anyhow::Result;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

use crate::format::Turn;

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub document_id: i64,
    pub title: String,
    pub chunk_index: i64,
    pub speaker: String,
    pub content: String,
    pub score: f32,
}

pub struct TranscriptIndex {
    conn: Connection,
}

impl TranscriptIndex {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS documents (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                source TEXT NOT NULL,
                model TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
                chunk_index INTEGER NOT NULL,
                speaker TEXT NOT NULL,
                content TEXT NOT NULL,
                embedding BLOB,
                embedding_dim INTEGER
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
                speaker, content, content=chunks, content_rowid=id
            );
            CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN
                INSERT INTO chunks_fts(rowid, speaker, content) VALUES (new.id, new.speaker, new.content);
            END;
            ",
        )?;
        Ok(Self { conn })
    }

    pub fn insert_document(
        &mut self,
        title: &str,
        source: &str,
        model: &str,
        turns: &[Turn],
        embeddings: Option<&[Vec<f32>]>,
    ) -> Result<i64> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO documents (title, source, model) VALUES (?1, ?2, ?3)",
            params![title, source, model],
        )?;
        let doc_id = tx.last_insert_rowid();

        let mut stmt = tx.prepare(
            "INSERT INTO chunks (document_id, chunk_index, speaker, content, embedding, embedding_dim)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;

        for (idx, t) in turns.iter().enumerate() {
            let (blob, dim): (Option<Vec<u8>>, Option<i64>) = match embeddings.and_then(|e| e.get(idx)) {
                Some(vec) if !vec.is_empty() => (Some(f32_to_bytes(vec)), Some(vec.len() as i64)),
                _ => (None, None),
            };
            stmt.execute(params![doc_id, idx as i64, t.speaker, t.text, blob, dim])?;
        }
        drop(stmt);
        tx.commit()?;
        Ok(doc_id)
    }

    pub fn hybrid_search(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        speaker_filter: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SearchHit>> {
        let mut fts_scores: HashMap<i64, f32> = HashMap::new();
        let fts_query = sanitize_fts_query(query);
        if !fts_query.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT rowid, bm25(chunks_fts) FROM chunks_fts WHERE chunks_fts MATCH ?1 LIMIT 100",
            )?;
            let rows = stmt.query_map(params![fts_query], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
            })?;
            for row in rows.flatten() {
                // bm25 is negative (more negative = better); convert to positive score
                let s = (-row.1).max(0.0) as f32;
                fts_scores.insert(row.0, s);
            }
        }

        let mut stmt = self.conn.prepare(
            "SELECT c.id, c.document_id, d.title, c.chunk_index, c.speaker, c.content, c.embedding
             FROM chunks c JOIN documents d ON d.id = c.document_id",
        )?;
        let mut hits = Vec::new();
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<Vec<u8>>>(6)?,
            ))
        })?;

        for row in rows.flatten() {
            let (id, doc_id, title, chunk_index, speaker, content, blob) = row;
            if let Some(sf) = speaker_filter {
                if !speaker.to_lowercase().contains(&sf.to_lowercase()) {
                    continue;
                }
            }
            let cos = match (query_embedding, blob.as_deref()) {
                (Some(qv), Some(b)) => cosine_similarity(qv, &bytes_to_f32(b)),
                _ => 0.0,
            };
            let fts = *fts_scores.get(&id).unwrap_or(&0.0);
            let combined = if query_embedding.is_some() {
                0.7 * cos + 0.3 * (fts / (1.0 + fts))
            } else {
                fts
            };
            if combined > 0.0 || query_embedding.is_some() {
                hits.push(SearchHit {
                    document_id: doc_id,
                    title,
                    chunk_index,
                    speaker,
                    content,
                    score: combined,
                });
            }
        }

        hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        hits.truncate(top_k);
        Ok(hits)
    }

    pub fn get_section(&self, document_id: i64, start_chunk: i64, limit: i64) -> Result<Vec<SearchHit>> {
        let mut stmt = self.conn.prepare(
            "SELECT c.document_id, d.title, c.chunk_index, c.speaker, c.content
             FROM chunks c JOIN documents d ON d.id = c.document_id
             WHERE c.document_id = ?1 AND c.chunk_index >= ?2
             ORDER BY c.chunk_index ASC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![document_id, start_chunk, limit], |r| {
            Ok(SearchHit {
                document_id: r.get(0)?,
                title: r.get(1)?,
                chunk_index: r.get(2)?,
                speaker: r.get(3)?,
                content: r.get(4)?,
                score: 1.0,
            })
        })?;
        Ok(rows.flatten().collect())
    }
}

fn sanitize_fts_query(q: &str) -> String {
    q.split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
        .filter(|w| w.len() >= 2)
        .collect::<Vec<_>>()
        .join(" OR ")
}

fn f32_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

fn bytes_to_f32(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 { 0.0 } else { dot / denom }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    #[test]
    fn sqlite_hybrid_search_works() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let turns = vec![
            Turn { speaker: "Auny".into(), text: "Rust audio pipelines are super fast.".into(), start: None, end: None },
            Turn { speaker: "Guest".into(), text: "We love compact 768-dim embeddings.".into(), start: None, end: None },
        ];
        let embs = vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]];
        let doc_id = idx.insert_document("Test", "test.mp3", "gemini-transcribe-1", &turns, Some(&embs)).unwrap();
        assert_eq!(doc_id, 1);

        let hits = idx.hybrid_search("embeddings", Some(&[0.0, 1.0, 0.0]), None, 2).unwrap();
        assert_eq!(hits[0].speaker, "Guest");
    }
}
