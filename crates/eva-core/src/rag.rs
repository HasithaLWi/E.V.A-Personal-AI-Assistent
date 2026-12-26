use crate::config::EvaConfig;
use crate::memory::{BrainStore, KnowledgeChunkHit};
use anyhow::Result;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::Path;
use walkdir::WalkDir;

const ALLOWED_EXTS: &[&str] = &[
    "md", "txt", "json", "toml", "yaml", "yml", "rs", "java", "sql", "log", "ps1", "py",
];

#[derive(Debug, Clone, Serialize)]
pub struct IngestReport {
    pub scanned_files: usize,
    pub indexed_files: usize,
    pub skipped_unchanged: usize,
    pub removed_missing: usize,
    pub total_chunks_written: usize,
}

fn sha256_str(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    format!("{:x}", h.finalize())
}

fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if current.len() + line.len() + 1 > max_chars && !current.trim().is_empty() {
            chunks.push(current.trim().to_string());
            current.clear();
        }
        if line.len() > max_chars {
            for slice in line.as_bytes().chunks(max_chars) {
                chunks.push(String::from_utf8_lossy(slice).to_string());
            }
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.trim().is_empty() {
        chunks.push(current.trim().to_string());
    }
    chunks
}

/// Recursively ingests technical documentation & notes from `D:\PersonalAI\Brain\Knowledge`
/// (or an explicit path) into SQLite FTS5 (`knowledge_chunks_fts`) — 0 MB VRAM, instant search.
pub fn ingest_knowledge_dir(
    cfg: &EvaConfig,
    store: &mut BrainStore,
    override_dir: Option<&Path>,
) -> Result<IngestReport> {
    let root = override_dir.unwrap_or(&cfg.knowledge_dir);
    if !root.exists() {
        std::fs::create_dir_all(root)?;
        return Ok(IngestReport {
            scanned_files: 0,
            indexed_files: 0,
            skipped_unchanged: 0,
            removed_missing: 0,
            total_chunks_written: 0,
        });
    }

    let mut scanned = 0usize;
    let mut indexed = 0usize;
    let mut skipped = 0usize;
    let mut removed = 0usize;
    let mut total_chunks = 0usize;
    let mut seen_paths = BTreeSet::new();

    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .unwrap_or_default();
        if !ALLOWED_EXTS.contains(&ext.as_str()) {
            continue;
        }
        scanned += 1;
        let Ok(content) = std::fs::read_to_string(path) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }
        let hash = sha256_str(&content);
        let path_str = path.to_string_lossy().to_string();
        seen_paths.insert(path_str.clone());

        if let Some((_, existing_hash)) = store.get_knowledge_doc_hash(&path_str)? {
            if existing_hash == hash {
                skipped += 1;
                continue;
            }
        }

        let chunks = chunk_text(&content, 700);
        total_chunks += chunks.len();
        store.replace_knowledge_doc(&path_str, &hash, &chunks)?;
        indexed += 1;
    }

    // Prune stale docs under `root` that were deleted from disk.
    let root_norm = root.to_string_lossy().to_lowercase();
    for existing in store.list_knowledge_doc_paths()? {
        if existing.to_lowercase().starts_with(&root_norm)
            && !seen_paths.contains(&existing)
            && !Path::new(&existing).exists()
        {
            if store.delete_knowledge_doc(&existing)? {
                removed += 1;
            }
        }
    }

    Ok(IngestReport {
        scanned_files: scanned,
        indexed_files: indexed,
        skipped_unchanged: skipped,
        removed_missing: removed,
        total_chunks_written: total_chunks,
    })
}

pub fn search_knowledge(
    store: &BrainStore,
    query: &str,
    limit: usize,
) -> Result<Vec<KnowledgeChunkHit>> {
    store.search_knowledge_chunks(query, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn rag_ingests_chunks_skips_unchanged_and_searches() {
        let dir = std::env::temp_dir().join(format!("eva_rag_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let doc = dir.join("mysql_notes.md");
        std::fs::File::create(&doc)
            .unwrap()
            .write_all(b"# MySQL Troubleshooting\nIf MySQL80 fails to start on port 3306, check error logs in ProgramData.")
            .unwrap();

        let cfg = EvaConfig::default();
        let mut store = BrainStore::open_in_memory().unwrap();

        let r1 = ingest_knowledge_dir(&cfg, &mut store, Some(&dir)).unwrap();
        assert_eq!(r1.indexed_files, 1);
        assert_eq!(r1.skipped_unchanged, 0);

        let r2 = ingest_knowledge_dir(&cfg, &mut store, Some(&dir)).unwrap();
        assert_eq!(r2.indexed_files, 0);
        assert_eq!(r2.skipped_unchanged, 1);

        let hits = search_knowledge(&store, "MySQL80 3306", 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].content.contains("ProgramData"));

        // Deleting a doc on disk prunes it cleanly from SQLite + FTS5
        std::fs::remove_file(&doc).unwrap();
        let r3 = ingest_knowledge_dir(&cfg, &mut store, Some(&dir)).unwrap();
        assert_eq!(r3.removed_missing, 1);
        assert!(search_knowledge(&store, "MySQL80", 3).unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
