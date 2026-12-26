use anyhow::Result;
use clap::Parser;
use eva_core::config::EvaConfig;
use eva_core::guardian;
use eva_core::llm::LlmClient;
use eva_core::memory::BrainStore;
use eva_core::rag;
use eva_core::skills;
use eva_core::watchdog;
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

const DASHBOARD_HTML: &str = include_str!("dashboard.html");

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

fn run_guardian_pass(cfg: &EvaConfig, notify_enabled: bool) -> Result<(watchdog::WatchdogSnapshot, Option<watchdog::WatchdogDiff>, eva_core::rag::IngestReport, usize, bool)> {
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
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 8192];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let raw = String::from_utf8_lossy(&buf[..n]);
    let first_line = raw.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or("");

    let store = BrainStore::open(&cfg.db_path)?;

    let (status, content_type, resp_body) = match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => (
            "200 OK",
            "text/html; charset=utf-8",
            DASHBOARD_HTML.to_string(),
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
            ("200 OK", "application/json", payload.to_string())
        }
        ("POST", "/api/stop") => {
            store.set_global_stop(true)?;
            ("200 OK", "application/json", r#"{"global_stop":true}"#.into())
        }
        ("POST", "/api/resume") => {
            store.set_global_stop(false)?;
            ("200 OK", "application/json", r#"{"global_stop":false}"#.into())
        }
        ("GET", "/api/world") => (
            "200 OK",
            "application/json",
            serde_json::to_string(&store.list_world_facts(false)?)?,
        ),
        ("POST", "/api/world/approve") => {
            let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_else(|_| json!({}));
            if let Some(id) = parsed["id"].as_i64() {
                let ok = store.set_world_fact_status(id, "verified_user")?;
                ("200 OK", "application/json", json!({"approved": ok, "id": id}).to_string())
            } else {
                ("400 Bad Request", "application/json", r#"{"error":"missing id"}"#.into())
            }
        }
        ("GET", "/api/watchdog") => (
            "200 OK",
            "application/json",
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
            ("200 OK", "application/json", payload.to_string())
        }
        ("GET", "/api/skills") => (
            "200 OK",
            "application/json",
            serde_json::to_string(&store.list_skills()?)?,
        ),
        ("GET", "/api/quarantine") => (
            "200 OK",
            "application/json",
            serde_json::to_string(&store.list_quarantine_batches()?)?,
        ),
        ("GET", "/api/sessions") => (
            "200 OK",
            "application/json",
            serde_json::to_string(&store.list_work_sessions(15)?)?,
        ),
        ("GET", "/api/consultations") => (
            "200 OK",
            "application/json",
            serde_json::to_string(&store.recent_consultations(15)?)?,
        ),
        _ => (
            "404 Not Found",
            "application/json",
            r#"{"error":"not found"}"#.into(),
        ),
    };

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
