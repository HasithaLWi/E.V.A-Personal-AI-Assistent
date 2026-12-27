use anyhow::Result;
use clap::Parser;
use eva_core::agent::{self, EvaAgent};
use eva_core::authority;
use eva_core::config::{EvaConfig, ThinkLevel};
use eva_core::guardian;
use eva_core::learning;
use eva_core::llm::LlmClient;
use eva_core::memory::BrainStore;
use eva_core::organizer;
use eva_core::rag;
use eva_core::research;
use eva_core::skills;
use eva_core::watchdog;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread;
use std::time::Duration;

const DASHBOARD_HTML: &str = include_str!("../../../desktop-shell/ui/index.html");
const DASHBOARD_TOKENS_CSS: &str = include_str!("../../../desktop-shell/ui/tokens.css");
const DASHBOARD_CSS: &str = include_str!("../../../desktop-shell/ui/app.css");
const DASHBOARD_ICONS_JS: &str = include_str!("../../../desktop-shell/ui/icons.js");
const DASHBOARD_JS: &str = include_str!("../../../desktop-shell/ui/app.js");
const MAX_HTTP_BYTES: usize = 128 * 1024;

#[derive(Parser)]
#[command(name = "eva-daemon", version, about = "E.V.A. background Watchdog & local web dashboard")]
struct Args {
    /// Localhost port for the Guardian web dashboard (127.0.0.1 only)
    #[arg(long, default_value_t = 18081)]
    port: u16,

    /// Background watchdog polling interval in seconds
    #[arg(long, default_value_t = 300)]
    interval_secs: u64,

    /// Run one watchdog + RAG ingest + project activity pass and exit
    #[arg(long)]
    once: bool,

    /// Disable Windows toast alert popups for warning-level watchdog diffs
    #[arg(long)]
    no_notify: bool,
}

fn run_guardian_pass(
    cfg: &EvaConfig,
    notify_enabled: bool,
) -> Result<(
    watchdog::WatchdogSnapshot,
    Option<watchdog::WatchdogDiff>,
    eva_core::rag::IngestReport,
    usize,
    bool,
)> {
    let mut store = BrainStore::open(&cfg.db_path)?;
    skills::ensure_default_skills(cfg, &store)?;
    let global_stop = store.is_global_stop_active().unwrap_or(false);
    let rag_rep = rag::ingest_knowledge_dir(cfg, &mut store, None)?;
    let (snap, diff) = watchdog::run_watchdog_tick_with_notify(
        cfg,
        &store,
        notify_enabled && !global_stop,
    )?;
    let sessions_saved = if global_stop {
        0
    } else {
        watchdog::record_auto_work_sessions(cfg, &store).unwrap_or(0)
    };
    Ok((snap, diff, rag_rep, sessions_saved, global_stop))
}

fn read_http_request(stream: &mut TcpStream) -> Result<(String, String, String)> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut data = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;

    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
        if data.len() > MAX_HTTP_BYTES {
            break;
        }
        if header_end.is_none() {
            if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let head = String::from_utf8_lossy(&data[..pos]);
                for line in head.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse::<usize>().unwrap_or(0);
                        }
                    }
                }
            }
        }
        if let Some(h_end) = header_end {
            if data.len() >= h_end + content_len {
                break;
            }
        }
    }

    if data.is_empty() {
        return Ok((String::new(), String::new(), String::new()));
    }
    let h_end = header_end.unwrap_or(data.len());
    let head = String::from_utf8_lossy(&data[..h_end]);
    let first_line = head.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
    let body = if h_end < data.len() {
        let end = (h_end + content_len).min(data.len());
        if content_len == 0 {
            String::from_utf8_lossy(&data[h_end..]).to_string()
        } else {
            String::from_utf8_lossy(&data[h_end..end]).to_string()
        }
    } else {
        String::new()
    };
    Ok((method, path, body))
}

fn main() -> Result<()> {
    let args = Args::parse();
    let cfg = EvaConfig::default();
    cfg.ensure_dirs()?;
    let notify_enabled = !args.no_notify;

    let (snap, diff, rag_rep, sessions_saved, global_stop) = run_guardian_pass(&cfg, notify_enabled)?;
    println!(
        "[eva-daemon] Startup tick done: C: {:.2} GB free, {} startup, {} tasks, {} active services, {} updater(s) | RAG indexed={} skipped={} removed={} | sessions_saved={} | diff_changes={} | global_stop={}",
        snap.c_free_gb,
        snap.startup_entries.len(),
        snap.scheduled_tasks.len(),
        snap.running_services.len(),
        snap.active_updaters.len(),
        rag_rep.indexed_files,
        rag_rep.skipped_unchanged,
        rag_rep.removed_missing,
        sessions_saved,
        diff.as_ref().map_or(false, |d| d.has_changes()),
        global_stop
    );

    if args.once {
        return Ok(());
    }

    // Spawn periodic Watchdog + RAG + Auto Work Sessions thread (SQLite WAL allows concurrent access)
    let bg_cfg = cfg.clone();
    let interval = Duration::from_secs(args.interval_secs.max(30));
    thread::spawn(move || loop {
        thread::sleep(interval);
        let _ = run_guardian_pass(&bg_cfg, notify_enabled);
    });

    let bind_addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&bind_addr)?;
    println!(
        "[eva-daemon] Guardian dashboard running at http://{} (press Ctrl+C to stop)",
        bind_addr
    );

    for stream in listener.incoming().flatten() {
        let req_cfg = cfg.clone();
        thread::spawn(move || {
            let _ = handle_client(stream, &req_cfg, notify_enabled);
        });
    }

    Ok(())
}

