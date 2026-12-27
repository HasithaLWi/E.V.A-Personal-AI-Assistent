use anyhow::Result;
use chrono::{Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub id: i64,
    pub kind: String,
    pub key: String,
    pub value: String,
    pub source: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectEntry {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub language: Option<String>,
    pub ide: Option<String>,
    pub dependencies: Option<String>,
    pub notes: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtectedApp {
    pub name: String,
    pub reason: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: i64,
    pub timestamp: String,
    pub user_prompt: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub policy_decision: String,
    pub outcome: String,
    pub latency_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkSession {
    pub id: i64,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub project_name: Option<String>,
    pub summary: String,
    pub snapshot_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationMessage {
    pub id: i64,
    pub conversation_id: i64,
    pub role: String,
    pub content: String,
    pub tool_summary: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldFact {
    pub id: i64,
    pub category: String,
    pub subject: String,
    pub predicate: String,
    pub object_value: String,
    pub source: String,
    pub confidence: f64,
    pub approval_status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub trigger_phrase: String,
    pub version: i64,
    pub status: String,
    pub permissions_json: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillStepRecord {
    pub step_order: i64,
    pub tool_name: String,
    pub arguments_json: String,
    pub condition_expr: String,
    pub on_failure: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedbackEntry {
    pub id: i64,
    pub audit_id: Option<i64>,
    pub conversation_id: Option<i64>,
    pub prompt: String,
    pub rating: String,
    pub correction: Option<String>,
    pub approved_for_training: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrainStats {
    pub conversations: i64,
    pub messages: i64,
    pub memories: i64,
    pub world_facts_verified: i64,
    pub world_facts_pending: i64,
    pub skills: i64,
    pub feedback_count: i64,
    pub training_examples: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetentionPolicy {
    pub chatter_days: i64,
    pub message_days: i64,
    pub pending_fact_days: i64,
    pub rejected_fact_days: i64,
    pub audit_days: i64,
    pub snapshot_days: i64,
    pub archive_dir: Option<PathBuf>,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            chatter_days: 7,
            message_days: 30,
            pending_fact_days: 30,
            rejected_fact_days: 7,
            audit_days: 30,
            snapshot_days: 14,
            archive_dir: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GcReport {
    pub dry_run: bool,
    pub conversations_distilled: usize,
    pub chatter_messages_pruned: usize,
    pub old_messages_pruned: usize,
    pub empty_conversations_pruned: usize,
    pub expired_pending_facts_pruned: usize,
    pub rejected_facts_pruned: usize,
    pub old_read_audits_pruned: usize,
    pub work_snapshots_cleared: usize,
    pub archive_file: Option<String>,
    pub db_bytes_before: u64,
    pub db_bytes_after: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllowedApp {
    pub alias: String,
    pub executable: String,
    pub description: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AllowedService {
    pub service_name: String,
    pub description: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineBatch {
    pub batch_id: String,
    pub reason: String,
    pub status: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineItem {
    pub id: i64,
    pub batch_id: String,
    pub original_path: String,
    pub quarantine_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogEvent {
    pub id: i64,
    pub severity: String,
    pub category: String,
    pub summary: String,
    pub details_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeChunkHit {
    pub path: String,
    pub chunk_index: i64,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    pub status: String,
    pub last_error: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsultationRecord {
    pub id: i64,
    pub problem: String,
    pub provider_profile: String,
    pub redacted_question: String,
    pub external_advice: String,
    pub local_evaluation: String,
    pub outcome: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelVersion {
    pub version: String,
    pub base_model: String,
    pub adapter_path: String,
    pub eval_score: f64,
    pub status: String,
    pub notes: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainingExampleRecord {
    pub id: i64,
    pub instruction: String,
    pub context_json: String,
    pub expected_json: String,
    pub source: String,
    pub approved: bool,
    pub exported: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingActionRecord {
    pub proposal_id: String,
    pub conversation_id: i64,
    pub user_prompt: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub level: i64,
    pub action: String,
    pub target: String,
    pub details: String,
    pub status: String,
    pub outcome_message: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileMoveRecord {
    pub id: i64,
    pub batch_id: String,
    pub reason: String,
    pub source_path: String,
    pub dest_path: String,
    pub status: String,
    pub created_at: String,
}

fn normalize_app_token(s: &str) -> String {
    let lower = s.trim().to_lowercase();
    let stripped = lower.strip_suffix(".exe").unwrap_or(&lower);
    stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Shared normalized matching for protected apps and process names
/// (e.g. `intellij_idea` <-> `IntelliJ IDEA` <-> `idea64.exe`).
pub fn is_protected_match(process_or_app: &str, protected_pattern: &str) -> bool {
    let a = normalize_app_token(process_or_app);
    let b = normalize_app_token(protected_pattern);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b || a.contains(&b) || b.contains(&a) {
        return true;
    }
    let intellij_a = a.contains("intellij") || a == "idea64" || a == "idea";
    let intellij_b = b.contains("intellij") || b == "idea64" || b == "idea";
    if intellij_a && intellij_b {
        return true;
    }
    let defender_a = a.contains("defender") || a == "msmpeng";
    let defender_b = b.contains("defender") || b == "msmpeng";
    defender_a && defender_b
}

fn build_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{}\"*", t))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" OR "))
    }
}

/// Persistent SQLite + FTS5 brain store for continuous conversations, memories,
/// Personal World Model facts, skills, feedback, work sessions, and audits.
pub struct BrainStore {
    conn: Connection,
    db_path: Option<PathBuf>,
}

impl BrainStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        let store = Self {
            conn,
            db_path: Some(path.to_path_buf()),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let store = Self {
            conn,
            db_path: None,
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
        )?;
        let ver: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap_or(0);
        if ver >= 9 {
            return Ok(());
        }

        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS memories (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                kind TEXT NOT NULL,
                key TEXT NOT NULL UNIQUE,
                value TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT 'user',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                kind,
                key,
                value,
                content='memories',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
                INSERT INTO memories_fts(rowid, kind, key, value)
                VALUES (new.id, new.kind, new.key, new.value);
            END;

            CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, kind, key, value)
                VALUES('delete', old.id, old.kind, old.key, old.value);
            END;

            CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, kind, key, value)
                VALUES('delete', old.id, old.kind, old.key, old.value);
                INSERT INTO memories_fts(rowid, kind, key, value)
                VALUES (new.id, new.kind, new.key, new.value);
            END;

            CREATE TABLE IF NOT EXISTS projects (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                path TEXT NOT NULL,
                language TEXT,
                ide TEXT,
                dependencies TEXT,
                notes TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS protected_apps (
                name TEXT PRIMARY KEY,
                reason TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp TEXT NOT NULL,
                user_prompt TEXT NOT NULL,
                tool_name TEXT NOT NULL,
                arguments_json TEXT NOT NULL,
                policy_decision TEXT NOT NULL,
                outcome TEXT NOT NULL,
                latency_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS work_sessions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                project_name TEXT,
                summary TEXT NOT NULL,
                snapshot_json TEXT
            );

            CREATE TABLE IF NOT EXISTS conversations (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                active INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                tool_summary TEXT,
                created_at TEXT NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                role,
                content,
                tool_summary,
                content='messages',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, role, content, tool_summary)
                VALUES (new.id, new.role, new.content, COALESCE(new.tool_summary, ''));
            END;

            CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, role, content, tool_summary)
                VALUES('delete', old.id, old.role, old.content, COALESCE(old.tool_summary, ''));
            END;

            CREATE TABLE IF NOT EXISTS world_facts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                category TEXT NOT NULL,
                subject TEXT NOT NULL,
                predicate TEXT NOT NULL,
                object_value TEXT NOT NULL,
                source TEXT NOT NULL,
                confidence REAL NOT NULL DEFAULT 0.8,
                approval_status TEXT NOT NULL DEFAULT 'inferred_pending',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                UNIQUE(category, subject, predicate)
            );

            CREATE TABLE IF NOT EXISTS skills (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL,
                trigger_phrase TEXT NOT NULL DEFAULT '',
                version INTEGER NOT NULL DEFAULT 1,
                status TEXT NOT NULL DEFAULT 'proposed',
                permissions_json TEXT NOT NULL DEFAULT '{}',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS skill_steps (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                skill_id TEXT NOT NULL REFERENCES skills(id) ON DELETE CASCADE,
                step_order INTEGER NOT NULL,
                tool_name TEXT NOT NULL,
                arguments_json TEXT NOT NULL DEFAULT '{}',
                condition_expr TEXT NOT NULL DEFAULT 'always',
                on_failure TEXT NOT NULL DEFAULT 'stop'
            );

            CREATE TABLE IF NOT EXISTS feedback (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                audit_id INTEGER,
                conversation_id INTEGER,
                prompt TEXT NOT NULL,
                rating TEXT NOT NULL,
                correction TEXT,
                approved_for_training INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS training_examples (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                instruction TEXT NOT NULL,
                context_json TEXT NOT NULL DEFAULT '{}',
                expected_json TEXT NOT NULL DEFAULT '{}',
                source TEXT NOT NULL,
                approved INTEGER NOT NULL DEFAULT 0,
                exported INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS authority_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS allowed_apps (
                alias TEXT PRIMARY KEY,
                executable TEXT NOT NULL,
                description TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS allowed_services (
                service_name TEXT PRIMARY KEY,
                description TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS quarantine_batches (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                batch_id TEXT NOT NULL UNIQUE,
                reason TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'active',
                file_count INTEGER NOT NULL DEFAULT 0,
                total_bytes INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS quarantine_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                batch_id TEXT NOT NULL REFERENCES quarantine_batches(batch_id) ON DELETE CASCADE,
                original_path TEXT NOT NULL,
                quarantine_path TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                sha256 TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'quarantined',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS watchdog_snapshots (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                snapshot_json TEXT NOT NULL,
                c_free_gb REAL NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS watchdog_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                severity TEXT NOT NULL,
                category TEXT NOT NULL,
                summary TEXT NOT NULL,
                details_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS knowledge_docs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                path TEXT NOT NULL UNIQUE,
                sha256 TEXT NOT NULL,
                chunk_count INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS knowledge_chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                doc_id INTEGER NOT NULL REFERENCES knowledge_docs(id) ON DELETE CASCADE,
                path TEXT NOT NULL,
                chunk_index INTEGER NOT NULL,
                content TEXT NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_chunks_fts USING fts5(
                path,
                content,
                content='knowledge_chunks',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS knowledge_chunks_ai AFTER INSERT ON knowledge_chunks BEGIN
                INSERT INTO knowledge_chunks_fts(rowid, path, content)
                VALUES (new.id, new.path, new.content);
            END;

            CREATE TRIGGER IF NOT EXISTS knowledge_chunks_ad AFTER DELETE ON knowledge_chunks BEGIN
                INSERT INTO knowledge_chunks_fts(knowledge_chunks_fts, rowid, path, content)
                VALUES('delete', old.id, old.path, old.content);
            END;

            CREATE TABLE IF NOT EXISTS provider_profiles (
                id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                label TEXT NOT NULL,
                base_url TEXT NOT NULL,
                model TEXT NOT NULL,
                api_key_env TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'available',
                last_error TEXT,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS consultations (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                problem TEXT NOT NULL,
                provider_profile TEXT NOT NULL,
                redacted_question TEXT NOT NULL,
                external_advice TEXT NOT NULL,
                local_evaluation TEXT NOT NULL DEFAULT 'pending_verification',
                outcome TEXT NOT NULL DEFAULT 'recorded',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS model_versions (
                version TEXT PRIMARY KEY,
                base_model TEXT NOT NULL,
                adapter_path TEXT NOT NULL,
                eval_score REAL NOT NULL DEFAULT 0.0,
                status TEXT NOT NULL DEFAULT 'candidate',
                notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS pending_actions (
                proposal_id TEXT PRIMARY KEY,
                conversation_id INTEGER NOT NULL,
                user_prompt TEXT NOT NULL,
                tool_name TEXT NOT NULL,
                arguments_json TEXT NOT NULL,
                level INTEGER NOT NULL,
                action TEXT NOT NULL,
                target TEXT NOT NULL,
                details TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                outcome_message TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS file_moves (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                batch_id TEXT NOT NULL,
                reason TEXT NOT NULL,
                source_path TEXT NOT NULL,
                dest_path TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'moved',
                created_at TEXT NOT NULL
            );

            INSERT OR IGNORE INTO world_facts (category, subject, predicate, object_value, source, confidence, approval_status, created_at, updated_at)
            SELECT 'owner', kind, key, value, source, 1.0, 'verified_user', created_at, updated_at
            FROM memories
            WHERE kind IN ('fact', 'preference');
            "#,
        )?;

        self.seed_default_protections()?;
        self.seed_default_allowlists()?;
        self.conn.execute_batch("PRAGMA user_version = 9;")?;
        Ok(())
    }

    fn seed_default_allowlists(&self) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT OR IGNORE INTO authority_state (key, value, updated_at) VALUES ('global_stop', 'false', ?1)",
            params![now],
        )?;

        let default_apps = [
            ("mspaint", "mspaint.exe", "Microsoft Paint"),
            ("notepad", "notepad.exe", "Windows Notepad"),
            ("calc", "calc.exe", "Windows Calculator"),
            ("explorer", "explorer.exe", "Windows File Explorer"),
            ("taskmgr", "taskmgr.exe", "Windows Task Manager"),
        ];
        for (alias, exe, desc) in default_apps {
            self.conn.execute(
                "INSERT OR IGNORE INTO allowed_apps (alias, executable, description, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![alias, exe, desc, now],
            )?;
        }

        let default_services = [
            ("MySQL", "Local MySQL database service"),
            ("MySQL80", "Local MySQL 8.0 database service"),
        ];
        for (svc, desc) in default_services {
            self.conn.execute(
                "INSERT OR IGNORE INTO allowed_services (service_name, description, created_at) VALUES (?1, ?2, ?3)",
                params![svc, desc, now],
            )?;
        }
        Ok(())
    }

    fn seed_default_protections(&self) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let defaults = [
            ("Windows Defender", "Core OS security protection"),
            ("MsMpEng.exe", "Windows Defender Antimalware Service"),
            ("System", "Windows kernel process"),
            ("Registry", "Windows Registry kernel process"),
            ("csrss.exe", "Windows Client/Server Runtime Subsystem"),
            ("lsass.exe", "Windows Local Security Authority"),
        ];
        for (name, reason) in defaults {
            self.conn.execute(
                "INSERT OR IGNORE INTO protected_apps (name, reason, created_at) VALUES (?1, ?2, ?3)",
                params![name, reason, now],
            )?;
        }
        Ok(())
    }

    pub fn upsert_memory(&self, kind: &str, key: &str, value: &str, source: &str) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO memories (kind, key, value, source, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?5)
            ON CONFLICT(key) DO UPDATE SET
                kind = excluded.kind,
                value = excluded.value,
                source = excluded.source,
                updated_at = excluded.updated_at
            "#,
            params![kind, key, value, source, now],
        )?;

        let id: i64 = self.conn.query_row(
            "SELECT id FROM memories WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn search_memories(&self, query: &str, limit: usize) -> Result<Vec<MemoryEntry>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut stmt = self.conn.prepare(
                "SELECT id, kind, key, value, source, updated_at FROM memories ORDER BY updated_at DESC LIMIT ?1",
            )?;
            let rows = stmt
                .query_map(params![limit as i64], |row| {
                    Ok(MemoryEntry {
                        id: row.get(0)?,
                        kind: row.get(1)?,
                        key: row.get(2)?,
                        value: row.get(3)?,
                        source: row.get(4)?,
                        updated_at: row.get(5)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(rows);
        }

        let Some(fts_query) = build_fts_query(trimmed) else {
            return Ok(Vec::new());
        };

        let mut stmt = self.conn.prepare(
            r#"
            SELECT m.id, m.kind, m.key, m.value, m.source, m.updated_at
            FROM memories_fts f
            JOIN memories m ON m.id = f.rowid
            WHERE memories_fts MATCH ?1
            ORDER BY bm25(memories_fts)
            LIMIT ?2
            "#,
        )?;
        let rows = stmt
            .query_map(params![fts_query, limit as i64], |row| {
                Ok(MemoryEntry {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    key: row.get(2)?,
                    value: row.get(3)?,
                    source: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn upsert_project(
        &self,
        name: &str,
        path: &str,
        language: Option<&str>,
        ide: Option<&str>,
        dependencies: Option<&str>,
        notes: Option<&str>,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO projects (name, path, language, ide, dependencies, notes, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(name) DO UPDATE SET
                path = excluded.path,
                language = COALESCE(excluded.language, projects.language),
                ide = COALESCE(excluded.ide, projects.ide),
                dependencies = COALESCE(excluded.dependencies, projects.dependencies),
                notes = COALESCE(excluded.notes, projects.notes),
                updated_at = excluded.updated_at
            "#,
            params![name, path, language, ide, dependencies, notes, now],
        )?;
        Ok(())
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, path, language, ide, dependencies, notes, updated_at FROM projects ORDER BY updated_at DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ProjectEntry {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    path: row.get(2)?,
                    language: row.get(3)?,
                    ide: row.get(4)?,
                    dependencies: row.get(5)?,
                    notes: row.get(6)?,
                    updated_at: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn add_protected_app(&self, name: &str, reason: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO protected_apps (name, reason, created_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(name) DO UPDATE SET reason = excluded.reason
            "#,
            params![name, reason, now],
        )?;
        Ok(())
    }

    pub fn list_protected_apps(&self) -> Result<Vec<ProtectedApp>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name, reason, created_at FROM protected_apps ORDER BY name")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ProtectedApp {
                    name: row.get(0)?,
                    reason: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn is_protected_app(&self, process_or_app: &str) -> Result<bool> {
        let apps = self.list_protected_apps()?;
        Ok(apps
            .iter()
            .any(|app| is_protected_match(process_or_app, &app.name)))
    }

    pub fn log_audit(
        &self,
        user_prompt: &str,
        tool_name: &str,
        arguments_json: &str,
        policy_decision: &str,
        outcome: &str,
        latency_ms: i64,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO audit_log (timestamp, user_prompt, tool_name, arguments_json, policy_decision, outcome, latency_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                now,
                user_prompt,
                tool_name,
                arguments_json,
                policy_decision,
                outcome,
                latency_ms
            ],
        )?;
        Ok(())
    }

    pub fn recent_audits(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, timestamp, user_prompt, tool_name, arguments_json, policy_decision, outcome, latency_ms FROM audit_log ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(AuditEntry {
                    id: row.get(0)?,
                    timestamp: row.get(1)?,
                    user_prompt: row.get(2)?,
                    tool_name: row.get(3)?,
                    arguments_json: row.get(4)?,
                    policy_decision: row.get(5)?,
                    outcome: row.get(6)?,
                    latency_ms: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn save_work_session(
        &self,
        project_name: Option<&str>,
        summary: &str,
        snapshot_json: Option<&str>,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO work_sessions (started_at, ended_at, project_name, summary, snapshot_json) VALUES (?1, ?1, ?2, ?3, ?4)",
            params![now, project_name, summary, snapshot_json],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn latest_work_session(&self) -> Result<Option<WorkSession>> {
        let session = self
            .conn
            .query_row(
                "SELECT id, started_at, ended_at, project_name, summary, snapshot_json FROM work_sessions ORDER BY id DESC LIMIT 1",
                [],
                |row| {
                    Ok(WorkSession {
                        id: row.get(0)?,
                        started_at: row.get(1)?,
                        ended_at: row.get(2)?,
                        project_name: row.get(3)?,
                        summary: row.get(4)?,
                        snapshot_json: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(session)
    }

    // --- Continuous Conversations (L2 + L3) ---

    pub fn get_or_create_active_conversation(&self) -> Result<Conversation> {
        let existing = self
            .conn
            .query_row(
                "SELECT id, title, summary, active, created_at, updated_at FROM conversations WHERE active = 1 ORDER BY id DESC LIMIT 1",
                [],
                |row| {
                    Ok(Conversation {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        summary: row.get(2)?,
                        active: row.get::<_, i64>(3)? != 0,
                        created_at: row.get(4)?,
                        updated_at: row.get(5)?,
                    })
                },
            )
            .optional()?;

        if let Some(conv) = existing {
            return Ok(conv);
        }
        self.start_new_conversation(None)
    }

    pub fn start_new_conversation(&self, title: Option<&str>) -> Result<Conversation> {
        let now = Utc::now().to_rfc3339();
        let resolved_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("E.V.A. Session")
            .to_string();

        self.conn
            .execute("UPDATE conversations SET active = 0 WHERE active = 1", [])?;
        self.conn.execute(
            "INSERT INTO conversations (title, summary, active, created_at, updated_at) VALUES (?1, '', 1, ?2, ?2)",
            params![resolved_title, now],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(Conversation {
            id,
            title: resolved_title,
            summary: String::new(),
            active: true,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn get_conversation(&self, id: i64) -> Result<Option<Conversation>> {
        let conv = self
            .conn
            .query_row(
                "SELECT id, title, summary, active, created_at, updated_at FROM conversations WHERE id = ?1",
                params![id],
                |row| {
                    Ok(Conversation {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        summary: row.get(2)?,
                        active: row.get::<_, i64>(3)? != 0,
                        created_at: row.get(4)?,
                        updated_at: row.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(conv)
    }

    pub fn list_conversations(&self, limit: usize) -> Result<Vec<Conversation>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, summary, active, created_at, updated_at FROM conversations ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(Conversation {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    summary: row.get(2)?,
                    active: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn update_conversation_summary(&self, conv_id: i64, summary: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE conversations SET summary = ?1, updated_at = ?2 WHERE id = ?3",
            params![summary.trim(), now, conv_id],
        )?;
        Ok(())
    }

    pub fn append_message(
        &self,
        conv_id: i64,
        role: &str,
        content: &str,
        tool_summary: Option<&str>,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO messages (conversation_id, role, content, tool_summary, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![conv_id, role, content, tool_summary, now],
        )?;
        self.conn.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE id = ?2",
            params![now, conv_id],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn recent_messages(&self, conv_id: i64, limit: usize) -> Result<Vec<ConversationMessage>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, conversation_id, role, content, tool_summary, created_at
            FROM (
                SELECT id, conversation_id, role, content, tool_summary, created_at
                FROM messages
                WHERE conversation_id = ?1
                ORDER BY id DESC
                LIMIT ?2
            )
            ORDER BY id ASC
            "#,
        )?;
        let rows = stmt
            .query_map(params![conv_id, limit as i64], |row| {
                Ok(ConversationMessage {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    tool_summary: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn search_messages(&self, query: &str, limit: usize) -> Result<Vec<ConversationMessage>> {
        let Some(fts_query) = build_fts_query(query.trim()) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            r#"
            SELECT m.id, m.conversation_id, m.role, m.content, m.tool_summary, m.created_at
            FROM messages_fts f
            JOIN messages m ON m.id = f.rowid
            WHERE messages_fts MATCH ?1
            ORDER BY bm25(messages_fts)
            LIMIT ?2
            "#,
        )?;
        let rows = stmt
            .query_map(params![fts_query, limit as i64], |row| {
                Ok(ConversationMessage {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    tool_summary: row.get(4)?,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    // --- Personal World Model ---

    pub fn upsert_world_fact(
        &self,
        category: &str,
        subject: &str,
        predicate: &str,
        object_value: &str,
        source: &str,
        confidence: f64,
        approval_status: &str,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO world_facts (category, subject, predicate, object_value, source, confidence, approval_status, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
            ON CONFLICT(category, subject, predicate) DO UPDATE SET
                object_value = CASE
                    WHEN world_facts.approval_status = 'verified_user' AND excluded.approval_status != 'verified_user'
                    THEN world_facts.object_value
                    ELSE excluded.object_value
                END,
                source = CASE
                    WHEN world_facts.approval_status = 'verified_user' AND excluded.approval_status != 'verified_user'
                    THEN world_facts.source
                    ELSE excluded.source
                END,
                confidence = MAX(world_facts.confidence, excluded.confidence),
                approval_status = CASE
                    WHEN world_facts.approval_status = 'verified_user' THEN 'verified_user'
                    ELSE excluded.approval_status
                END,
                updated_at = excluded.updated_at
            "#,
            params![
                category,
                subject,
                predicate,
                object_value,
                source,
                confidence,
                approval_status,
                now
            ],
        )?;
        let id: i64 = self.conn.query_row(
            "SELECT id FROM world_facts WHERE category = ?1 AND subject = ?2 AND predicate = ?3",
            params![category, subject, predicate],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn list_world_facts(&self, only_verified: bool) -> Result<Vec<WorldFact>> {
        let sql = if only_verified {
            "SELECT id, category, subject, predicate, object_value, source, confidence, approval_status, created_at, updated_at FROM world_facts WHERE approval_status IN ('verified_user', 'verified_system') ORDER BY category, subject, predicate"
        } else {
            "SELECT id, category, subject, predicate, object_value, source, confidence, approval_status, created_at, updated_at FROM world_facts ORDER BY approval_status DESC, category, subject"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(WorldFact {
                    id: row.get(0)?,
                    category: row.get(1)?,
                    subject: row.get(2)?,
                    predicate: row.get(3)?,
                    object_value: row.get(4)?,
                    source: row.get(5)?,
                    confidence: row.get(6)?,
                    approval_status: row.get(7)?,
                    created_at: row.get(8)?,
                    updated_at: row.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn set_world_fact_status(&self, id: i64, status: &str) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let changed = self.conn.execute(
            "UPDATE world_facts SET approval_status = ?1, updated_at = ?2 WHERE id = ?3",
            params![status, now, id],
        )?;
        Ok(changed > 0)
    }

    pub fn search_world_facts(&self, query: &str, limit: usize) -> Result<Vec<WorldFact>> {
        let trimmed = query.trim().to_lowercase();
        let all = self.list_world_facts(false)?;
        if trimmed.is_empty() {
            return Ok(all.into_iter().take(limit).collect());
        }
        let terms: Vec<&str> = trimmed
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|t| !t.is_empty())
            .collect();
        let matched: Vec<WorldFact> = all
            .into_iter()
            .filter(|f| {
                f.approval_status != "rejected" && {
                    let hay = format!(
                        "{} {} {} {}",
                        f.category, f.subject, f.predicate, f.object_value
                    )
                    .to_lowercase();
                    terms.iter().any(|t| hay.contains(t))
                }
            })
            .take(limit)
            .collect();
        Ok(matched)
    }

    // --- Skills Registry ---

    pub fn upsert_skill(
        &self,
        id: &str,
        name: &str,
        description: &str,
        trigger_phrase: &str,
        version: i64,
        status: &str,
        permissions_json: &str,
        steps: &[SkillStepRecord],
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO skills (id, name, description, trigger_phrase, version, status, permissions_json, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                trigger_phrase = excluded.trigger_phrase,
                version = excluded.version,
                status = excluded.status,
                permissions_json = excluded.permissions_json,
                updated_at = excluded.updated_at
            "#,
            params![
                id,
                name,
                description,
                trigger_phrase,
                version,
                status,
                permissions_json,
                now
            ],
        )?;
        self.conn
            .execute("DELETE FROM skill_steps WHERE skill_id = ?1", params![id])?;
        for s in steps {
            self.conn.execute(
                "INSERT INTO skill_steps (skill_id, step_order, tool_name, arguments_json, condition_expr, on_failure) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    s.step_order,
                    s.tool_name,
                    s.arguments_json,
                    s.condition_expr,
                    s.on_failure
                ],
            )?;
        }
        Ok(())
    }

    pub fn get_skill(&self, id: &str) -> Result<Option<(SkillRecord, Vec<SkillStepRecord>)>> {
        let skill = self
            .conn
            .query_row(
                "SELECT id, name, description, trigger_phrase, version, status, permissions_json, updated_at FROM skills WHERE id = ?1",
                params![id],
                |row| {
                    Ok(SkillRecord {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        description: row.get(2)?,
                        trigger_phrase: row.get(3)?,
                        version: row.get(4)?,
                        status: row.get(5)?,
                        permissions_json: row.get(6)?,
                        updated_at: row.get(7)?,
                    })
                },
            )
            .optional()?;

        let Some(rec) = skill else {
            return Ok(None);
        };

        let mut stmt = self.conn.prepare(
            "SELECT step_order, tool_name, arguments_json, condition_expr, on_failure FROM skill_steps WHERE skill_id = ?1 ORDER BY step_order ASC",
        )?;
        let steps = stmt
            .query_map(params![id], |row| {
                Ok(SkillStepRecord {
                    step_order: row.get(0)?,
                    tool_name: row.get(1)?,
                    arguments_json: row.get(2)?,
                    condition_expr: row.get(3)?,
                    on_failure: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some((rec, steps)))
    }

    pub fn list_skills(&self) -> Result<Vec<SkillRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, description, trigger_phrase, version, status, permissions_json, updated_at FROM skills ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SkillRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    description: row.get(2)?,
                    trigger_phrase: row.get(3)?,
                    version: row.get(4)?,
                    status: row.get(5)?,
                    permissions_json: row.get(6)?,
                    updated_at: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn update_skill_status(&self, id: &str, status: &str) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let changed = self.conn.execute(
            "UPDATE skills SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![status, now, id],
        )?;
        Ok(changed > 0)
    }

    // --- Authority State & Allowlists (Phase 2) ---

    pub fn is_global_stop_active(&self) -> Result<bool> {
        let val: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM authority_state WHERE key = 'global_stop'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(matches!(val.as_deref(), Some("true") | Some("1")))
    }

    pub fn set_global_stop(&self, stopped: bool) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let val = if stopped { "true" } else { "false" };
        self.conn.execute(
            r#"
            INSERT INTO authority_state (key, value, updated_at)
            VALUES ('global_stop', ?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at
            "#,
            params![val, now],
        )?;
        Ok(())
    }

    pub fn upsert_allowed_app(&self, alias: &str, executable: &str, description: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO allowed_apps (alias, executable, description, created_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(alias) DO UPDATE SET
                executable = excluded.executable,
                description = excluded.description
            "#,
            params![alias.trim().to_lowercase(), executable.trim(), description.trim(), now],
        )?;
        Ok(())
    }

    pub fn list_allowed_apps(&self) -> Result<Vec<AllowedApp>> {
        let mut stmt = self
            .conn
            .prepare("SELECT alias, executable, description, created_at FROM allowed_apps ORDER BY alias")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(AllowedApp {
                    alias: row.get(0)?,
                    executable: row.get(1)?,
                    description: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn upsert_allowed_service(&self, service_name: &str, description: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO allowed_services (service_name, description, created_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(service_name) DO UPDATE SET description = excluded.description
            "#,
            params![service_name.trim(), description.trim(), now],
        )?;
        Ok(())
    }

    pub fn list_allowed_services(&self) -> Result<Vec<AllowedService>> {
        let mut stmt = self
            .conn
            .prepare("SELECT service_name, description, created_at FROM allowed_services ORDER BY service_name")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(AllowedService {
                    service_name: row.get(0)?,
                    description: row.get(1)?,
                    created_at: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    // --- Quarantine Manifests (Phase 2) ---

    pub fn create_quarantine_batch(&self, batch_id: &str, reason: &str) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO quarantine_batches (batch_id, reason, status, file_count, total_bytes, created_at) VALUES (?1, ?2, 'active', 0, 0, ?3)",
            params![batch_id, reason, now],
        )?;
        Ok(())
    }

    pub fn add_quarantine_item(
        &self,
        batch_id: &str,
        original_path: &str,
        quarantine_path: &str,
        size_bytes: u64,
        sha256: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO quarantine_items (batch_id, original_path, quarantine_path, size_bytes, sha256, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, 'quarantined', ?6)",
            params![batch_id, original_path, quarantine_path, size_bytes as i64, sha256, now],
        )?;
        self.conn.execute(
            "UPDATE quarantine_batches SET file_count = file_count + 1, total_bytes = total_bytes + ?1 WHERE batch_id = ?2",
            params![size_bytes as i64, batch_id],
        )?;
        Ok(())
    }

    pub fn list_quarantine_batches(&self) -> Result<Vec<QuarantineBatch>> {
        let mut stmt = self.conn.prepare(
            "SELECT batch_id, reason, status, file_count, total_bytes, created_at FROM quarantine_batches ORDER BY id DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(QuarantineBatch {
                    batch_id: row.get(0)?,
                    reason: row.get(1)?,
                    status: row.get(2)?,
                    file_count: row.get::<_, i64>(3)? as usize,
                    total_bytes: row.get::<_, i64>(4)? as u64,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn list_quarantine_items(&self, batch_id: &str) -> Result<Vec<QuarantineItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, batch_id, original_path, quarantine_path, size_bytes, sha256, status, created_at FROM quarantine_items WHERE batch_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![batch_id], |row| {
                Ok(QuarantineItem {
                    id: row.get(0)?,
                    batch_id: row.get(1)?,
                    original_path: row.get(2)?,
                    quarantine_path: row.get(3)?,
                    size_bytes: row.get::<_, i64>(4)? as u64,
                    sha256: row.get(5)?,
                    status: row.get(6)?,
                    created_at: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn set_quarantine_item_status(&self, id: i64, status: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE quarantine_items SET status = ?1 WHERE id = ?2",
            params![status, id],
        )?;
        Ok(())
    }

    pub fn set_quarantine_batch_status(&self, batch_id: &str, status: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE quarantine_batches SET status = ?1 WHERE batch_id = ?2",
            params![status, batch_id],
        )?;
        Ok(())
    }

    // --- Watchdog (Phase 3) ---

    pub fn latest_watchdog_snapshot(&self) -> Result<Option<(String, f64, String)>> {
        self.conn
            .query_row(
                "SELECT snapshot_json, c_free_gb, created_at FROM watchdog_snapshots ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_watchdog_snapshot(&self, snapshot_json: &str, c_free_gb: f64) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO watchdog_snapshots (snapshot_json, c_free_gb, created_at) VALUES (?1, ?2, ?3)",
            params![snapshot_json, c_free_gb, now],
        )?;
        // Keep only the latest 30 snapshots so eva.db stays lean
        self.conn.execute(
            "DELETE FROM watchdog_snapshots WHERE id NOT IN (SELECT id FROM watchdog_snapshots ORDER BY id DESC LIMIT 30)",
            [],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn log_watchdog_event(
        &self,
        severity: &str,
        category: &str,
        summary: &str,
        details_json: &str,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO watchdog_events (severity, category, summary, details_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![severity, category, summary, details_json, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn recent_watchdog_events(&self, limit: usize) -> Result<Vec<WatchdogEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, severity, category, summary, details_json, created_at FROM watchdog_events ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(WatchdogEvent {
                    id: r.get(0)?,
                    severity: r.get(1)?,
                    category: r.get(2)?,
                    summary: r.get(3)?,
                    details_json: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    // --- Knowledge / RAG (Phase 3) ---

    pub fn get_knowledge_doc_hash(&self, path: &str) -> Result<Option<(i64, String)>> {
        self.conn
            .query_row(
                "SELECT id, sha256 FROM knowledge_docs WHERE path = ?1",
                params![path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn replace_knowledge_doc(&mut self, path: &str, sha256: &str, chunks: &[String]) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        let tx = self.conn.transaction()?;
        if let Some(old_id) = tx
            .query_row(
                "SELECT id FROM knowledge_docs WHERE path = ?1",
                params![path],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            tx.execute("DELETE FROM knowledge_chunks WHERE doc_id = ?1", params![old_id])?;
            tx.execute(
                "UPDATE knowledge_docs SET sha256 = ?1, chunk_count = ?2, updated_at = ?3 WHERE id = ?4",
                params![sha256, chunks.len() as i64, now, old_id],
            )?;
            for (idx, chunk) in chunks.iter().enumerate() {
                tx.execute(
                    "INSERT INTO knowledge_chunks (doc_id, path, chunk_index, content) VALUES (?1, ?2, ?3, ?4)",
                    params![old_id, path, idx as i64, chunk],
                )?;
            }
        } else {
            tx.execute(
                "INSERT INTO knowledge_docs (path, sha256, chunk_count, updated_at) VALUES (?1, ?2, ?3, ?4)",
                params![path, sha256, chunks.len() as i64, now],
            )?;
            let doc_id = tx.last_insert_rowid();
            for (idx, chunk) in chunks.iter().enumerate() {
                tx.execute(
                    "INSERT INTO knowledge_chunks (doc_id, path, chunk_index, content) VALUES (?1, ?2, ?3, ?4)",
                    params![doc_id, path, idx as i64, chunk],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn search_knowledge_chunks(&self, query: &str, limit: usize) -> Result<Vec<KnowledgeChunkHit>> {
        let Some(fts_query) = build_fts_query(query.trim()) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(
            r#"
            SELECT c.path, c.chunk_index, c.content
            FROM knowledge_chunks_fts f
            JOIN knowledge_chunks c ON c.id = f.rowid
            WHERE knowledge_chunks_fts MATCH ?1
            ORDER BY bm25(knowledge_chunks_fts)
            LIMIT ?2
            "#,
        )?;
        let rows = stmt
            .query_map(params![fts_query, limit as i64], |r| {
                Ok(KnowledgeChunkHit {
                    path: r.get(0)?,
                    chunk_index: r.get(1)?,
                    content: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn knowledge_doc_count(&self) -> Result<(i64, i64)> {
        let docs: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM knowledge_docs", [], |r| r.get(0))?;
        let chunks: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM knowledge_chunks", [], |r| r.get(0))?;
        Ok((docs, chunks))
    }

    pub fn list_knowledge_doc_paths(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT path FROM knowledge_docs")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn delete_knowledge_doc(&mut self, path: &str) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let doc_id = tx
            .query_row(
                "SELECT id FROM knowledge_docs WHERE path = ?1",
                params![path],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        if let Some(id) = doc_id {
            tx.execute("DELETE FROM knowledge_chunks WHERE doc_id = ?1", params![id])?;
            tx.execute("DELETE FROM knowledge_docs WHERE id = ?1", params![id])?;
            tx.commit()?;
            return Ok(true);
        }
        Ok(false)
    }

    // --- Provider Profiles & Consultations (Phase 4) ---

    pub fn upsert_provider_profile(
        &self,
        id: &str,
        provider: &str,
        label: &str,
        base_url: &str,
        model: &str,
        api_key_env: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO provider_profiles (id, provider, label, base_url, model, api_key_env, status, last_error, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'available', NULL, ?7)
            ON CONFLICT(id) DO UPDATE SET
                provider = excluded.provider,
                label = excluded.label,
                base_url = excluded.base_url,
                model = excluded.model,
                api_key_env = excluded.api_key_env,
                updated_at = excluded.updated_at
            "#,
            params![id, provider, label, base_url, model, api_key_env, now],
        )?;
        Ok(())
    }

    pub fn list_provider_profiles(&self) -> Result<Vec<ProviderProfile>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, provider, label, base_url, model, api_key_env, status, last_error, updated_at FROM provider_profiles ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ProviderProfile {
                    id: r.get(0)?,
                    provider: r.get(1)?,
                    label: r.get(2)?,
                    base_url: r.get(3)?,
                    model: r.get(4)?,
                    api_key_env: r.get(5)?,
                    status: r.get(6)?,
                    last_error: r.get(7)?,
                    updated_at: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn set_provider_status(&self, id: &str, status: &str, last_error: Option<&str>) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "UPDATE provider_profiles SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4",
            params![status, last_error, now, id],
        )?;
        Ok(())
    }

    pub fn record_consultation(
        &self,
        problem: &str,
        provider_profile: &str,
        redacted_question: &str,
        external_advice: &str,
        local_evaluation: &str,
        outcome: &str,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO consultations (problem, provider_profile, redacted_question, external_advice, local_evaluation, outcome, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![problem, provider_profile, redacted_question, external_advice, local_evaluation, outcome, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn recent_consultations(&self, limit: usize) -> Result<Vec<ConsultationRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, problem, provider_profile, redacted_question, external_advice, local_evaluation, outcome, created_at FROM consultations ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(ConsultationRecord {
                    id: r.get(0)?,
                    problem: r.get(1)?,
                    provider_profile: r.get(2)?,
                    redacted_question: r.get(3)?,
                    external_advice: r.get(4)?,
                    local_evaluation: r.get(5)?,
                    outcome: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_consultation(&self, id: i64) -> Result<Option<ConsultationRecord>> {
        self.conn
            .query_row(
                "SELECT id, problem, provider_profile, redacted_question, external_advice, local_evaluation, outcome, created_at FROM consultations WHERE id = ?1",
                params![id],
                |r| {
                    Ok(ConsultationRecord {
                        id: r.get(0)?,
                        problem: r.get(1)?,
                        provider_profile: r.get(2)?,
                        redacted_question: r.get(3)?,
                        external_advice: r.get(4)?,
                        local_evaluation: r.get(5)?,
                        outcome: r.get(6)?,
                        created_at: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn update_consultation_evaluation(
        &self,
        id: i64,
        local_evaluation: &str,
        outcome: &str,
    ) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE consultations SET local_evaluation = ?1, outcome = ?2 WHERE id = ?3",
            params![local_evaluation, outcome, id],
        )?;
        Ok(changed > 0)
    }

    pub fn search_consultations(&self, query: &str, limit: usize) -> Result<Vec<ConsultationRecord>> {
        let q = query.trim();
        if q.is_empty() {
            return self.recent_consultations(limit);
        }
        let pattern = format!("%{}%", q);
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, problem, provider_profile, redacted_question, external_advice, local_evaluation, outcome, created_at
            FROM consultations
            WHERE problem LIKE ?1 OR redacted_question LIKE ?1 OR external_advice LIKE ?1 OR local_evaluation LIKE ?1
            ORDER BY id DESC
            LIMIT ?2
            "#,
        )?;
        let rows = stmt
            .query_map(params![pattern, limit as i64], |r| {
                Ok(ConsultationRecord {
                    id: r.get(0)?,
                    problem: r.get(1)?,
                    provider_profile: r.get(2)?,
                    redacted_question: r.get(3)?,
                    external_advice: r.get(4)?,
                    local_evaluation: r.get(5)?,
                    outcome: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    // --- Training Export & Model Version Registry (Phase 5) ---

    pub fn list_approved_training_examples(&self) -> Result<Vec<TrainingExampleRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, instruction, context_json, expected_json, source, approved, exported, created_at FROM training_examples WHERE approved = 1 ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TrainingExampleRecord {
                    id: r.get(0)?,
                    instruction: r.get(1)?,
                    context_json: r.get(2)?,
                    expected_json: r.get(3)?,
                    source: r.get(4)?,
                    approved: r.get::<_, i64>(5)? != 0,
                    exported: r.get::<_, i64>(6)? != 0,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn mark_training_examples_exported(&self, ids: &[i64]) -> Result<()> {
        for id in ids {
            self.conn.execute(
                "UPDATE training_examples SET exported = 1 WHERE id = ?1",
                params![id],
            )?;
        }
        Ok(())
    }

    pub fn list_all_training_examples(&self, limit: usize) -> Result<Vec<TrainingExampleRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, instruction, context_json, expected_json, source, approved, exported, created_at FROM training_examples ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(TrainingExampleRecord {
                    id: r.get(0)?,
                    instruction: r.get(1)?,
                    context_json: r.get(2)?,
                    expected_json: r.get(3)?,
                    source: r.get(4)?,
                    approved: r.get::<_, i64>(5)? != 0,
                    exported: r.get::<_, i64>(6)? != 0,
                    created_at: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn set_training_example_approved(&self, id: i64, approved: bool) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE training_examples SET approved = ?1 WHERE id = ?2",
            params![if approved { 1 } else { 0 }, id],
        )?;
        Ok(n > 0)
    }

    // --- Pending UI Action Proposals (Phase 6) ---

    pub fn save_pending_action(
        &self,
        proposal_id: &str,
        conversation_id: i64,
        user_prompt: &str,
        tool_name: &str,
        arguments_json: &str,
        level: i64,
        action: &str,
        target: &str,
        details: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO pending_actions (proposal_id, conversation_id, user_prompt, tool_name, arguments_json, level, action, target, details, status, created_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10)
            ON CONFLICT(proposal_id) DO NOTHING
            "#,
            params![
                proposal_id,
                conversation_id,
                user_prompt,
                tool_name,
                arguments_json,
                level,
                action,
                target,
                details,
                now
            ],
        )?;
        Ok(())
    }

    pub fn list_pending_actions(&self, conv_id: Option<i64>) -> Result<Vec<PendingActionRecord>> {
        let sql = if conv_id.is_some() {
            "SELECT proposal_id, conversation_id, user_prompt, tool_name, arguments_json, level, action, target, details, status, outcome_message, created_at FROM pending_actions WHERE status = 'pending' AND conversation_id = ?1 ORDER BY created_at DESC"
        } else {
            "SELECT proposal_id, conversation_id, user_prompt, tool_name, arguments_json, level, action, target, details, status, outcome_message, created_at FROM pending_actions WHERE status = 'pending' ORDER BY created_at DESC LIMIT 20"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<PendingActionRecord> {
            Ok(PendingActionRecord {
                proposal_id: r.get(0)?,
                conversation_id: r.get(1)?,
                user_prompt: r.get(2)?,
                tool_name: r.get(3)?,
                arguments_json: r.get(4)?,
                level: r.get(5)?,
                action: r.get(6)?,
                target: r.get(7)?,
                details: r.get(8)?,
                status: r.get(9)?,
                outcome_message: r.get(10)?,
                created_at: r.get(11)?,
            })
        };
        let rows = if let Some(cid) = conv_id {
            stmt.query_map(params![cid], map_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            stmt.query_map([], map_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(rows)
    }

    pub fn resolve_pending_action_record(
        &self,
        proposal_id: &str,
        new_status: &str,
        outcome_message: &str,
    ) -> Result<Option<PendingActionRecord>> {
        let existing = self
            .conn
            .query_row(
                "SELECT proposal_id, conversation_id, user_prompt, tool_name, arguments_json, level, action, target, details, status, outcome_message, created_at FROM pending_actions WHERE proposal_id = ?1 AND status = 'pending'",
                params![proposal_id],
                |r| {
                    Ok(PendingActionRecord {
                        proposal_id: r.get(0)?,
                        conversation_id: r.get(1)?,
                        user_prompt: r.get(2)?,
                        tool_name: r.get(3)?,
                        arguments_json: r.get(4)?,
                        level: r.get(5)?,
                        action: r.get(6)?,
                        target: r.get(7)?,
                        details: r.get(8)?,
                        status: r.get(9)?,
                        outcome_message: r.get(10)?,
                        created_at: r.get(11)?,
                    })
                },
            )
            .optional()?;
        let Some(rec) = existing else {
            return Ok(None);
        };
        self.conn.execute(
            "UPDATE pending_actions SET status = ?1, outcome_message = ?2 WHERE proposal_id = ?3",
            params![new_status, outcome_message, proposal_id],
        )?;
        Ok(Some(rec))
    }

    // --- Reversible File Organizer Moves (Phase 7) ---

    pub fn record_file_move(
        &self,
        batch_id: &str,
        reason: &str,
        source_path: &str,
        dest_path: &str,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO file_moves (batch_id, reason, source_path, dest_path, status, created_at) VALUES (?1, ?2, ?3, ?4, 'moved', ?5)",
            params![batch_id, reason, source_path, dest_path, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn list_file_moves_by_batch(&self, batch_id: &str) -> Result<Vec<FileMoveRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, batch_id, reason, source_path, dest_path, status, created_at FROM file_moves WHERE batch_id = ?1 ORDER BY id DESC",
        )?;
        let rows = stmt
            .query_map(params![batch_id], |r| {
                Ok(FileMoveRecord {
                    id: r.get(0)?,
                    batch_id: r.get(1)?,
                    reason: r.get(2)?,
                    source_path: r.get(3)?,
                    dest_path: r.get(4)?,
                    status: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn list_recent_file_moves(&self, limit: usize) -> Result<Vec<FileMoveRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, batch_id, reason, source_path, dest_path, status, created_at FROM file_moves ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(FileMoveRecord {
                    id: r.get(0)?,
                    batch_id: r.get(1)?,
                    reason: r.get(2)?,
                    source_path: r.get(3)?,
                    dest_path: r.get(4)?,
                    status: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn mark_file_move_undone(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE file_moves SET status = 'undone' WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn list_active_move_batches(&self) -> Result<Vec<(String, usize)>> {
        let mut stmt = self.conn.prepare(
            "SELECT batch_id, COUNT(*) FROM file_moves WHERE status = 'moved' GROUP BY batch_id",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn rename_conversation(&self, id: i64, new_title: &str) -> Result<bool> {
        let now = Utc::now().to_rfc3339();
        let n = self.conn.execute(
            "UPDATE conversations SET title = ?1, updated_at = ?2 WHERE id = ?3",
            params![new_title.trim(), now, id],
        )?;
        Ok(n > 0)
    }

    pub fn activate_conversation(&self, id: i64) -> Result<bool> {
        let exists = self.get_conversation(id)?.is_some();
        if !exists {
            return Ok(false);
        }
        self.conn
            .execute("UPDATE conversations SET active = 0 WHERE active = 1", [])?;
        self.conn
            .execute("UPDATE conversations SET active = 1 WHERE id = ?1", params![id])?;
        Ok(true)
    }

    pub fn register_model_version(
        &self,
        version: &str,
        base_model: &str,
        adapter_path: &str,
        eval_score: f64,
        notes: &str,
    ) -> Result<()> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            r#"
            INSERT INTO model_versions (version, base_model, adapter_path, eval_score, status, notes, created_at)
            VALUES (?1, ?2, ?3, ?4, 'candidate', ?5, ?6)
            ON CONFLICT(version) DO UPDATE SET
                base_model = excluded.base_model,
                adapter_path = excluded.adapter_path,
                eval_score = excluded.eval_score,
                notes = excluded.notes
            "#,
            params![version, base_model, adapter_path, eval_score, notes, now],
        )?;
        Ok(())
    }

    pub fn activate_model_version(&self, version: &str) -> Result<Option<ModelVersion>> {
        let found = self
            .list_model_versions()?
            .into_iter()
            .find(|m| m.version == version);
        let Some(mv) = found else {
            return Ok(None);
        };
        self.conn.execute(
            "UPDATE model_versions SET status = 'archived' WHERE status = 'active'",
            [],
        )?;
        self.conn.execute(
            "UPDATE model_versions SET status = 'active' WHERE version = ?1",
            params![version],
        )?;
        Ok(Some(ModelVersion {
            status: "active".to_string(),
            ..mv
        }))
    }

    pub fn list_model_versions(&self) -> Result<Vec<ModelVersion>> {
        let mut stmt = self.conn.prepare(
            "SELECT version, base_model, adapter_path, eval_score, status, notes, created_at FROM model_versions ORDER BY created_at DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ModelVersion {
                    version: r.get(0)?,
                    base_model: r.get(1)?,
                    adapter_path: r.get(2)?,
                    eval_score: r.get(3)?,
                    status: r.get(4)?,
                    notes: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn list_work_sessions(&self, limit: usize) -> Result<Vec<WorkSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, started_at, ended_at, project_name, summary, snapshot_json FROM work_sessions ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(WorkSession {
                    id: row.get(0)?,
                    started_at: row.get(1)?,
                    ended_at: row.get(2)?,
                    project_name: row.get(3)?,
                    summary: row.get(4)?,
                    snapshot_json: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    // --- Feedback & Training Curation ---

    pub fn record_feedback(
        &self,
        audit_id: Option<i64>,
        conversation_id: Option<i64>,
        prompt: &str,
        rating: &str,
        correction: Option<&str>,
        approved_for_training: bool,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO feedback (audit_id, conversation_id, prompt, rating, correction, approved_for_training, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                audit_id,
                conversation_id,
                prompt,
                rating,
                correction,
                if approved_for_training { 1 } else { 0 },
                now
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn queue_training_example(
        &self,
        instruction: &str,
        context_json: &str,
        expected_json: &str,
        source: &str,
        approved: bool,
    ) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        self.conn.execute(
            "INSERT INTO training_examples (instruction, context_json, expected_json, source, approved, exported, created_at) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6)",
            params![
                instruction,
                context_json,
                expected_json,
                source,
                if approved { 1 } else { 0 },
                now
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn brain_stats(&self) -> Result<BrainStats> {
        Ok(BrainStats {
            conversations: self
                .conn
                .query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get(0))?,
            messages: self
                .conn
                .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?,
            memories: self
                .conn
                .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))?,
            world_facts_verified: self.conn.query_row(
                "SELECT COUNT(*) FROM world_facts WHERE approval_status IN ('verified_user', 'verified_system')",
                [],
                |r| r.get(0),
            )?,
            world_facts_pending: self.conn.query_row(
                "SELECT COUNT(*) FROM world_facts WHERE approval_status = 'inferred_pending'",
                [],
                |r| r.get(0),
            )?,
            skills: self
                .conn
                .query_row("SELECT COUNT(*) FROM skills", [], |r| r.get(0))?,
            feedback_count: self
                .conn
                .query_row("SELECT COUNT(*) FROM feedback", [], |r| r.get(0))?,
            training_examples: self
                .conn
                .query_row("SELECT COUNT(*) FROM training_examples", [], |r| r.get(0))?,
        })
    }

    pub fn db_file_size_bytes(&self) -> u64 {
        let Some(ref p) = self.db_path else {
            return 0;
        };
        let main_len = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let wal_path = PathBuf::from(format!("{}-wal", p.display()));
        let wal_len = std::fs::metadata(wal_path).map(|m| m.len()).unwrap_or(0);
        main_len.saturating_add(wal_len)
    }

    /// Distills unsummarized old conversations, archives substantive old messages to
    /// `D:\PersonalAI\Backups\Archive`, prunes low-value chatter / expired pending facts /
    /// heavy snapshots / old read audits, and vacuums SQLite + optimizes FTS5.
    /// Permanent tables (`memories`, verified `world_facts`, `projects`, `protected_apps`,
    /// `skills`, `conversations.summary`, `feedback`) are never deleted.
    pub fn run_gc(&mut self, policy: &RetentionPolicy, dry_run: bool) -> Result<GcReport> {
        let now = Utc::now();
        let chatter_cutoff = (now - Duration::days(policy.chatter_days.max(0))).to_rfc3339();
        let message_cutoff = (now - Duration::days(policy.message_days.max(0))).to_rfc3339();
        let pending_cutoff = (now - Duration::days(policy.pending_fact_days.max(0))).to_rfc3339();
        let rejected_cutoff = (now - Duration::days(policy.rejected_fact_days.max(0))).to_rfc3339();
        let audit_cutoff = (now - Duration::days(policy.audit_days.max(0))).to_rfc3339();
        let snapshot_cutoff = (now - Duration::days(policy.snapshot_days.max(0))).to_rfc3339();

        let db_bytes_before = self.db_file_size_bytes();

        // Protect the active conversation's recent 10 messages from chatter cleanup.
        let mut protected_active_ids: BTreeSet<i64> = BTreeSet::new();
        {
            let mut stmt = self.conn.prepare(
                r#"
                SELECT m.id
                FROM messages m
                JOIN conversations c ON c.id = m.conversation_id
                WHERE c.active = 1
                ORDER BY m.id DESC
                LIMIT 10
                "#,
            )?;
            for id in stmt.query_map([], |r| r.get::<_, i64>(0))?.flatten() {
                protected_active_ids.insert(id);
            }
        }

        // 1. Identify chatter messages older than `chatter_cutoff`
        let mut chatter_ids: Vec<i64> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT id, content, tool_summary FROM messages WHERE created_at <= ?1",
            )?;
            for row in stmt
                .query_map(params![chatter_cutoff], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                })?
                .flatten()
            {
                let (id, content, tool_sum) = row;
                if protected_active_ids.contains(&id) {
                    continue;
                }
                if tool_sum.is_none() && is_chatter_message(&content) {
                    chatter_ids.push(id);
                }
            }
        }
        let chatter_set: BTreeSet<i64> = chatter_ids.iter().copied().collect();

        // 2. Identify substantive old messages in inactive conversations (`active = 0`)
        let mut old_messages: Vec<ConversationMessage> = Vec::new();
        let mut convs_needing_distill: BTreeSet<i64> = BTreeSet::new();
        {
            let mut stmt = self.conn.prepare(
                r#"
                SELECT m.id, m.conversation_id, m.role, m.content, m.tool_summary, m.created_at, c.summary
                FROM messages m
                JOIN conversations c ON c.id = m.conversation_id
                WHERE c.active = 0 AND m.created_at <= ?1
                ORDER BY m.id ASC
                "#,
            )?;
            for row in stmt
                .query_map(params![message_cutoff], |r| {
                    Ok((
                        ConversationMessage {
                            id: r.get(0)?,
                            conversation_id: r.get(1)?,
                            role: r.get(2)?,
                            content: r.get(3)?,
                            tool_summary: r.get(4)?,
                            created_at: r.get(5)?,
                        },
                        r.get::<_, String>(6)?,
                    ))
                })?
                .flatten()
            {
                let (msg, summary) = row;
                if chatter_set.contains(&msg.id) {
                    continue;
                }
                if summary.trim().is_empty() {
                    convs_needing_distill.insert(msg.conversation_id);
                }
                old_messages.push(msg);
            }
        }

        // Count other retention targets
        let expired_pending_facts_pruned: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM world_facts WHERE approval_status = 'inferred_pending' AND updated_at <= ?1",
            params![pending_cutoff],
            |r| r.get::<_, i64>(0),
        )? as usize;

        let rejected_facts_pruned: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM world_facts WHERE approval_status = 'rejected' AND updated_at <= ?1",
            params![rejected_cutoff],
            |r| r.get::<_, i64>(0),
        )? as usize;

        let old_read_audits_pruned: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE policy_decision IN ('ALLOWED_READ_ONLY', 'ALLOWED_SKILL_RUN') AND timestamp <= ?1",
            params![audit_cutoff],
            |r| r.get::<_, i64>(0),
        )? as usize;

        let work_snapshots_cleared: usize = self.conn.query_row(
            "SELECT COUNT(*) FROM work_sessions WHERE snapshot_json IS NOT NULL AND started_at <= ?1",
            params![snapshot_cutoff],
            |r| r.get::<_, i64>(0),
        )? as usize;

        let empty_conversations_estimate: usize = self.conn.query_row(
            r#"
            SELECT COUNT(*) FROM conversations c
            WHERE c.active = 0
              AND TRIM(c.summary) = ''
              AND NOT EXISTS (
                  SELECT 1 FROM messages m
                  WHERE m.conversation_id = c.id
                    AND m.created_at > ?1
              )
            "#,
            params![message_cutoff],
            |r| r.get::<_, i64>(0),
        )? as usize;

        if dry_run {
            return Ok(GcReport {
                dry_run: true,
                conversations_distilled: convs_needing_distill.len(),
                chatter_messages_pruned: chatter_ids.len(),
                old_messages_pruned: old_messages.len(),
                empty_conversations_pruned: empty_conversations_estimate,
                expired_pending_facts_pruned,
                rejected_facts_pruned,
                old_read_audits_pruned,
                work_snapshots_cleared,
                archive_file: None,
                db_bytes_before,
                db_bytes_after: db_bytes_before,
            });
        }

        // Distill any unsummarized inactive conversations BEFORE deleting their messages
        let mut distilled_count = 0usize;
        for cid in &convs_needing_distill {
            let msgs = self.recent_messages(*cid, 24)?;
            let mut lines = Vec::new();
            for m in msgs {
                if is_chatter_message(&m.content) && m.tool_summary.is_none() {
                    continue;
                }
                let snippet: String = m.content.chars().take(110).collect();
                let tools = m
                    .tool_summary
                    .as_deref()
                    .map(|t| format!(" [{}]", t))
                    .unwrap_or_default();
                lines.push(format!("- {}{}: {}", m.role, tools, snippet));
                if lines.len() >= 8 {
                    break;
                }
            }
            if !lines.is_empty() {
                let summary = lines.join("\n");
                self.update_conversation_summary(*cid, &summary)?;
                distilled_count += 1;
            }
        }

        // Archive substantive old messages to cold JSONL before deleting from SQLite
        let mut archive_file = None;
        if !old_messages.is_empty() {
            if let Some(ref dir) = policy.archive_dir {
                std::fs::create_dir_all(dir)?;
                let fname = format!("pruned-messages-{}.jsonl", now.format("%Y-%m"));
                let archive_path = dir.join(fname);
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&archive_path)?;
                for m in &old_messages {
                    serde_json::to_writer(&mut f, m)?;
                    f.write_all(b"\n")?;
                }
                archive_file = Some(archive_path.to_string_lossy().to_string());
            }
        }

        // Execute all deletions atomically inside a transaction
        let empty_convs_deleted: usize;
        {
            let tx = self.conn.transaction()?;
            for id in &chatter_ids {
                tx.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
            }
            for m in &old_messages {
                tx.execute("DELETE FROM messages WHERE id = ?1", params![m.id])?;
            }
            tx.execute(
                "DELETE FROM world_facts WHERE approval_status = 'inferred_pending' AND updated_at <= ?1",
                params![pending_cutoff],
            )?;
            tx.execute(
                "DELETE FROM world_facts WHERE approval_status = 'rejected' AND updated_at <= ?1",
                params![rejected_cutoff],
            )?;
            tx.execute(
                "DELETE FROM audit_log WHERE policy_decision IN ('ALLOWED_READ_ONLY', 'ALLOWED_SKILL_RUN') AND timestamp <= ?1",
                params![audit_cutoff],
            )?;
            tx.execute(
                "UPDATE work_sessions SET snapshot_json = NULL WHERE snapshot_json IS NOT NULL AND started_at <= ?1",
                params![snapshot_cutoff],
            )?;
            empty_convs_deleted = tx.execute(
                "DELETE FROM conversations WHERE active = 0 AND TRIM(summary) = '' AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.conversation_id = conversations.id)",
                [],
            )?;
            tx.commit()?;
        }

        // Optimize FTS5 indexes and compact SQLite pages on disk
        self.conn.execute_batch(
            r#"
            INSERT INTO messages_fts(messages_fts) VALUES('optimize');
            INSERT INTO memories_fts(memories_fts) VALUES('optimize');
            PRAGMA wal_checkpoint(TRUNCATE);
            VACUUM;
            "#,
        )?;

        let db_bytes_after = self.db_file_size_bytes();

        Ok(GcReport {
            dry_run: false,
            conversations_distilled: distilled_count,
            chatter_messages_pruned: chatter_ids.len(),
            old_messages_pruned: old_messages.len(),
            empty_conversations_pruned: empty_convs_deleted,
            expired_pending_facts_pruned,
            rejected_facts_pruned,
            old_read_audits_pruned,
            work_snapshots_cleared,
            archive_file,
            db_bytes_before,
            db_bytes_after,
        })
    }
}

fn is_chatter_message(text: &str) -> bool {
    let trimmed = text.trim().to_lowercase();
    let cleaned = trimmed.trim_matches(|c: char| !c.is_alphanumeric() && c != ' ');
    if cleaned.is_empty() {
        return true;
    }
    if matches!(
        cleaned,
        "hi" | "hello"
            | "hey"
            | "ok"
            | "okay"
            | "yes"
            | "no"
            | "thanks"
            | "thank you"
            | "cool"
            | "nice"
            | "bye"
            | "oohh"
            | "oh"
            | "hello how can i assist you today"
            | "hello how can i help you today"
    ) {
        return true;
    }
    cleaned.len() <= 6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_fts_and_upsert_work() {
        let store = BrainStore::open_in_memory().expect("open in-memory db");
        store
            .upsert_memory("preference", "java_ide", "Always use IntelliJ IDEA for Java", "user")
            .unwrap();
        store
            .upsert_memory("fact", "mysql_port", "MySQL runs on port 3306", "user")
            .unwrap();

        let hits = store.search_memories("IntelliJ Java?", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].key, "java_ide");

        store
            .upsert_memory("preference", "java_ide", "IntelliJ IDEA Ultimate", "user")
            .unwrap();
        let updated = store.search_memories("Ultimate", 5).unwrap();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].value, "IntelliJ IDEA Ultimate");
    }

    #[test]
    fn protected_apps_normalization_and_sessions_work() {
        let store = BrainStore::open_in_memory().unwrap();
        assert!(store.is_protected_app("Windows Defender").unwrap());
        assert!(!store.is_protected_app("Discord").unwrap());

        store.add_protected_app("intellij_idea", "Active IDE").unwrap();
        assert!(store.is_protected_app("IntelliJ IDEA").unwrap());
        assert!(store.is_protected_app("idea64.exe").unwrap());

        let id = store
            .save_work_session(Some("ETec"), "Worked on ItemController", None)
            .unwrap();
        assert!(id > 0);
        let latest = store.latest_work_session().unwrap().unwrap();
        assert_eq!(latest.project_name.as_deref(), Some("ETec"));
    }

    #[test]
    fn continuous_conversation_messages_and_fts_work() {
        let store = BrainStore::open_in_memory().unwrap();
        let c1 = store.get_or_create_active_conversation().unwrap();
        store
            .append_message(c1.id, "user", "Check whether MySQL80 is running", None)
            .unwrap();
        store
            .append_message(
                c1.id,
                "assistant",
                "MySQL80 is currently stopped.",
                Some("check_service(MySQL80)"),
            )
            .unwrap();
        store
            .update_conversation_summary(c1.id, "Checked MySQL80 status; it was stopped.")
            .unwrap();

        let c2 = store.start_new_conversation(Some("Day 2")).unwrap();
        assert_ne!(c1.id, c2.id);

        // Cross-session recall finds Day 1 conversation message via FTS5
        let hits = store.search_messages("MySQL80", 5).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].conversation_id, c1.id);

        let stats = store.brain_stats().unwrap();
        assert_eq!(stats.conversations, 2);
        assert_eq!(stats.messages, 2);
    }

    #[test]
    fn world_facts_protect_verified_user_entries_from_silent_override() {
        let store = BrainStore::open_in_memory().unwrap();
        let id = store
            .upsert_world_fact(
                "project",
                "ETec",
                "ide",
                "IntelliJ IDEA",
                "user",
                1.0,
                "verified_user",
            )
            .unwrap();
        // Inferred guess must NOT silently overwrite verified_user fact
        store
            .upsert_world_fact(
                "project",
                "ETec",
                "ide",
                "VS Code",
                "ai_inference",
                0.6,
                "inferred_pending",
            )
            .unwrap();
        let facts = store.list_world_facts(true).unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].id, id);
        assert_eq!(facts[0].object_value, "IntelliJ IDEA");
    }

    #[test]
    fn brain_gc_distills_archives_and_keeps_permanent_knowledge() {
        let dir = std::env::temp_dir().join(format!("eva_gc_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let db_path = dir.join("eva.db");
        let archive_dir = dir.join("Archive");

        let mut store = BrainStore::open(&db_path).unwrap();
        store
            .upsert_memory("preference", "ide", "IntelliJ IDEA", "user")
            .unwrap();
        let verified_id = store
            .upsert_world_fact("project", "ETec", "uses", "MySQL", "user", 1.0, "verified_user")
            .unwrap();
        store
            .upsert_world_fact("owner", "temp_guess", "k", "v", "ai_inference", 0.5, "inferred_pending")
            .unwrap();
        let rej_id = store
            .upsert_world_fact("owner", "bad_guess", "k", "v", "ai_inference", 0.5, "rejected")
            .unwrap();
        let _ = rej_id;

        // Conv 1 (inactive, unsummarized) with chatter + substantive turn + snapshot + audit
        let c1 = store.get_or_create_active_conversation().unwrap();
        store.append_message(c1.id, "user", "hi", None).unwrap();
        store
            .append_message(c1.id, "user", "Check C drive free space", None)
            .unwrap();
        store
            .append_message(
                c1.id,
                "assistant",
                "C drive has 9.22 GB free.",
                Some("get_disk_usage"),
            )
            .unwrap();
        store
            .save_work_session(Some("ETec"), "Checked disk", Some(r#"{"big":true}"#))
            .unwrap();
        store
            .log_audit("check C", "get_disk_usage", "{}", "ALLOWED_READ_ONLY", "ok", 1)
            .unwrap();

        // Switch to Conv 2 (active) so Conv 1 becomes inactive
        let c2 = store.start_new_conversation(Some("Active")).unwrap();
        store.append_message(c2.id, "user", "hi", None).unwrap();

        let policy = RetentionPolicy {
            chatter_days: 0,
            message_days: 0,
            pending_fact_days: 0,
            rejected_fact_days: 0,
            audit_days: 0,
            snapshot_days: 0,
            archive_dir: Some(archive_dir.clone()),
        };

        // Dry run changes nothing
        let dry = store.run_gc(&policy, true).unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.conversations_distilled, 1);
        assert_eq!(dry.chatter_messages_pruned, 1); // c2's "hi" is protected!
        assert_eq!(dry.old_messages_pruned, 2);

        // Real GC run
        let report = store.run_gc(&policy, false).unwrap();
        assert!(!report.dry_run);
        assert_eq!(report.conversations_distilled, 1);
        assert_eq!(report.chatter_messages_pruned, 1);
        assert_eq!(report.old_messages_pruned, 2);
        assert_eq!(report.expired_pending_facts_pruned, 1);
        assert_eq!(report.rejected_facts_pruned, 1);
        assert_eq!(report.work_snapshots_cleared, 1);
        assert!(report.archive_file.is_some());
        assert!(PathBuf::from(report.archive_file.unwrap()).exists());

        // Permanent items preserved + c1 distilled summary preserved + active c2 "hi" preserved
        assert_eq!(store.list_world_facts(true).unwrap()[0].id, verified_id);
        assert_eq!(store.search_memories("IntelliJ", 5).unwrap().len(), 1);
        let c1_after = store.get_conversation(c1.id).unwrap().unwrap();
        assert!(c1_after.summary.contains("9.22 GB free"));
        assert_eq!(store.recent_messages(c2.id, 10).unwrap().len(), 1);
        let last_ws = store.latest_work_session().unwrap().unwrap();
        assert!(last_ws.snapshot_json.is_none());
        assert_eq!(last_ws.summary, "Checked disk");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
