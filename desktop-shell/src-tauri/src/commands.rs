use crate::brain_supervisor::{BrainProcessStatus, SharedSupervisor};
use crate::win32_float::{
    self, ActiveOverride, OpenDesktopWindow, WindowCapture,
};
use eva_core::agent::{self, EvaAgent};
use eva_core::authority::{self, ActionProposal};
use eva_core::coding;
use eva_core::config::{EvaConfig, ThinkLevel};
use eva_core::guardian::{self, DiscoveredApp};
use eva_core::learning;
use eva_core::memory::BrainStore;
use eva_core::organizer;
use eva_core::providers;
use eva_core::quarantine;
use eva_core::rag;
use eva_core::research;
use eva_core::skills;
use eva_core::voice;
use eva_core::watchdog;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

pub struct DesktopState {
    pub config: EvaConfig,
    pub supervisor: SharedSupervisor,
    pub overrides_path: PathBuf,
    pub last_capture: Mutex<Option<WindowCapture>>,
    pub sticky_images: Mutex<HashMap<String, WindowCapture>>,
}

fn open_store(cfg: &EvaConfig) -> Result<BrainStore, String> {
    BrainStore::open(&cfg.db_path).map_err(|e| e.to_string())
}

pub fn append_studio_log(log_dir: &Path, msg: &str) {
    let log_path = log_dir.join("studio-error.log");
    let _ = std::fs::create_dir_all(log_dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        use std::io::Write;
        let _ = writeln!(
            f,
            "[{}] {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            msg
        );
    }
}

async fn run_blocking<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn log_ui_error(state: State<DesktopState>, msg: String) {
    append_studio_log(&state.config.log_dir, &msg);
}

#[derive(Debug, Serialize)]
pub struct VaultEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

#[tauri::command]
pub async fn get_studio_status(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    let sup_arc = std::sync::Arc::clone(&state.supervisor);
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let brain = {
            let mut sup = sup_arc.lock().unwrap();
            sup.poll_status(&cfg)
        };
        let protected = store.list_protected_apps().unwrap_or_default();
        let drives = guardian::get_disk_usage(None);
        let (ram_total_gb, ram_used_gb, avail_gb, procs) =
            guardian::get_running_processes("memory", 10, &protected);
        let stats = store.brain_stats().map_err(|e| e.to_string())?;
        let (k_docs, k_chunks) = store.knowledge_doc_count().unwrap_or((0, 0));
        let cloud_models: Vec<Value> = store
            .list_provider_profiles()
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                json!({
                    "id": format!("cloud:{}", p.id),
                    "profile_id": p.id,
                    "name": format!("{} ({})", p.label, p.model),
                    "provider": p.provider,
                    "model": p.model,
                    "key_source": providers::provider_key_source(&p),
                })
            })
            .collect();

        Ok(json!({
            "is_tauri": true,
            "db_path": cfg.db_path.display().to_string(),
            "llm_url": cfg.llm_base_url,
            "llm_online": brain.online,
            "brain_process": brain,
            "cloud_models": cloud_models,
            "global_stop": store.is_global_stop_active().unwrap_or(false),
            "ram_used_gb": ram_used_gb,
            "ram_total_gb": ram_total_gb,
            "ram_available_gb": avail_gb,
            "drives": drives,
            "top_processes": procs,
            "brain": stats,
            "knowledge_docs": k_docs,
            "knowledge_chunks": k_chunks,
        }))
    })
    .await
}

#[tauri::command]
pub async fn select_model_ui(
    state: State<'_, DesktopState>,
    target: String,
    mode: String,
) -> Result<BrainProcessStatus, String> {
    let cfg = state.config.clone();
    let sup_arc = std::sync::Arc::clone(&state.supervisor);
    run_blocking(move || {
        let mut sup = sup_arc.lock().unwrap();
        if target.starts_with("cloud:") {
            sup.set_active_model_target(&cfg, &target);
            Ok(sup.poll_status(&cfg))
        } else {
            Ok(sup.switch_local_model(&cfg, &target, &mode))
        }
    })
    .await
}

