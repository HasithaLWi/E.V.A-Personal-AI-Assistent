use anyhow::Result;
use clap::{Parser, Subcommand};
use eva_core::agent::{AgentTurnOutput, EvaAgent};
use eva_core::authority::{self, ActionProposal};
use eva_core::config::EvaConfig;
use eva_core::guardian;
use eva_core::learning;
use eva_core::llm::LlmClient;
use eva_core::memory::{BrainStore, RetentionPolicy};
use eva_core::quarantine;
use eva_core::skills;
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "eva",
    version,
    about = "E.V.A. — Evolving Virtual Assistant (local-first Windows guardian)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Offline-capable read-only System, Storage, and Brain health report
    Status,

    /// Ask E.V.A. a question or run a read-only diagnostic via llama-server
    Ask {
        /// Enable Qwen3 thinking mode
        #[arg(long)]
        think: bool,
        /// Show tool trace, learned facts, compaction, and token/latency stats
        #[arg(short, long)]
        verbose: bool,
        /// Prompt text
        prompt: Vec<String>,
    },

    /// Start an interactive continuous chat with E.V.A. (auto-resumes active session)
    Chat {
        /// Start a fresh conversation instead of resuming the active one
        #[arg(long)]
        new: bool,
        /// Enable Qwen3 thinking mode
        #[arg(long)]
        think: bool,
        /// Show tool trace, learned facts, compaction, and token/latency stats
        #[arg(short, long)]
        verbose: bool,
    },

    /// Save a preference, fact, note, or protected_app into SQLite memory
    Remember {
        /// preference | fact | note | protected_app
        kind: String,
        key: String,
        value: Vec<String>,
    },

    /// Search E.V.A.'s SQLite FTS5 memory, past conversations, and world model
    Recall { query: Vec<String> },

    /// Inspect or teach E.V.A.'s Personal World Model
    World {
        #[command(subcommand)]
        action: WorldAction,
    },

    /// List, approve, or run reusable skills in D:\PersonalAI\Brain\Skills
    Skill {
        #[command(subcommand)]
        action: SkillAction,
    },

    /// Inspect or clean up SQLite brain storage (`stats`, `gc`)
    Brain {
        #[command(subcommand)]
        action: BrainAction,
    },

    /// Record explicit feedback or corrections for E.V.A.'s learning system
    Feedback {
        /// good | partial | bad
        rating: String,
        /// Optional correction rule
        #[arg(long)]
        correction: Option<String>,
        /// Original prompt or task description
        prompt: Vec<String>,
    },

    /// Register or list development projects
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },

    /// Save or inspect work sessions ("what was I doing last time?")
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },

    /// Scan temporary folders (read-only)
    Temp { path: Option<PathBuf> },

    /// Scan a folder for exact SHA-256 duplicate files (read-only)
    Dupes { path: PathBuf },

    /// Show recent tool audit log entries
    History {
        #[arg(default_value_t = 15)]
        limit: usize,
    },

    /// Activate Global Stop (blocks all Level 2+ OS actions immediately)
    Stop,

    /// Clear Global Stop so confirmed Level 2+ actions may run again
    Resume,

    /// Manage allowlisted launchable applications (`list`, `add`, `launch`, `close`)
    App {
        #[command(subcommand)]
        action: AppAction,
    },

    /// Manage allowlisted dev Windows services (`list`, `allow`, `start`, `stop`)
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },

    /// Manage reversible Quarantine storage (`list`, `add`, `restore`, `purge`)
    Quarantine {
        #[command(subcommand)]
        action: QuarantineAction,
    },

    /// Compare two backup folders safely using SHA-256
    Backup {
        #[command(subcommand)]
        action: BackupAction,
    },
}

#[derive(Subcommand)]
enum WorldAction {
    /// List verified and pending Personal World Model facts
    List {
        /// Show only user/system verified facts
        #[arg(long)]
        verified: bool,
    },
    /// Add a verified owner/computer/project/relationship fact
    Add {
        /// owner | computer | project | relationship | situation
        category: String,
        subject: String,
        predicate: String,
        value: Vec<String>,
    },
    /// Approve a pending inferred fact by ID
    Approve { id: i64 },
    /// Reject a pending inferred fact by ID
    Reject { id: i64 },
    /// Export world_model.json to D:\PersonalAI\Brain\Memory
    Export,
}

