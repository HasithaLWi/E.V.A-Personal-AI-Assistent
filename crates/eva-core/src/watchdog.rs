use crate::config::EvaConfig;
use crate::guardian;
use crate::memory::BrainStore;
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
use walkdir::WalkDir;

const KNOWN_UPDATER_TOKENS: &[&str] = &[
    "wuauserv",
    "usosvc",
    "dosvc",
    "trustedinstaller",
    "edgeupdate",
    "microsoftedgeupdate",
    "gupdate",
    "googleupdate",
    "braveupdate",
    "adobearm",
];

const DEV_TOOL_TOKENS: &[&str] = &[
    "idea64",
    "code",
    "antigravity ide",
    "studio64",
    "devenv",
    "eclipse",
    "cargo",
    "rustc",
    "mvn",
    "java",
    "node",
    "python",
    "mysqld",
    "git",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogSnapshot {
    pub captured_at: String,
    pub c_free_gb: f64,
    pub startup_entries: BTreeSet<String>,
    pub scheduled_tasks: BTreeSet<String>,
    pub running_services: BTreeSet<String>,
    #[serde(default)]
    pub active_updaters: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchdogDiff {
    pub c_free_delta_gb: f64,
    pub added_startup: Vec<String>,
    pub removed_startup: Vec<String>,
    pub added_tasks: Vec<String>,
    pub removed_tasks: Vec<String>,
    pub started_services: Vec<String>,
    pub stopped_services: Vec<String>,
    pub added_updaters: Vec<String>,
    pub removed_updaters: Vec<String>,
}

impl WatchdogDiff {
    pub fn has_changes(&self) -> bool {
        !self.added_startup.is_empty()
            || !self.removed_startup.is_empty()
            || !self.added_tasks.is_empty()
            || !self.removed_tasks.is_empty()
            || !self.started_services.is_empty()
            || !self.stopped_services.is_empty()
            || !self.added_updaters.is_empty()
            || !self.removed_updaters.is_empty()
            || self.c_free_delta_gb <= -0.5
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectActivity {
    pub project_name: String,
    pub path: String,
    pub git_changes: Vec<String>,
    pub recent_files: Vec<String>,
    #[serde(default)]
    pub active_dev_tools: Vec<String>,
    #[serde(default)]
    pub latest_backups: Vec<String>,
}

fn read_registry_run_key(key: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(output) = Command::new("reg.exe").args(["query", key]).output() else {
        return out;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("HKEY_") {
            continue;
        }
        if let Some(name) = trimmed.split("    ").next() {
            let n = name.trim();
            if !n.is_empty() {
                out.insert(format!("{} :: {}", key, n));
            }
        }
    }
    out
}

fn read_scheduled_tasks() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(output) = Command::new("schtasks.exe")
        .args(["/query", "/fo", "CSV", "/nh"])
        .output()
    else {
        return out;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(first_col) = trimmed.split("\",\"").next() {
            let task = first_col.trim_matches('"').trim();
            if task.starts_with('\\') {
                out.insert(task.to_string());
            }
        }
    }
    out
}

fn read_running_services() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(output) = Command::new("sc.exe")
        .args(["query", "type=", "service"])
        .output()
    else {
        return out;
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if let Some(rest) = line.trim().strip_prefix("SERVICE_NAME:") {
            let svc = rest.trim();
            if !svc.is_empty() {
                out.insert(svc.to_string());
            }
        }
    }
    out
}

pub fn detect_updaters_from_names<'a, I>(names: I) -> BTreeSet<String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut out = BTreeSet::new();
    for raw in names {
        let lower = raw.to_lowercase();
        if KNOWN_UPDATER_TOKENS.iter().any(|t| lower.contains(t)) {
            out.insert(raw.to_string());
        }
    }
    out
}

fn read_process_names() -> BTreeSet<String> {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing().with_processes(ProcessRefreshKind::nothing()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let mut names = BTreeSet::new();
    for proc_info in sys.processes().values() {
        let name = proc_info.name().to_string_lossy();
        let n = name.trim();
        if !n.is_empty() {
            names.insert(n.to_string());
        }
    }
    names
}

pub fn capture_snapshot() -> WatchdogSnapshot {
    let mut startup = BTreeSet::new();
    for key in [
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
        r"HKLM\Software\Microsoft\Windows\CurrentVersion\Run",
    ] {
        startup.extend(read_registry_run_key(key));
    }

    let c_free_gb = guardian::get_disk_usage(Some("C:"))
        .into_iter()
        .next()
        .map(|d| d.free_gb)
        .unwrap_or(0.0);

    let running_services = read_running_services();
    let proc_names = read_process_names();
    let mut active_updaters = BTreeSet::new();
    for s in detect_updaters_from_names(running_services.iter().map(String::as_str)) {
        active_updaters.insert(format!("svc:{}", s));
    }
    for p in detect_updaters_from_names(proc_names.iter().map(String::as_str)) {
        active_updaters.insert(format!("proc:{}", p));
    }

    WatchdogSnapshot {
        captured_at: Utc::now().to_rfc3339(),
        c_free_gb,
        startup_entries: startup,
        scheduled_tasks: read_scheduled_tasks(),
        running_services,
        active_updaters,
    }
}

pub fn diff_snapshots(prev: &WatchdogSnapshot, curr: &WatchdogSnapshot) -> WatchdogDiff {
    let diff_sets = |old: &BTreeSet<String>, new: &BTreeSet<String>| -> (Vec<String>, Vec<String>) {
        let added = new.difference(old).cloned().collect();
        let removed = old.difference(new).cloned().collect();
        (added, removed)
    };

    let (added_startup, removed_startup) = diff_sets(&prev.startup_entries, &curr.startup_entries);
    let (added_tasks, removed_tasks) = diff_sets(&prev.scheduled_tasks, &curr.scheduled_tasks);
    let (started_services, stopped_services) =
        diff_sets(&prev.running_services, &curr.running_services);
    let (added_updaters, removed_updaters) =
        diff_sets(&prev.active_updaters, &curr.active_updaters);

    WatchdogDiff {
        c_free_delta_gb: ((curr.c_free_gb - prev.c_free_gb) * 100.0).round() / 100.0,
        added_startup,
        removed_startup,
        added_tasks,
        removed_tasks,
        started_services,
        stopped_services,
        added_updaters,
        removed_updaters,
    }
}

pub fn escape_toast_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Sends a native Windows toast notification using built-in WinRT APIs via PowerShell.
/// Passes strings strictly via environment variables (no shell interpolation, zero extra crates).
pub fn notify_windows_toast(title: &str, body: &str) -> bool {
    let safe_title = escape_toast_xml(title);
    let safe_body = escape_toast_xml(body);
    let ps_script = r#"
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml("<toast><visual><binding template='ToastText02'><text id='1'>$env:EVA_TOAST_TITLE</text><text id='2'>$env:EVA_TOAST_BODY</text></binding></visual></toast>")
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('E.V.A. Guardian').Show($toast)
"#;
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps_script])
        .env("EVA_TOAST_TITLE", safe_title)
        .env("EVA_TOAST_BODY", safe_body)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn append_watchdog_log(cfg: &EvaConfig, record: &serde_json::Value) {
    let _ = std::fs::create_dir_all(&cfg.log_dir);
    let path = cfg
        .log_dir
        .join(format!("watchdog-{}.jsonl", Utc::now().format("%Y-%m")));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = serde_json::to_writer(&mut f, record);
        let _ = f.write_all(b"\n");
    }
}

