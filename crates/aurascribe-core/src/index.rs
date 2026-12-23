use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags};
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

    /// Open an existing transcript index without creating a database or initializing tables.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("Cannot open transcript index for reading: {}", path.display()))?;
        conn.prepare(
            "SELECT c.embedding_dim FROM chunks c JOIN documents d ON d.id = c.document_id LIMIT 0",
        )
        .with_context(|| format!("Invalid transcript index: {}", path.display()))?;
        Ok(Self { conn })
    }

    /// An index containing only text does not need an embedding request.
    pub fn embedding_dim(&self) -> Result<Option<usize>> {
        let (min, max): (Option<i64>, Option<i64>) = self.conn.query_row(
            "SELECT min(embedding_dim), max(embedding_dim) FROM chunks WHERE embedding IS NOT NULL",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(min == max, "Mixed embedding dimensions in index. Rebuild with one --embed-dim or use keyword search without an API key.");
        Ok(min.map(usize::try_from).transpose()?)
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
        if let Some(vectors) = embeddings {
            ensure!(vectors.len() == turns.len(), "Expected one embedding per indexed turn");
            if let Some(dim) = vectors.iter().find(|v| !v.is_empty()).map(Vec::len) {
                ensure!(vectors.iter().all(|v| v.is_empty() || v.len() == dim), "Inconsistent embedding dimensions");
                let incompatible: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM chunks WHERE embedding_dim != ?1)",
                    [i64::try_from(dim)?],
                    |row| row.get(0),
                )?;
                ensure!(!incompatible, "Embedding dimension {dim} does not match the index");
            }
        }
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
            // A row can still win after speaker filtering or combining with vector scores.
            // Do not discard matches in insertion order before ranking.
            let mut stmt = self.conn.prepare(
                "SELECT rowid, bm25(chunks_fts) FROM chunks_fts WHERE chunks_fts MATCH ?1",
            )?;
            let rows = stmt.query_map(params![fts_query], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
            })?;
            for row in rows {
                let row = row?;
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

        for row in rows {
            let (id, doc_id, title, chunk_index, speaker, content, blob) = row?;
            if let Some(sf) = speaker_filter {
                if !speaker.to_lowercase().contains(&sf.to_lowercase()) {
                    continue;
                }
            }
            let cos = match (query_embedding, blob.as_deref()) {
                (Some(qv), Some(b)) => {
                    ensure!(b.len() == std::mem::size_of_val(qv), "Query and index embedding dimensions differ");
                    cosine_similarity(qv, &bytes_to_f32(b))
                }
                _ => 0.0,
            };
            let fts = *fts_scores.get(&id).unwrap_or(&0.0);
            let combined = if query_embedding.is_some() {
                0.7 * cos + 0.3 * (fts / (1.0 + fts))
            } else {
                fts
            };
            if combined > 0.0 || (query_embedding.is_some() && blob.is_some()) {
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
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn sanitize_fts_query(q: &str) -> String {
    // Quote each term as a phrase. FTS5 then uses its own tokenizer for both
    // indexing and lookup, keeping parts of a contraction together.
    q.split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(|word| format!(r#""{}""#, word.replace('"', r#""""#)))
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

    fn turn(speaker: &str, text: &str) -> Turn {
        Turn { speaker: speaker.into(), text: text.into(), start: None, end: None }
    }

    #[test]
    fn reads_never_create_or_initialize_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("typo.db");
        assert!(TranscriptIndex::open_read_only(&path).is_err());
        assert!(!path.exists());
        let other = Connection::open(&path).unwrap();
        other.execute_batch("CREATE TABLE unrelated (i INTEGER);").unwrap();
        assert!(TranscriptIndex::open_read_only(&path).is_err());
        assert!(other.prepare("SELECT * FROM chunks").is_err());
    }

    #[test]
    fn keyword_search_handles_operators_punctuation_and_late_matches() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let mut turns = vec![turn("Host", "common topic"); 110];
        turns.push(turn("Guest", "common follow-up don't X NOT"));
        let id = idx.insert_document("Episode", "e.wav", "model", &turns, None).unwrap();
        let reader = TranscriptIndex::open_read_only(tmp.path()).unwrap();
        assert_eq!(reader.embedding_dim().unwrap(), None);
        assert_eq!(reader.get_section(id, 110, 1).unwrap()[0].speaker, "Guest");
        for q in ["common", "follow-up", "don't", "X", "NOT", "X AND Y", "OR X NEAR"] {
            let hits = reader.hybrid_search(q, None, Some("guest"), 1).unwrap();
            assert_eq!(hits.len(), 1, "{q}");
            assert_eq!(hits[0].chunk_index, 110);
        }
        assert!(reader.hybrid_search("...", None, None, 1).unwrap().is_empty());
    }

    #[test]
    fn punctuation_does_not_create_independent_fragments() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let turns = [
            turn("Guest", "don't follow-up résumé"),
            turn("Host", "can't keep up"),
        ];
        idx.insert_document("Episode", "e.wav", "model", &turns, None).unwrap();
        for q in ["don't", "follow-up", "re\u{301}sume\u{301}", r#""follow-up""#] {
            let hits = idx.hybrid_search(q, None, None, 5).unwrap();
            assert_eq!(hits.len(), 1, "{q}");
            assert_eq!(hits[0].speaker, "Guest");
        }
    }

    #[test]
    fn respects_the_stored_embedding_dimension() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let turns = [turn("Host", "example")];
        idx.insert_document("Text", "text.wav", "model", &[turn("Guest", "other")], None).unwrap();
        idx.insert_document("A", "a.wav", "model", &turns, Some(&[vec![1.0; 3]])).unwrap();
        assert_eq!(idx.embedding_dim().unwrap(), Some(3));
        assert_eq!(idx.hybrid_search("other", None, None, 5).unwrap().len(), 1);
        assert_eq!(idx.hybrid_search("example", Some(&[1.0; 3]), None, 5).unwrap().len(), 1);
        assert!(idx.insert_document("B", "b.wav", "model", &turns, Some(&[vec![1.0; 2]])).is_err());
        assert!(idx.hybrid_search("example", Some(&[1.0; 2]), None, 1).is_err());
        assert_eq!(idx.hybrid_search("example", None, None, 5).unwrap().len(), 1);
    }
}
