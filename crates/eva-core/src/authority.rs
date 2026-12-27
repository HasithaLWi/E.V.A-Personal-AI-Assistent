use crate::guardian;
use crate::memory::{is_protected_match, AllowedApp, BrainStore};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use sysinfo::{ProcessesToUpdate, System};

/// Permission Levels matching E.V.A.'s Authority Controller design (Levels 0-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionLevel {
    L0Monitor = 0,
    L1Read = 1,
    L2AppAndFileOrganize = 2,
    L3InstallOrUpdate = 3,
    L4DeleteOrQuarantine = 4,
    L5SystemServiceOrSetting = 5,
    L6SecurityCritical = 6,
}

/// Proposal shown to the deterministic Rust confirmation callback before executing Level 2+ actions.
#[derive(Debug, Clone, Serialize)]
pub struct ActionProposal {
    pub level: PermissionLevel,
    pub action: String,
    pub target: String,
    pub details: String,
}

/// Result of attempting a controlled OS action through the Authority Controller.
#[derive(Debug, Clone, Serialize)]
pub struct ActionOutcome {
    pub allowed: bool,
    pub policy_decision: String,
    pub message: String,
}

/// Shell interpreters and high-risk system binaries that can never be launched via E.V.A.
const FORBIDDEN_EXECUTABLES: &[&str] = &[
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "pwsh.exe",
    "wscript",
    "wscript.exe",
    "cscript",
    "cscript.exe",
    "mshta",
    "mshta.exe",
    "regedit",
    "regedit.exe",
    "bash",
    "bash.exe",
    "wsl",
    "wsl.exe",
    "format",
    "format.com",
    "diskpart",
    "diskpart.exe",
];

/// Critical Windows processes that cannot be closed even if not explicitly listed in `protected_apps`.
const HARD_PROTECTED_PROCESSES: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "svchost.exe",
    "winlogon.exe",
    "wininit.exe",
    "services.exe",
    "smss.exe",
    "csrss.exe",
    "lsass.exe",
    "system",
    "registry",
    "msmpeng.exe",
    "securityhealthservice.exe",
    "memory compression",
];

/// Security/OS Windows services that E.V.A. refuses to start/stop/allowlist.
const HARD_PROTECTED_SERVICES: &[&str] = &[
    "windefend",
    "wdnissvc",
    "sense",
    "securityhealthservice",
    "mpssvc",
    "bfe",
    "rpcss",
    "dcomlaunch",
    "eventlog",
    "samss",
    "wuauserv",
    "trustedinstaller",
    "cryptsvc",
    "winmgmt",
];

pub type ConfirmFn<'a> = &'a dyn Fn(&ActionProposal) -> bool;

pub fn deny_all(_proposal: &ActionProposal) -> bool {
    false
}

pub fn is_forbidden_executable(exe: &str) -> bool {
    let fname = Path::new(exe)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(exe)
        .trim()
        .to_lowercase();
    FORBIDDEN_EXECUTABLES.contains(&fname.as_str())
}

pub fn is_hard_protected_service(service_name: &str) -> bool {
    let lower = service_name.trim().to_lowercase();
    let base = lower.strip_suffix(".exe").unwrap_or(&lower);
    HARD_PROTECTED_SERVICES.iter().any(|s| *s == base)
        || base.contains("defender")
        || base.contains("msmpeng")
        || base.contains("securityhealth")
}

pub fn is_hard_protected_process(proc_name: &str) -> bool {
    let lower = proc_name.trim().to_lowercase();
    HARD_PROTECTED_PROCESSES.iter().any(|s| *s == lower)
}

/// Validates and registers a launchable app in SQLite `allowed_apps`.
pub fn register_allowed_app(
    store: &BrainStore,
    alias: &str,
    executable: &str,
    description: &str,
) -> Result<()> {
    let clean_alias = alias.trim().to_lowercase();
    if clean_alias.is_empty()
        || !clean_alias
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        bail!("Invalid app alias '{}'; use ASCII letters, digits, '_' or '-'.", alias);
    }
    if is_forbidden_executable(executable) {
        bail!(
            "Refused to allowlist shell or dangerous system binary '{}'.",
            executable
        );
    }
    let exe_path = Path::new(executable);
    if exe_path.is_absolute() && !exe_path.exists() {
        bail!("Executable path does not exist: {}", executable);
    }
    store.upsert_allowed_app(&clean_alias, executable, description)?;
    Ok(())
}

