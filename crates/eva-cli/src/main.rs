use anyhow::Result;
use clap::{Parser, Subcommand};
use eva_core::agent::{AgentTurnOutput, EvaAgent};
use eva_core::authority::{self, ActionProposal};
use eva_core::coding;
use eva_core::config::EvaConfig;
use eva_core::guardian;
use eva_core::learning;
use eva_core::llm::{ChatMessage, LlmClient};
use eva_core::memory::{BrainStore, RetentionPolicy};
use eva_core::organizer;
use eva_core::providers;
use eva_core::quarantine;
use eva_core::rag;
use eva_core::research;
use eva_core::skills;
use eva_core::voice;
use eva_core::watchdog;
use serde_json::{json, Value};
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

    /// Capture Windows Watchdog snapshots or view detected changes
    Watchdog {
        #[command(subcommand)]
        action: WatchdogAction,
    },

    /// Ingest and search local technical docs/notes in SQLite FTS5 RAG
    Knowledge {
        #[command(subcommand)]
        action: KnowledgeAction,
    },

    /// Manage authorized external AI provider profiles (stores env-var names only)
    Provider {
        #[command(subcommand)]
        action: ProviderAction,
    },

    /// Consult an external AI provider with mandatory redaction and Y/N preview
    Consult {
        #[command(subcommand)]
        action: ConsultAction,
    },

    /// Search or fetch official public docs APIs (crates.io, Stack Exchange, Wikipedia, Tavily)
    Research {
        #[command(subcommand)]
        action: ResearchAction,
    },

    /// Inspect projects, gather redacted code context, create worktrees, or run tests
    Code {
        #[command(subcommand)]
        action: CodeAction,
    },

    /// Export approved training examples for Cloud QLoRA fine-tuning
    Training {
        #[command(subcommand)]
        action: TrainingAction,
    },

    /// Register, list, or activate LoRA adapter model versions
    Model {
        #[command(subcommand)]
        action: ModelAction,
    },

    /// Check optional local voice runtimes (whisper.cpp STT / piper TTS)
    Voice {
        #[command(subcommand)]
        action: VoiceAction,
    },

    /// Inspect connected removable drives and portable/MTP USB devices
    Device {
        #[command(subcommand)]
        action: DeviceAction,
    },

    /// Safely sort files inside a user folder (`Downloads`, `Screenshots`) with undo support
    Organize {
        dir: PathBuf,
        #[arg(long, default_value = "user folder organization")]
        reason: String,
    },

    /// Undo a previous `eva organize` batch using SQLite file_moves history
    OrganizeUndo { batch_id: String },

    /// Preview redacted text currently on the Windows clipboard
    Clipboard,
}