fn handle_client(mut stream: TcpStream, cfg: &EvaConfig, notify_enabled: bool) -> Result<()> {
    let (method, path, body) = read_http_request(&mut stream)?;
    if method.is_empty() {
        return Ok(());
    }

    let mut store = BrainStore::open(&cfg.db_path)?;

    let (status, content_type, resp_body) = match (method.as_str(), path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => (
            "200 OK",
            "text/html; charset=utf-8",
            DASHBOARD_HTML.to_string(),
        ),
        ("GET", "/tokens.css") => (
            "200 OK",
            "text/css; charset=utf-8",
            DASHBOARD_TOKENS_CSS.to_string(),
        ),
        ("GET", "/app.css") => (
            "200 OK",
            "text/css; charset=utf-8",
            DASHBOARD_CSS.to_string(),
        ),
        ("GET", "/icons.js") => (
            "200 OK",
            "application/javascript; charset=utf-8",
            DASHBOARD_ICONS_JS.to_string(),
        ),
        ("GET", "/app.js") => (
            "200 OK",
            "application/javascript; charset=utf-8",
            DASHBOARD_JS.to_string(),
        ),
        ("GET", "/api/status") => {
            let protected = store.list_protected_apps().unwrap_or_default();
            let drives = guardian::get_disk_usage(None);
            let (ram_total_gb, ram_used_gb, _avail, _) =
                guardian::get_running_processes("memory", 1, &protected);
            let brain = store.brain_stats()?;
            let (knowledge_docs, knowledge_chunks) = store.knowledge_doc_count().unwrap_or((0, 0));
            let payload = json!({
                "db_path": cfg.db_path.display().to_string(),
                "llm_url": cfg.llm_base_url,
                "llm_online": LlmClient::new(cfg).health_check(),
                "global_stop": store.is_global_stop_active().unwrap_or(false),
                "ram_used_gb": ram_used_gb,
                "ram_total_gb": ram_total_gb,
                "drives": drives,
                "brain": brain,
                "knowledge_docs": knowledge_docs,
                "knowledge_chunks": knowledge_chunks,
            });
            ("200 OK", "application/json; charset=utf-8", payload.to_string())
        }
        ("GET", "/api/chat/history") => {
            let conv = store.get_or_create_active_conversation()?;
            let msgs = store.recent_messages(conv.id, 40)?;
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
            let payload = json!({
                "conversation_id": conv.id,
                "title": conv.title,
                "summary": conv.summary,
                "messages": msgs,
                "active_move_batches": active_move_batches,
                "active_quarantine_batches": active_quarantine_batches,
            });
            ("200 OK", "application/json; charset=utf-8", payload.to_string())
        }
        ("POST", "/api/chat/new") => {
            let conv = store.start_new_conversation(None)?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                json!({"conversation_id": conv.id}).to_string(),
            )
        }
        ("POST", "/api/chat") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let msg = parsed["message"].as_str().unwrap_or("").trim();
            let level = parsed["think_level"]
                .as_str()
                .map(ThinkLevel::from_str_lossy)
                .unwrap_or_else(|| {
                    if parsed["think"].as_bool().unwrap_or(false) {
                        ThinkLevel::Medium
                    } else {
                        ThinkLevel::Off
                    }
                });
            if msg.is_empty() {
                (
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    r#"{"error":"message is required"}"#.into(),
                )
            } else {
                let agent = EvaAgent::new(cfg, &store);
                let mut session = agent.start_session(true)?;
                let mut noop = |_stage: &str, _detail: &str, _step: usize| {};
                match agent.run_session_turn_with_progress(&mut session, msg, level, &mut noop) {
                    Ok(out) => {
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
                        let payload = json!({
                            "conversation_id": out.conversation_id,
                            "answer": out.answer,
                            "tool_trace": out.tool_trace,
                            "route_hint": out.route_hint,
                            "learned_fact_ids": out.learned_fact_ids,
                            "compacted": out.compacted,
                            "pending_actions": pending_ui,
                            "speed_tps": out.last_tg_tps,
                        });
                        ("200 OK", "application/json; charset=utf-8", payload.to_string())
                    }
                    Err(e) => (
                        "502 Bad Gateway",
                        "application/json; charset=utf-8",
                        json!({"error": e.to_string()}).to_string(),
                    ),
                }
            }
        }
        ("GET", "/api/actions/pending") => {
            let list = store.list_pending_actions(None)?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_string(&list)?,
            )
        }
        ("POST", "/api/actions/resolve") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let pid = parsed["proposal_id"].as_str().unwrap_or("").trim();
            let approve = parsed["approve"].as_bool().unwrap_or(false);
            match agent::resolve_pending_action(cfg, &store, pid, approve)? {
                Some((approved, decision, note)) => (
                    "200 OK",
                    "application/json; charset=utf-8",
                    json!({"resolved": true, "approved": approved, "decision": decision, "message": note}).to_string(),
                ),
                None => (
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    r#"{"error":"pending action not found or already resolved"}"#.into(),
                ),
            }
        }
        ("GET", "/api/clipboard") => {
            let (clean, redactions) = organizer::read_clipboard_redacted()?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                json!({"text": clean, "redactions": redactions}).to_string(),
            )
        }
        ("POST", "/api/research/scrape") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let url = parsed["url"].as_str().unwrap_or("").trim();
            let headless = parsed["headless"].as_bool().unwrap_or(false);
            let save_to_rag = parsed["save_to_rag"].as_bool().unwrap_or(true);
            match research::scrape_webpage(
                cfg,
                Some(&mut store),
                url,
                headless,
                save_to_rag,
                &|_| true,
            ) {
                Ok(rep) => (
                    "200 OK",
                    "application/json; charset=utf-8",
                    serde_json::to_string(&rep)?,
                ),
                Err(e) => (
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    json!({"error": e.to_string()}).to_string(),
                ),
            }
        }
        ("GET", "/api/organize/moves") => {
            let moves = store.list_recent_file_moves(30)?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_string(&moves)?,
            )
        }
        ("POST", "/api/organize") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let dir = parsed["dir"].as_str().unwrap_or("").trim();
            let reason = parsed["reason"].as_str().unwrap_or("dashboard organize");
            match organizer::organize_folder(cfg, &store, Path::new(dir), reason, &|_| true) {
                Ok(rep) => (
                    "200 OK",
                    "application/json; charset=utf-8",
                    serde_json::to_string(&rep)?,
                ),
                Err(e) => (
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    json!({"error": e.to_string()}).to_string(),
                ),
            }
        }
        ("POST", "/api/organize/undo") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let batch_id = parsed["batch_id"].as_str().unwrap_or("").trim();
            match organizer::undo_organize_batch(&store, batch_id, &|_| true) {
                Ok(restored) => (
                    "200 OK",
                    "application/json; charset=utf-8",
                    json!({"restored": restored, "batch_id": batch_id}).to_string(),
                ),
                Err(e) => (
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    json!({"error": e.to_string()}).to_string(),
                ),
            }
        }
        ("GET", "/api/apps/discover") => {
            let apps = guardian::discover_installed_apps()?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_string(&apps)?,
            )
        }
        ("POST", "/api/apps/allow") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let alias = parsed["alias"].as_str().unwrap_or("").trim();
            let exe = parsed["executable"].as_str().unwrap_or("").trim();
            let name = parsed["name"].as_str().unwrap_or(alias).trim();
            match authority::register_allowed_app(&store, alias, exe, name) {
                Ok(_) => (
                    "200 OK",
                    "application/json; charset=utf-8",
                    json!({"added": true, "alias": alias}).to_string(),
                ),
                Err(e) => (
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    json!({"error": e.to_string()}).to_string(),
                ),
            }
        }
        ("GET", "/api/devices") => {
            let devs = guardian::list_connected_devices();
            (
                "200 OK",
                "application/json; charset=utf-8",
                serde_json::to_string(&devs)?,
            )
        }
        ("POST", "/api/feedback") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let prompt = parsed["prompt"].as_str().unwrap_or("dashboard interaction");
            let rating = parsed["rating"].as_str().unwrap_or("good");
            let conv_id = parsed["conversation_id"].as_i64();
            let correction = parsed["correction"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let (fb_id, tr_id) =
                learning::record_feedback_and_curate(&store, conv_id, prompt, rating, correction)?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                json!({"feedback_id": fb_id, "training_example_id": tr_id}).to_string(),
            )
        }
        ("GET", "/api/models") => {
            let ptr_path = cfg.adapters_dir.join("active-adapter.txt");
            let active_ptr = std::fs::read_to_string(&ptr_path).ok().map(|s| s.trim().to_string());
            let models = store.list_model_versions()?;
            let payload = json!({
                "models": models,
                "active_adapter_ptr": active_ptr,
            });
            ("200 OK", "application/json; charset=utf-8", payload.to_string())
        }
        ("POST", "/api/models/activate") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            let Some(ver) = parsed["version"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return write_http_response(
                    &mut stream,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    r#"{"error":"version is required"}"#,
                );
            };
            match store.activate_model_version(ver)? {
                Some(mv) => {
                    std::fs::create_dir_all(&cfg.adapters_dir)?;
                    let ptr_path = cfg.adapters_dir.join("active-adapter.txt");
                    std::fs::write(&ptr_path, mv.adapter_path.trim())?;
                    (
                        "200 OK",
                        "application/json; charset=utf-8",
                        json!({"activated": mv.version, "adapter_path": mv.adapter_path}).to_string(),
                    )
                }
                None => (
                    "404 Not Found",
                    "application/json; charset=utf-8",
                    r#"{"error":"model version not found"}"#.into(),
                ),
            }
        }
        ("POST", "/api/training/export") => {
            let examples = store.list_approved_training_examples()?;
            let out_path = cfg.memory_dir.join("training_dataset.jsonl");
            std::fs::create_dir_all(&cfg.memory_dir)?;
            let mut file = std::fs::File::create(&out_path)?;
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
                serde_json::to_writer(&mut file, &line)?;
                file.write_all(b"\n")?;
                ids.push(ex.id);
            }
            store.mark_training_examples_exported(&ids)?;
            (
                "200 OK",
                "application/json; charset=utf-8",
                json!({"exported": ids.len(), "path": out_path.display().to_string()}).to_string(),
            )
        }
        ("POST", "/api/stop") => {
            store.set_global_stop(true)?;
            ("200 OK", "application/json; charset=utf-8", r#"{"global_stop":true}"#.into())
        }
        ("POST", "/api/resume") => {
            store.set_global_stop(false)?;
            ("200 OK", "application/json; charset=utf-8", r#"{"global_stop":false}"#.into())
        }
        ("GET", "/api/world") => (
            "200 OK",
            "application/json; charset=utf-8",
            serde_json::to_string(&store.list_world_facts(false)?)?,
        ),
        ("POST", "/api/world/approve") => {
            let parsed: Value = serde_json::from_str(&body).unwrap_or_else(|_| json!({}));
            if let Some(id) = parsed["id"].as_i64() {
                let ok = store.set_world_fact_status(id, "verified_user")?;
                (
                    "200 OK",
                    "application/json; charset=utf-8",
                    json!({"approved": ok, "id": id}).to_string(),
                )
            } else {
                (
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    r#"{"error":"missing id"}"#.into(),
                )
            }
        }
        ("GET", "/api/watchdog") => (
            "200 OK",
            "application/json; charset=utf-8",
            serde_json::to_string(&store.recent_watchdog_events(20)?)?,
        ),
        ("POST", "/api/watchdog/tick") => {
            let (snap, diff, rag_rep, sessions_saved, stopped) =
                run_guardian_pass(cfg, notify_enabled)?;
            let payload = json!({
                "c_free_gb": snap.c_free_gb,
                "startup_count": snap.startup_entries.len(),
                "task_count": snap.scheduled_tasks.len(),
                "service_count": snap.running_services.len(),
                "updater_count": snap.active_updaters.len(),
                "has_changes": diff.as_ref().map_or(false, |d| d.has_changes()),
                "rag_indexed": rag_rep.indexed_files,
                "rag_removed": rag_rep.removed_missing,
                "sessions_saved": sessions_saved,
                "alerts_paused": stopped
            });
            ("200 OK", "application/json; charset=utf-8", payload.to_string())
        }
        ("GET", "/api/skills") => (
            "200 OK",
            "application/json; charset=utf-8",
            serde_json::to_string(&store.list_skills()?)?,
        ),
        ("GET", "/api/quarantine") => (
            "200 OK",
            "application/json; charset=utf-8",
            serde_json::to_string(&store.list_quarantine_batches()?)?,
        ),
        ("GET", "/api/sessions") => (
            "200 OK",
            "application/json; charset=utf-8",
            serde_json::to_string(&store.list_work_sessions(15)?)?,
        ),
        ("GET", "/api/consultations") => (
            "200 OK",
            "application/json; charset=utf-8",
            serde_json::to_string(&store.recent_consultations(15)?)?,
        ),
        _ => (
            "404 Not Found",
            "application/json; charset=utf-8",
            r#"{"error":"not found"}"#.into(),
        ),
    };

    write_http_response(&mut stream, status, content_type, &resp_body)
}

fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    resp_body: &str,
) -> Result<()> {
    let response = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        content_type,
        resp_body.len(),
        resp_body
    );
    stream.write_all(response.as_bytes())?;
    Ok(())
}
