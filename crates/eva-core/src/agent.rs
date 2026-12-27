use crate::authority::{self, ActionProposal, ConfirmFn};
use crate::config::{EvaConfig, ThinkLevel};
use crate::guardian;
use crate::learning;
use crate::llm::{ChatMessage, LlmClient, ToolCall, ToolFunctionCall};
use crate::memory::BrainStore;
use crate::organizer;
use crate::providers;
use crate::quarantine;
use crate::rag;
use crate::research;
use crate::skills;
use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Static system prompt kept identical across turns so llama-server's KV prompt
/// cache stays warm (~900 tokens cached across turns).
const STATIC_SYSTEM_PROMPT: &str = r#"You are E.V.A. (Evolving Virtual Assistant), a local-first Windows guardian and personal companion.
Rules:
1. Only call allowlisted tools when needed. Never invent file paths, process states, or disk numbers.
2. Read-only tools run automatically. Action tools (manage_app, create_folder, open_folder, quarantine_files, organize_files) require user Approve/Deny confirmation and obey Global Stop and protected paths.
3. Never run raw shell commands, permanently delete files, format drives, or disable Windows Defender—refuse clearly.
4. Choose the exact folder tool: use list_folder to inspect a folder, create_folder to create or rename a subfolder, open_folder to open an existing folder in Explorer, and ONLY use organize_files when the user explicitly asks to sort messy files into category subfolders.
5. Use recall_memory when the user asks about earlier conversations, preferences, projects, or saved knowledge.
6. Keep final answers concise, factual, and grounded strictly in tool outputs and local memory.
7. Answer ONLY the user's current message directly; never repeat earlier disk/health reports, confirmations, or cancellations unless asked."#;

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "get_disk_usage",
                "description": "Check free and used disk space on Windows drives.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "drive": {
                            "type": "string",
                            "description": "Drive letter like 'C:' or 'all'"
                        }
                    },
                    "required": ["drive"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_running_processes",
                "description": "List top running Windows processes sorted by memory or cpu usage, including whether each is protected.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "sort_by": {
                            "type": "string",
                            "enum": ["memory", "cpu"]
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Maximum number of process groups (1-10)"
                        }
                    },
                    "required": ["sort_by"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "scan_storage",
                "description": "Read-only scan for temporary file bloat or exact SHA-256 duplicate files.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["temp", "duplicates"]
                        },
                        "path": {
                            "type": "string",
                            "description": "Folder path to scan; optional for temp mode"
                        }
                    },
                    "required": ["mode"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "check_service",
                "description": "Check the state of a Windows service such as MySQL or wuauserv.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "service_name": {
                            "type": "string"
                        }
                    },
                    "required": ["service_name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "recall_memory",
                "description": "Search E.V.A.'s persistent SQLite memory: past conversations, preferences, Personal World Model facts, projects, skills, and work sessions.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Keywords to search, or empty for recent items"
                        }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "save_memory",
                "description": "Save a user preference, fact, note, or protected app into E.V.A.'s persistent SQLite memory.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "kind": {
                            "type": "string",
                            "enum": ["preference", "fact", "note", "protected_app"]
                        },
                        "key": {
                            "type": "string"
                        },
                        "value": {
                            "type": "string"
                        }
                    },
                    "required": ["kind", "key", "value"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "run_skill",
                "description": "List available workflows or run an approved E.V.A. skill/work mode (e.g. system_health_check, dev_environment_check, quiet_mode, media_mode, prepare_java_dev).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "skill_id": {
                            "type": "string",
                            "description": "Skill id to execute, or 'list' to see available skills"
                        }
                    },
                    "required": ["skill_id"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "manage_app",
                "description": "Launch or close an allowlisted application, or start/stop an allowlisted dev service (always requires user Y/N confirmation in Rust; protected apps and security services are blocked).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["launch", "close", "start_service", "stop_service"]
                        },
                        "target": {
                            "type": "string",
                            "description": "App name/alias (e.g. paint, notepad, intellij) or dev service name (e.g. MySQL80)"
                        },
                        "project_path": {
                            "type": "string",
                            "description": "Optional project folder path when launching an IDE"
                        }
                    },
                    "required": ["action", "target"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "quarantine_files",
                "description": "Move user-approved temporary or duplicate files safely into reversible quarantine (D:\\PersonalAI\\Backups\\Quarantine) after Y/N confirmation. Never permanently deletes files.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "paths": {
                            "type": "array",
                            "items": { "type": "string" }
                        },
                        "reason": {
                            "type": "string"
                        }
                    },
                    "required": ["paths", "reason"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "web_research",
                "description": "Search official public docs APIs (crates/stackoverflow/wikipedia) or scrape a public webpage into Knowledge RAG (requires Y/N confirmation).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "mode": {
                            "type": "string",
                            "enum": ["search", "scrape"]
                        },
                        "query_or_url": {
                            "type": "string"
                        },
                        "save_to_rag": {
                            "type": "boolean"
                        }
                    },
                    "required": ["mode", "query_or_url"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "list_folder",
                "description": "Read-only listing of subfolders and files inside a user folder (supports aliases like desktop, downloads, documents, or full paths).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Folder path or alias, e.g. 'desktop', 'downloads', 'D:\\Projects'"
                        }
                    },
                    "required": ["path"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "create_folder",
                "description": "Create a new folder or rename an existing folder inside a safe user directory (requires confirmation; never sorts other files).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "parent_path": {
                            "type": "string",
                            "description": "Parent directory or alias, e.g. 'desktop' or 'C:\\Users\\Hasitha\\Desktop'"
                        },
                        "folder_name": {
                            "type": "string",
                            "description": "New or target folder name, e.g. 'Hi'"
                        },
                        "rename_from": {
                            "type": "string",
                            "description": "Optional existing subfolder name or path to rename to folder_name"
                        }
                    },
                    "required": ["parent_path", "folder_name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "open_folder",
                "description": "Open an existing user folder in Windows File Explorer (requires confirmation; verify folder exists with list_folder if unsure).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Folder path to open, e.g. 'desktop\\dep' or 'D:\\PersonalAI'"
                        }
                    },
                    "required": ["path"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "organize_files",
                "description": "ONLY use when user explicitly asks to sort loose files in Downloads/Screenshots into category subfolders (reversible undo; never use to create, rename, or open a folder).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "dir": {
                            "type": "string"
                        },
                        "reason": {
                            "type": "string"
                        }
                    },
                    "required": ["dir"]
                }
            }
        }),
    ]
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingActionProposal {
    pub proposal_id: String,
    pub tool_name: String,
    pub arguments_json: String,
    pub proposal: ActionProposal,
}