#[derive(Subcommand)]
enum DeviceAction {
    /// List connected removable USB drives and portable/MTP devices
    List,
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
    List {
        #[arg(default_value_t = 10)]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum AppAction {
    List,
    /// Discover installed desktop apps from Windows Start Menu shortcuts
    Discover {
        /// Automatically allowlist newly discovered apps (skipping protected/forbidden binaries)
        #[arg(long)]
        auto_add: bool,
    },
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

#[derive(Subcommand)]
enum WatchdogAction {
    /// Capture a snapshot now and diff against the previous baseline
    Tick {
        /// Show a Windows toast alert if warning-level changes are found
        #[arg(long)]
        notify: bool,
    },
    /// Show recent Watchdog events
    Events {
        #[arg(default_value_t = 20)]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum KnowledgeAction {
    /// Index text/code/markdown files into SQLite FTS5 (default: Brain\Knowledge)
    Ingest { dir: Option<PathBuf> },
    /// Search indexed knowledge chunks via FTS5
    Search { query: Vec<String> },
}

#[derive(Subcommand)]
enum ProviderAction {
    /// List configured external/local AI provider profiles
    List,
    /// Add or update a provider profile (api_key_env is an env-var name, never a key)
    Add {
        id: String,
        /// anthropic | gemini | openai | groq | local | openai_compat
        provider: String,
        label: String,
        base_url: String,
        model: String,
        api_key_env: String,
    },
    /// Reset a provider profile status back to 'available'
    Reset { id: String },
    /// Store a provider API key securely in Windows Credential Manager (reads from stdin)
    SetKey { id: String },
    /// Check whether a provider key is found in Credential Manager or env var (never prints key)
    KeyStatus { id: String },
    /// Remove a provider API key from Windows Credential Manager
    DeleteKey { id: String },
}

#[derive(Subcommand)]
enum ConsultAction {
    /// Show recent external consultation logs
    List {
        #[arg(default_value_t = 15)]
        limit: usize,
    },
    /// Ask an authorized provider profile with secret redaction, Y/N preview, and failover
    Ask {
        profile_id: String,
        #[arg(long, default_value = "technical consultation")]
        problem: String,
        question: Vec<String>,
    },
    /// Record local verification evaluation & outcome for a past consultation
    Eval {
        id: i64,
        #[arg(long, default_value = "verified")]
        outcome: String,
        evaluation: Vec<String>,
    },
    /// Compare a stored consultation's advice against a local project's stack & safety rules
    Compare { id: i64, project_path: PathBuf },
}

#[derive(Subcommand)]
enum ResearchAction {
    /// Query official public APIs (auto | crates | stackoverflow | wikipedia | tavily)
    Search {
        #[arg(long, default_value = "auto")]
        source: String,
        /// Save results into Brain\Knowledge and re-index SQLite FTS5 RAG
        #[arg(long)]
        save: bool,
        query: Vec<String>,
    },
    /// Fetch a single public documentation URL (blocks private/loopback hosts)
    Fetch {
        url: String,
        /// Save fetched plain-text excerpt into Brain\Knowledge and re-index RAG
        #[arg(long)]
        save: bool,
    },
    /// Scrape a public webpage into clean Markdown (supports --headless Edge JS render)
    Scrape {
        url: String,
        #[arg(long)]
        headless: bool,
        #[arg(long)]
        save: bool,
    },
    /// Politely crawl same-origin public docs pages (up to 6 pages, respects robots.txt)
    Crawl {
        url: String,
        #[arg(long, default_value_t = 4)]
        pages: usize,
        #[arg(long)]
        save: bool,
    },
}

#[derive(Subcommand)]
enum CodeAction {
    /// Scan a project directory and summarize type, manifests, and file counts
    Scan { path: PathBuf },
    /// Collect compact, secret-redacted code context matching query terms
    Context { path: PathBuf, query: Vec<String> },
    /// Show git diff stats & redacted patch (optionally explain via local llama-server)
    Diff {
        path: PathBuf,
        #[arg(long)]
        staged: bool,
        #[arg(long)]
        explain: bool,
    },
    /// Create an isolated Git branch + worktree (requires Y/N confirmation)
    Worktree {
        repo: PathBuf,
        branch: String,
        dir: PathBuf,
    },
    /// Run allowlisted project tests (cargo/mvn/pytest/npm; requires Y/N confirmation)
    Test { path: PathBuf },
}

#[derive(Subcommand)]
enum TrainingAction {
    /// Export approved training_examples rows to Brain\Memory\training_dataset.jsonl
    Export,
}

#[derive(Subcommand)]
enum ModelAction {
    /// List registered LoRA adapter versions
    List,
    /// Register a GGUF LoRA adapter candidate
    Register {
        version: String,
        adapter_path: PathBuf,
        #[arg(long, default_value = "Qwen/Qwen3-1.7B")]
        base_model: String,
        #[arg(long, default_value_t = 0.0)]
        score: f64,
        #[arg(long, default_value = "")]
        notes: String,
    },
    /// Activate a registered adapter (updates SQLite + active-adapter.txt for start-brain.cmd)
    Activate { version: String },
}

#[derive(Subcommand)]
enum VoiceAction {
    /// Check whether whisper.cpp, piper, and voice models exist in D:\PersonalAI\Runtime
    Status,
    /// Transcribe a local WAV file using whisper.cpp
    Transcribe {
        wav: PathBuf,
        #[arg(long)]
        model: Option<PathBuf>,
    },
    /// Synthesize text to a local WAV file using piper.exe (optionally play it)
    Speak {
        #[arg(long, default_value = r"D:\PersonalAI\Cache\temp\eva_reply.wav")]
        out: PathBuf,
        #[arg(long)]
        model: Option<PathBuf>,
        #[arg(long)]
        play: bool,
        text: Vec<String>,
    },
    /// Record microphone audio (1-20s) via native winmm.dll and transcribe with whisper.cpp
    Listen {
        #[arg(long, default_value_t = 5)]
        secs: u64,
        #[arg(long)]
        model: Option<PathBuf>,
    },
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
            println!("Commands: /new, /clear, /summary, /world, /approve <id>, /consult <profile> <q>, /research <q>, /good, /bad <fix>, /stop, /resume, exit");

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

                if let Some(rest) = trimmed.strip_prefix("/consult ") {
                    let mut parts = rest.trim().splitn(2, char::is_whitespace);
                    let prof = parts.next().unwrap_or("").trim();
                    let q = parts.next().unwrap_or("").trim();
                    if prof.is_empty() || q.is_empty() {
                        println!("Usage: /consult <profile_id> <question>");
                    } else {
                        match providers::consult_with_failover(
                            &cfg,
                            &store,
                            prof,
                            "chat consultation",
                            q,
                            &prompt_user_confirm,
                        ) {
                            Ok((cid, resp)) => {
                                println!(
                                    "\n[Consultation #{} | {} / {}]\n{}",
                                    cid, resp.provider_id, resp.model, resp.content
                                );
                            }
                            Err(e) => eprintln!("Consultation error: {}", e),
                        }
                    }
                    continue;
                }
                if let Some(q) = trimmed.strip_prefix("/research ") {
                    match BrainStore::open(&cfg.db_path).and_then(|mut rstore| {
                        research::search_official_docs(
                            &cfg,
                            &mut rstore,
                            q.trim(),
                            "auto",
                            true,
                            &prompt_user_confirm,
                        )
                    }) {
                        Ok(rep) => {
                            println!(
                                "\n[Research ({}) | consultation={:?}]",
                                rep.source, rep.consultation_id
                            );
                            for h in rep.hits {
                                println!("  - {} : {} ({})", h.title, h.snippet, h.url);
                            }
                            if let Some(p) = rep.saved_knowledge_path {
                                println!("  Saved to RAG: {}", p);
                            }
                        }
                        Err(e) => eprintln!("Research error: {}", e),
                    }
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
                    if let Some(ref raw) = s.snapshot_json {
                        if let Ok(act) = serde_json::from_str::<watchdog::ProjectActivity>(raw) {
                            if !act.active_dev_tools.is_empty() {
                                println!("Active dev tools: {}", act.active_dev_tools.join(", "));
                            }
                            if !act.git_changes.is_empty() {
                                println!("Git changes: {}", act.git_changes.join(" | "));
                            }
                            if !act.recent_files.is_empty() {
                                println!("Recent files: {}", act.recent_files.join(", "));
                            }
                            if !act.latest_backups.is_empty() {
                                println!("Latest backups: {}", act.latest_backups.join(", "));
                            }
                        }
                    }
                }
                None => println!("No saved work sessions yet."),
            },
            SessionAction::List { limit } => {
                let sessions = store.list_work_sessions(limit)?;
                if sessions.is_empty() {
                    println!("No saved work sessions yet.");
                } else {
                    for s in sessions {
                        println!(
                            "#{} [{} | {}] {}",
                            s.id,
                            s.started_at,
                            s.project_name.as_deref().unwrap_or("general"),
                            s.summary
                        );
                    }
                }
            }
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
            AppAction::Discover { auto_add } => {
                let found = guardian::discover_installed_apps()?;
                println!("Discovered {} Start Menu app(s):", found.len());
                let mut added = 0usize;
                for app in &found {
                    if auto_add
                        && authority::register_allowed_app(
                            &store,
                            &app.alias,
                            &app.executable,
                            &app.name,
                        )
                        .is_ok()
                    {
                        added += 1;
                    }
                    println!("- {} ({}) -> {}", app.alias, app.name, app.executable);
                }
                if auto_add {
                    println!("Auto-allowlisted {} app(s).", added);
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
        Commands::Watchdog { action } => match action {
            WatchdogAction::Tick { notify } => {
                let (snap, diff) = watchdog::run_watchdog_tick_with_notify(&cfg, &store, notify)?;
                println!(
                    "Watchdog snapshot saved: C: {:.2} GB free, {} startup, {} tasks, {} active services, {} updater(s)",
                    snap.c_free_gb,
                    snap.startup_entries.len(),
                    snap.scheduled_tasks.len(),
                    snap.running_services.len(),
                    snap.active_updaters.len()
                );
                if let Some(d) = diff {
                    println!(
                        "Changes vs previous: has_changes={} | C: delta={:+.2} GB | startup +{} -{} | tasks +{} -{} | updaters +{} -{} | services +{} -{}",
                        d.has_changes(),
                        d.c_free_delta_gb,
                        d.added_startup.len(),
                        d.removed_startup.len(),
                        d.added_tasks.len(),
                        d.removed_tasks.len(),
                        d.added_updaters.len(),
                        d.removed_updaters.len(),
                        d.started_services.len(),
                        d.stopped_services.len()
                    );
                } else {
                    println!("Initial Watchdog baseline recorded.");
                }
            }
            WatchdogAction::Events { limit } => {
                let events = store.recent_watchdog_events(limit)?;
                if events.is_empty() {
                    println!("No Watchdog events recorded yet.");
                } else {
                    for e in events {
                        println!(
                            "#{} [{} | {} | {}] {}",
                            e.id, e.created_at, e.severity, e.category, e.summary
                        );
                    }
                }
            }
        },
        Commands::Knowledge { action } => match action {
            KnowledgeAction::Ingest { dir } => {
                let rep = rag::ingest_knowledge_dir(&cfg, &mut store, dir.as_deref())?;
                println!(
                    "RAG ingest complete: scanned={}, indexed={}, skipped_unchanged={}, removed_missing={}, chunks_written={}",
                    rep.scanned_files, rep.indexed_files, rep.skipped_unchanged, rep.removed_missing, rep.total_chunks_written
                );
            }
            KnowledgeAction::Search { query } => {
                let q = query.join(" ");
                let hits = rag::search_knowledge(&store, &q, 8)?;
                if hits.is_empty() {
                    println!("No matching knowledge chunks for '{}'.", q);
                } else {
                    for h in hits {
                        let preview: String = h.content.replace('\n', " ").chars().take(180).collect();
                        println!("- {} [chunk #{}]: {}", h.path, h.chunk_index, preview);
                    }
                }
            }
        },
        Commands::Provider { action } => match action {
            ProviderAction::List => {
                let list = store.list_provider_profiles()?;
                if list.is_empty() {
                    println!("No provider profiles configured yet.");
                } else {
                    for p in list {
                        let src = providers::provider_key_source(&p);
                        println!(
                            "- {} [{} | {} | key={}] {} -> {} (model={}, key_env={})",
                            p.id, p.provider, p.status, src, p.label, p.base_url, p.model, p.api_key_env
                        );
                    }
                }
            }
            ProviderAction::Add {
                id,
                provider,
                label,
                base_url,
                model,
                api_key_env,
            } => {
                store.upsert_provider_profile(
                    &id,
                    &provider,
                    &label,
                    &base_url,
                    &model,
                    &api_key_env,
                )?;
                println!(
                    "Saved provider profile '{}' ({} / {}, key env var '{}').",
                    id, provider, model, api_key_env
                );
            }
            ProviderAction::Reset { id } => {
                store.set_provider_status(&id, "available", None)?;
                println!("Provider profile '{}' reset to 'available'.", id);
            }
            ProviderAction::SetKey { id } => {
                print!("Enter API key for '{}' (stored in Windows Credential Manager, never SQLite): ", id);
                io::stdout().flush()?;
                let mut key = String::new();
                io::stdin().read_line(&mut key)?;
                providers::store_provider_key(&id, key.trim())?;
                println!(
                    "Stored API key securely in Windows Credential Manager target '{}'.",
                    providers::cred_target_for(&id)
                );
            }
            ProviderAction::KeyStatus { id } => {
                let profiles = store.list_provider_profiles()?;
                if let Some(p) = profiles.into_iter().find(|p| p.id == id) {
                    println!(
                        "Profile '{}' key source: {} (target='{}', env='{}')",
                        p.id,
                        providers::provider_key_source(&p),
                        providers::cred_target_for(&p.id),
                        p.api_key_env
                    );
                } else {
                    let has_cred = providers::read_provider_key_from_credman(&id).is_some();
                    println!(
                        "Credential Manager target '{}': {}",
                        providers::cred_target_for(&id),
                        if has_cred { "FOUND" } else { "MISSING" }
                    );
                }
            }
            ProviderAction::DeleteKey { id } => {
                let removed = providers::delete_provider_key(&id);
                println!(
                    "Credential Manager target '{}': {}",
                    providers::cred_target_for(&id),
                    if removed { "DELETED" } else { "NOT FOUND" }
                );
            }
        },
        Commands::Consult { action } => match action {
            ConsultAction::List { limit } => {
                let rows = store.recent_consultations(limit)?;
                if rows.is_empty() {
                    println!("No external consultations logged yet.");
                } else {
                    for r in rows {
                        let preview: String = r.external_advice.replace('\n', " ").chars().take(120).collect();
                        println!(
                            "#{} [{} | {} | {}] {}: {}",
                            r.id, r.created_at, r.provider_profile, r.outcome, r.problem, preview
                        );
                    }
                }
            }
            ConsultAction::Ask {
                profile_id,
                problem,
                question,
            } => {
                let q = question.join(" ");
                if q.trim().is_empty() {
                    anyhow::bail!("Provide a question to send to '{}'.", profile_id);
                }
                let route = providers::recommend_route(&q);
                println!("Routing hint: {}", route);
                let (cid, resp) = providers::consult_with_failover(
                    &cfg,
                    &store,
                    &profile_id,
                    &problem,
                    &q,
                    &prompt_user_confirm,
                )?;
                println!(
                    "\n[Consultation #{} | {} / {}]\n{}",
                    cid, resp.provider_id, resp.model, resp.content
                );
            }
            ConsultAction::Eval {
                id,
                outcome,
                evaluation,
            } => {
                let text = evaluation.join(" ");
                if store.update_consultation_evaluation(id, &text, &outcome)? {
                    println!("Updated consultation #{} -> outcome='{}'.", id, outcome);
                } else {
                    anyhow::bail!("Consultation #{} not found.", id);
                }
            }
            ConsultAction::Compare { id, project_path } => {
                let rec = store
                    .get_consultation(id)?
                    .ok_or_else(|| anyhow::anyhow!("Consultation #{} not found.", id))?;
                let check = coding::compare_advice_with_project(&project_path, &rec.external_advice)?;
                println!(
                    "Consultation #{} vs {} ({:?}):",
                    id, check.project_type, check.manifests
                );
                for n in check.compatible_notes {
                    println!("  [OK] {}", n);
                }
                for w in check.warnings {
                    println!("  [WARN] {}", w);
                }
            }
        },
        Commands::Research { action } => match action {
            ResearchAction::Search {
                source,
                save,
                query,
            } => {
                let q = query.join(" ");
                let rep = research::search_official_docs(
                    &cfg,
                    &mut store,
                    &q,
                    &source,
                    save,
                    &prompt_user_confirm,
                )?;
                println!(
                    "Research ({}) — {} hit(s) | consultation={:?}",
                    rep.source,
                    rep.hits.len(),
                    rep.consultation_id
                );
                for h in rep.hits {
                    println!("  - {} | {} ({})", h.title, h.snippet, h.url);
                }
                if let Some(p) = rep.saved_knowledge_path {
                    println!("Saved to Knowledge RAG: {}", p);
                }
            }
            ResearchAction::Fetch { url, save } => {
                let (excerpt, saved) =
                    research::fetch_doc_url(&cfg, &mut store, &url, save, &prompt_user_confirm)?;
                println!("{}\n", excerpt);
                if let Some(p) = saved {
                    println!("Saved to Knowledge RAG: {}", p);
                }
            }
            ResearchAction::Scrape {
                url,
                headless,
                save,
            } => {
                let rep = research::scrape_webpage(
                    &cfg,
                    Some(&mut store),
                    &url,
                    headless,
                    save,
                    &prompt_user_confirm,
                )?;
                println!(
                    "Scraped {} (headless_edge={}, links={}, redactions={}):\n\n{}",
                    rep.url, rep.used_headless_edge, rep.links_found, rep.redactions, rep.markdown
                );
                if let Some(p) = rep.saved_knowledge_path {
                    println!("\nSaved to Knowledge RAG: {}", p);
                }
            }
            ResearchAction::Crawl { url, pages, save } => {
                let reps = research::crawl_docs_site(
                    &cfg,
                    Some(&mut store),
                    &url,
                    pages,
                    save,
                    &prompt_user_confirm,
                )?;
                println!("Crawled {} page(s):", reps.len());
                for r in reps {
                    println!(
                        "- {} ({} chars, saved={:?})",
                        r.url,
                        r.markdown.len(),
                        r.saved_knowledge_path
                    );
                }
            }
        },
        Commands::Code { action } => match action {
            CodeAction::Scan { path } => {
                let rep = coding::scan_project(&path)?;
                println!(
                    "Project: {} ({})\nFiles: {} | Manifests: {:?}",
                    rep.path, rep.project_type, rep.total_files, rep.key_manifests
                );
                let mut exts: Vec<_> = rep.extension_counts.iter().collect();
                exts.sort_by(|a, b| b.1.cmp(a.1));
                for (ext, count) in exts.into_iter().take(10) {
                    println!("  .{}: {}", ext, count);
                }
            }
            CodeAction::Context { path, query } => {
                let q = query.join(" ");
                let snippets = coding::collect_code_context(&path, &q, 6000)?;
                if snippets.is_empty() {
                    println!("No matching code context snippets found for '{}'.", q);
                } else {
                    for s in snippets {
                        println!("--- {} ---\n{}\n", s.file, s.content);
                    }
                }
            }
            CodeAction::Diff {
                path,
                staged,
                explain,
            } => {
                let rep = coding::git_diff_summary(&path, staged)?;
                println!(
                    "Diff ({}): redactions={} truncated={}\n{}\n",
                    if rep.staged { "staged" } else { "working tree" },
                    rep.redactions,
                    rep.truncated,
                    if rep.stat.is_empty() { "(no changes)" } else { &rep.stat }
                );
                if !rep.redacted_diff.trim().is_empty() {
                    println!("{}", rep.redacted_diff);
                    if explain {
                        let client = LlmClient::new(&cfg);
                        let msgs = vec![
                            ChatMessage::system("You are E.V.A. Summarize the following redacted git diff concisely in bullet points, highlighting risks or bugs."),
                            ChatMessage::user(rep.redacted_diff.chars().take(3500).collect::<String>()),
                        ];
                        let reply = client.chat_completion(&msgs, &[], false, 0.1, 512)?;
                        println!("\n[Local Diff Explanation]\n{}", reply.content);
                    }
                }
            }
            CodeAction::Worktree { repo, branch, dir } => {
                let msg = coding::create_isolated_worktree(
                    &store,
                    &repo,
                    &branch,
                    &dir,
                    &prompt_user_confirm,
                )?;
                println!("{}", msg);
            }
            CodeAction::Test { path } => {
                let res = coding::run_project_tests(&store, &path, &prompt_user_confirm)?;
                println!(
                    "Runner: {} | succeeded={} | exit_code={:?}\n{}",
                    res.runner, res.succeeded, res.exit_code, res.output_preview
                );
            }
        },
        Commands::Training { action } => match action {
            TrainingAction::Export => {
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
                println!(
                    "Exported {} approved training example(s) to {}",
                    ids.len(),
                    out_path.display()
                );
            }
        },
        Commands::Model { action } => match action {
            ModelAction::List => {
                let models = store.list_model_versions()?;
                if models.is_empty() {
                    println!("No LoRA adapter versions registered yet.");
                } else {
                    for m in models {
                        println!(
                            "- {} [{}] base={} score={:.3} path={} {}",
                            m.version, m.status, m.base_model, m.eval_score, m.adapter_path, m.notes
                        );
                    }
                }
            }
            ModelAction::Register {
                version,
                adapter_path,
                base_model,
                score,
                notes,
            } => {
                let p = adapter_path.to_string_lossy().to_string();
                store.register_model_version(&version, &base_model, &p, score, &notes)?;
                println!(
                    "Registered model adapter '{}' (base={}, score={:.3}) -> {}",
                    version, base_model, score, p
                );
            }
            ModelAction::Activate { version } => {
                match store.activate_model_version(&version)? {
                    Some(mv) => {
                        std::fs::create_dir_all(&cfg.adapters_dir)?;
                        let ptr_path = cfg.adapters_dir.join("active-adapter.txt");
                        std::fs::write(&ptr_path, mv.adapter_path.trim())?;
                        println!(
                            "Activated model version '{}' -> {}\nUpdated pointer: {}",
                            mv.version,
                            mv.adapter_path,
                            ptr_path.display()
                        );
                    }
                    None => anyhow::bail!("Model version '{}' not found.", version),
                }
            }
        },
        Commands::Device { action } => match action {
            DeviceAction::List => {
                let devs = guardian::list_connected_devices();
                if devs.is_empty() {
                    println!("No removable drives or portable MTP/USB devices detected.");
                } else {
                    for d in devs {
                        println!("- [{}] {} ({})", d.kind, d.name, d.detail);
                    }
                }
            }
        },
        Commands::Voice { action } => match action {
            VoiceAction::Status => {
                let st = voice::check_voice_status();
                println!(
                    "Whisper STT ({}): {} (models: {})\nPiper TTS ({}): {} (models: {})\nNote: {}",
                    st.whisper_dir,
                    if st.whisper_ready { "READY" } else { "NOT INSTALLED" },
                    st.whisper_models.len(),
                    st.piper_dir,
                    if st.piper_ready { "READY" } else { "NOT INSTALLED" },
                    st.piper_models.len(),
                    st.note
                );
            }
            VoiceAction::Transcribe { wav, model } => {
                let txt = voice::transcribe_wav(&wav, model.as_deref())?;
                println!("{}", txt);
            }
            VoiceAction::Speak {
                out,
                model,
                play,
                text,
            } => {
                let phrase = text.join(" ");
                let saved = voice::synthesize_speech(&phrase, &out, model.as_deref())?;
                println!("Saved synthesized WAV to {}", saved.display());
                if play {
                    voice::play_wav(&saved)?;
                }
            }
            VoiceAction::Listen { secs, model } => {
                println!("Listening via microphone for {}s...", secs.clamp(1, 20));
                let txt = voice::push_to_talk_transcribe(secs, model.as_deref())?;
                println!("Transcript: {}", txt);
            }
        },
        Commands::Organize { dir, reason } => {
            let rep = organizer::organize_folder(&cfg, &store, &dir, &reason, &prompt_user_confirm)?;
            println!(
                "Organized {} file(s) -> batch '{}'",
                rep.moved_count, rep.batch_id
            );
            for s in rep.skipped {
                println!("  Note: {}", s);
            }
        }
        Commands::OrganizeUndo { batch_id } => {
            let restored = organizer::undo_organize_batch(&store, &batch_id, &prompt_user_confirm)?;
            println!("Restored {} file(s) from batch '{}'.", restored, batch_id);
        }
        Commands::Clipboard => {
            let (clean, redactions) = organizer::read_clipboard_redacted()?;
            println!("Clipboard (redactions={}):\n{}", redactions, clean);
        }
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
    let (knowledge_docs, knowledge_chunks) = store.knowledge_doc_count().unwrap_or((0, 0));
    let watchdog_events = store.recent_watchdog_events(50).map(|v| v.len()).unwrap_or(0);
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
    println!(
        "Knowledge RAG: {} doc(s), {} chunk(s) | Watchdog Events (recent): {}",
        knowledge_docs, knowledge_chunks, watchdog_events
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
    if out.route_hint == "cloud_consult" {
        println!(
            "[Route] Complex task hint=cloud_consult (use `/consult <profile_id> <question>` or `/research <query>` if needed)."
        );
    }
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