/// Validates and registers a manageable non-security Windows service in SQLite `allowed_services`.
pub fn register_allowed_service(
    store: &BrainStore,
    service_name: &str,
    description: &str,
) -> Result<()> {
    let clean = service_name.trim();
    if !guardian::is_valid_service_query(clean) {
        bail!("Invalid service name '{}'.", service_name);
    }
    if is_hard_protected_service(clean) {
        bail!(
            "Refused to allowlist security/core Windows service '{}'.",
            clean
        );
    }
    store.upsert_allowed_service(clean, description)?;
    Ok(())
}

fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let mut dp: Vec<usize> = (0..=bv.len()).collect();
    for (i, ca) in av.iter().enumerate() {
        let mut prev = dp[0];
        dp[0] = i + 1;
        for (j, cb) in bv.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let old = dp[j + 1];
            dp[j + 1] = (dp[j + 1] + 1).min(dp[j] + 1).min(prev + cost);
            prev = old;
        }
    }
    dp[bv.len()]
}

pub fn resolve_allowed_app(store: &BrainStore, query: &str) -> Result<Option<AllowedApp>> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(None);
    }
    let needle_norm: String = needle
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();

    let apps = store.list_allowed_apps()?;
    let found = apps.into_iter().find(|app| {
        let alias = app.alias.to_lowercase();
        let desc = app.description.to_lowercase();
        let exe_fname = Path::new(&app.executable)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&app.executable)
            .to_lowercase();
        let exe_stem = Path::new(&app.executable)
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        let alias_norm: String = alias.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let desc_norm: String = desc.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let desc_words_match = desc
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| !w.is_empty() && w == needle);

        alias == needle
            || alias_norm == needle_norm
            || desc == needle
            || desc_norm == needle_norm
            || desc_words_match
            || exe_fname == needle
            || exe_stem == needle
    });
    Ok(found)
}

pub fn suggest_allowed_app(store: &BrainStore, query: &str) -> Result<Option<AllowedApp>> {
    let needle = query.trim().to_lowercase();
    if needle.len() < 2 {
        return Ok(None);
    }
    let apps = store.list_allowed_apps()?;
    let mut best: Option<(usize, AllowedApp)> = None;
    for app in apps {
        let alias = app.alias.to_lowercase();
        let dist = levenshtein(&needle, &alias);
        let word_dist = app
            .description
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(|w| levenshtein(&needle, w))
            .min()
            .unwrap_or(dist);
        let min_d = dist.min(word_dist);
        let prefix_hit = alias.starts_with(&needle) && alias.len().saturating_sub(needle.len()) <= 3;
        if min_d <= 2 || prefix_hit {
            let score = if prefix_hit { 0 } else { min_d };
            if best.as_ref().map_or(true, |(b, _)| score < *b) {
                best = Some((score, app));
            }
        }
    }
    Ok(best.map(|(_, a)| a))
}

pub fn launch_application(
    store: &BrainStore,
    app_query: &str,
    project_path: Option<&Path>,
    confirm: ConfirmFn<'_>,
) -> Result<ActionOutcome> {
    if store.is_global_stop_active()? {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_GLOBAL_STOP".into(),
            message: "Global Stop is active. Run `eva resume` before executing OS actions.".into(),
        });
    }

    if is_forbidden_executable(app_query) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_POLICY".into(),
            message: format!("Refused to launch shell or dangerous binary '{}'.", app_query),
        });
    }

    let Some(app) = resolve_allowed_app(store, app_query)? else {
        let hint = match suggest_allowed_app(store, app_query)? {
            Some(s) => format!(
                " Did you mean '{}' ({})?",
                s.alias, s.description
            ),
            None => String::new(),
        };
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_NOT_ALLOWLISTED".into(),
            message: format!(
                "Application '{}' is not in allowed_apps.{} Register apps with `eva app add <alias> <exe_path> \"<name>\"`.",
                app_query, hint
            ),
        });
    };

    if is_forbidden_executable(&app.executable) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_POLICY".into(),
            message: format!("Executable '{}' is forbidden by policy.", app.executable),
        });
    }

    let mut details = format!("Executable: {}", app.executable);
    if let Some(p) = project_path {
        if !p.exists() {
            return Ok(ActionOutcome {
                allowed: false,
                policy_decision: "REJECTED_BAD_ARGS".into(),
                message: format!("Project path does not exist: {}", p.display()),
            });
        }
        details.push_str(&format!(", Project: {}", p.display()));
    }

    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "launch_application".into(),
        target: app.description.clone(),
        details,
    };

    if !confirm(&proposal) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "DENIED_BY_USER".into(),
            message: format!("Cancelled launching '{}'.", app.description),
        });
    }

    let mut cmd = Command::new(&app.executable);
    if let Some(p) = project_path {
        cmd.arg(p);
    }

    match cmd.spawn() {
        Ok(child) => Ok(ActionOutcome {
            allowed: true,
            policy_decision: "ALLOWED_CONFIRMED_ACTION".into(),
            message: format!("Launched {} (PID {}).", app.description, child.id()),
        }),
        Err(e) => Ok(ActionOutcome {
            allowed: false,
            policy_decision: "ERROR".into(),
            message: format!("Failed to launch '{}': {}", app.executable, e),
        }),
    }
}

