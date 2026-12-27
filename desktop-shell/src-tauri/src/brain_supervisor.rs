use eva_core::config::EvaConfig;
use eva_core::llm::LlmClient;
use serde::Serialize;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
pub struct LocalModelEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub size_gb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrainProcessStatus {
    pub online: bool,
    pub mode: String,
    pub managed_pid: Option<u32>,
    pub active_model: String,
    pub active_lora: Option<String>,
    pub endpoint: String,
    pub note: String,
    pub available_models: Vec<LocalModelEntry>,
}

pub struct BrainSupervisor {
    child: Option<Child>,
    mode: String,
    active_model: String,
    last_note: String,
}

pub type SharedSupervisor = Arc<Mutex<BrainSupervisor>>;

impl BrainSupervisor {
    pub fn new() -> SharedSupervisor {
        let cfg = EvaConfig::default();
        let initial_model = read_selected_model(&cfg)
            .or_else(|| find_default_gguf_model().map(|p| p.to_string_lossy().to_string()))
            .unwrap_or_default();
        Arc::new(Mutex::new(Self {
            child: None,
            mode: "vulkan".to_string(),
            active_model: initial_model,
            last_note: "Initializing".to_string(),
        }))
    }

    pub fn active_model_target(&self) -> String {
        self.active_model.clone()
    }

    pub fn set_active_model_target(&mut self, cfg: &EvaConfig, target: &str) {
        self.active_model = target.trim().to_string();
        let _ = write_selected_model(cfg, &self.active_model);
    }

    pub fn poll_status(&mut self, cfg: &EvaConfig) -> BrainProcessStatus {
        if let Some(ref mut ch) = self.child {
            if let Ok(Some(exit)) = ch.try_wait() {
                self.last_note = format!("Managed llama-server exited ({})", exit);
                self.child = None;
            }
        }
        let available_models = discover_local_models();
        if self.active_model.is_empty() {
            if let Some(first) = available_models.first() {
                self.active_model = first.path.clone();
            }
        }
        let is_cloud = self.active_model.starts_with("cloud:");
        let online = if is_cloud {
            true
        } else {
            LlmClient::new(cfg).health_check()
        };
        let active_lora = read_active_lora(cfg);
        let managed_pid = self.child.as_ref().map(|c| c.id());
        let note = if is_cloud {
            format!("Cloud route active ({})", self.active_model.trim_start_matches("cloud:"))
        } else if online && managed_pid.is_some() {
            format!("Running managed ({})", self.mode)
        } else if online {
            "Attached to local llama-server (18080)".to_string()
        } else if managed_pid.is_some() {
            format!("Warming up {} model...", self.mode)
        } else {
            self.last_note.clone()
        };

        BrainProcessStatus {
            online,
            mode: self.mode.clone(),
            managed_pid,
            active_model: self.active_model.clone(),
            active_lora,
            endpoint: cfg.llm_base_url.clone(),
            note,
            available_models,
        }
    }