#[tauri::command]
pub async fn start_local_brain(
    state: State<'_, DesktopState>,
    mode: String,
) -> Result<BrainProcessStatus, String> {
    let cfg = state.config.clone();
    let sup_arc = std::sync::Arc::clone(&state.supervisor);
    run_blocking(move || {
        let mut sup = sup_arc.lock().unwrap();
        Ok(sup.start_brain(&cfg, &mode))
    })
    .await
}

#[tauri::command]
pub async fn stop_local_brain(
    state: State<'_, DesktopState>,
) -> Result<BrainProcessStatus, String> {
    let cfg = state.config.clone();
    let sup_arc = std::sync::Arc::clone(&state.supervisor);
    run_blocking(move || {
        let mut sup = sup_arc.lock().unwrap();
        sup.stop_brain();
        Ok(sup.poll_status(&cfg))
    })
    .await
}

#[tauri::command]
pub async fn toggle_global_stop(
    state: State<'_, DesktopState>,
    stop: bool,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store.set_global_stop(stop).map_err(|e| e.to_string())?;
        Ok(stop)
    })
    .await
}

#[tauri::command]
pub async fn run_watchdog_now(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let mut store = open_store(&cfg)?;
        let stopped = store.is_global_stop_active().unwrap_or(false);
        let rag_rep = rag::ingest_knowledge_dir(&cfg, &mut store, None).map_err(|e| e.to_string())?;
        let (snap, diff) = watchdog::run_watchdog_tick_with_notify(&cfg, &store, !stopped)
            .map_err(|e| e.to_string())?;
        let sessions_saved = if stopped {
            0
        } else {
            watchdog::record_auto_work_sessions(&cfg, &store).unwrap_or(0)
        };
        Ok(json!({
            "c_free_gb": snap.c_free_gb,
            "updaters": snap.active_updaters.len(),
            "has_changes": diff.as_ref().map_or(false, |d| d.has_changes()),
            "rag_indexed": rag_rep.indexed_files,
            "rag_removed": rag_rep.removed_missing,
            "sessions_saved": sessions_saved,
        }))
    })
    .await
}

// --- Chat & Stateful Approvals ---

#[tauri::command]
pub async fn get_chat_history(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let conv = store.get_or_create_active_conversation().map_err(|e| e.to_string())?;
        let msgs = store.recent_messages(conv.id, 40).map_err(|e| e.to_string())?;
        let pending = store.list_pending_actions(Some(conv.id)).unwrap_or_default();
        let all_convs = store.list_conversations(25).unwrap_or_default();
        let active_move_batches: Vec<Value> = store
            .list_active_move_batches()
            .unwrap_or_default()
            .into_iter()
            .map(|(batch_id, count)| json!({"batch_id": batch_id, "count": count}))
            .collect();
        let active_quarantine_batches: Vec<String> = store
            .list_quarantine_batches()
            .unwrap_or_default()
            .into_iter()
            .filter(|b| b.status == "active")
            .map(|b| b.batch_id)
            .collect();
        Ok(json!({
            "conversation_id": conv.id,
            "title": conv.title,
            "summary": conv.summary,
            "messages": msgs,
            "pending_actions": pending,
            "conversations": all_convs,
            "active_move_batches": active_move_batches,
            "active_quarantine_batches": active_quarantine_batches,
        }))
    })
    .await
}

#[tauri::command]
pub async fn new_conversation(
    state: State<'_, DesktopState>,
    title: Option<String>,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let conv = store.start_new_conversation(title.as_deref()).map_err(|e| e.to_string())?;
        Ok(json!({"conversation_id": conv.id, "title": conv.title}))
    })
    .await
}

