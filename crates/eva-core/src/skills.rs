use crate::authority::{self, ConfirmFn};
use crate::config::EvaConfig;
use crate::guardian;
use crate::memory::{BrainStore, ProtectedApp, SkillRecord, SkillStepRecord};
use crate::quarantine;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
    pub trigger_phrase: String,
    pub version: i64,
    /// discovered | proposed | tested | approved | active | needs_review
    pub status: String,
    pub permissions: Value,
    pub steps: Vec<SkillStepDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillStepDef {
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
    #[serde(default = "default_condition")]
    pub condition: String,
    #[serde(default = "default_on_failure")]
    pub on_failure: String,
}

fn default_condition() -> String {
    "always".to_string()
}

fn default_on_failure() -> String {
    "stop".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct StepExecutionResult {
    pub step_order: usize,
    pub tool: String,
    pub status: String,
    pub output_preview: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillRunReport {
    pub skill_id: String,
    pub skill_name: String,
    pub status_before: String,
    pub status_after: String,
    pub succeeded: bool,
    pub steps: Vec<StepExecutionResult>,
}

pub fn ensure_default_skills(cfg: &EvaConfig, store: &BrainStore) -> Result<()> {
    sync_disk_skills_to_db(cfg, store)?;

    if store.get_skill("system_health_check")?.is_none() {
        let health = SkillDefinition {
            id: "system_health_check".to_string(),
            name: "System & C: Health Check".to_string(),
            description: "Inspect drive free space, temp bloat, and top RAM consumers.".to_string(),
            trigger_phrase: "check system health".to_string(),
            version: 1,
            status: "approved".to_string(),
            permissions: json!({"level": 0, "read_only": true}),
            steps: vec![
                SkillStepDef {
                    tool: "get_disk_usage".to_string(),
                    arguments: json!({"drive": "all"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "scan_storage".to_string(),
                    arguments: json!({"mode": "temp"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_running_processes".to_string(),
                    arguments: json!({"sort_by": "memory", "limit": 8}),
                    condition: "always".to_string(),
                    on_failure: "stop".to_string(),
                },
            ],
        };
        save_skill(cfg, store, &health)?;
    }

    if store.get_skill("dev_environment_check")?.is_none() {
        let dev = SkillDefinition {
            id: "dev_environment_check".to_string(),
            name: "Dev Environment Check".to_string(),
            description: "Check MySQL service, active memory usage, and D: drive workspace space."
                .to_string(),
            trigger_phrase: "check my dev environment".to_string(),
            version: 1,
            status: "approved".to_string(),
            permissions: json!({"level": 1, "read_only": true}),
            steps: vec![
                SkillStepDef {
                    tool: "check_service".to_string(),
                    arguments: json!({"service_name": "MySQL"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_running_processes".to_string(),
                    arguments: json!({"sort_by": "memory", "limit": 6}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_disk_usage".to_string(),
                    arguments: json!({"drive": "D:"}),
                    condition: "always".to_string(),
                    on_failure: "stop".to_string(),
                },
            ],
        };
        save_skill(cfg, store, &dev)?;
    }

    if store.get_skill("prepare_java_dev")?.is_none() {
        let java_dev = SkillDefinition {
            id: "prepare_java_dev".to_string(),
            name: "Prepare Java Dev Mode".to_string(),
            description: "Check MySQL, optionally start MySQL80 (confirmed), launch IntelliJ IDEA (if registered), and verify D: space.".to_string(),
            trigger_phrase: "prepare my dev environment".to_string(),
            version: 1,
            status: "proposed".to_string(),
            permissions: json!({"level": 2, "requires_confirmation": true}),
            steps: vec![
                SkillStepDef {
                    tool: "check_service".to_string(),
                    arguments: json!({"service_name": "MySQL"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "start_service".to_string(),
                    arguments: json!({"service_name": "MySQL80"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "launch_application".to_string(),
                    arguments: json!({"app": "intellij"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_disk_usage".to_string(),
                    arguments: json!({"drive": "D:"}),
                    condition: "always".to_string(),
                    on_failure: "stop".to_string(),
                },
            ],
        };
        save_skill(cfg, store, &java_dev)?;
    }

    if store.get_skill("quiet_mode")?.is_none() {
        let quiet = SkillDefinition {
            id: "quiet_mode".to_string(),
            name: "Quiet Work Mode Check".to_string(),
            description: "Inspect Windows Update activity, top RAM consumers, and C: space without disabling security protections.".to_string(),
            trigger_phrase: "enter quiet mode".to_string(),
            version: 1,
            status: "approved".to_string(),
            permissions: json!({"level": 1, "read_only": true}),
            steps: vec![
                SkillStepDef {
                    tool: "check_service".to_string(),
                    arguments: json!({"service_name": "wuauserv"}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_running_processes".to_string(),
                    arguments: json!({"sort_by": "memory", "limit": 8}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_disk_usage".to_string(),
                    arguments: json!({"drive": "C:"}),
                    condition: "always".to_string(),
                    on_failure: "stop".to_string(),
                },
            ],
        };
        save_skill(cfg, store, &quiet)?;
    }

    if store.get_skill("media_mode")?.is_none() {
        let media = SkillDefinition {
            id: "media_mode".to_string(),
            name: "Media Mode Check".to_string(),
            description: "Check top CPU and RAM background apps plus C:/D: headroom before media editing or playback.".to_string(),
            trigger_phrase: "enter media mode".to_string(),
            version: 1,
            status: "approved".to_string(),
            permissions: json!({"level": 1, "read_only": true}),
            steps: vec![
                SkillStepDef {
                    tool: "get_running_processes".to_string(),
                    arguments: json!({"sort_by": "cpu", "limit": 8}),
                    condition: "always".to_string(),
                    on_failure: "continue".to_string(),
                },
                SkillStepDef {
                    tool: "get_disk_usage".to_string(),
                    arguments: json!({"drive": "all"}),
                    condition: "always".to_string(),
                    on_failure: "stop".to_string(),
                },
            ],
        };
        save_skill(cfg, store, &media)?;
    }

    Ok(())
}

pub fn save_skill(cfg: &EvaConfig, store: &BrainStore, def: &SkillDefinition) -> Result<()> {
    if def.id.trim().is_empty()
        || !def
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        bail!(
            "Invalid skill id '{}'; use ASCII letters, digits, '_' or '-'.",
            def.id
        );
    }

    std::fs::create_dir_all(&cfg.skills_dir)?;
    let path = cfg.skills_dir.join(format!("{}.json", def.id));
    std::fs::write(&path, serde_json::to_string_pretty(def)?)?;

    let records: Vec<SkillStepRecord> = def
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| SkillStepRecord {
            step_order: (i + 1) as i64,
            tool_name: s.tool.clone(),
            arguments_json: serde_json::to_string(&s.arguments).unwrap_or_else(|_| "{}".into()),
            condition_expr: s.condition.clone(),
            on_failure: s.on_failure.clone(),
        })
        .collect();

    store.upsert_skill(
        &def.id,
        &def.name,
        &def.description,
        &def.trigger_phrase,
        def.version,
        &def.status,
        &serde_json::to_string(&def.permissions).unwrap_or_else(|_| "{}".into()),
        &records,
    )?;
    Ok(())
}

pub fn sync_disk_skills_to_db(cfg: &EvaConfig, store: &BrainStore) -> Result<usize> {
    if !cfg.skills_dir.exists() {
        return Ok(0);
    }
    let mut count = 0usize;
    for entry in std::fs::read_dir(&cfg.skills_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let raw = std::fs::read_to_string(&path)?;
            if let Ok(def) = serde_json::from_str::<SkillDefinition>(&raw) {
                let records: Vec<SkillStepRecord> = def
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(i, s)| SkillStepRecord {
                        step_order: (i + 1) as i64,
                        tool_name: s.tool.clone(),
                        arguments_json: serde_json::to_string(&s.arguments)
                            .unwrap_or_else(|_| "{}".into()),
                        condition_expr: s.condition.clone(),
                        on_failure: s.on_failure.clone(),
                    })
                    .collect();
                store.upsert_skill(
                    &def.id,
                    &def.name,
                    &def.description,
                    &def.trigger_phrase,
                    def.version,
                    &def.status,
                    &serde_json::to_string(&def.permissions).unwrap_or_else(|_| "{}".into()),
                    &records,
                )?;
                count += 1;
            }
        }
    }
    Ok(count)
}

pub fn set_skill_status(cfg: &EvaConfig, store: &BrainStore, id: &str, status: &str) -> Result<bool> {
    let allowed = [
        "discovered",
        "proposed",
        "tested",
        "approved",
        "active",
        "needs_review",
    ];
    if !allowed.contains(&status) {
        bail!("Unsupported skill status '{}'.", status);
    }
    let ok = store.update_skill_status(id, status)?;
    if ok {
        let path = cfg.skills_dir.join(format!("{}.json", id));
        if path.exists() {
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(mut def) = serde_json::from_str::<SkillDefinition>(&raw) {
                    def.status = status.to_string();
                    let _ = std::fs::write(&path, serde_json::to_string_pretty(&def)?);
                }
            }
        }
    }
    Ok(ok)
}

pub fn execute_skill(
    cfg: &EvaConfig,
    store: &BrainStore,
    id: &str,
    allow_test_mode: bool,
    protected: &[ProtectedApp],
    confirm: ConfirmFn<'_>,
) -> Result<SkillRunReport> {
    let (rec, steps): (SkillRecord, Vec<SkillStepRecord>) = store
        .get_skill(id)?
        .ok_or_else(|| anyhow::anyhow!("Skill '{}' not found.", id))?;

    let runnable = matches!(rec.status.as_str(), "approved" | "active")
        || (allow_test_mode && matches!(rec.status.as_str(), "proposed" | "tested" | "discovered"));
    if !runnable {
        bail!(
            "Skill '{}' has status '{}' and requires approval first (`eva skill approve {}`).",
            rec.id,
            rec.status,
            rec.id
        );
    }

    let mut results = Vec::new();
    let mut prev_ok = true;
    let mut all_ok = true;

    for step in &steps {
        if step.condition_expr == "if_previous_ok" && !prev_ok {
            results.push(StepExecutionResult {
                step_order: step.step_order as usize,
                tool: step.tool_name.clone(),
                status: "SKIPPED".to_string(),
                output_preview: "Skipped because previous step did not succeed.".to_string(),
            });
            continue;
        }

        let args: Value =
            serde_json::from_str(&step.arguments_json).unwrap_or_else(|_| json!({}));
        let (step_ok, status, output) =
            run_skill_step(cfg, &step.tool_name, &args, store, protected, confirm);
        prev_ok = step_ok;
        if !step_ok {
            all_ok = false;
        }

        let preview: String = output.chars().take(320).collect();
        let _ = store.log_audit(
            &format!("skill:{}", rec.id),
            &step.tool_name,
            &step.arguments_json,
            &status,
            &preview,
            0,
        );

        results.push(StepExecutionResult {
            step_order: step.step_order as usize,
            tool: step.tool_name.clone(),
            status,
            output_preview: preview,
        });

        if !step_ok && step.on_failure == "stop" {
            break;
        }
    }

    let status_after = if !all_ok {
        let _ = set_skill_status(cfg, store, &rec.id, "needs_review");
        "needs_review".to_string()
    } else if allow_test_mode && rec.status == "proposed" {
        let _ = set_skill_status(cfg, store, &rec.id, "tested");
        "tested".to_string()
    } else {
        rec.status.clone()
    };

    Ok(SkillRunReport {
        skill_id: rec.id,
        skill_name: rec.name,
        status_before: rec.status,
        status_after,
        succeeded: all_ok,
        steps: results,
    })
}

fn run_skill_step(
    cfg: &EvaConfig,
    tool_name: &str,
    args: &Value,
    store: &BrainStore,
    protected: &[ProtectedApp],
    confirm: ConfirmFn<'_>,
) -> (bool, String, String) {
    match tool_name {
        "get_disk_usage" => {
            let disks = guardian::get_disk_usage(args["drive"].as_str());
            (true, "ALLOWED_READ_ONLY".into(), json!(disks).to_string())
        }
        "get_running_processes" => {
            let sort = args["sort_by"].as_str().unwrap_or("memory");
            let limit = (args["limit"].as_u64().unwrap_or(8) as usize).clamp(1, 10);
            let (tot, used, avail, procs) = guardian::get_running_processes(sort, limit, protected);
            (
                true,
                "ALLOWED_READ_ONLY".into(),
                json!({"total_ram_gb": tot, "used_ram_gb": used, "available_ram_gb": avail, "processes": procs}).to_string(),
            )
        }
        "scan_storage" => {
            let mode = args["mode"].as_str().unwrap_or("temp");
            let path_opt = args["path"].as_str().map(str::trim).filter(|s| !s.is_empty());
            if mode == "duplicates" {
                match path_opt {
                    Some(p) => match guardian::find_duplicates(Path::new(p), 25_000) {
                        Ok(mut r) => {
                            r.groups.truncate(5);
                            (true, "ALLOWED_READ_ONLY".into(), json!(r).to_string())
                        }
                        Err(e) => (false, "ERROR".into(), e.to_string()),
                    },
                    None => (false, "ERROR".into(), "Missing path for duplicate scan".into()),
                }
            } else {
                match guardian::scan_temp_storage(path_opt.map(Path::new), 25_000) {
                    Ok(mut r) => {
                        r.largest_files.truncate(5);
                        (true, "ALLOWED_READ_ONLY".into(), json!(r).to_string())
                    }
                    Err(e) => (false, "ERROR".into(), e.to_string()),
                }
            }
        }
        "check_service" => {
            let svc = args["service_name"].as_str().unwrap_or("");
            match guardian::check_service(svc) {
                Ok(r) => (true, "ALLOWED_READ_ONLY".into(), json!(r).to_string()),
                Err(e) => (false, "BLOCKED_POLICY".into(), e.to_string()),
            }
        }
        "recall_memory" => {
            let q = args["query"].as_str().unwrap_or("");
            let mems = store.search_memories(q, 5).unwrap_or_default();
            (true, "ALLOWED_READ_ONLY".into(), json!(mems).to_string())
        }
        "launch_application" => {
            let app = args["app"].as_str().or_else(|| args["app_name"].as_str()).unwrap_or("");
            let proj = args["project_path"].as_str().map(Path::new);
            match authority::launch_application(store, app, proj, confirm) {
                Ok(out) => (out.allowed, out.policy_decision, out.message),
                Err(e) => (false, "ERROR".into(), e.to_string()),
            }
        }
        "close_application" => {
            let app = args["app"].as_str().or_else(|| args["app_name"].as_str()).unwrap_or("");
            match authority::close_application(store, app, confirm) {
                Ok(out) => (out.allowed, out.policy_decision, out.message),
                Err(e) => (false, "ERROR".into(), e.to_string()),
            }
        }
        "start_service" | "stop_service" => {
            let op = if tool_name == "start_service" { "start" } else { "stop" };
            let svc = args["service_name"].as_str().unwrap_or("");
            match authority::control_service(store, svc, op, confirm) {
                Ok(out) => (out.allowed, out.policy_decision, out.message),
                Err(e) => (false, "ERROR".into(), e.to_string()),
            }
        }
        "quarantine_files" => {
            let paths: Vec<PathBuf> = args["paths"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .map(PathBuf::from)
                        .collect()
                })
                .unwrap_or_default();
            let reason = args["reason"].as_str().unwrap_or("skill quarantine");
            match quarantine::quarantine_files(cfg, store, &paths, reason, confirm) {
                Ok(r) => (true, "ALLOWED_CONFIRMED_ACTION".into(), json!(r).to_string()),
                Err(e) => (false, "BLOCKED_OR_CANCELLED".into(), e.to_string()),
            }
        }
        other => (
            false,
            "BLOCKED_NOT_ALLOWLISTED".into(),
            format!("Tool '{}' is not allowlisted.", other),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_skills_sync_and_fail_safely_for_mutating_steps() {
        let dir = std::env::temp_dir().join(format!("eva_skill_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = EvaConfig::default();
        cfg.skills_dir = dir.join("Skills");

        let store = BrainStore::open_in_memory().unwrap();
        ensure_default_skills(&cfg, &store).unwrap();
        let list = store.list_skills().unwrap();
        assert_eq!(list.len(), 5);

        let proposed = SkillDefinition {
            id: "launch_test".to_string(),
            name: "Launch Test".to_string(),
            description: "Tests gating of Phase 2 launch action".to_string(),
            trigger_phrase: "launch test".to_string(),
            version: 1,
            status: "proposed".to_string(),
            permissions: json!({"level": 2}),
            steps: vec![SkillStepDef {
                tool: "launch_application".to_string(),
                arguments: json!({"app": "IntelliJ IDEA"}),
                condition: "always".to_string(),
                on_failure: "stop".to_string(),
            }],
        };
        save_skill(&cfg, &store, &proposed).unwrap();

        // Running unapproved skill without allow_test_mode must fail
        assert!(execute_skill(&cfg, &store, "launch_test", false, &[], &authority::deny_all).is_err());

        // Running in test mode with deny_all blocks cleanly and transitions to needs_review
        let report = execute_skill(&cfg, &store, "launch_test", true, &[], &authority::deny_all).unwrap();
        assert!(!report.succeeded);
        assert_eq!(report.status_after, "needs_review");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