#[derive(Subcommand)]
enum SkillAction {
    /// List all skills in Brain\Skills and SQLite
    List,
    /// Approve a proposed/discovered skill by ID
    Approve { id: String },
    /// Run an approved skill (or test a proposed skill with --test)
    Run {
        id: String,
        #[arg(long)]
        test: bool,
    },
}

#[derive(Subcommand)]
enum BrainAction {
    /// Show SQLite database size and record counts
    Stats,
    /// Distill old conversations, archive raw messages, and prune stale junk
    Gc {
        /// Retention window in days for full raw messages, audits, and pending facts
        #[arg(long, default_value_t = 30)]
        days: i64,
        /// Retention window in days for short chatter messages ("hi", "ok", etc.)
        #[arg(long, default_value_t = 7)]
        chatter_days: i64,
        /// Preview what would be cleaned without modifying eva.db
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum ProjectAction {
    Add {
        name: String,
        path: PathBuf,
        #[arg(long)]
        lang: Option<String>,
        #[arg(long)]
        ide: Option<String>,
        #[arg(long)]
        deps: Option<String>,
        #[arg(long)]
        notes: Option<String>,
    },
    List,
}

#[derive(Subcommand)]
enum SessionAction {
    Save {
        #[arg(long)]
        project: Option<String>,
        summary: Vec<String>,
    },
    Last,
}

#[derive(Subcommand)]
enum AppAction {
    List,
    Add {
        alias: String,
        executable: String,
        description: Vec<String>,
    },
    Launch {
        target: String,
        #[arg(long)]
        project_path: Option<PathBuf>,
    },
    Close { target: String },
}

#[derive(Subcommand)]
enum ServiceAction {
    List,
    Allow {
        name: String,
        description: Vec<String>,
    },
    Start { name: String },
    Stop { name: String },
}

#[derive(Subcommand)]
enum QuarantineAction {
    List,
    Add {
        #[arg(long, default_value = "manual cleanup")]
        reason: String,
        paths: Vec<PathBuf>,
    },
    Restore { batch_id: String },
    Purge {
        #[arg(long, default_value_t = 14)]
        older_than: i64,
    },
}

#[derive(Subcommand)]
enum BackupAction {
    Compare { dir_a: PathBuf, dir_b: PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = EvaConfig::default();
    cfg.ensure_dirs()?;
    let mut store = BrainStore::open(&cfg.db_path)?;
    skills::ensure_default_skills(&cfg, &store)?;

    match cli.command {
        Commands::Status => cmd_status(&cfg, &store)?,
        Commands::Ask {
            think,
            verbose,
            prompt,
        } => {
            let text = prompt.join(" ").trim().to_string();
            if text.is_empty() {
                anyhow::bail!("Provide a prompt, e.g.: eva ask \"check C drive space\"");
            }
            let agent = EvaAgent::new(&cfg, &store);
            let mut session = agent.start_session(true)?;
            let out = agent.run_session_turn(&mut session, &text, think, &prompt_user_confirm)?;
            print_agent_output(&out, verbose);
        }
        Commands::Chat {
            new,
            think,
            verbose,
        } => {
            let agent = EvaAgent::new(&cfg, &store);
            let mut session = agent.start_session(!new)?;
            println!(
                "E.V.A. continuous chat (conv #{}, brain: {}, recent turns: {}).",
                session.conversation_id,
                cfg.llm_base_url,
                session.turns.len()
            );
            if !session.summary.trim().is_empty() {
                println!("Resumed summary:\n{}", session.summary.trim());
            }
            println!("Commands: /new, /clear, /summary, /world, /approve <id>, /good, /bad <fix>, /stop, /resume, exit");

            let mut last_prompt: Option<String> = None;

            loop {
                print!("\nYou> ");
                io::stdout().flush()?;
                let mut line = String::new();
                if io::stdin().read_line(&mut line)? == 0 {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if trimmed.eq_ignore_ascii_case("exit") || trimmed.eq_ignore_ascii_case("quit") {
                    break;
                }
                if trimmed.eq_ignore_ascii_case("/new") {
                    session = agent.start_session(false)?;
                    println!("Started new conversation #{}.", session.conversation_id);
                    continue;
                }
                if trimmed.eq_ignore_ascii_case("/clear") || trimmed.eq_ignore_ascii_case("clear") {
                    session.turns.clear();
                    session.summary.clear();
                    println!("Cleared active RAM window for this prompt.");
                    continue;
                }
                if trimmed.eq_ignore_ascii_case("/summary") {
                    if session.summary.trim().is_empty() {
                        println!("No compacted summary yet (turns in RAM: {}).", session.turns.len());
                    } else {
                        println!("Rolling Summary (Conv #{}):\n{}", session.conversation_id, session.summary);
                    }
                    continue;
                }
                if trimmed.eq_ignore_ascii_case("/world") {
                    print_world_facts(&store, false)?;
                    continue;
                }
                if let Some(rest) = trimmed.strip_prefix("/approve ") {
                    if let Ok(id) = rest.trim().parse::<i64>() {
                        if store.set_world_fact_status(id, "verified_user")? {
                            println!("Approved world fact #{}.", id);
                        } else {
                            println!("World fact #{} not found.", id);
                        }
                    } else {
                        println!("Usage: /approve <id>");
                    }
                    continue;
                }
                if trimmed.eq_ignore_ascii_case("/good") {
                    let p = last_prompt.as_deref().unwrap_or("last interaction");
                    let (fb, tr) = learning::record_feedback_and_curate(
                        &store,
                        Some(session.conversation_id),
                        p,
                        "good",
                        None,
                    )?;
                    println!("Recorded positive feedback #{} (training_id={:?}).", fb, tr);
                    continue;
                }
                if let Some(fix) = trimmed.strip_prefix("/bad ") {
                    let p = last_prompt.as_deref().unwrap_or("last interaction");
                    let (fb, tr) = learning::record_feedback_and_curate(
                        &store,
                        Some(session.conversation_id),
                        p,
                        "bad",
                        Some(fix.trim()),
                    )?;
                    println!(
                        "Recorded correction feedback #{} (training_id={:?}).",
                        fb, tr
                    );
                    continue;
                }

                if trimmed.eq_ignore_ascii_case("/stop") {
                    store.set_global_stop(true)?;
                    println!("GLOBAL STOP activated. All Level 2+ OS actions are blocked.");
                    continue;
                }
                if trimmed.eq_ignore_ascii_case("/resume") {
                    store.set_global_stop(false)?;
                    println!("Global Stop cleared. Confirmed Level 2+ actions allowed.");
                    continue;
                }
                last_prompt = Some(trimmed.to_string());
                match agent.run_session_turn(&mut session, trimmed, think, &prompt_user_confirm) {
                    Ok(out) => print_agent_output(&out, verbose),
                    Err(e) => eprintln!("Error: {}", e),
                }
            }
        }
        Commands::Remember { kind, key, value } => {
            let val = value.join(" ");
            if kind == "protected_app" {
                store.add_protected_app(&key, &val)?;
                store.upsert_world_fact(
                    "owner",
                    &key,
                    "protected_app",
                    &val,
                    "user",
                    1.0,
                    "verified_user",
                )?;
                println!("Protected app added: {} ({})", key, val);
            } else {
                let id = store.upsert_memory(&kind, &key, &val, "user")?;
                store.upsert_world_fact(
                    "owner",
                    &kind,
                    &key,
                    &val,
                    "user",
                    1.0,
                    "verified_user",
                )?;
                println!("Saved memory #{}: [{}] {} = {}", id, kind, key, val);
            }
        }
        Commands::Recall { query } => {
            let q = query.join(" ");
            let mems = store.search_memories(&q, 10)?;
            let msgs = store.search_messages(&q, 8)?;
            let facts = store.search_world_facts(&q, 10)?;

            println!("Memories ({}):", mems.len());
            for m in mems {
                println!("  #{} [{}] {} = {}", m.id, m.kind, m.key, m.value);
            }
            println!("World Facts ({}):", facts.len());
            for f in facts {
                println!(
                    "  #{} [{}] {}.{} = {} ({})",
                    f.id, f.category, f.subject, f.predicate, f.object_value, f.approval_status
                );
            }
            println!("Past Conversation Hits ({}):", msgs.len());
            for m in msgs {
                let preview: String = m.content.chars().take(120).collect();
                println!("  [conv #{} | {}] {}", m.conversation_id, m.role, preview);
            }
        }
        Commands::World { action } => match action {
            WorldAction::List { verified } => print_world_facts(&store, verified)?,
            WorldAction::Add {
                category,
                subject,
                predicate,
                value,
            } => {
                let val = value.join(" ");
                let id = store.upsert_world_fact(
                    &category,
                    &subject,
                    &predicate,
                    &val,
                    "user",
                    1.0,
                    "verified_user",
                )?;
                println!(
                    "Saved verified world fact #{}: [{}] {}.{} = {}",
                    id, category, subject, predicate, val
                );
            }
            WorldAction::Approve { id } => {
                if store.set_world_fact_status(id, "verified_user")? {
                    println!("Approved world fact #{}.", id);
                } else {
                    println!("World fact #{} not found.", id);
                }
            }
            WorldAction::Reject { id } => {
                if store.set_world_fact_status(id, "rejected")? {
                    println!("Rejected world fact #{}.", id);
                } else {
                    println!("World fact #{} not found.", id);
                }
            }
            WorldAction::Export => {
                let path = learning::export_world_model(&cfg, &store)?;
                println!("Exported Personal World Model to {}", path.display());
            }
        },
        Commands::Skill { action } => match action {
            SkillAction::List => {
                let list = store.list_skills()?;
                if list.is_empty() {
                    println!("No skills found.");
                } else {
                    for s in list {
                        println!(
                            "- {} (v{}, {}) : {} [trigger=\"{}\"]",
                            s.id, s.version, s.status, s.name, s.trigger_phrase
                        );
                    }
                }
            }
            SkillAction::Approve { id } => {
                if skills::set_skill_status(&cfg, &store, &id, "approved")? {
                    println!("Skill '{}' marked approved.", id);
                } else {
                    println!("Skill '{}' not found.", id);
                }
            }
            SkillAction::Run { id, test } => {
                let protected = store.list_protected_apps()?;
                let report =
                    skills::execute_skill(&cfg, &store, &id, test, &protected, &prompt_user_confirm)?;
                println!(
                    "Skill '{}' ({}) | status: {} -> {} | succeeded={}",
                    report.skill_id,
                    report.skill_name,
                    report.status_before,
                    report.status_after,
                    report.succeeded
                );
                for st in report.steps {
                    println!(
                        "  {}. {} [{}]: {}",
                        st.step_order, st.tool, st.status, st.output_preview
                    );
                }
            }
        },
        Commands::Brain { action } => match action {
            BrainAction::Stats => {
                let stats = store.brain_stats()?;
                let bytes = store.db_file_size_bytes();
                println!("Database: {} ({:.2} KB)", cfg.db_path.display(), bytes as f64 / 1024.0);
                println!(
                    "Conversations: {} | Messages: {} | Memories: {}",
                    stats.conversations, stats.messages, stats.memories
                );
                println!(
                    "World Facts: {} verified, {} pending | Skills: {} | Feedback: {} | Training Examples: {}",
                    stats.world_facts_verified,
                    stats.world_facts_pending,
                    stats.skills,
                    stats.feedback_count,
                    stats.training_examples
                );
            }
            BrainAction::Gc {
                days,
                chatter_days,
                dry_run,
            } => {
                let policy = RetentionPolicy {
                    chatter_days,
                    message_days: days,
                    pending_fact_days: days,
                    rejected_fact_days: chatter_days.min(7),
                    audit_days: days,
                    snapshot_days: (days / 2).max(chatter_days),
                    archive_dir: Some(cfg.backup_dir.join("Archive")),
                };
                let report = store.run_gc(&policy, dry_run)?;
                println!(
                    "=== E.V.A. Brain GC ({}) ===",
                    if report.dry_run { "DRY RUN" } else { "APPLIED" }
                );
                println!("Conversations distilled:   {}", report.conversations_distilled);
                println!("Chatter messages pruned:   {}", report.chatter_messages_pruned);
                println!("Old raw messages pruned:   {}", report.old_messages_pruned);
                println!("Empty convs pruned:        {}", report.empty_conversations_pruned);
                println!("Expired pending facts:     {}", report.expired_pending_facts_pruned);
                println!("Rejected facts pruned:     {}", report.rejected_facts_pruned);
                println!("Old read-only audits:      {}", report.old_read_audits_pruned);
                println!("Work snapshots cleared:    {}", report.work_snapshots_cleared);
                if let Some(ref arc) = report.archive_file {
                    println!("Cold archive written to:   {}", arc);
                }
                println!(
                    "SQLite size: {:.2} KB -> {:.2} KB",
                    report.db_bytes_before as f64 / 1024.0,
                    report.db_bytes_after as f64 / 1024.0
                );
            }
        },
        Commands::Feedback {
            rating,
            correction,
            prompt,
        } => {
            let text = prompt.join(" ");
            let (fb_id, train_id) = learning::record_feedback_and_curate(
                &store,
                None,
                &text,
                &rating,
                correction.as_deref(),
            )?;
            println!(
                "Saved feedback #{} (rating={}, training_example_id={:?}).",
                fb_id, rating, train_id
            );
        }
        Commands::Project { action } => match action {
            ProjectAction::Add {
                name,
                path,
                lang,
                ide,
                deps,
                notes,
            } => {
                let path_str = path.to_string_lossy().to_string();
                store.upsert_project(
                    &name,
                    &path_str,
                    lang.as_deref(),
                    ide.as_deref(),
                    deps.as_deref(),
                    notes.as_deref(),
                )?;
                store.upsert_world_fact(
                    "project",
                    &name,
                    "path",
                    &path_str,
                    "user",
                    1.0,
                    "verified_user",
                )?;
                if let Some(ref l) = lang {
                    store.upsert_world_fact(
                        "project",
                        &name,
                        "language",
                        l,
                        "user",
                        1.0,
                        "verified_user",
                    )?;
                }
                if let Some(ref i) = ide {
                    store.upsert_world_fact(
                        "project",
                        &name,
                        "ide",
                        i,
                        "user",
                        1.0,
                        "verified_user",
                    )?;
                }
                if let Some(ref d) = deps {
                    store.upsert_world_fact(
                        "relationship",
                        &name,
                        "depends_on",
                        d,
                        "user",
                        1.0,
                        "verified_user",
                    )?;
                }
                println!("Saved project '{}' -> {}", name, path.display());
            }
            ProjectAction::List => {
                let projects = store.list_projects()?;
                if projects.is_empty() {
                    println!("No projects registered yet.");
                } else {
                    for p in projects {
                        println!(
                            "- {} : {} [lang={}, ide={}, deps={}]",
                            p.name,
                            p.path,
                            p.language.as_deref().unwrap_or("-"),
                            p.ide.as_deref().unwrap_or("-"),
                            p.dependencies.as_deref().unwrap_or("-")
                        );
                    }
                }
            }
        },
        Commands::Session { action } => match action {
            SessionAction::Save { project, summary } => {
                let protected = store.list_protected_apps()?;
                let snap = guardian::collect_system_snapshot(&protected)?;
                let snap_json = serde_json::to_string(&snap)?;
                let sum = summary.join(" ");
                let id = store.save_work_session(project.as_deref(), &sum, Some(&snap_json))?;
                println!("Saved work session #{}", id);
            }
            SessionAction::Last => match store.latest_work_session()? {
                Some(s) => {
                    println!(
                        "Session #{} ({})\nProject: {}\nSummary: {}",
                        s.id,
                        s.started_at,
                        s.project_name.as_deref().unwrap_or("general"),
                        s.summary
                    );
                }
                None => println!("No saved work sessions yet."),
            },
        },
        Commands::Temp { path } => {
            let report = guardian::scan_temp_storage(path.as_deref(), 50_000)?;
            println!(
                "Temp scan (read-only): {} files, {:.2} MB across {:?} (skipped unreadable: {})",
                report.file_count, report.total_mb, report.scanned_roots, report.skipped_entries
            );
            for f in report.largest_files {
                println!("  {:.2} MB  {}", f.size_mb, f.path);
            }
        }
        Commands::Dupes { path } => {
            let report = guardian::find_duplicates(&path, 50_000)?;
            println!(
                "Duplicate scan (read-only): {} files scanned (truncated={}), {} duplicate groups, {:.2} MB reclaimable",
                report.scanned_files,
                report.truncated,
                report.duplicate_group_count,
                report.total_reclaimable_mb
            );
            for g in report.groups {
                println!(
                    "\n  SHA256 {}... ({:.2} MB reclaimable):",
                    &g.sha256[..12],
                    g.reclaimable_mb
                );
                for p in g.paths {
                    println!("    - {}", p);
                }
            }
        }
        Commands::History { limit } => {
            let rows = store.recent_audits(limit)?;
            if rows.is_empty() {
                println!("No audited tool calls yet.");
            } else {
                for r in rows {
                    println!(
                        "#{} [{}] {}({}) -> {} ({} ms) | prompt=\"{}\"",
                        r.id,
                        r.timestamp,
                        r.tool_name,
                        r.arguments_json,
                        r.policy_decision,
                        r.latency_ms,
                        r.user_prompt
                    );
                }
            }
        }
        Commands::Stop => {
            store.set_global_stop(true)?;
            println!("GLOBAL STOP activated. All Level 2+ OS actions are blocked.");
        }
        Commands::Resume => {
            store.set_global_stop(false)?;
            println!("Global Stop cleared. Confirmed Level 2+ actions are allowed.");
        }
        Commands::App { action } => match action {
            AppAction::List => {
                for a in store.list_allowed_apps()? {
                    println!("- {} -> {} ({})", a.alias, a.executable, a.description);
                }
            }
            AppAction::Add {
                alias,
                executable,
                description,
            } => {
                let desc = if description.is_empty() {
                    alias.clone()
                } else {
                    description.join(" ")
                };
                authority::register_allowed_app(&store, &alias, &executable, &desc)?;
                println!("Allowlisted app '{}' -> {} ({})", alias, executable, desc);
            }
            AppAction::Launch {
                target,
                project_path,
            } => {
                let out = authority::launch_application(
                    &store,
                    &target,
                    project_path.as_deref(),
                    &prompt_user_confirm,
                )?;
                println!("[{}] {}", out.policy_decision, out.message);
            }
            AppAction::Close { target } => {
                let out = authority::close_application(&store, &target, &prompt_user_confirm)?;
                println!("[{}] {}", out.policy_decision, out.message);
            }
        },
        Commands::Service { action } => match action {
            ServiceAction::List => {
                for s in store.list_allowed_services()? {
                    println!("- {} ({})", s.service_name, s.description);
                }
            }
            ServiceAction::Allow { name, description } => {
                let desc = if description.is_empty() {
                    "User-allowlisted service".to_string()
                } else {
                    description.join(" ")
                };
                authority::register_allowed_service(&store, &name, &desc)?;
                println!("Allowlisted service '{}' ({})", name, desc);
            }
            ServiceAction::Start { name } => {
                let out = authority::control_service(&store, &name, "start", &prompt_user_confirm)?;
                println!("[{}] {}", out.policy_decision, out.message);
            }
            ServiceAction::Stop { name } => {
                let out = authority::control_service(&store, &name, "stop", &prompt_user_confirm)?;
                println!("[{}] {}", out.policy_decision, out.message);
            }
        },
        Commands::Quarantine { action } => match action {
            QuarantineAction::List => {
                let batches = store.list_quarantine_batches()?;
                if batches.is_empty() {
                    println!("Quarantine is empty.");
                } else {
                    for b in batches {
                        println!(
                            "- {} [{}] {} file(s), {:.2} MB | {} ({})",
                            b.batch_id,
                            b.status,
                            b.file_count,
                            b.total_bytes as f64 / (1024.0 * 1024.0),
                            b.reason,
                            b.created_at
                        );
                    }
                }
            }
            QuarantineAction::Add { reason, paths } => {
                let report =
                    quarantine::quarantine_files(&cfg, &store, &paths, &reason, &prompt_user_confirm)?;
                println!(
                    "Quarantined {} file(s) ({:.2} MB) -> batch '{}' ({})",
                    report.moved_count, report.total_mb, report.batch_id, report.quarantine_dir
                );
                for s in report.skipped {
                    println!("  Skipped: {}", s);
                }
            }
            QuarantineAction::Restore { batch_id } => {
                let report = quarantine::restore_batch(&store, &batch_id, &prompt_user_confirm)?;
                println!(
                    "Restored {} file(s) from batch '{}'.",
                    report.restored_count, report.batch_id
                );
                for s in report.skipped {
                    println!("  Skipped: {}", s);
                }
            }
            QuarantineAction::Purge { older_than } => {
                let report = quarantine::purge_old_batches(
                    &cfg,
                    &store,
                    older_than,
                    &prompt_user_confirm,
                )?;
                println!(
                    "Purged {} batch(es), {} file(s), reclaimed {:.2} MB.",
                    report.purged_batches, report.purged_files, report.reclaimed_mb
                );
            }
        },
        Commands::Backup { action } => match action {
            BackupAction::Compare { dir_a, dir_b } => {
                let report = quarantine::compare_backup_dirs(&dir_a, &dir_b)?;
                println!(
                    "Backup Compare:\n  A: {}\n  B: {}\n  Identical: {} file(s)\n  Only in A: {} file(s)\n  Only in B: {} file(s)\n  Modified in both: {} file(s)",
                    report.dir_a,
                    report.dir_b,
                    report.identical_files,
                    report.only_in_a.len(),
                    report.only_in_b.len(),
                    report.modified_in_both.len()
                );
                for f in report.only_in_a.iter().take(10) {
                    println!("  [A only] {}", f);
                }
                for f in report.only_in_b.iter().take(10) {
                    println!("  [B only] {}", f);
                }
                for f in report.modified_in_both.iter().take(10) {
                    println!("  [Modified] {}", f);
                }
            }
        },
    }

    Ok(())
}

fn print_world_facts(store: &BrainStore, only_verified: bool) -> Result<()> {
    let facts = store.list_world_facts(only_verified)?;
    if facts.is_empty() {
        println!("No Personal World Model facts recorded yet.");
        return Ok(());
    }
    for f in facts {
        println!(
            "#{} [{} | {} | conf={:.2}] {}.{} = {} (src={})",
            f.id,
            f.approval_status,
            f.category,
            f.confidence,
            f.subject,
            f.predicate,
            f.object_value,
            f.source
        );
    }
    Ok(())
}

fn cmd_status(cfg: &EvaConfig, store: &BrainStore) -> Result<()> {
    let protected = store.list_protected_apps()?;
    let snap = guardian::collect_system_snapshot(&protected)?;
    let llm_online = LlmClient::new(cfg).health_check();
    let stats = store.brain_stats()?;
    let convs = store.list_conversations(1)?;

    let global_stop = store.is_global_stop_active()?;
    let active_q = store
        .list_quarantine_batches()?
        .into_iter()
        .filter(|b| b.status == "active")
        .count();

    println!("=== E.V.A. System & Storage Guardian ===");
    println!(
        "Local Brain ({}): {} | Global Stop: {} | Active Quarantine Batches: {}",
        cfg.llm_base_url,
        if llm_online { "ONLINE" } else { "OFFLINE" },
        if global_stop { "ACTIVE (actions blocked)" } else { "OFF" },
        active_q
    );
    println!("Database: {}", cfg.db_path.display());
    println!(
        "Brain Stats: {} convs, {} msgs, {} memories, {} verified facts ({} pending), {} skills, {} feedback",
        stats.conversations,
        stats.messages,
        stats.memories,
        stats.world_facts_verified,
        stats.world_facts_pending,
        stats.skills,
        stats.feedback_count
    );
    if let Some(c) = convs.first() {
        println!("Active Conversation: #{} ({})", c.id, c.title);
    }
    println!(
        "RAM: {:.2} GB used / {:.2} GB total ({:.2} GB available)",
        snap.used_ram_gb, snap.total_ram_gb, snap.available_ram_gb
    );

    println!("\nDrives:");
    for d in &snap.drives {
        let warn = if d.low_space_warning { " [LOW SPACE!]" } else { "" };
        println!(
            "  {}  {:.2} GB free / {:.2} GB total ({:.1}% free){}",
            d.mount, d.free_gb, d.total_gb, d.free_percent, warn
        );
    }

    println!("\nTop RAM Consumers:");
    for p in &snap.top_memory_processes {
        let tag = if p.protected { " [PROTECTED]" } else { "" };
        println!(
            "  {:<28} {:>8.1} MB  ({} proc, {:.1}% CPU){}",
            p.name, p.total_memory_mb, p.instances, p.total_cpu_percent, tag
        );
    }

    println!(
        "\nTemp Directories (read-only): {} files, {:.2} MB across {} location(s)",
        snap.temp_summary.file_count,
        snap.temp_summary.total_mb,
        snap.temp_summary.scanned_roots.len()
    );
    if let Some(top) = snap.temp_summary.largest_files.first() {
        println!("  Largest temp file: {:.2} MB ({})", top.size_mb, top.path);
    }

    let projects = store.list_projects()?;
    println!("\nRegistered Projects: {}", projects.len());
    for p in projects.iter().take(5) {
        println!("  - {} -> {}", p.name, p.path);
    }

    if let Some(last) = store.latest_work_session()? {
        println!(
            "\nLatest Work Session: [{}] {}",
            last.project_name.as_deref().unwrap_or("general"),
            last.summary
        );
    }

    Ok(())
}

fn prompt_user_confirm(proposal: &ActionProposal) -> bool {
    println!(
        "\n[CONFIRM | Level {} | {}]\n  Target:  {}\n  Details: {}",
        proposal.level as u8, proposal.action, proposal.target, proposal.details
    );
    print!("  Proceed? [y/N]: ");
    let _ = io::stdout().flush();
    let mut input = String::new();
    if io::stdin().read_line(&mut input).is_err() {
        return false;
    }
    matches!(input.trim().to_lowercase().as_str(), "y" | "yes")
}

fn print_agent_output(out: &AgentTurnOutput, verbose: bool) {
    if verbose && !out.tool_trace.is_empty() {
        println!("[Tool trace]");
        for line in &out.tool_trace {
            println!("  - {}", line);
        }
    }
    if verbose {
        if let Some(ref think) = out.reasoning_preview {
            let preview: String = think.chars().take(240).collect();
            println!("[Thinking] {}", preview);
        }
        if !out.learned_fact_ids.is_empty() {
            println!(
                "[Learned] Queued {} pending world fact(s): {:?} (use `eva world list` / `/approve <id>`)",
                out.learned_fact_ids.len(),
                out.learned_fact_ids
            );
        }
        if out.compacted {
            println!(
                "[Memory] Compacted older turns into rolling L2 summary for conv #{}",
                out.conversation_id
            );
        }
    }
    println!("\nE.V.A.> {}", out.answer);
    if verbose {
        let tps = out
            .last_tg_tps
            .map(|v| format!("{:.1} t/s", v))
            .unwrap_or_else(|| "-".to_string());
        println!(
            "[Stats] finish={}, prompt={} tok (cached={}), completion={} tok, speed={}",
            out.finish_reason,
            out.total_prompt_tokens,
            out.total_cached_tokens,
            out.total_completion_tokens,
            tps
        );
    }
}