#[tauri::command]
pub async fn switch_conversation(state: State<'_, DesktopState>, id: i64) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store.activate_conversation(id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn rename_conversation(
    state: State<'_, DesktopState>,
    id: i64,
    title: String,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store.rename_conversation(id, &title).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn send_chat_message(
    app: AppHandle,
    state: State<'_, DesktopState>,
    message: String,
    think_level: Option<String>,
    think: Option<bool>,
    model_target: Option<String>,
    attach_clipboard: bool,
    attach_window: bool,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    let active_target = {
        let sup = state.supervisor.lock().unwrap();
        model_target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| sup.active_model_target())
    };
    let level = match think_level.as_deref() {
        Some(s) => ThinkLevel::from_str_lossy(s),
        None => {
            if think.unwrap_or(false) {
                ThinkLevel::Medium
            } else {
                ThinkLevel::Off
            }
        }
    };

    run_blocking(move || {
        let mut prompt = message.trim().to_string();
        if prompt.is_empty() {
            return Err("Message cannot be empty".into());
        }
        if attach_window {
            if let Some(fg) = win32_float::get_foreground_window(std::process::id()) {
                prompt.push_str(&format!(
                    "\n[Active window: {} — {}]",
                    fg.process_name, fg.title
                ));
            }
        }
        if attach_clipboard {
            if let Ok((clip, _)) = organizer::read_clipboard_redacted() {
                if !clip.is_empty() {
                    prompt.push_str(&format!("\n[Clipboard snippet:\n{}\n]", clip));
                }
            }
        }

        let store = open_store(&cfg)?;
        if let Some(profile_id) = active_target.strip_prefix("cloud:") {
            let _ = app.emit(
                "eva://chat-progress",
                json!({"stage": "cloud", "detail": format!("Consulting cloud model ({})...", profile_id), "step": 1}),
            );
            let conv = store.get_or_create_active_conversation().map_err(|e| e.to_string())?;
            let allow = |_: &ActionProposal| -> bool { true };
            let (_, resp) = providers::consult_with_failover(
                &cfg,
                &store,
                profile_id,
                "Studio Chat",
                &prompt,
                &allow,
            )
            .map_err(|e| e.to_string())?;
            let _ = store.append_message(conv.id, "user", &prompt, None);
            let _ = store.append_message(conv.id, "assistant", &resp.content, Some(&format!("cloud:{}", resp.model)));
            if conv.title.eq_ignore_ascii_case("E.V.A. Session") {
                let title: String = prompt.split_whitespace().take(5).collect::<Vec<_>>().join(" ");
                if !title.is_empty() {
                    let _ = store.rename_conversation(conv.id, &title);
                }
            }
            return Ok(json!({
                "conversation_id": conv.id,
                "answer": resp.content,
                "tool_trace": [format!("cloud:{} ({})", resp.provider_id, resp.model)],
                "route_hint": "cloud",
                "learned_fact_ids": [],
                "compacted": false,
                "pending_actions": [],
                "speed_tps": null,
            }));
        }

        let agent = EvaAgent::new(&cfg, &store);
        let mut session = agent.start_session(true).map_err(|e| e.to_string())?;
        let mut emit_progress = |stage: &str, detail: &str, step: usize| {
            let _ = app.emit(
                "eva://chat-progress",
                json!({"stage": stage, "detail": detail, "step": step}),
            );
        };
        let out = agent
            .run_session_turn_with_progress(&mut session, &prompt, level, &mut emit_progress)
            .map_err(|e| e.to_string())?;

        let pending_ui: Vec<Value> = out
            .pending_actions
            .iter()
            .map(|p| {
                json!({
                    "proposal_id": p.proposal_id,
                    "level": p.proposal.level as u8,
                    "action": p.proposal.action,
                    "target": p.proposal.target,
                    "details": p.proposal.details,
                })
            })
            .collect();

        Ok(json!({
            "conversation_id": out.conversation_id,
            "answer": out.answer,
            "tool_trace": out.tool_trace,
            "route_hint": out.route_hint,
            "learned_fact_ids": out.learned_fact_ids,
            "compacted": out.compacted,
            "pending_actions": pending_ui,
            "speed_tps": out.last_tg_tps,
        }))
    })
    .await
}

#[tauri::command]
pub async fn resolve_pending_action(
    state: State<'_, DesktopState>,
    proposal_id: String,
    approve: bool,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        match agent::resolve_pending_action(&cfg, &store, &proposal_id, approve)
            .map_err(|e| e.to_string())?
        {
            Some((approved, decision, note)) => Ok(json!({
                "resolved": true,
                "approved": approved,
                "decision": decision,
                "message": note,
            })),
            None => Err("Pending action not found or already resolved".into()),
        }
    })
    .await
}

#[tauri::command]
pub async fn submit_feedback(
    state: State<'_, DesktopState>,
    conversation_id: Option<i64>,
    prompt: String,
    rating: String,
    correction: Option<String>,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let (fb, tr) = learning::record_feedback_and_curate(
            &store,
            conversation_id,
            &prompt,
            &rating,
            correction.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        Ok(json!({"feedback_id": fb, "training_example_id": tr}))
    })
    .await
}