/// Captures a new Windows Watchdog snapshot without sending toast notifications.
pub fn run_watchdog_tick(
    cfg: &EvaConfig,
    store: &BrainStore,
) -> Result<(WatchdogSnapshot, Option<WatchdogDiff>)> {
    run_watchdog_tick_with_notify(cfg, store, false)
}

/// Captures a new Windows Watchdog snapshot, diffs against the prior baseline in SQLite,
/// records notable events into `watchdog_events` + `D:\PersonalAI\Logs\watchdog-YYYY-MM.jsonl`,
/// and optionally shows a Windows toast alert for warning-level changes.
pub fn run_watchdog_tick_with_notify(
    cfg: &EvaConfig,
    store: &BrainStore,
    notify_on_warn: bool,
) -> Result<(WatchdogSnapshot, Option<WatchdogDiff>)> {
    let curr = capture_snapshot();
    let curr_json = serde_json::to_string(&curr)?;

    let prev_opt = store
        .latest_watchdog_snapshot()?
        .and_then(|(s, _, _)| serde_json::from_str::<WatchdogSnapshot>(&s).ok());

    let diff_opt = prev_opt.as_ref().map(|prev| diff_snapshots(prev, &curr));
    let mut warn_alerts: Vec<String> = Vec::new();

    if let Some(ref diff) = diff_opt {
        if !diff.added_startup.is_empty() {
            let summary = format!("{} new startup entry(s) detected", diff.added_startup.len());
            let details = json!({"added": diff.added_startup}).to_string();
            let _ = store.log_watchdog_event("warn", "startup", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "warn", "category": "startup", "summary": summary, "added": diff.added_startup}));
            warn_alerts.push(summary);
        }
        if !diff.removed_startup.is_empty() {
            let summary = format!("{} startup entry(s) removed", diff.removed_startup.len());
            let details = json!({"removed": diff.removed_startup}).to_string();
            let _ = store.log_watchdog_event("info", "startup", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "info", "category": "startup", "summary": summary, "removed": diff.removed_startup}));
        }
        if !diff.added_tasks.is_empty() {
            let summary = format!("{} new scheduled task(s) detected", diff.added_tasks.len());
            let details = json!({"added": diff.added_tasks}).to_string();
            let _ = store.log_watchdog_event("warn", "scheduled_task", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "warn", "category": "scheduled_task", "summary": summary, "added": diff.added_tasks}));
            warn_alerts.push(summary);
        }
        if !diff.removed_tasks.is_empty() {
            let summary = format!("{} scheduled task(s) removed", diff.removed_tasks.len());
            let details = json!({"removed": diff.removed_tasks}).to_string();
            let _ = store.log_watchdog_event("info", "scheduled_task", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "info", "category": "scheduled_task", "summary": summary, "removed": diff.removed_tasks}));
        }
        if !diff.added_updaters.is_empty() {
            let summary = format!(
                "{} background updater(s) started: {}",
                diff.added_updaters.len(),
                diff.added_updaters.join(", ")
            );
            let details = json!({"added": diff.added_updaters}).to_string();
            let _ = store.log_watchdog_event("warn", "updater", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "warn", "category": "updater", "summary": summary, "added": diff.added_updaters}));
            warn_alerts.push(summary);
        }
        if !diff.removed_updaters.is_empty() {
            let summary = format!(
                "{} background updater(s) stopped",
                diff.removed_updaters.len()
            );
            let details = json!({"removed": diff.removed_updaters}).to_string();
            let _ = store.log_watchdog_event("info", "updater", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "info", "category": "updater", "summary": summary, "removed": diff.removed_updaters}));
        }
        if !diff.started_services.is_empty() || !diff.stopped_services.is_empty() {
            let allowed_svcs: BTreeSet<String> = store
                .list_allowed_services()
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.service_name.to_lowercase())
                .collect();
            let dev_started: Vec<String> = diff
                .started_services
                .iter()
                .filter(|s| allowed_svcs.contains(&s.to_lowercase()))
                .cloned()
                .collect();
            let dev_stopped: Vec<String> = diff
                .stopped_services
                .iter()
                .filter(|s| allowed_svcs.contains(&s.to_lowercase()))
                .cloned()
                .collect();
            // Ignore routine transient Windows background services so Watchdog stays high-signal.
            if !dev_started.is_empty() || !dev_stopped.is_empty() {
                let summary = format!(
                    "Tracked dev services changed (+{} started / -{} stopped): {}",
                    dev_started.len(),
                    dev_stopped.len(),
                    [dev_started.clone(), dev_stopped.clone()].concat().join(", ")
                );
                let details = json!({"started": dev_started, "stopped": dev_stopped}).to_string();
                let _ = store.log_watchdog_event("info", "service", &summary, &details);
                append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "info", "category": "service", "summary": summary}));
            }
        }
        if diff.c_free_delta_gb <= -0.5 {
            let summary = format!(
                "C: free space dropped by {:.2} GB (now {:.2} GB)",
                diff.c_free_delta_gb.abs(),
                curr.c_free_gb
            );
            let details = json!({"delta_gb": diff.c_free_delta_gb, "c_free_gb": curr.c_free_gb}).to_string();
            let _ = store.log_watchdog_event("warn", "storage", &summary, &details);
            append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "warn", "category": "storage", "summary": summary}));
            warn_alerts.push(summary);
        }
    } else {
        let summary = format!(
            "Baseline captured: {} startup, {} tasks, {} active services, {} updater(s), C: {:.2} GB free",
            curr.startup_entries.len(),
            curr.scheduled_tasks.len(),
            curr.running_services.len(),
            curr.active_updaters.len(),
            curr.c_free_gb
        );
        let _ = store.log_watchdog_event("info", "baseline", &summary, "{}");
        append_watchdog_log(cfg, &json!({"ts": curr.captured_at, "severity": "info", "category": "baseline", "summary": summary}));
    }

    store.save_watchdog_snapshot(&curr_json, curr.c_free_gb)?;

    if notify_on_warn && !warn_alerts.is_empty() {
        let body = warn_alerts.join(" • ");
        let _ = notify_windows_toast("E.V.A. Watchdog Alert", &body);
    }

    Ok((curr, diff_opt))
}

