use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    #[serde(skip)]
    pub snippet: Option<String>,
}

pub struct TranscriptIndex {
    conn: Connection,
    has_times: bool,
}

impl TranscriptIndex {
    /// Open an index for writing, creating it if it is missing. Only the owner can read it.
    pub fn open(path: &Path) -> Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(path) {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                check_owner(path)?;
                #[cfg(unix)]
                make_private(path)?;
            }
            Err(err) => return Err(err.into()),
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;
            BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS documents (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                source TEXT NOT NULL,
                model TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE IF NOT EXISTS source_keys (
                digest BLOB PRIMARY KEY,
                document_id INTEGER UNIQUE NOT NULL REFERENCES documents(id) ON DELETE CASCADE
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
            CREATE INDEX IF NOT EXISTS chunks_document ON chunks(document_id, chunk_index);
            CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
                speaker, content, content=chunks, content_rowid=id
            );
            CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN
                INSERT INTO chunks_fts(rowid, speaker, content) VALUES (new.id, new.speaker, new.content);
            END;
            CREATE TRIGGER IF NOT EXISTS chunks_ad AFTER DELETE ON chunks BEGIN
                INSERT INTO chunks_fts(chunks_fts, rowid, speaker, content)
                VALUES ('delete', old.id, old.speaker, old.content);
            END;
            CREATE TRIGGER IF NOT EXISTS chunks_au AFTER UPDATE OF speaker, content ON chunks BEGIN
                INSERT INTO chunks_fts(chunks_fts, rowid, speaker, content)
                VALUES ('delete', old.id, old.speaker, old.content);
                INSERT INTO chunks_fts(rowid, speaker, content) VALUES (new.id, new.speaker, new.content);
            END;
            ",
        )?;
        if !has_times(&conn)? {
            conn.execute_batch(
                "ALTER TABLE chunks ADD COLUMN start_time TEXT;
                                ALTER TABLE chunks ADD COLUMN end_time TEXT;",
            )?;
        }
        conn.execute_batch("COMMIT;")?;
        Ok(Self {
            conn,
            has_times: true,
        })
    }

    /// Open an existing transcript index without creating a database or initializing tables.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| {
                format!(
                    "Cannot open transcript index for reading: {}",
                    path.display()
                )
            })?;
        check_tables(&conn)
            .with_context(|| format!("Invalid transcript index: {}", path.display()))?;
        Ok(Self {
            has_times: has_times(&conn)?,
            conn,
        })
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
        self.insert_document_for_input(source, title, source, model, turns, embeddings)
    }

    /// Keep the internal identity separate from the redacted display label.
    pub fn insert_document_for_input(
        &mut self,
        input: &str,
        title: &str,
        source: &str,
        model: &str,
        turns: &[Turn],
        embeddings: Option<&[Vec<f32>]>,
    ) -> Result<i64> {
        let key = source_key(input);
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT document_id FROM source_keys WHERE digest = ?1",
                [key.as_ref()],
                |row| row.get(0),
            )
            .optional()?;
        // Retire matching legacy records only on a successful replacement.
        tx.execute(
            "DELETE FROM documents WHERE source = ?1 AND id NOT IN
                    (SELECT document_id FROM source_keys)",
            [input],
        )?;
        let doc_id = if let Some(id) = existing {
            tx.execute("DELETE FROM chunks WHERE document_id = ?1", [id])?;
            tx.execute(
                "UPDATE documents SET title = ?1, source = ?2, model = ?3,
                        created_at = CURRENT_TIMESTAMP WHERE id = ?4",
                params![title, source, model, id],
            )?;
            id
        } else {
            tx.execute(
                "INSERT INTO documents (title, source, model) VALUES (?1, ?2, ?3)",
                params![title, source, model],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO source_keys (digest, document_id) VALUES (?1, ?2)",
                params![key.as_ref(), id],
            )?;
            id
        };
        if let Some(vectors) = embeddings {
            ensure!(
                vectors.len() == turns.len(),
                "Expected one embedding per indexed turn"
            );
            if let Some(dim) = vectors.iter().find(|v| !v.is_empty()).map(Vec::len) {
                ensure!(
                    vectors.iter().all(|v| v.is_empty() || v.len() == dim),
                    "Inconsistent embedding dimensions"
                );
                let incompatible: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM chunks WHERE embedding_dim != ?1)",
                    [i64::try_from(dim)?],
                    |row| row.get(0),
                )?;
                ensure!(
                    !incompatible,
                    "Embedding dimension {dim} does not match the index"
                );
            }
        }
        let mut stmt = tx.prepare(
            "INSERT INTO chunks (document_id, chunk_index, speaker, content, embedding, embedding_dim, start_time, end_time)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;

        for (idx, t) in turns.iter().enumerate() {
            let (blob, dim): (Option<Vec<u8>>, Option<i64>) = match embeddings
                .and_then(|e| e.get(idx))
            {
                Some(vec) if !vec.is_empty() => (Some(f32_to_bytes(vec)), Some(vec.len() as i64)),
                _ => (None, None),
            };
            stmt.execute(params![
                doc_id, idx as i64, t.speaker, t.text, blob, dim, t.start, t.end
            ])?;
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
        let mut hits = Vec::new();
        if top_k == 0 {
            return Ok(hits);
        }
        let mut fts_scores = HashMap::new();
        let filter = speaker_filter.map(str::to_lowercase);
        let matches = |speaker: &str| {
            filter
                .as_ref()
                .is_none_or(|f| speaker.to_lowercase().contains(f))
        };
        let fts_query = sanitize_fts_query(query);
        if !fts_query.is_empty() {
            // FTS5 orders by increasing (negative) rank. Stop after top_k
            // matching speakers for text-only queries. Hybrid ranking needs all.
            let mut stmt = self.conn.prepare(&format!(
                "SELECT c.document_id, d.title, c.chunk_index, c.speaker, c.content, {},
                        c.id, rank, snippet(chunks_fts, 1, '', '', '…', 32)
                 FROM chunks_fts JOIN chunks c ON c.id = chunks_fts.rowid
                 JOIN documents d ON d.id = c.document_id
                 WHERE chunks_fts MATCH ?1 ORDER BY rank",
                self.time_columns()
            ))?;
            let mut rows = stmt.query([fts_query])?;
            while let Some(row) = rows.next()? {
                if !matches(&row.get::<_, String>(3)?) {
                    continue;
                }
                let score = (-row.get::<_, f64>(8)?).max(0.0) as f32;
                let snippet: String = row.get(9)?;
                if query_embedding.is_none() {
                    let mut hit = read_hit(row)?;
                    hit.score = score;
                    hit.snippet = Some(snippet);
                    hits.push(hit);
                    if hits.len() == top_k {
                        break;
                    }
                } else {
                    fts_scores.insert(row.get::<_, i64>(7)?, (score, snippet));
                }
            }
        }
        let Some(qv) = query_embedding else {
            return Ok(hits);
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT c.document_id, d.title, c.chunk_index, c.speaker, c.content, {}, c.id, c.embedding
             FROM chunks c JOIN documents d ON d.id = c.document_id", self.time_columns()
        ))?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if !matches(&row.get::<_, String>(3)?) {
                continue;
            }
            let fts_match = fts_scores.remove(&row.get::<_, i64>(7)?);
            let cosine = match row.get::<_, Option<Vec<u8>>>(8)? {
                Some(blob) => {
                    ensure!(
                        blob.len() == std::mem::size_of_val(qv),
                        "Query and index embedding dimensions differ"
                    );
                    cosine_similarity(qv, &bytes_to_f32(&blob))
                }
                None if fts_match.is_some() => 0.0,
                None => continue,
            };
            let mut hit = read_hit(row)?;
            let fts = fts_match
                .map(|(score, snippet)| {
                    hit.snippet = Some(snippet);
                    score
                })
                .unwrap_or(0.0);
            hit.score = 0.7 * cosine + 0.3 * (fts / (1.0 + fts));
            hits.push(hit);
        }
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(top_k);
        Ok(hits)
    }

    fn time_columns(&self) -> &'static str {
        if self.has_times {
            "c.start_time, c.end_time"
        } else {
            "NULL, NULL"
        }
    }

    pub fn get_section(
        &self,
        document_id: i64,
        start_chunk: i64,
        limit: i64,
    ) -> Result<Vec<SearchHit>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT c.document_id, d.title, c.chunk_index, c.speaker, c.content, {}
             FROM chunks c JOIN documents d ON d.id = c.document_id
             WHERE c.document_id = ?1 AND c.chunk_index >= ?2
             ORDER BY c.chunk_index ASC LIMIT ?3",
            self.time_columns()
        ))?;
        let rows = stmt.query_map(params![document_id, start_chunk, limit], read_hit)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn check_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.prepare(
        "SELECT c.embedding_dim, f.rowid FROM chunks c
         JOIN documents d ON d.id = c.document_id
         JOIN chunks_fts f ON f.rowid = c.id LIMIT 0",
    )
    .map(drop)
}