// --- D:\PersonalAI Vault, Files & Quarantine ---

fn resolve_under_personal_ai(rel: &str) -> Result<PathBuf, String> {
    let root = Path::new(r"D:\PersonalAI");
    let clean = rel.trim().trim_start_matches(['\\', '/']);
    if clean.contains("..") {
        return Err("Relative '..' traversal is not allowed".into());
    }
    let joined = if clean.is_empty() {
        root.to_path_buf()
    } else {
        root.join(clean)
    };
    Ok(joined)
}

#[tauri::command]
pub async fn browse_vault(rel_path: String) -> Result<Vec<VaultEntry>, String> {
    run_blocking(move || {
        let dir = resolve_under_personal_ai(&rel_path)?;
        if !dir.is_dir() {
            return Err(format!("Folder does not exist: {}", dir.display()));
        }
        let mut entries = Vec::new();
        let rd = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
        for ent in rd.flatten() {
            let p = ent.path();
            let meta = ent.metadata().ok();
            let is_dir = p.is_dir();
            let size_bytes = if is_dir {
                0
            } else {
                meta.map(|m| m.len()).unwrap_or(0)
            };
            entries.push(VaultEntry {
                name: ent.file_name().to_string_lossy().to_string(),
                path: p.to_string_lossy().to_string(),
                is_dir,
                size_bytes,
            });
        }
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(entries)
    })
    .await
}

#[tauri::command]
pub async fn save_knowledge_note(
    state: State<'_, DesktopState>,
    filename: String,
    content: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let clean_name = filename.trim().replace(['\\', '/', ':'], "_");
        if clean_name.is_empty() {
            return Err("Filename required".into());
        }
        let fname = if clean_name.ends_with(".md") || clean_name.ends_with(".txt") {
            clean_name
        } else {
            format!("{}.md", clean_name)
        };
        let dst = cfg.knowledge_dir.join(fname);
        std::fs::create_dir_all(&cfg.knowledge_dir).map_err(|e| e.to_string())?;
        std::fs::write(&dst, content).map_err(|e| e.to_string())?;
        let mut store = open_store(&cfg)?;
        let rep = rag::ingest_knowledge_dir(&cfg, &mut store, None).map_err(|e| e.to_string())?;
        Ok(json!({"saved": dst.display().to_string(), "indexed": rep.indexed_files, "chunks": rep.total_chunks_written}))
    })
    .await
}

#[tauri::command]
pub async fn clean_personalai_temp() -> Result<Value, String> {
    run_blocking(move || {
        let temp_dir = Path::new(r"D:\PersonalAI\Cache\temp");
        if !temp_dir.is_dir() {
            return Ok(json!({"removed_entries": 0}));
        }
        let mut removed = 0usize;
        if let Ok(rd) = std::fs::read_dir(temp_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                let ok = if p.is_dir() {
                    std::fs::remove_dir_all(&p).is_ok()
                } else {
                    std::fs::remove_file(&p).is_ok()
                };
                if ok {
                    removed += 1;
                }
            }
        }
        Ok(json!({"removed_entries": removed}))
    })
    .await
}

#[tauri::command]
pub async fn scan_temp_storage(path: Option<String>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = path.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(Path::new);
        let rep = guardian::scan_temp_storage(p, 25_000).map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn scan_duplicates(path: String) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let rep = guardian::find_duplicates(Path::new(path.trim()), 25_000).map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn quarantine_files_ui(
    state: State<'_, DesktopState>,
    paths: Vec<String>,
    reason: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let pbufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let allow = |_: &ActionProposal| -> bool { true };
        let rep = quarantine::quarantine_files(&cfg, &store, &pbufs, &reason, &allow)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn list_quarantine_and_moves(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let batches = store.list_quarantine_batches().map_err(|e| e.to_string())?;
        let moves = store.list_recent_file_moves(25).map_err(|e| e.to_string())?;
        Ok(json!({"quarantine": batches, "file_moves": moves}))
    })
    .await
}