    pub fn switch_local_model(
        &mut self,
        cfg: &EvaConfig,
        model_path: &str,
        requested_mode: &str,
    ) -> BrainProcessStatus {
        let p = PathBuf::from(model_path.trim());
        if !p.is_file() {
            self.last_note = format!("Model file not found: {}", model_path);
            return self.poll_status(cfg);
        }
        self.stop_brain();
        // If an external llama-server holds port 18080, stop it before loading the newly selected model.
        #[cfg(windows)]
        if LlmClient::new(cfg).health_check() {
            let mut killer = Command::new("taskkill");
            killer.args(["/F", "/IM", "llama-server.exe"]);
            killer.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            killer.creation_flags(CREATE_NO_WINDOW);
            let _ = killer.status();
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        self.set_active_model_target(cfg, model_path);
        self.start_brain(cfg, requested_mode)
    }

    pub fn start_brain(&mut self, cfg: &EvaConfig, requested_mode: &str) -> BrainProcessStatus {
        if LlmClient::new(cfg).health_check() && self.child.is_none() {
            self.last_note = "Attached to existing llama-server".to_string();
            return self.poll_status(cfg);
        }
        if self.child.is_some() {
            return self.poll_status(cfg);
        }

        let mode = if requested_mode.eq_ignore_ascii_case("cpu") {
            "cpu"
        } else {
            "vulkan"
        };
        self.mode = mode.to_string();

        let runtime_dir = if mode == "cpu" {
            PathBuf::from(r"D:\PersonalAI\Runtime\llama.cpp")
        } else {
            PathBuf::from(r"D:\PersonalAI\Runtime\llama.cpp-vulkan")
        };
        let exe_path = runtime_dir.join("llama-server.exe");
        let chosen = if !self.active_model.is_empty()
            && !self.active_model.starts_with("cloud:")
            && PathBuf::from(&self.active_model).is_file()
        {
            Some(PathBuf::from(&self.active_model))
        } else {
            find_default_gguf_model()
        };

        if !exe_path.is_file() {
            self.last_note = format!("Missing runtime binary: {}", exe_path.display());
            return self.poll_status(cfg);
        }
        let Some(model) = chosen else {
            self.last_note = r"No .gguf model found under D:\PersonalAI\Models".to_string();
            return self.poll_status(cfg);
        };
        self.active_model = model.to_string_lossy().to_string();

        let port = cfg
            .llm_base_url
            .trim_end_matches("/v1")
            .rsplit(':')
            .next()
            .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or("18080")
            .to_string();

        let mut cmd = Command::new(&exe_path);
        cmd.current_dir(&runtime_dir);
        cmd.arg("-m").arg(&model);
        if let Some(lora) = read_active_lora(cfg) {
            if PathBuf::from(&lora).is_file() {
                cmd.arg("--lora").arg(lora);
            }
        }
        if mode == "cpu" {
            cmd.args([
                "-c",
                "4096",
                "-np",
                "1",
                "-t",
                "3",
                "-tb",
                "4",
                "-fa",
                "on",
                "--jinja",
                "--host",
                "127.0.0.1",
                "--port",
                &port,
            ]);
        } else {
            cmd.args([
                "-c",
                "4096",
                "-ctk",
                "q8_0",
                "-ctv",
                "q8_0",
                "-np",
                "1",
                "-ngl",
                "99",
                "-t",
                "3",
                "-tb",
                "4",
                "-fa",
                "on",
                "--jinja",
                "--poll",
                "100",
                "--prio",
                "2",
                "--host",
                "127.0.0.1",
                "--port",
                &port,
            ]);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        match cmd.spawn() {
            Ok(ch) => {
                self.last_note = format!("Spawned {} llama-server (PID {})", mode, ch.id());
                self.child = Some(ch);
            }
            Err(e) => {
                self.last_note = format!("Failed to spawn llama-server: {}", e);
            }
        }
        self.poll_status(cfg)
    }

    pub fn stop_brain(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
            self.last_note = "Stopped managed llama-server".to_string();
        }
    }
}

fn read_selected_model(cfg: &EvaConfig) -> Option<String> {
    let ptr = cfg.memory_dir.join("active_model.txt");
    let raw = std::fs::read_to_string(ptr).ok()?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else if trimmed.starts_with("cloud:") || PathBuf::from(&trimmed).is_file() {
        Some(trimmed)
    } else {
        None
    }
}

fn write_selected_model(cfg: &EvaConfig, target: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(&cfg.memory_dir)?;
    std::fs::write(cfg.memory_dir.join("active_model.txt"), target.trim())
}

fn read_active_lora(cfg: &EvaConfig) -> Option<String> {
    let ptr = cfg.adapters_dir.join("active-adapter.txt");
    let raw = std::fs::read_to_string(ptr).ok()?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() || !PathBuf::from(&trimmed).exists() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn discover_local_models() -> Vec<LocalModelEntry> {
    let root = PathBuf::from(r"D:\PersonalAI\Models");
    let mut paths = walkdir_ggufs(&root);
    paths.sort();
    paths
        .into_iter()
        .filter(|p| {
            !p.components()
                .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("adapters"))
        })
        .map(|p| {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("model")
                .to_string();
            let size_bytes = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let size_gb = ((size_bytes as f64 / (1024.0 * 1024.0 * 1024.0)) * 100.0).round() / 100.0;
            let full = p.to_string_lossy().to_string();
            LocalModelEntry {
                id: full.clone(),
                name,
                path: full,
                size_gb,
            }
        })
        .collect()
}

fn find_default_gguf_model() -> Option<PathBuf> {
    let preferred = PathBuf::from(r"D:\PersonalAI\Models\Qwen3\Qwen3-1.7B-Q4_K_M.gguf");
    if preferred.is_file() {
        return Some(preferred);
    }
    let models_root = PathBuf::from(r"D:\PersonalAI\Models");
    for entry in walkdir_ggufs(&models_root) {
        if !entry
            .components()
            .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("adapters"))
        {
            return Some(entry);
        }
    }
    None
}

fn walkdir_ggufs(root: &PathBuf) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_dir() {
            out.extend(walkdir_ggufs(&p));
        } else if p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("gguf")) == Some(true) {
            out.push(p);
        }
    }
    out
}