/// Accept an empty database or an AuraScribe index. Check through a read-only
/// connection because even the switch to WAL changes another program's file.
fn check_owner(path: &Path) -> Result<()> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table'",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        tables == 0 || check_tables(&conn).is_ok(),
        "{} belongs to another program and was left unchanged. Choose a new file name or an index created by AuraScribe.",
        path.display()
    );
    Ok(())
}

/// Remove access by other users from an index and the files SQLite keeps beside it.
#[cfg(unix)]
fn make_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.canonicalize()?.into_os_string();
        file.push(suffix);
        if let Ok(meta) = std::fs::metadata(&file) {
            let mode = meta.permissions().mode() & 0o600;
            // A shared index can belong to someone else. It stays usable.
            let _ = std::fs::set_permissions(&file, PermissionsExt::from_mode(mode));
        }
    }
    Ok(())
}

fn has_times(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT count(*) = 2 FROM pragma_table_info('chunks')
                    WHERE name IN ('start_time', 'end_time')",
        [],
        |row| row.get(0),
    )
}

fn read_hit(row: &rusqlite::Row<'_>) -> rusqlite::Result<SearchHit> {
    Ok(SearchHit {
        document_id: row.get(0)?,
        title: row.get(1)?,
        chunk_index: row.get(2)?,
        speaker: row.get(3)?,
        content: row.get(4)?,
        start: row.get(5)?,
        end: row.get(6)?,
        score: 1.0,
        snippet: None,
    })
}