#[tauri::command]
pub async fn restore_quarantine_ui(
    state: State<'_, DesktopState>,
    batch_id: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let rep = quarantine::restore_batch(&store, &batch_id, &allow).map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn organize_folder_ui(
    state: State<'_, DesktopState>,
    dir: String,
    reason: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let rep = organizer::organize_folder(&cfg, &store, Path::new(dir.trim()), &reason, &allow)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn undo_organize_ui(
    state: State<'_, DesktopState>,
    batch_id: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let restored = organizer::undo_organize_batch(&store, &batch_id, &allow).map_err(|e| e.to_string())?;
        Ok(json!({"restored": restored, "batch_id": batch_id}))
    })
    .await
}

// --- Guardian Apps, Processes, Devices & Watchdog ---

#[tauri::command]
pub async fn get_guardian_data(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let events = store.recent_watchdog_events(30).unwrap_or_default();
        let allowed_apps = store.list_allowed_apps().unwrap_or_default();
        let protected_apps = store.list_protected_apps().unwrap_or_default();
        let devices = guardian::list_connected_devices();
        let open_windows = win32_float::list_desktop_windows(std::process::id());
        Ok(json!({
            "watchdog": events,
            "allowed_apps": allowed_apps,
            "protected_apps": protected_apps,
            "devices": devices,
            "open_windows": open_windows,
        }))
    })
    .await
}

#[tauri::command]
pub async fn discover_installed_apps() -> Result<Vec<DiscoveredApp>, String> {
    run_blocking(move || guardian::discover_installed_apps().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub async fn allow_app_ui(
    state: State<'_, DesktopState>,
    alias: String,
    executable: String,
    name: String,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        authority::register_allowed_app(&store, &alias, &executable, &name).map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn protect_app_ui(
    state: State<'_, DesktopState>,
    name: String,
    reason: String,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store.add_protected_app(&name, &reason).map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn close_process_ui(state: State<'_, DesktopState>, target: String) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let out = authority::close_application(&store, &target, &allow).map_err(|e| e.to_string())?;
        serde_json::to_value(out).map_err(|e| e.to_string())
    })
    .await
}

// --- Brain, World Model, RAG ---

#[tauri::command]
pub async fn get_brain_data(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let facts = store.list_world_facts(false).unwrap_or_default();
        let memories = store.search_memories("", 30).unwrap_or_default();
        let doc_paths = store.list_knowledge_doc_paths().unwrap_or_default();
        Ok(json!({
            "world_facts": facts,
            "memories": memories,
            "knowledge_docs": doc_paths,
        }))
    })
    .await
}

#[tauri::command]
pub async fn approve_world_fact(
    state: State<'_, DesktopState>,
    id: i64,
    status: String,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store.set_world_fact_status(id, &status).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn add_world_fact_ui(
    state: State<'_, DesktopState>,
    category: String,
    subject: String,
    predicate: String,
    value: String,
) -> Result<i64, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store
            .upsert_world_fact(&category, &subject, &predicate, &value, "user", 1.0, "verified_user")
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn search_knowledge_ui(
    state: State<'_, DesktopState>,
    query: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let hits = rag::search_knowledge(&store, &query, 10).map_err(|e| e.to_string())?;
        serde_json::to_value(hits).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn run_brain_gc_ui(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let mut store = open_store(&cfg)?;
        let policy = eva_core::memory::RetentionPolicy {
            archive_dir: Some(cfg.backup_dir.join("Archive")),
            ..Default::default()
        };
        let rep = store.run_gc(&policy, false).map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
}

// --- Projects, Coding Buddy, Skills ---

#[tauri::command]
pub async fn get_coding_data(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let projects = store.list_projects().unwrap_or_default();
        let sessions = store.list_work_sessions(20).unwrap_or_default();
        let skills_list = store.list_skills().unwrap_or_default();
        Ok(json!({
            "projects": projects,
            "sessions": sessions,
            "skills": skills_list,
        }))
    })
    .await
}

