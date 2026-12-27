use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkLevel {
    Off,
    Low,
    Medium,
    High,
}

impl ThinkLevel {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "medium" | "med" | "on" | "true" => Self::Medium,
            "high" | "max" => Self::High,
            _ => Self::Off,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn params(&self, base_temp: f32, base_tokens: u32) -> (bool, f32, u32) {
        match self {
            Self::Off => (false, base_temp, base_tokens),
            Self::Low => (true, 0.35, 768),
            Self::Medium => (true, 0.6, 1280),
            Self::High => (true, 0.7, 2048),
        }
    }
}

/// Runtime configuration for E.V.A., rooted on `D:\PersonalAI` by default
/// so models, databases, knowledge, skills, logs, and backups stay off `C:`.
#[derive(Debug, Clone)]
pub struct EvaConfig {
    pub llm_base_url: String,
    pub model_name: String,
    pub db_path: PathBuf,
    pub skills_dir: PathBuf,
    pub memory_dir: PathBuf,
    pub knowledge_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub quarantine_dir: PathBuf,
    pub captures_dir: PathBuf,
    pub adapters_dir: PathBuf,
    pub log_dir: PathBuf,
    pub enable_thinking: bool,
    pub temperature: f32,
    pub max_tokens: u32,
    pub thinking_temperature: f32,
    pub thinking_max_tokens: u32,
    pub history_token_budget: usize,
    pub l1_max_turns: usize,
}

impl Default for EvaConfig {
    fn default() -> Self {
        Self {
            llm_base_url: std::env::var("EVA_LLM_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:18080/v1".to_string()),
            model_name: std::env::var("EVA_MODEL").unwrap_or_else(|_| "local".to_string()),
            db_path: PathBuf::from(
                std::env::var("EVA_DB_PATH")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Brain\Database\eva.db".to_string()),
            ),
            skills_dir: PathBuf::from(
                std::env::var("EVA_SKILLS_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Brain\Skills".to_string()),
            ),
            memory_dir: PathBuf::from(
                std::env::var("EVA_MEMORY_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Brain\Memory".to_string()),
            ),
            knowledge_dir: PathBuf::from(
                std::env::var("EVA_KNOWLEDGE_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Brain\Knowledge".to_string()),
            ),
            backup_dir: PathBuf::from(
                std::env::var("EVA_BACKUP_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Backups".to_string()),
            ),
            quarantine_dir: PathBuf::from(
                std::env::var("EVA_QUARANTINE_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Backups\Quarantine".to_string()),
            ),
            captures_dir: PathBuf::from(
                std::env::var("EVA_CAPTURES_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Brain\Captures".to_string()),
            ),
            adapters_dir: PathBuf::from(
                std::env::var("EVA_ADAPTERS_DIR")
                    .unwrap_or_else(|_| r"D:\PersonalAI\Models\Adapters".to_string()),
            ),
            log_dir: PathBuf::from(
                std::env::var("EVA_LOG_DIR").unwrap_or_else(|_| r"D:\PersonalAI\Logs".to_string()),
            ),
            enable_thinking: false,
            temperature: 0.1,
            max_tokens: 512,
            thinking_temperature: 0.6,
            thinking_max_tokens: 1024,
            history_token_budget: 2600,
            l1_max_turns: 4,
        }
    }
}

impl EvaConfig {
    /// Ensures parent directories exist for the SQLite database, brain folders, logs, and backups.
    pub fn ensure_dirs(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::create_dir_all(&self.skills_dir)?;
        std::fs::create_dir_all(&self.memory_dir)?;
        std::fs::create_dir_all(&self.knowledge_dir)?;
        std::fs::create_dir_all(&self.backup_dir)?;
        std::fs::create_dir_all(&self.quarantine_dir)?;
        std::fs::create_dir_all(&self.captures_dir)?;
        std::fs::create_dir_all(&self.adapters_dir)?;
        std::fs::create_dir_all(&self.log_dir)?;
        Ok(())
    }
}