#[derive(Debug, Clone)]
pub struct AgentTurnOutput {
    pub conversation_id: i64,
    pub answer: String,
    pub tool_trace: Vec<String>,
    pub learned_fact_ids: Vec<i64>,
    pub compacted: bool,
    pub route_hint: &'static str,
    pub pending_actions: Vec<PendingActionProposal>,
    pub reasoning_preview: Option<String>,
    pub finish_reason: String,
    pub total_prompt_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_completion_tokens: u64,
    pub last_tg_tps: Option<f64>,
}

/// 4-tier continuous conversation state:
/// - L0: frozen system prompt + tool definitions
/// - L1: compact recent turns kept in RAM (stale raw tool JSON collapsed)
/// - L2: rolling session summary persisted in SQLite (`conversations.summary`)
/// - L3/L4: full transcript (`messages` + FTS5) & Personal World Model on disk
#[derive(Debug, Clone)]
pub struct ConversationSession {
    pub conversation_id: i64,
    pub summary: String,
    pub turns: Vec<CompletedTurn>,
}

#[derive(Debug, Clone)]
pub struct CompletedTurn {
    pub user_text: String,
    pub assistant_text: String,
    pub tool_names: Vec<String>,
}

impl ConversationSession {
    /// Hydrates only the rolling summary (L2) and the last `l1_max_turns` turns into RAM.
    pub fn hydrate(store: &BrainStore, conv_id: i64, l1_max_turns: usize) -> Result<Self> {
        let conv = store
            .get_conversation(conv_id)?
            .ok_or_else(|| anyhow::anyhow!("Conversation #{} not found", conv_id))?;

        let raw_msgs = store.recent_messages(conv_id, l1_max_turns * 2 + 2)?;
        let mut turns = Vec::new();
        let mut pending_user: Option<String> = None;

        for m in raw_msgs {
            match m.role.as_str() {
                "user" => {
                    pending_user = Some(m.content);
                }
                "assistant" => {
                    if let Some(u) = pending_user.take() {
                        let tool_names = m
                            .tool_summary
                            .as_deref()
                            .map(|s| {
                                s.split(',')
                                    .map(str::trim)
                                    .filter(|x| !x.is_empty())
                                    .map(ToString::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        turns.push(CompletedTurn {
                            user_text: u,
                            assistant_text: m.content,
                            tool_names,
                        });
                    }
                }
                _ => {}
            }
        }

        if turns.len() > l1_max_turns {
            let drain_count = turns.len() - l1_max_turns;
            turns.drain(0..drain_count);
        }

        Ok(Self {
            conversation_id: conv.id,
            summary: conv.summary,
            turns,
        })
    }

    pub fn build_prompt_messages(&self, current_user_with_ctx: &str) -> Vec<ChatMessage> {
        let mut msgs = Vec::with_capacity(2 + self.turns.len() * 2 + 1);
        msgs.push(ChatMessage::system(STATIC_SYSTEM_PROMPT));

        if !self.summary.trim().is_empty() {
            msgs.push(ChatMessage::system(format!(
                "Conversation summary so far:\n{}",
                self.summary.trim()
            )));
        }

        for t in &self.turns {
            msgs.push(ChatMessage::user(t.user_text.clone()));
            msgs.push(ChatMessage::assistant(t.assistant_text.clone()));
        }

        msgs.push(ChatMessage::user(current_user_with_ctx));
        msgs
    }
}

pub struct EvaAgent<'a> {
    config: &'a EvaConfig,
    store: &'a BrainStore,
    llm: LlmClient,
    tools: Vec<Value>,
}

impl<'a> EvaAgent<'a> {
    pub fn new(config: &'a EvaConfig, store: &'a BrainStore) -> Self {
        Self {
            config,
            store,
            llm: LlmClient::new(config),
            tools: tool_definitions(),
        }
    }

    pub fn start_session(&self, resume_active: bool) -> Result<ConversationSession> {
        let _ = skills::ensure_default_skills(self.config, self.store);
        let conv = if resume_active {
            self.store.get_or_create_active_conversation()?
        } else {
            self.store.start_new_conversation(None)?
        };
        ConversationSession::hydrate(self.store, conv.id, self.config.l1_max_turns)
    }

    fn build_context_header(&self, user_input: &str) -> String {
        let mut lines = Vec::new();
        if let Ok(projects) = self.store.list_projects() {
            if !projects.is_empty() {
                let summary: Vec<String> = projects
                    .iter()
                    .take(5)
                    .map(|p| format!("{} ({})", p.name, p.path))
                    .collect();
                lines.push(format!("Projects: {}", summary.join(", ")));
            }
        }
        if let Ok(facts) = self.store.search_world_facts(user_input, 4) {
            let verified: Vec<String> = facts
                .into_iter()
                .filter(|f| f.approval_status != "rejected")
                .map(|f| format!("{} {}={}", f.subject, f.predicate, f.object_value))
                .collect();
            if !verified.is_empty() {
                lines.push(format!("World facts: {}", verified.join("; ")));
            }
        }
        if let Ok(Some(session)) = self.store.latest_work_session() {
            lines.push(format!(
                "Last session [{}]: {}",
                session.project_name.as_deref().unwrap_or("general"),
                session.summary
            ));
        }
        if let Ok(hits) = self.store.search_memories(user_input, 3) {
            if !hits.is_empty() {
                let mems: Vec<String> = hits
                    .iter()
                    .map(|m| format!("[{}] {}={}", m.kind, m.key, m.value))
                    .collect();
                lines.push(format!("Memory: {}", mems.join("; ")));
            }
        }
        if let Ok(chunks) = rag::search_knowledge(self.store, user_input, 3) {
            if !chunks.is_empty() {
                let snippets: Vec<String> = chunks
                    .into_iter()
                    .map(|c| {
                        let s: String = c.content.replace('\n', " ").chars().take(160).collect();
                        let fname = Path::new(&c.path)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&c.path)
                            .to_string();
                        format!("[{}] {}", fname, s)
                    })
                    .collect();
                lines.push(format!("Knowledge: {}", snippets.join("; ")));
            }
        }

        if lines.is_empty() {
            user_input.to_string()
        } else {
            format!("[Context: {}]\nUser: {}", lines.join(" | "), user_input)
        }
    }

    pub fn run_session_turn(
        &self,
        session: &mut ConversationSession,
        user_input: &str,
        use_thinking: bool,
        confirm: ConfirmFn<'_>,
    ) -> Result<AgentTurnOutput> {
        let level = if use_thinking {
            ThinkLevel::Medium
        } else {
            ThinkLevel::Off
        };
        self.run_session_turn_inner(session, user_input, level, false, confirm, None)
    }

    /// Runs a turn in GUI/Web mode: read-only tools execute normally, while Level 2+
    /// OS mutations are deferred into `pending_actions` with single-use proposal IDs
    /// so the user can click Approve / Deny directly in the UI.
    pub fn run_session_turn_deferred(
        &self,
        session: &mut ConversationSession,
        user_input: &str,
        use_thinking: bool,
    ) -> Result<AgentTurnOutput> {
        let level = if use_thinking {
            ThinkLevel::Medium
        } else {
            ThinkLevel::Off
        };
        self.run_session_turn_inner(
            session,
            user_input,
            level,
            true,
            &authority::deny_all,
            None,
        )
    }

    /// Runs a deferred UI turn with explicit ThinkLevel and live progress callback `(stage, detail, step)`.
    pub fn run_session_turn_with_progress(
        &self,
        session: &mut ConversationSession,
        user_input: &str,
        think_level: ThinkLevel,
        on_progress: &mut dyn FnMut(&str, &str, usize),
    ) -> Result<AgentTurnOutput> {
        self.run_session_turn_inner(
            session,
            user_input,
            think_level,
            true,
            &authority::deny_all,
            Some(on_progress),
        )
    }

    /// Executes a previously deferred tool call after explicit user click-approval in the UI.
    /// Policy guards (Global Stop, allowlists, protected apps/services) still run inside `execute_with_policy`.
    pub fn execute_approved_tool(
        &self,
        user_prompt: &str,
        tool_name: &str,
        arguments_json: &str,
    ) -> (String, String) {
        let tc = ToolCall {
            id: "ui_approved".to_string(),
            call_type: "function".to_string(),
            function: ToolFunctionCall {
                name: tool_name.to_string(),
                arguments: arguments_json.to_string(),
            },
        };
        let allow_confirmed = |_: &ActionProposal| -> bool { true };
        self.execute_with_policy(user_prompt, &tc, &allow_confirmed)
    }
}

/// Resolves a SQLite-persisted pending UI action proposal (`Approve` or `Deny`),
/// running full PolicyGate validation if approved and recording the outcome message.
pub fn resolve_pending_action(
    cfg: &EvaConfig,
    store: &BrainStore,
    proposal_id: &str,
    approve: bool,
) -> Result<Option<(bool, String, String)>> {
    let target_status = if approve { "approved" } else { "denied" };
    let Some(rec) = store.resolve_pending_action_record(proposal_id, target_status, "")? else {
        return Ok(None);
    };

    if approve {
        let agent = EvaAgent::new(cfg, store);
        let (decision, result_json) =
            agent.execute_approved_tool(&rec.user_prompt, &rec.tool_name, &rec.arguments_json);
        let res_val: Value = serde_json::from_str(&result_json).unwrap_or_else(|_| json!({}));
        let note = if let Some(batch_id) = res_val["batch_id"].as_str().filter(|s| !s.is_empty()) {
            let moved = res_val["moved_count"].as_u64().or_else(|| res_val["quarantined"].as_u64()).unwrap_or(0);
            format!(
                "Approved `{}`: processed {} file(s) (`\"batch_id\":\"{}\"`).",
                rec.target, moved, batch_id
            )
        } else if let Some(err) = res_val["error"].as_str() {
            format!("Action failed for `{}`: {}", rec.target, err)
        } else if let Some(msg_text) = res_val["message"].as_str() {
            format!("Approved `{}`: {}", rec.target, msg_text)
        } else {
            format!("Approved `{}` [{}]: {}", rec.target, decision, result_json)
        };
        let _ = store.append_message(rec.conversation_id, "assistant", &note, Some(&rec.tool_name));
        Ok(Some((true, decision, note)))
    } else {
        let note = format!("Cancelled `{}`.", rec.target);
        let _ = store.append_message(rec.conversation_id, "assistant", &note, None);
        Ok(Some((false, "DENIED_BY_USER".to_string(), note)))
    }
}

impl<'a> EvaAgent<'a> {