#[tauri::command]
pub async fn add_project_ui(
    state: State<'_, DesktopState>,
    name: String,
    path: String,
    lang: Option<String>,
    ide: Option<String>,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store
            .upsert_project(&name, &path, lang.as_deref(), ide.as_deref(), None, None)
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn project_git_diff_ui(path: String, staged: bool) -> Result<Value, String> {
    run_blocking(move || {
        let rep = coding::git_diff_summary(Path::new(path.trim()), staged).map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn run_project_tests_ui(
    state: State<'_, DesktopState>,
    path: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let res = coding::run_project_tests(&store, Path::new(path.trim()), &allow).map_err(|e| e.to_string())?;
        serde_json::to_value(res).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn run_skill_ui(state: State<'_, DesktopState>, id: String) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let protected = store.list_protected_apps().unwrap_or_default();
        let allow = |_: &ActionProposal| -> bool { true };
        let rep = skills::execute_skill(&cfg, &store, &id, false, &protected, &allow)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
}

// --- Web Scrape, Official Research & Cloud Providers ---

#[tauri::command]
pub async fn get_cloud_data(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let profiles: Vec<Value> = store
            .list_provider_profiles()
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                let src = providers::provider_key_source(&p);
                json!({
                    "id": p.id,
                    "provider": p.provider,
                    "label": p.label,
                    "base_url": p.base_url,
                    "model": p.model,
                    "api_key_env": p.api_key_env,
                    "status": p.status,
                    "key_source": src,
                })
            })
            .collect();
        let consultations = store.recent_consultations(20).unwrap_or_default();
        Ok(json!({"providers": profiles, "consultations": consultations}))
    })
    .await
}

#[tauri::command]
pub async fn add_provider_ui(
    state: State<'_, DesktopState>,
    id: String,
    provider: String,
    label: String,
    base_url: String,
    model: String,
    api_key_env: String,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store
            .upsert_provider_profile(&id, &provider, &label, &base_url, &model, &api_key_env)
            .map_err(|e| e.to_string())?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn set_provider_key_ui(id: String, secret: String) -> Result<String, String> {
    run_blocking(move || {
        providers::store_provider_key(&id, &secret).map_err(|e| e.to_string())?;
        Ok(providers::cred_target_for(&id))
    })
    .await
}

#[tauri::command]
pub async fn scrape_webpage_ui(
    state: State<'_, DesktopState>,
    url: String,
    headless: bool,
    save_to_rag: bool,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let rep = research::scrape_webpage(&cfg, Some(&mut store), &url, headless, save_to_rag, &allow)
            .map_err(|e| e.to_string())?;
        serde_json::to_value(rep).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn consult_provider_ui(
    state: State<'_, DesktopState>,
    profile_id: String,
    problem: String,
    question: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store(&cfg)?;
        let allow = |_: &ActionProposal| -> bool { true };
        let (cid, resp) = providers::consult_with_failover(&cfg, &store, &profile_id, &problem, &question, &allow)
            .map_err(|e| e.to_string())?;
        Ok(json!({
            "consultation_id": cid,
            "provider_id": resp.provider_id,
            "model": resp.model,
            "content": resp.content,
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

// --- Training, LoRA Models & Voice ---

#[tauri::command]
pub async fn get_training_and_models(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let examples = store.list_all_training_examples(40).unwrap_or_default();
        let models = store.list_model_versions().unwrap_or_default();
        let voice_st = voice::check_voice_status();
        let ptr = std::fs::read_to_string(cfg.adapters_dir.join("active-adapter.txt"))
            .ok()
            .map(|s| s.trim().to_string());
        Ok(json!({
            "training_examples": examples,
            "models": models,
            "active_adapter_ptr": ptr,
            "voice": voice_st,
        }))
    })
    .await
}

#[tauri::command]
pub async fn approve_training_example_ui(
    state: State<'_, DesktopState>,
    id: i64,
    approved: bool,
) -> Result<bool, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store.set_training_example_approved(id, approved).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub async fn export_training_ui(state: State<'_, DesktopState>) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        let examples = store.list_approved_training_examples().map_err(|e| e.to_string())?;
        let out_path = cfg.memory_dir.join("training_dataset.jsonl");
        std::fs::create_dir_all(&cfg.memory_dir).map_err(|e| e.to_string())?;
        let mut file = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
        let mut ids = Vec::with_capacity(examples.len());
        for ex in &examples {
            let expected: Value = serde_json::from_str(&ex.expected_json)
                .unwrap_or_else(|_| Value::String(ex.expected_json.clone()));
            let context: Value = serde_json::from_str(&ex.context_json)
                .unwrap_or_else(|_| Value::String(ex.context_json.clone()));
            let line = json!({
                "id": ex.id,
                "instruction": ex.instruction,
                "context": context,
                "expected": expected,
                "source": ex.source,
            });
            serde_json::to_writer(&mut file, &line).map_err(|e| e.to_string())?;
            use std::io::Write;
            file.write_all(b"\n").map_err(|e| e.to_string())?;
            ids.push(ex.id);
        }
        store.mark_training_examples_exported(&ids).map_err(|e| e.to_string())?;
        Ok(json!({"exported": ids.len(), "path": out_path.display().to_string()}))
    })
    .await
}

#[tauri::command]
pub async fn register_and_activate_model(
    state: State<'_, DesktopState>,
    version: String,
    adapter_path: String,
    score: f64,
    notes: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        store
            .register_model_version(&version, "Qwen/Qwen3-1.7B", &adapter_path, score, &notes)
            .map_err(|e| e.to_string())?;
        if let Some(mv) = store.activate_model_version(&version).map_err(|e| e.to_string())? {
            std::fs::create_dir_all(&cfg.adapters_dir).map_err(|e| e.to_string())?;
            std::fs::write(cfg.adapters_dir.join("active-adapter.txt"), mv.adapter_path.trim())
                .map_err(|e| e.to_string())?;
            Ok(json!({"activated": mv.version, "adapter_path": mv.adapter_path}))
        } else {
            Err("Model registration failed".into())
        }
    })
    .await
}

#[tauri::command]
pub async fn activate_model_ui(
    state: State<'_, DesktopState>,
    version: String,
) -> Result<Value, String> {
    let cfg = state.config.clone();
    run_blocking(move || {
        let store = open_store(&cfg)?;
        if let Some(mv) = store.activate_model_version(&version).map_err(|e| e.to_string())? {
            std::fs::create_dir_all(&cfg.adapters_dir).map_err(|e| e.to_string())?;
            std::fs::write(cfg.adapters_dir.join("active-adapter.txt"), mv.adapter_path.trim())
                .map_err(|e| e.to_string())?;
            Ok(json!({"activated": mv.version, "adapter_path": mv.adapter_path}))
        } else {
            Err(format!("Model '{}' not found", version))
        }
    })
    .await
}

#[tauri::command]
pub async fn voice_speak_ui(
    state: State<'_, DesktopState>,
    text: String,
    play: bool,
) -> Result<String, String> {
    let _ = &state.config;
    run_blocking(move || {
        let out_wav = PathBuf::from(r"D:\PersonalAI\Cache\temp\eva_tts.wav");
        let saved = voice::synthesize_speech(&text, &out_wav, None).map_err(|e| e.to_string())?;
        if play {
            voice::play_wav(&saved).map_err(|e| e.to_string())?;
        }
        Ok(saved.display().to_string())
    })
    .await
}

#[tauri::command]
pub async fn voice_listen_ui(seconds: u64) -> Result<String, String> {
    run_blocking(move || voice::push_to_talk_transcribe(seconds, None).map_err(|e| e.to_string())).await
}

// --- FloatDeck Orb, HUD, Window Management & Captures ---

#[tauri::command]
pub fn switch_to_orb(app: AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.hide();
    }
    if let Some(orb) = app.get_webview_window("orb") {
        let _ = orb.show();
        let _ = orb.set_focus();
    }
}