fn find_project_backups(project_name: &str, project_path: &Path, backup_dir: &Path) -> Vec<String> {
    let needle = project_name.trim().to_lowercase();
    if needle.len() < 2 {
        return Vec::new();
    }
    let mut hits: Vec<(SystemTime, String)> = Vec::new();
    let mut search_roots = vec![backup_dir.to_path_buf()];
    if let Some(parent) = project_path.parent() {
        if parent.exists() {
            search_roots.push(parent.to_path_buf());
        }
    }

    let mut seen = BTreeSet::new();
    for root in search_roots {
        if !root.exists() {
            continue;
        }
        for entry in WalkDir::new(&root)
            .follow_links(false)
            .max_depth(2)
            .into_iter()
            .flatten()
        {
            let p = entry.path();
            if p == project_path || p == root {
                continue;
            }
            let fname = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            let looks_backup = fname.contains("backup")
                || fname.ends_with(".zip")
                || fname.ends_with(".7z")
                || fname.ends_with(".tar.gz");
            if fname.contains(&needle) && looks_backup {
                let full = p.to_string_lossy().to_string();
                if seen.insert(full.clone()) {
                    let mtime = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    hits.push((mtime, full));
                }
            }
        }
    }

    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.into_iter().take(3).map(|(_, p)| p).collect()
}