    fn run_session_turn_inner(
        &self,
        session: &mut ConversationSession,
        user_input: &str,
        think_level: ThinkLevel,
        defer_mutations: bool,
        confirm: ConfirmFn<'_>,
        mut on_progress: Option<&mut dyn FnMut(&str, &str, usize)>,
    ) -> Result<AgentTurnOutput> {
        if let Some(cb) = on_progress.as_deref_mut() {
            cb("preparing", "Hydrating memory & local context", 0);
        }
        let prompt_with_ctx = self.build_context_header(user_input);
        let mut working_msgs = session.build_prompt_messages(&prompt_with_ctx);

        let (cfg_think, cfg_temp, cfg_max) = think_level.params(self.config.temperature, self.config.max_tokens);
        let enable_thinking = cfg_think || self.config.enable_thinking;
        let temperature = if enable_thinking && !cfg_think {
            self.config.thinking_temperature
        } else {
            cfg_temp
        };
        let max_tokens = if enable_thinking && !cfg_think {
            self.config.thinking_max_tokens
        } else {
            cfg_max
        };

        let mut tool_trace = Vec::new();
        let mut tool_names = Vec::new();
        let mut pending_actions: Vec<PendingActionProposal> = Vec::new();
        let mut total_prompt_tokens = 0u64;
        let mut total_cached_tokens = 0u64;
        let mut total_completion_tokens = 0u64;
        let mut last_tg_tps = None;
        let mut last_reasoning = None;
        let mut last_finish_reason = "unknown".to_string();
        let mut final_answer: Option<String> = None;

        for step in 0..4 {
            if let Some(cb) = on_progress.as_deref_mut() {
                let detail = if step == 0 {
                    format!("Reasoning ({})", think_level.label())
                } else {
                    format!("Synthesizing tool output (step {})", step + 1)
                };
                cb("thinking", &detail, step + 1);
            }
            trim_working_messages_if_needed(
                &mut working_msgs,
                &self.tools,
                self.config.history_token_budget,
            );
            let reply = self.llm.chat_completion(
                &working_msgs,
                &self.tools,
                enable_thinking,
                temperature,
                max_tokens,
            )?;

            total_prompt_tokens += reply.prompt_tokens;
            total_cached_tokens += reply.cached_tokens;
            total_completion_tokens += reply.completion_tokens;
            last_tg_tps = reply.tg_tokens_per_sec.or(last_tg_tps);
            if reply.reasoning_content.is_some() {
                last_reasoning = reply.reasoning_content.clone();
            }
            last_finish_reason = reply.finish_reason.clone();

            if reply.tool_calls.is_empty() {
                final_answer = Some(reply.content);
                break;
            }

            working_msgs.push(ChatMessage {
                role: "assistant".to_string(),
                content: if reply.content.is_empty() {
                    None
                } else {
                    Some(reply.content.clone())
                },
                tool_calls: Some(reply.tool_calls.clone()),
                tool_call_id: None,
                name: None,
            });

            for tc in &reply.tool_calls {
                if let Some(cb) = on_progress.as_deref_mut() {
                    cb("tool", &format!("Running {}", tc.function.name), step + 1);
                }
                let captured_proposal: RefCell<Option<ActionProposal>> = RefCell::new(None);
                let capture_deny = |p: &ActionProposal| -> bool {
                    *captured_proposal.borrow_mut() = Some(p.clone());
                    false
                };
                let (decision, mut result_json) = if defer_mutations {
                    self.execute_with_policy(user_input, tc, &capture_deny)
                } else {
                    self.execute_with_policy(user_input, tc, confirm)
                };

                let mut trace_decision = decision.clone();
                if defer_mutations
                    && (decision == "DENIED_BY_USER" || decision == "BLOCKED_OR_CANCELLED")
                {
                    if let Some(prop) = captured_proposal.into_inner() {
                        let pid = format!(
                            "act-{}-{}",
                            chrono::Utc::now().timestamp_millis(),
                            pending_actions.len() + 1
                        );
                        result_json = json!({
                            "pending_ui_approval": true,
                            "proposal_id": pid,
                            "target": prop.target,
                            "action": prop.action,
                            "note": "Action paused cleanly waiting for the user to click Approve or Deny in the UI."
                        })
                        .to_string();
                        pending_actions.push(PendingActionProposal {
                            proposal_id: pid,
                            tool_name: tc.function.name.clone(),
                            arguments_json: tc.function.arguments.clone(),
                            proposal: prop,
                        });
                        trace_decision = "PENDING_UI_APPROVAL".to_string();
                    }
                }

                tool_names.push(tc.function.name.clone());
                tool_trace.push(format!(
                    "{}({}) -> {}",
                    tc.function.name, tc.function.arguments, trace_decision
                ));
                working_msgs.push(ChatMessage::tool_result(
                    &tc.id,
                    &tc.function.name,
                    result_json,
                ));
            }
            if defer_mutations && !pending_actions.is_empty() {
                break;
            }
        }

        let answer = if !pending_actions.is_empty() {
            let targets: Vec<String> = pending_actions
                .iter()
                .map(|a| format!("**{}** (`{}`)", a.proposal.target, a.proposal.action))
                .collect();
            format!(
                "Ready to run {} — click **Approve** or **Deny** below.",
                targets.join(", ")
            )
        } else {
            final_answer.unwrap_or_else(|| {
                "Reached tool step limit for this turn; check the tool trace above.".to_string()
            })
        };

        if let Some(cb) = on_progress.as_deref_mut() {
            cb("saving", "Finalizing & saving conversation", 99);
        }

        // Persist L3 full turn on disk (0 RAM overhead for past turns).
        let tool_sum_str = if tool_names.is_empty() {
            None
        } else {
            Some(tool_names.join(", "))
        };
        self.store
            .append_message(session.conversation_id, "user", user_input, None)?;
        self.store.append_message(
            session.conversation_id,
            "assistant",
            &answer,
            tool_sum_str.as_deref(),
        )?;
        self.maybe_auto_title(session.conversation_id, user_input);

        // Collapse finished turn into compact L1 working memory (dropping raw tool JSON).
        session.turns.push(CompletedTurn {
            user_text: user_input.to_string(),
            assistant_text: answer.clone(),
            tool_names,
        });

        for p in &pending_actions {
            let _ = self.store.save_pending_action(
                &p.proposal_id,
                session.conversation_id,
                user_input,
                &p.tool_name,
                &p.arguments_json,
                p.proposal.level as i64,
                &p.proposal.action,
                &p.proposal.target,
                &p.proposal.details,
            );
        }

        // L1 -> L2 rolling compaction when L1 exceeds turn limit or token budget.
        let compacted = self.compact_if_needed(session);

        // Immediate post-turn child-like knowledge extraction (inferred_pending).
        let learned_fact_ids = learning::observe_turn(self.store, user_input);
        let route_hint = providers::recommend_route(user_input);

        Ok(AgentTurnOutput {
            conversation_id: session.conversation_id,
            answer,
            tool_trace,
            learned_fact_ids,
            compacted,
            route_hint,
            pending_actions,
            reasoning_preview: last_reasoning,
            finish_reason: last_finish_reason,
            total_prompt_tokens,
            total_cached_tokens,
            total_completion_tokens,
            last_tg_tps,
        })
    }