#[tauri::command]
pub fn open_full_studio(app: AppHandle) {
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.hide();
    }
    if let Some(orb) = app.get_webview_window("orb") {
        let _ = orb.hide();
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    }
}

#[tauri::command]
pub fn toggle_hud_from_orb(app: AppHandle) {
    if let Some(hud) = app.get_webview_window("hud") {
        if hud.is_visible().unwrap_or(false) {
            let _ = hud.hide();
        } else {
            let _ = hud.show();
            let _ = hud.set_focus();
        }
    }
}

#[tauri::command]
pub async fn list_open_windows_ui() -> Result<Vec<OpenDesktopWindow>, String> {
    run_blocking(move || Ok(win32_float::list_desktop_windows(std::process::id()))).await
}

#[tauri::command]
pub async fn pin_window_ui(
    state: State<'_, DesktopState>,
    hwnd: isize,
    topmost: bool,
) -> Result<(), String> {
    let overrides_path = state.overrides_path.clone();
    run_blocking(move || {
        win32_float::pin_window(hwnd, topmost)?;
        let (pid, _) = win32_float::get_process_info(hwnd);
        let mut overrides = win32_float::load_overrides(&overrides_path);
        overrides.retain(|o| o.hwnd != hwnd);
        if topmost {
            overrides.push(ActiveOverride { hwnd, pid, topmost: true });
        }
        win32_float::save_overrides(&overrides_path, &overrides);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn snap_window_ui(hwnd: isize, preset: String) -> Result<(), String> {
    run_blocking(move || win32_float::snap_window(hwnd, &preset)).await
}

#[tauri::command]
pub async fn restore_all_windows_ui(state: State<'_, DesktopState>) -> Result<usize, String> {
    let overrides_path = state.overrides_path.clone();
    run_blocking(move || Ok(win32_float::restore_all_overrides(&overrides_path))).await
}

#[tauri::command]
pub async fn capture_foreground_window_ui(
    state: State<'_, DesktopState>,
) -> Result<WindowCapture, String> {
    let cfg = state.config.clone();
    let cap = run_blocking(move || {
        let target = win32_float::get_foreground_window(std::process::id())
            .or_else(|| win32_float::list_desktop_windows(std::process::id()).into_iter().next())
            .ok_or_else(|| "No visible desktop window found to capture".to_string())?;
        win32_float::capture_window_png(target.hwnd, &target.title, &cfg.captures_dir)
    })
    .await?;
    *state.last_capture.lock().unwrap() = Some(cap.clone());
    Ok(cap)
}

#[tauri::command]
pub fn get_last_capture(state: State<DesktopState>) -> Option<WindowCapture> {
    state.last_capture.lock().unwrap().clone()
}

#[tauri::command]
pub async fn open_sticky_note(
    app: AppHandle,
    state: State<'_, DesktopState>,
    title: String,
    image_data_url: String,
) -> Result<String, String> {
    let label = format!("sticky-{}", chrono::Utc::now().timestamp_millis());
    {
        let mut map = state.sticky_images.lock().unwrap();
        map.insert(
            label.clone(),
            WindowCapture {
                file_name: String::new(),
                path: String::new(),
                title: title.clone(),
                data_url: image_data_url,
            },
        );
    }
    let url = format!("sticky.html?id={}&title={}", url_enc(&label), url_enc(&title));
    WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(url.into()))
        .title(&format!("Sticky — {}", title))
        .inner_size(360.0, 270.0)
        .always_on_top(true)
        .decorations(false)
        .resizable(true)
        .skip_taskbar(true)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(label)
}

#[tauri::command]
pub fn get_sticky_payload(state: State<DesktopState>, id: String) -> Option<WindowCapture> {
    state.sticky_images.lock().unwrap().get(&id).cloned()
}

#[tauri::command]
pub async fn open_companion_tool(app: AppHandle, kind: String) -> Result<String, String> {
    let (label, title, url, is_external) = match kind.as_str() {
        "scratchpad" => ("tool-scratchpad", "E.V.A. Scratchpad", "scratchpad.html", false),
        "timer" => ("tool-timer", "E.V.A. Focus Timer", "timer.html", false),
        "devdocs" => ("tool-devdocs", "DevDocs", "https://devdocs.io", true),
        "chatgpt" => ("tool-chatgpt", "ChatGPT Companion", "https://chatgpt.com", true),
        "gemini" => ("tool-gemini", "Gemini Companion", "https://gemini.google.com", true),
        _ => return Err("Unknown companion tool".into()),
    };
    if let Some(existing) = app.get_webview_window(label) {
        let _ = existing.show();
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        return Ok(label.to_string());
    }
    let wurl = if is_external {
        WebviewUrl::External(url.parse().map_err(|e| format!("Bad URL: {e}"))?)
    } else {
        WebviewUrl::App(url.into())
    };
    WebviewWindowBuilder::new(&app, label, wurl)
        .title(title)
        .inner_size(520.0, 620.0)
        .always_on_top(!is_external)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(label.to_string())
}

fn url_enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}