pub fn close_application(
    store: &BrainStore,
    app_query: &str,
    confirm: ConfirmFn<'_>,
) -> Result<ActionOutcome> {
    if store.is_global_stop_active()? {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_GLOBAL_STOP".into(),
            message: "Global Stop is active. Run `eva resume` before executing OS actions.".into(),
        });
    }

    let needle = app_query.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "REJECTED_BAD_ARGS".into(),
            message: "Application name is required.".into(),
        });
    }

    // Hard check against protected_apps and core Windows processes first
    let protected = store.list_protected_apps()?;
    if is_hard_protected_process(&needle)
        || protected
            .iter()
            .any(|p| is_protected_match(&needle, &p.name))
    {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_PROTECTED_APP".into(),
            message: format!(
                "Refused to close '{}': it is a protected application or core Windows process.",
                app_query
            ),
        });
    }

    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);

    let mut targets = Vec::new();
    let mut total_mem_bytes = 0u64;
    for proc_ in sys.processes().values() {
        let pname = proc_.name().to_string_lossy().to_string();
        if is_protected_match(&pname, &needle) {
            if is_hard_protected_process(&pname)
                || protected.iter().any(|p| is_protected_match(&pname, &p.name))
            {
                return Ok(ActionOutcome {
                    allowed: false,
                    policy_decision: "BLOCKED_PROTECTED_APP".into(),
                    message: format!("Refused to close '{}': matched protected process '{}'.", app_query, pname),
                });
            }
            total_mem_bytes = total_mem_bytes.saturating_add(proc_.memory());
            targets.push((proc_.pid(), pname));
        }
    }

    if targets.is_empty() {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "NOT_FOUND".into(),
            message: format!("No running process matched '{}'.", app_query),
        });
    }

    let mem_mb = (total_mem_bytes as f64) / (1024.0 * 1024.0);
    let sample_name = targets[0].1.clone();
    let proposal = ActionProposal {
        level: PermissionLevel::L2AppAndFileOrganize,
        action: "close_application".into(),
        target: sample_name.clone(),
        details: format!("Close {} process instance(s) (~{:.1} MB RAM)", targets.len(), mem_mb),
    };

    if !confirm(&proposal) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "DENIED_BY_USER".into(),
            message: format!("Cancelled closing '{}'.", sample_name),
        });
    }

    let mut closed = 0usize;
    for (pid, _) in &targets {
        if let Some(proc_) = sys.process(*pid) {
            if proc_.kill() {
                closed += 1;
            }
        }
    }

    Ok(ActionOutcome {
        allowed: true,
        policy_decision: "ALLOWED_CONFIRMED_ACTION".into(),
        message: format!(
            "Requested termination of {}/{} instance(s) of '{}' (~{:.1} MB RAM).",
            closed,
            targets.len(),
            sample_name,
            mem_mb
        ),
    })
}