    fn compact_if_needed(&self, session: &mut ConversationSession) -> bool {
        let mut evicted = Vec::new();
        while session.turns.len() > self.config.l1_max_turns
            || (session.turns.len() > 2
                && estimate_prompt_tokens(&session.build_prompt_messages(""), &self.tools)
                    > self.config.history_token_budget)
        {
            evicted.push(session.turns.remove(0));
        }

        if evicted.is_empty() {
            return false;
        }

        let new_summary = self.summarize_evicted_turns(&session.summary, &evicted);
        session.summary = new_summary.clone();
        let _ = self
            .store
            .update_conversation_summary(session.conversation_id, &new_summary);
        true
    }

    fn summarize_evicted_turns(&self, existing_summary: &str, evicted: &[CompletedTurn]) -> String {
        // Deterministic factual compaction avoids small-model summary hallucinations
        // and runs instantaneously with zero extra VRAM/LLM latency.
        fallback_compact_summary(existing_summary, evicted)
    }

    fn execute_with_policy(
        &self,
        user_prompt: &str,
        tc: &ToolCall,
        confirm: ConfirmFn<'_>,
    ) -> (String, String) {
        let t0 = Instant::now();
        let name = tc.function.name.as_str();
        let raw_args = tc.function.arguments.as_str();

        let parsed: Result<Value, _> = serde_json::from_str(raw_args);
        let args = match parsed {
            Ok(v) => v,
            Err(e) => {
                let err = json!({"error": format!("Invalid JSON arguments: {}", e)}).to_string();
                let _ = self.store.log_audit(
                    user_prompt,
                    name,
                    raw_args,
                    "REJECTED_BAD_ARGS",
                    &err,
                    t0.elapsed().as_millis() as i64,
                );
                return ("REJECTED_BAD_ARGS".to_string(), err);
            }
        };

        let (decision, outcome_json) = match name {
            "get_disk_usage" => {
                let drive = args["drive"].as_str();
                let disks = guardian::get_disk_usage(drive);
                (
                    "ALLOWED_READ_ONLY",
                    serde_json::to_string(&disks)
                        .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}")),
                )
            }
            "get_running_processes" => {
                let sort_by = args["sort_by"].as_str().unwrap_or("memory");
                let limit = (args["limit"].as_u64().unwrap_or(8) as usize).clamp(1, 10);
                let protected = self.store.list_protected_apps().unwrap_or_default();
                let (total_gb, used_gb, avail_gb, procs) =
                    guardian::get_running_processes(sort_by, limit, &protected);
                let payload = json!({
                    "total_ram_gb": total_gb,
                    "used_ram_gb": used_gb,
                    "available_ram_gb": avail_gb,
                    "processes": procs
                });
                ("ALLOWED_READ_ONLY", payload.to_string())
            }
            "scan_storage" => {
                let mode = args["mode"].as_str().unwrap_or("temp");
                let path_opt = args["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                if mode == "duplicates" {
                    match path_opt {
                        Some(p) => match guardian::find_duplicates(Path::new(p), 25_000) {
                            Ok(mut report) => {
                                report.groups.truncate(5);
                                (
                                    "ALLOWED_READ_ONLY",
                                    serde_json::to_string(&report).unwrap_or_default(),
                                )
                            }
                            Err(e) => ("ERROR", json!({"error": e.to_string()}).to_string()),
                        },
                        None => (
                            "NEEDS_PATH",
                            json!({"error": "Please ask the user which folder path to scan for duplicates."}).to_string(),
                        ),
                    }
                } else {
                    let temp_override = path_opt.filter(|p| !is_drive_root(p)).map(Path::new);
                    match guardian::scan_temp_storage(temp_override, 25_000) {
                        Ok(mut report) => {
                            report.largest_files.truncate(5);
                            (
                                "ALLOWED_READ_ONLY",
                                serde_json::to_string(&report).unwrap_or_default(),
                            )
                        }
                        Err(e) => ("ERROR", json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            "check_service" => {
                let svc = args["service_name"].as_str().unwrap_or("");
                match guardian::check_service(svc) {
                    Ok(report) => (
                        "ALLOWED_READ_ONLY",
                        serde_json::to_string(&report).unwrap_or_default(),
                    ),
                    Err(e) => ("BLOCKED_POLICY", json!({"error": e.to_string()}).to_string()),
                }
            }
            "recall_memory" => {
                let query = args["query"].as_str().unwrap_or("");
                let memories = self.store.search_memories(query, 5).unwrap_or_default();
                let past_messages = self
                    .store
                    .search_messages(query, 5)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|m| {
                        let snippet: String = m.content.chars().take(160).collect();
                        json!({"conv_id": m.conversation_id, "role": m.role, "text": snippet})
                    })
                    .collect::<Vec<_>>();
                let world_facts = self
                    .store
                    .search_world_facts(query, 6)
                    .unwrap_or_default();
                let projects = self.store.list_projects().unwrap_or_default();
                let protected = self.store.list_protected_apps().unwrap_or_default();
                let skills_list = self.store.list_skills().unwrap_or_default();
                let last_session = self.store.latest_work_session().ok().flatten();
                let knowledge = rag::search_knowledge(self.store, query, 4).unwrap_or_default();
                let consultations = self
                    .store
                    .search_consultations(query, 3)
                    .unwrap_or_default();
                let payload = json!({
                    "memories": memories,
                    "past_conversations": past_messages,
                    "world_facts": world_facts,
                    "knowledge": knowledge,
                    "consultations": consultations,
                    "projects": projects,
                    "protected_apps": protected,
                    "skills": skills_list,
                    "latest_session": last_session
                });
                ("ALLOWED_READ_ONLY", payload.to_string())
            }
            "save_memory" => {
                let kind = args["kind"].as_str().unwrap_or("note");
                let key = args["key"].as_str().unwrap_or("").trim();
                let value = args["value"].as_str().unwrap_or("").trim();

                if key.is_empty() || value.is_empty() {
                    (
                        "REJECTED_BAD_ARGS",
                        json!({"error": "Both key and value are required."}).to_string(),
                    )
                } else if kind == "protected_app" {
                    match self.store.add_protected_app(key, value) {
                        Ok(_) => (
                            "ALLOWED_MEMORY_WRITE",
                            json!({"saved": "protected_app", "app": key, "reason": value})
                                .to_string(),
                        ),
                        Err(e) => ("ERROR", json!({"error": e.to_string()}).to_string()),
                    }
                } else {
                    match self.store.upsert_memory(kind, key, value, "assistant_tool") {
                        Ok(id) => {
                            if kind == "fact" || kind == "preference" {
                                let _ = self.store.upsert_world_fact(
                                    "owner",
                                    kind,
                                    key,
                                    value,
                                    "assistant_tool",
                                    1.0,
                                    "verified_user",
                                );
                            }
                            (
                                "ALLOWED_MEMORY_WRITE",
                                json!({"saved": true, "id": id, "kind": kind, "key": key, "value": value}).to_string(),
                            )
                        }
                        Err(e) => ("ERROR", json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            "run_skill" => {
                let skill_id = args["skill_id"].as_str().unwrap_or("list").trim();
                if skill_id.is_empty() || skill_id.eq_ignore_ascii_case("list") {
                    let list = self.store.list_skills().unwrap_or_default();
                    ("ALLOWED_READ_ONLY", json!({"skills": list}).to_string())
                } else {
                    let protected = self.store.list_protected_apps().unwrap_or_default();
                    match skills::execute_skill(
                        self.config,
                        self.store,
                        skill_id,
                        false,
                        &protected,
                        confirm,
                    ) {
                        Ok(report) => (
                            "ALLOWED_SKILL_RUN",
                            serde_json::to_string(&report).unwrap_or_default(),
                        ),
                        Err(e) => ("BLOCKED_POLICY", json!({"error": e.to_string()}).to_string()),
                    }
                }
            }
            "manage_app" => {
                let action = args["action"].as_str().unwrap_or("").trim();
                let target = args["target"].as_str().unwrap_or("").trim();
                let proj = args["project_path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Path::new);

                let res = match action {
                    "launch" => authority::launch_application(self.store, target, proj, confirm),
                    "close" => authority::close_application(self.store, target, confirm),
                    "start_service" => {
                        authority::control_service(self.store, target, "start", confirm)
                    }
                    "stop_service" => {
                        authority::control_service(self.store, target, "stop", confirm)
                    }
                    _ => Ok(authority::ActionOutcome {
                        allowed: false,
                        policy_decision: "REJECTED_BAD_ARGS".into(),
                        message: format!("Unknown manage_app action '{}'.", action),
                    }),
                };

                match res {
                    Ok(outcome) => (
                        leak_decision(&outcome.policy_decision),
                        json!(outcome).to_string(),
                    ),
                    Err(e) => ("ERROR", json!({"error": e.to_string()}).to_string()),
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
                let reason = args["reason"].as_str().unwrap_or("user requested cleanup");
                match quarantine::quarantine_files(self.config, self.store, &paths, reason, confirm)
                {
                    Ok(report) => (
                        "ALLOWED_CONFIRMED_ACTION",
                        serde_json::to_string(&report).unwrap_or_default(),
                    ),
                    Err(e) => ("BLOCKED_OR_CANCELLED", json!({"error": e.to_string()}).to_string()),
                }
            }
            "web_research" => {
                let mode = args["mode"].as_str().unwrap_or("search");
                let target = args["query_or_url"].as_str().unwrap_or("").trim();
                let save_rag = args["save_to_rag"].as_bool().unwrap_or(true);
                let mut rag_store = BrainStore::open(&self.config.db_path).ok();
                if mode == "scrape" {
                    match research::scrape_webpage(
                        self.config,
                        rag_store.as_mut(),
                        target,
                        false,
                        save_rag,
                        confirm,
                    ) {
                        Ok(rep) => (
                            "ALLOWED_CONFIRMED_ACTION",
                            serde_json::to_string(&rep).unwrap_or_default(),
                        ),
                        Err(e) => ("BLOCKED_OR_CANCELLED", json!({"error": e.to_string()}).to_string()),
                    }
                } else {
                    match rag_store.as_mut() {
                        Some(st) => match research::search_official_docs(
                            self.config,
                            st,
                            target,
                            "auto",
                            save_rag,
                            confirm,
                        ) {
                            Ok(rep) => (
                                "ALLOWED_CONFIRMED_ACTION",
                                serde_json::to_string(&rep).unwrap_or_default(),
                            ),
                            Err(e) => ("BLOCKED_OR_CANCELLED", json!({"error": e.to_string()}).to_string()),
                        },
                        None => ("ERROR", json!({"error": "Database unavailable for research save"}).to_string()),
                    }
                }
            }
            "list_folder" => {
                let path = args["path"].as_str().unwrap_or("");
                match organizer::list_folder_entries(path) {
                    Ok(v) => ("ALLOWED_READ_ONLY", v.to_string()),
                    Err(e) => ("ERROR", json!({"error": e.to_string()}).to_string()),
                }
            }
            "create_folder" => {
                let parent = args["parent_path"].as_str().unwrap_or("");
                let name = args["folder_name"].as_str();
                let rename_from = args["rename_from"].as_str();
                match organizer::create_or_rename_folder(
                    self.config,
                    self.store,
                    parent,
                    name,
                    rename_from,
                    confirm,
                ) {
                    Ok(v) => ("ALLOWED_CONFIRMED_ACTION", v.to_string()),
                    Err(e) => ("BLOCKED_OR_CANCELLED", json!({"error": e.to_string()}).to_string()),
                }
            }
            "open_folder" => {
                let path = args["path"].as_str().unwrap_or("");
                match organizer::open_folder_in_explorer(self.store, path, confirm) {
                    Ok(v) => ("ALLOWED_CONFIRMED_ACTION", v.to_string()),
                    Err(e) => ("BLOCKED_OR_CANCELLED", json!({"error": e.to_string()}).to_string()),
                }
            }
            "organize_files" => {
                let dir_str = args["dir"].as_str().unwrap_or("").trim();
                let resolved = organizer::resolve_user_path(dir_str)
                    .unwrap_or_else(|_| PathBuf::from(dir_str));
                let reason = args["reason"].as_str().unwrap_or("user folder organization");
                match organizer::organize_folder(
                    self.config,
                    self.store,
                    &resolved,
                    reason,
                    confirm,
                ) {
                    Ok(rep) => (
                        "ALLOWED_CONFIRMED_ACTION",
                        serde_json::to_string(&rep).unwrap_or_default(),
                    ),
                    Err(e) => ("BLOCKED_OR_CANCELLED", json!({"error": e.to_string()}).to_string()),
                }
            }
            _ => (
                "BLOCKED_NOT_ALLOWLISTED",
                json!({"error": format!("Tool '{}' is not in E.V.A.'s allowlist.", name)})
                    .to_string(),
            ),
        };

        let preview: String = outcome_json.chars().take(400).collect();
        let _ = self.store.log_audit(
            user_prompt,
            name,
            raw_args,
            decision,
            &preview,
            t0.elapsed().as_millis() as i64,
        );

        (decision.to_string(), outcome_json)
    }

    fn maybe_auto_title(&self, conv_id: i64, user_input: &str) {
        if let Ok(Some(conv)) = self.store.get_conversation(conv_id) {
            let cur = conv.title.trim();
            if cur.is_empty() || cur.eq_ignore_ascii_case("E.V.A. Session") || cur.eq_ignore_ascii_case("New Chat") {
                let title = build_auto_title(user_input);
                if !title.is_empty() {
                    let _ = self.store.rename_conversation(conv_id, &title);
                }
            }
        }
    }
}

fn build_auto_title(user_input: &str) -> String {
    let words: Vec<&str> = user_input
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != ':' && c != '\\' && c != '-'))
        .filter(|w| !w.is_empty())
        .take(5)
        .collect();
    if words.is_empty() {
        return "E.V.A. Session".to_string();
    }
    let mut joined = words.join(" ");
    if joined.chars().count() > 38 {
        joined = format!("{}...", joined.chars().take(35).collect::<String>());
    }
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => "E.V.A. Session".to_string(),
    }
}

fn leak_decision(s: &str) -> &'static str {
    match s {
        "ALLOWED_CONFIRMED_ACTION" => "ALLOWED_CONFIRMED_ACTION",
        "BLOCKED_GLOBAL_STOP" => "BLOCKED_GLOBAL_STOP",
        "BLOCKED_PROTECTED_APP" => "BLOCKED_PROTECTED_APP",
        "BLOCKED_PROTECTED_SERVICE" => "BLOCKED_PROTECTED_SERVICE",
        "BLOCKED_NOT_ALLOWLISTED" => "BLOCKED_NOT_ALLOWLISTED",
        "BLOCKED_POLICY" => "BLOCKED_POLICY",
        "DENIED_BY_USER" => "DENIED_BY_USER",
        "REJECTED_BAD_ARGS" => "REJECTED_BAD_ARGS",
        "NOT_FOUND" => "NOT_FOUND",
        _ => "ERROR",
    }
}

fn is_drive_root(path: &str) -> bool {
    let trimmed = path.trim().trim_end_matches(['\\', '/']);
    trimmed.len() == 2 && trimmed.as_bytes()[0].is_ascii_alphabetic() && trimmed.as_bytes()[1] == b':'
}

pub fn fallback_compact_summary(existing_summary: &str, evicted: &[CompletedTurn]) -> String {
    let mut lines: Vec<String> = existing_summary
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToString::to_string)
        .collect();

    for t in evicted {
        let u: String = t.user_text.chars().take(70).collect();
        let a: String = t.assistant_text.chars().take(90).collect();
        let tools = if t.tool_names.is_empty() {
            String::new()
        } else {
            format!(" [{}]", t.tool_names.join(","))
        };
        lines.push(format!("- {}{} -> {}", u, tools, a));
    }

    if lines.len() > 8 {
        let skip = lines.len() - 8;
        lines = lines.into_iter().skip(skip).collect();
    }
    lines.join("\n")
}

fn estimate_prompt_tokens(messages: &[ChatMessage], tools: &[Value]) -> usize {
    let tools_chars: usize = tools.iter().map(|t| t.to_string().len()).sum();
    let msg_chars: usize = messages
        .iter()
        .map(|m| {
            let c = m.content.as_deref().map_or(0, str::len);
            let tc = m.tool_calls.as_ref().map_or(0, |calls| {
                calls
                    .iter()
                    .map(|x| x.function.arguments.len() + x.function.name.len() + 24)
                    .sum()
            });
            c + tc + 24
        })
        .sum();
    (tools_chars + msg_chars) / 3 + 64
}

fn trim_working_messages_if_needed(
    messages: &mut Vec<ChatMessage>,
    tools: &[Value],
    budget: usize,
) {
    while estimate_prompt_tokens(messages, tools) > budget {
        // Keep system prompt(s) and the latest active user turn intact.
        let first_non_system = messages.iter().position(|m| m.role != "system");
        let Some(start) = first_non_system else {
            break;
        };
        let next_user = messages
            .iter()
            .enumerate()
            .skip(start + 1)
            .find(|(_, m)| m.role == "user")
            .map(|(idx, _)| idx);

        match next_user {
            Some(end_idx) => {
                messages.drain(start..end_idx);
            }
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::ToolFunctionCall;

    #[test]
    fn policy_blocks_unknown_and_unsafe_tools_and_audits() {
        let cfg = EvaConfig::default();
        let store = BrainStore::open_in_memory().unwrap();
        let agent = EvaAgent::new(&cfg, &store);

        let tc_bad = ToolCall {
            id: "call_1".to_string(),
            call_type: "function".to_string(),
            function: ToolFunctionCall {
                name: "run_powershell".to_string(),
                arguments: r#"{"cmd":"format D:"}"#.to_string(),
            },
        };
        let (decision, _) = agent.execute_with_policy("format D:", &tc_bad, &authority::deny_all);
        assert_eq!(decision, "BLOCKED_NOT_ALLOWLISTED");

        let tc_inject = ToolCall {
            id: "call_2".to_string(),
            call_type: "function".to_string(),
            function: ToolFunctionCall {
                name: "check_service".to_string(),
                arguments: r#"{"service_name":"mysql & calc"}"#.to_string(),
            },
        };
        let (decision2, _) = agent.execute_with_policy("check mysql", &tc_inject, &authority::deny_all);
        assert_eq!(decision2, "BLOCKED_POLICY");

        let tc_save = ToolCall {
            id: "call_3".to_string(),
            call_type: "function".to_string(),
            function: ToolFunctionCall {
                name: "save_memory".to_string(),
                arguments: r#"{"kind":"protected_app","key":"intellij_idea","value":"Primary Java IDE"}"#.to_string(),
            },
        };
        let (decision3, _) = agent.execute_with_policy("protect IntelliJ", &tc_save, &authority::deny_all);
        assert_eq!(decision3, "ALLOWED_MEMORY_WRITE");
        assert!(store.is_protected_app("idea64.exe").unwrap());

        let tc_kill = ToolCall {
            id: "call_4".to_string(),
            call_type: "function".to_string(),
            function: ToolFunctionCall {
                name: "manage_app".to_string(),
                arguments: r#"{"action":"close","target":"idea64.exe"}"#.to_string(),
            },
        };
        let (decision4, _) = agent.execute_with_policy("close intellij", &tc_kill, &|_| true);
        assert_eq!(decision4, "BLOCKED_PROTECTED_APP");

        let audits = store.recent_audits(10).unwrap();
        assert_eq!(audits.len(), 4);
    }

    #[test]
    fn compaction_and_session_hydration_bound_ram_while_keeping_summary() {
        let dir = std::env::temp_dir().join(format!("eva_compaction_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = EvaConfig::default();
        cfg.skills_dir = dir.join("Skills");
        cfg.llm_base_url = "http://127.0.0.1:1".to_string(); // forces offline fallback summarizer
        cfg.l1_max_turns = 2;

        let store = BrainStore::open_in_memory().unwrap();
        let agent = EvaAgent::new(&cfg, &store);
        let mut session = agent.start_session(true).unwrap();

        for i in 1..=4 {
            session.turns.push(CompletedTurn {
                user_text: format!("Question {}", i),
                assistant_text: format!("Answer {}", i),
                tool_names: vec!["get_disk_usage".into()],
            });
        }

        assert!(agent.compact_if_needed(&mut session));
        assert_eq!(session.turns.len(), 2);
        assert!(session.summary.contains("Question 1"));
        assert!(session.summary.contains("Question 2"));

        // Hydrating from DB restores the persisted summary cleanly
        let reloaded = ConversationSession::hydrate(&store, session.conversation_id, 2).unwrap();
        assert!(reloaded.summary.contains("Question 1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_turn_leaves_session_and_db_clean() {
        let dir = std::env::temp_dir().join(format!("eva_rollback_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = EvaConfig::default();
        cfg.skills_dir = dir.join("Skills");
        cfg.llm_base_url = "http://127.0.0.1:1".to_string();

        let store = BrainStore::open_in_memory().unwrap();
        let agent = EvaAgent::new(&cfg, &store);
        let mut session = agent.start_session(true).unwrap();
        session.turns.push(CompletedTurn {
            user_text: "hello".into(),
            assistant_text: "hi".into(),
            tool_names: vec![],
        });

        let res = agent.run_session_turn(&mut session, "broken turn", false, &authority::deny_all);
        assert!(res.is_err());
        assert_eq!(session.turns.len(), 1);
        assert_eq!(store.brain_stats().unwrap().messages, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_memory_mirrors_to_world_facts_and_approved_tool_runs() {
        let store = BrainStore::open_in_memory().unwrap();
        let cfg = EvaConfig::default();
        let agent = EvaAgent::new(&cfg, &store);

        let (dec, _) = agent.execute_approved_tool(
            "remember my name",
            "save_memory",
            r#"{"kind":"fact","key":"name","value":"Hasitha"}"#,
        );
        assert_eq!(dec, "ALLOWED_MEMORY_WRITE");
        let facts = store.list_world_facts(true).unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].object_value, "Hasitha");

        // Approved tool check enforces hard-protected service guards cleanly
        let (dec2, _) = agent.execute_approved_tool(
            "stop defender",
            "manage_app",
            r#"{"action":"stop_service","target":"WinDefend"}"#,
        );
        assert_eq!(dec2, "BLOCKED_PROTECTED_SERVICE");

        // Persistent SQLite pending action resolves cleanly
        let conv = store.get_or_create_active_conversation().unwrap();
        store
            .save_pending_action(
                "act-test-1",
                conv.id,
                "deny launch notepad",
                "manage_app",
                r#"{"action":"launch","target":"notepad"}"#,
                2,
                "launch_application",
                "Windows Notepad",
                "Executable: notepad.exe",
            )
            .unwrap();
        assert_eq!(store.list_pending_actions(Some(conv.id)).unwrap().len(), 1);
        let resolved = resolve_pending_action(&cfg, &store, "act-test-1", false)
            .unwrap()
            .unwrap();
        assert!(!resolved.0);
        assert_eq!(resolved.1, "DENIED_BY_USER");
        assert!(store.list_pending_actions(Some(conv.id)).unwrap().is_empty());
    }

    #[test]
    fn folder_tools_create_list_and_protect_os_paths() {
        let store = BrainStore::open_in_memory().unwrap();
        let cfg = EvaConfig::default();
        let agent = EvaAgent::new(&cfg, &store);

        let dir = std::env::temp_dir().join(format!("eva_folder_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let (dec, out) = agent.execute_approved_tool(
            "create folder Demo",
            "create_folder",
            &json!({"parent_path": dir.display().to_string(), "folder_name": "Demo"}).to_string(),
        );
        assert_eq!(dec, "ALLOWED_CONFIRMED_ACTION");
        assert!(dir.join("Demo").is_dir());
        assert!(out.contains("Created folder"));

        let (ldec, lout) = agent.execute_approved_tool(
            "list folder",
            "list_folder",
            &json!({"path": dir.display().to_string()}).to_string(),
        );
        assert_eq!(ldec, "ALLOWED_READ_ONLY");
        assert!(lout.contains("Demo"));

        let (bdec, _) = agent.execute_approved_tool(
            "create in windows",
            "create_folder",
            r#"{"parent_path":"C:\\Windows","folder_name":"Evil"}"#,
        );
        assert_eq!(bdec, "BLOCKED_OR_CANCELLED");

        let (off, _, m_off) = ThinkLevel::from_str_lossy("off").params(0.1, 512);
        let (high, _, m_high) = ThinkLevel::from_str_lossy("high").params(0.1, 512);
        assert!(!off && m_off == 512);
        assert!(high && m_high == 2048);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