fn detect_active_dev_tools(proc_names: &BTreeSet<String>) -> Vec<String> {
    let mut tools = BTreeSet::new();
    for name in proc_names {
        let lower = name.to_lowercase();
        if DEV_TOOL_TOKENS.iter().any(|t| lower.contains(t)) {
            tools.insert(name.clone());
        }
    }
    tools.into_iter().take(10).collect()
}

/// Inspects registered projects for recent edits, git status, active dev tools, and latest backups
/// to support automatic Work Sessions ("What was I doing yesterday?").
pub fn scan_project_activity(cfg: &EvaConfig, store: &BrainStore) -> Result<Vec<ProjectActivity>> {
    let projects = store.list_projects()?;
    let day_ago = SystemTime::now()
        .checked_sub(Duration::from_secs(86400))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let proc_names = read_process_names();
    let active_dev_tools = detect_active_dev_tools(&proc_names);

    let mut activities = Vec::new();
    for proj in projects {
        let root = Path::new(&proj.path);
        if !root.is_dir() {
            continue;
        }

        let mut git_changes = Vec::new();
        if root.join(".git").exists() {
            if let Ok(out) = Command::new("git")
                .args(["-C", &proj.path, "status", "--short"])
                .output()
            {
                for line in String::from_utf8_lossy(&out.stdout).lines().take(20) {
                    let t = line.trim();
                    if !t.is_empty() {
                        git_changes.push(t.to_string());
                    }
                }
            }
        }

        let mut recent_files = Vec::new();
        for entry in WalkDir::new(root)
            .follow_links(false)
            .max_depth(5)
            .into_iter()
            .filter_entry(|e| {
                let n = e.file_name().to_string_lossy();
                !matches!(n.as_ref(), "target" | "node_modules" | ".git" | "build" | "dist")
            })
            .flatten()
        {
            if entry.file_type().is_file() {
                if let Ok(meta) = entry.metadata() {
                    if let Ok(mtime) = meta.modified() {
                        if mtime >= day_ago {
                            if let Ok(rel) = entry.path().strip_prefix(root) {
                                recent_files.push(rel.to_string_lossy().replace('\\', "/"));
                                if recent_files.len() >= 15 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        recent_files.sort();
        let latest_backups = find_project_backups(&proj.name, root, &cfg.backup_dir);

        if !git_changes.is_empty() || !recent_files.is_empty() {
            activities.push(ProjectActivity {
                project_name: proj.name,
                path: proj.path,
                git_changes,
                recent_files,
                active_dev_tools: active_dev_tools.clone(),
                latest_backups,
            });
        }
    }

    Ok(activities)
}

pub fn format_activity_summary(a: &ProjectActivity) -> String {
    let mut parts = vec![format!(
        "{} recent file(s), {} git change(s)",
        a.recent_files.len(),
        a.git_changes.len()
    )];
    if !a.active_dev_tools.is_empty() {
        parts.push(format!("tools: {}", a.active_dev_tools.join(", ")));
    }
    if let Some(first_bk) = a.latest_backups.first() {
        let name = Path::new(first_bk)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(first_bk);
        parts.push(format!("backup: {}", name));
    }
    parts.join(" | ")
}

/// Records automatic Work Sessions for active registered projects while deduplicating
/// unchanged consecutive snapshots so periodic daemon ticks don't spam SQLite.
pub fn record_auto_work_sessions(cfg: &EvaConfig, store: &BrainStore) -> Result<usize> {
    let activities = scan_project_activity(cfg, store)?;
    if activities.is_empty() {
        return Ok(0);
    }
    let existing = store.list_work_sessions(30)?;
    let mut saved = 0usize;

    for a in activities.iter().take(5) {
        let summary = format_activity_summary(a);
        let duplicate = existing
            .iter()
            .find(|s| s.project_name.as_deref() == Some(a.project_name.as_str()))
            .map(|prev| {
                if let Some(ref raw) = prev.snapshot_json {
                    if let Ok(prev_act) = serde_json::from_str::<ProjectActivity>(raw) {
                        return prev_act.recent_files == a.recent_files
                            && prev_act.git_changes == a.git_changes
                            && prev_act.latest_backups == a.latest_backups;
                    }
                }
                prev.summary == summary
            })
            .unwrap_or(false);
        if duplicate {
            continue;
        }
        let snap = serde_json::to_string(a)?;
        store.save_work_session(Some(&a.project_name), &summary, Some(&snap))?;
        saved += 1;
    }

    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_diff_detects_new_startup_updaters_removals_and_storage_drop() {
        let prev = WatchdogSnapshot {
            captured_at: "t1".into(),
            c_free_gb: 10.0,
            startup_entries: ["HKCU :: OneDrive".to_string(), "HKCU :: OldApp".to_string()]
                .into_iter()
                .collect(),
            scheduled_tasks: ["\\OldTask".to_string()].into_iter().collect(),
            running_services: ["MySQL80".to_string()].into_iter().collect(),
            active_updaters: BTreeSet::new(),
        };
        let curr = WatchdogSnapshot {
            captured_at: "t2".into(),
            c_free_gb: 9.1,
            startup_entries: ["HKCU :: OneDrive".to_string(), "HKCU :: ChromeUpdater".to_string()]
                .into_iter()
                .collect(),
            scheduled_tasks: ["\\GoogleUpdateTask".to_string()].into_iter().collect(),
            running_services: BTreeSet::new(),
            active_updaters: ["svc:wuauserv".to_string()].into_iter().collect(),
        };
        let diff = diff_snapshots(&prev, &curr);
        assert!(diff.has_changes());
        assert_eq!(diff.added_startup, vec!["HKCU :: ChromeUpdater"]);
        assert_eq!(diff.removed_startup, vec!["HKCU :: OldApp"]);
        assert_eq!(diff.added_tasks, vec!["\\GoogleUpdateTask"]);
        assert_eq!(diff.removed_tasks, vec!["\\OldTask"]);
        assert_eq!(diff.stopped_services, vec!["MySQL80"]);
        assert_eq!(diff.added_updaters, vec!["svc:wuauserv"]);
        assert!((diff.c_free_delta_gb - (-0.9)).abs() < 0.01);
    }

    #[test]
    fn xml_escape_and_updater_detection_work() {
        let found = detect_updaters_from_names([
            "explorer.exe",
            "wuauserv",
            "GoogleUpdate.exe",
            "edgeupdate",
            "notepad.exe",
        ]);
        assert!(found.contains("wuauserv"));
        assert!(found.contains("GoogleUpdate.exe"));
        assert!(found.contains("edgeupdate"));
        assert!(!found.contains("explorer.exe"));
        assert_eq!(escape_toast_xml("C:<a&b>\"'"), "C:&lt;a&amp;b&gt;&quot;&apos;");
    }

    #[test]
    fn auto_work_session_deduplicates_unchanged_activity() {
        let dir = std::env::temp_dir().join(format!("eva_ws_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let proj_dir = dir.join("DemoProj");
        let bk_dir = dir.join("Backups");
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::create_dir_all(&bk_dir).unwrap();
        std::fs::write(proj_dir.join("main.rs"), "fn main() {}").unwrap();
        std::fs::write(bk_dir.join("DemoProj_Backup_1.zip"), "zip").unwrap();

        let mut cfg = EvaConfig::default();
        cfg.backup_dir = bk_dir;
        let store = BrainStore::open_in_memory().unwrap();
        store
            .upsert_project("DemoProj", &proj_dir.to_string_lossy(), Some("Rust"), None, None, None)
            .unwrap();

        let first = record_auto_work_sessions(&cfg, &store).unwrap();
        let second = record_auto_work_sessions(&cfg, &store).unwrap();
        assert_eq!(first, 1);
        assert_eq!(second, 0);

        let latest = store.latest_work_session().unwrap().unwrap();
        assert!(latest.summary.contains("DemoProj_Backup_1.zip"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