fn source_key(input: &str) -> ring::digest::Digest {
    let identity = match reqwest::Url::parse(input) {
        Ok(mut url) if matches!(url.scheme(), "http" | "https") => {
            url.set_fragment(None);
            let _ = url.set_username("");
            let _ = url.set_password(None);
            // Ignore expiring signatures but keep media selectors such as ?v=.
            let pairs: Vec<_> = url
                .query_pairs()
                .filter(|(key, _)| {
                    let key = key.to_ascii_lowercase();
                    !key.starts_with("x-amz-")
                        && !key.starts_with("x-goog-")
                        && !matches!(
                            key.as_str(),
                            "token" | "expires" | "signature" | "sig" | "access_token"
                        )
                })
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            url.set_query(None);
            if !pairs.is_empty() {
                url.query_pairs_mut().extend_pairs(pairs);
            }
            url.to_string()
        }
        _ => std::fs::canonicalize(input)
            .unwrap_or_else(|_| input.into())
            .to_string_lossy()
            .into_owned(),
    };
    ring::digest::digest(&ring::digest::SHA256, identity.as_bytes())
}

/// Keep source turn timings (never invent word-level timing). Bound both
/// ordinary word counts and unspaced text before requesting embeddings.
pub fn index_passages(turns: &[Turn]) -> Vec<Turn> {
    let mut passages = Vec::new();
    for turn in turns {
        let mut start = 0;
        let mut chars = 0;
        let mut words = 0;
        let mut in_word = false;
        let mut boundary = None;
        for (i, c) in turn.text.char_indices() {
            if c.is_whitespace() {
                boundary = Some(i);
            }
            let begins_word = !c.is_whitespace() && !in_word;
            if chars >= 900 || (begins_word && words == 200) {
                let end = boundary.filter(|&b| b > start).unwrap_or(i);
                if !turn.text[start..end].trim().is_empty() {
                    passages.push(Turn {
                        text: turn.text[start..end].trim().to_owned(),
                        speaker: turn.speaker.clone(),
                        start: turn.start.clone(),
                        end: turn.end.clone(),
                    });
                }
                start = end;
                chars = turn.text[start..i].chars().count();
                words = usize::from(!turn.text[start..i].trim().is_empty());
                boundary = None;
            }
            words += usize::from(begins_word);
            in_word = !c.is_whitespace();
            chars += 1;
        }
        let rest = turn.text[start..].trim();
        if !rest.is_empty() {
            passages.push(Turn {
                text: rest.to_owned(),
                speaker: turn.speaker.clone(),
                start: turn.start.clone(),
                end: turn.end.clone(),
            });
        }
    }
    passages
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
    b.as_chunks()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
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
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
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
            Turn {
                speaker: "Auny".into(),
                text: "Rust audio pipelines are super fast.".into(),
                start: None,
                end: None,
            },
            Turn {
                speaker: "Guest".into(),
                text: "We love compact 768-dim embeddings.".into(),
                start: None,
                end: None,
            },
        ];
        let embs = vec![vec![1.0, 0.0, 0.0], vec![0.0, 1.0, 0.0]];
        let doc_id = idx
            .insert_document(
                "Test",
                "test.mp3",
                "gemini-transcribe-1",
                &turns,
                Some(&embs),
            )
            .unwrap();
        assert_eq!(doc_id, 1);

        let hits = idx
            .hybrid_search("embeddings", Some(&[0.0, 1.0, 0.0]), None, 2)
            .unwrap();
        assert_eq!(hits[0].speaker, "Guest");
    }

    fn turn(speaker: &str, text: &str) -> Turn {
        Turn {
            speaker: speaker.into(),
            text: text.into(),
            start: None,
            end: None,
        }
    }

    #[test]
    fn reads_never_create_or_initialize_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("typo.db");
        assert!(TranscriptIndex::open_read_only(&path).is_err());
        assert!(!path.exists());
        let other = Connection::open(&path).unwrap();
        other
            .execute_batch("CREATE TABLE unrelated (i INTEGER);")
            .unwrap();
        assert!(TranscriptIndex::open_read_only(&path).is_err());
        assert!(other.prepare("SELECT * FROM chunks").is_err());
    }

    #[test]
    fn a_foreign_database_is_refused_byte_for_byte_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        for (name, schema) in [
            ("app.db", "CREATE TABLE unrelated (i INTEGER);"),
            (
                "documents.db",
                "CREATE TABLE documents (id INTEGER); CREATE TABLE chunks (id INTEGER, document_id INTEGER);",
            ),
        ] {
            let path = dir.path().join(name);
            let other = Connection::open(&path).unwrap();
            other.execute_batch(schema).unwrap();
            drop(other);
            let before = std::fs::read(&path).unwrap();
            let error = TranscriptIndex::open(&path).err().unwrap().to_string();
            assert!(error.contains("Choose a new file name"), "{error}");
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn new_indexes_are_readable_by_the_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.db");
        let _open = TranscriptIndex::open(&path).unwrap();
        let files = || {
            std::fs::read_dir(dir.path())
                .unwrap()
                .map(|f| f.unwrap().path())
        };
        let all_private =
            || files().all(|f| f.metadata().unwrap().permissions().mode() & 0o777 == 0o600);
        assert!(all_private());
        assert_eq!(files().count(), 3);

        // An index from an earlier release becomes private when it is next written.
        for file in files() {
            std::fs::set_permissions(file, PermissionsExt::from_mode(0o644)).unwrap();
        }
        TranscriptIndex::open_read_only(&path).unwrap();
        assert!(!all_private());
        TranscriptIndex::open(&path).unwrap();
        assert!(all_private());
    }

    #[test]
    fn keyword_search_handles_operators_punctuation_and_late_matches() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let mut turns = vec![turn("Host", "common topic"); 110];
        turns.push(turn("Guest", "common follow-up don't X NOT"));
        let id = idx
            .insert_document("Episode", "e.wav", "model", &turns, None)
            .unwrap();
        let reader = TranscriptIndex::open_read_only(tmp.path()).unwrap();
        assert_eq!(reader.embedding_dim().unwrap(), None);
        assert_eq!(reader.get_section(id, 110, 1).unwrap()[0].speaker, "Guest");
        for q in [
            "common",
            "follow-up",
            "don't",
            "X",
            "NOT",
            "X AND Y",
            "OR X NEAR",
        ] {
            let hits = reader.hybrid_search(q, None, Some("guest"), 1).unwrap();
            assert_eq!(hits.len(), 1, "{q}");
            assert_eq!(hits[0].chunk_index, 110);
        }
        assert!(reader
            .hybrid_search("...", None, None, 1)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn punctuation_does_not_create_independent_fragments() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let turns = [
            turn("Guest", "don't follow-up résumé"),
            turn("Host", "can't keep up"),
        ];
        idx.insert_document("Episode", "e.wav", "model", &turns, None)
            .unwrap();
        for q in [
            "don't",
            "follow-up",
            "re\u{301}sume\u{301}",
            r#""follow-up""#,
        ] {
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
        idx.insert_document("Text", "text.wav", "model", &[turn("Guest", "other")], None)
            .unwrap();
        idx.insert_document("A", "a.wav", "model", &turns, Some(&[vec![1.0; 3]]))
            .unwrap();
        assert_eq!(idx.embedding_dim().unwrap(), Some(3));
        assert_eq!(idx.hybrid_search("other", None, None, 5).unwrap().len(), 1);
        assert_eq!(
            idx.hybrid_search("example", Some(&[1.0; 3]), None, 5)
                .unwrap()
                .len(),
            1
        );
        assert!(idx
            .insert_document("B", "b.wav", "model", &turns, Some(&[vec![1.0; 2]]))
            .is_err());
        assert!(idx
            .hybrid_search("example", Some(&[1.0; 2]), None, 1)
            .is_err());
        assert_eq!(
            idx.hybrid_search("example", None, None, 5).unwrap().len(),
            1
        );
    }

    #[test]
    fn replacement_updates_fts_atomically_and_keeps_section_ids() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let before = idx
            .insert_document("A", "one.wav", "m", &[turn("A", "old")], None)
            .unwrap();
        let after = idx
            .insert_document("B", "one.wav", "m", &[turn("B", "new")], None)
            .unwrap();
        assert_eq!(before, after);
        assert!(idx.hybrid_search("old", None, None, 4).unwrap().is_empty());
        assert_eq!(idx.hybrid_search("new", None, None, 4).unwrap().len(), 1);
        assert!(idx
            .insert_document("C", "one.wav", "m", &[turn("C", "invalid")], Some(&[]))
            .is_err());
        assert_eq!(idx.get_section(before, 0, 5).unwrap()[0].content, "new");
        idx.conn
            .execute(
                "UPDATE chunks SET content = 'edited' WHERE document_id = ?1",
                [before],
            )
            .unwrap();
        assert!(idx.hybrid_search("new", None, None, 4).unwrap().is_empty());
        assert_eq!(idx.hybrid_search("edited", None, None, 4).unwrap().len(), 1);
        idx.conn
            .execute("DELETE FROM documents WHERE id=?1", [before])
            .unwrap();
        assert!(idx.get_section(before, 0, 5).unwrap().is_empty());
        assert!(idx
            .hybrid_search("edited", None, None, 4)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn media_identity_is_distinct_from_public_source() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        let mut insert = |input: &str| {
            idx.insert_document_for_input(
                input,
                "Episode",
                "https://example.org/watch",
                "m",
                &[turn("Host", "hello")],
                None,
            )
            .unwrap()
        };
        let first = insert("https://example.org/watch?v=aaa&expires=1");
        assert_eq!(first, insert("https://example.org/watch?v=aaa&expires=2"));
        assert_ne!(first, insert("https://example.org/watch?v=bbb"));
        assert_ne!(insert("a/interview.mp3"), insert("b/interview.mp3"));
        assert_eq!(idx.hybrid_search("hello", None, None, 10).unwrap().len(), 4);
    }

    #[test]
    fn long_passages_have_timing_and_context_near_the_match() {
        let mut original = turn("Host", &format!("{}needle", "filler ".repeat(290)));
        original.start = Some("00:01".into());
        original.end = Some("15:00".into());
        let passages = index_passages(&[original]);
        assert!(passages.len() > 1);
        assert!(passages
            .iter()
            .all(|p| p.text.chars().count() <= 900 && p.speaker == "Host"));
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        idx.insert_document("Lecture", "lecture.mp3", "m", &passages, None)
            .unwrap();
        let hits = idx.hybrid_search("needle", None, None, 1).unwrap();
        assert_eq!(hits[0].start.as_deref(), Some("00:01"));
        assert_eq!(hits[0].end.as_deref(), Some("15:00"));
        assert!(hits[0].snippet.as_ref().unwrap().contains("needle"));
        let unspaced = "文".repeat(2100);
        let split = index_passages(&[turn("Host", &unspaced)]);
        assert_eq!(split.len(), 3);
        assert_eq!(
            split.iter().map(|p| p.text.as_str()).collect::<String>(),
            unspaced
        );
    }

    #[test]
    fn legacy_indexes_stay_readable_before_and_after_upgrade() {
        let tmp = NamedTempFile::new().unwrap();
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        idx.insert_document("A", "file.wav", "m", &[turn("A", "hello")], None)
            .unwrap();
        idx.conn
            .execute_batch(
                "DROP TABLE source_keys;
            ALTER TABLE chunks DROP COLUMN start_time;
            ALTER TABLE chunks DROP COLUMN end_time;",
            )
            .unwrap();
        drop(idx);
        let reader = TranscriptIndex::open_read_only(tmp.path()).unwrap();
        assert_eq!(
            reader.hybrid_search("hello", None, None, 2).unwrap()[0].start,
            None
        );
        drop(reader);
        let mut idx = TranscriptIndex::open(tmp.path()).unwrap();
        idx.insert_document("B", "file.wav", "m", &[turn("B", "hello")], None)
            .unwrap();
        let hits = idx.hybrid_search("hello", None, None, 2).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].speaker, "B");
    }
}