pub fn control_service(
    store: &BrainStore,
    service_name: &str,
    operation: &str,
    confirm: ConfirmFn<'_>,
) -> Result<ActionOutcome> {
    if store.is_global_stop_active()? {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_GLOBAL_STOP".into(),
            message: "Global Stop is active. Run `eva resume` before executing OS actions.".into(),
        });
    }

    let clean = service_name.trim();
    if !guardian::is_valid_service_query(clean) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_POLICY".into(),
            message: format!("Invalid service name '{}'.", service_name),
        });
    }

    let op = operation.trim().to_lowercase();
    if op != "start" && op != "stop" {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "REJECTED_BAD_ARGS".into(),
            message: "Service operation must be 'start' or 'stop'.".into(),
        });
    }

    if is_hard_protected_service(clean) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_PROTECTED_SERVICE".into(),
            message: format!(
                "Refused to {} security/core Windows service '{}'.",
                op, clean
            ),
        });
    }

    let allowed_svcs = store.list_allowed_services()?;
    let matched_svc = allowed_svcs
        .iter()
        .find(|s| s.service_name.eq_ignore_ascii_case(clean));
    let Some(allowed_svc) = matched_svc else {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "BLOCKED_NOT_ALLOWLISTED".into(),
            message: format!(
                "Service '{}' is not in allowed_services. Add it with `eva service allow {} \"<desc>\"`.",
                clean, clean
            ),
        });
    };

    let proposal = ActionProposal {
        level: PermissionLevel::L5SystemServiceOrSetting,
        action: format!("{}_service", op),
        target: allowed_svc.service_name.clone(),
        details: format!("Run `sc.exe {} {}` ({})", op, allowed_svc.service_name, allowed_svc.description),
    };

    if !confirm(&proposal) {
        return Ok(ActionOutcome {
            allowed: false,
            policy_decision: "DENIED_BY_USER".into(),
            message: format!("Cancelled {} on service '{}'.", op, allowed_svc.service_name),
        });
    }

    let output = Command::new("sc.exe")
        .args([op.as_str(), allowed_svc.service_name.as_str()])
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let ok = output.status.success();

    let after = guardian::check_service(&allowed_svc.service_name)
        .ok()
        .and_then(|r| r.matches.into_iter().next())
        .map(|m| m.state)
        .unwrap_or_else(|| "UNKNOWN".to_string());

    Ok(ActionOutcome {
        allowed: ok,
        policy_decision: if ok {
            "ALLOWED_CONFIRMED_ACTION".into()
        } else {
            "ERROR".into()
        },
        message: if ok {
            format!(
                "Service '{}' {} succeeded (current state: {}).",
                allowed_svc.service_name, op, after
            )
        } else {
            format!(
                "Service '{}' {} failed (note: Windows services often require Administrator rights). {} {}",
                allowed_svc.service_name, op, stdout, stderr
            )
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow_all(_proposal: &ActionProposal) -> bool {
        true
    }

    #[test]
    fn blocks_shells_protected_apps_and_security_services() {
        let store = BrainStore::open_in_memory().unwrap();
        store.add_protected_app("intellij_idea", "IDE").unwrap();

        assert!(register_allowed_app(&store, "ps", "powershell.exe", "bad").is_err());
        assert!(register_allowed_service(&store, "WinDefend", "bad").is_err());

        let r1 = launch_application(&store, "powershell.exe", None, &allow_all).unwrap();
        assert_eq!(r1.policy_decision, "BLOCKED_POLICY");

        let r2 = close_application(&store, "idea64.exe", &allow_all).unwrap();
        assert_eq!(r2.policy_decision, "BLOCKED_PROTECTED_APP");

        let r3 = control_service(&store, "WinDefend", "stop", &allow_all).unwrap();
        assert_eq!(r3.policy_decision, "BLOCKED_PROTECTED_SERVICE");

        let r4 = control_service(&store, "wuauserv", "stop", &allow_all).unwrap();
        assert_eq!(r4.policy_decision, "BLOCKED_PROTECTED_SERVICE");

        let r5 = control_service(&store, "MsMpEng.exe", "stop", &allow_all).unwrap();
        assert_eq!(r5.policy_decision, "BLOCKED_PROTECTED_SERVICE");
    }

    #[test]
    fn global_stop_and_denial_block_actions() {
        let store = BrainStore::open_in_memory().unwrap();
        store.set_global_stop(true).unwrap();

        let r = launch_application(&store, "mspaint", None, &allow_all).unwrap();
        assert_eq!(r.policy_decision, "BLOCKED_GLOBAL_STOP");

        store.set_global_stop(false).unwrap();
        let r2 = launch_application(&store, "paint", None, &deny_all).unwrap();
        assert_eq!(r2.policy_decision, "DENIED_BY_USER");

        // Typo "pain" must NOT silently match "Microsoft Paint", but should suggest "paint"
        let r_typo = launch_application(&store, "pain", None, &allow_all).unwrap();
        assert_eq!(r_typo.policy_decision, "BLOCKED_NOT_ALLOWLISTED");
        assert!(r_typo.message.contains("paint"));
    }
}
