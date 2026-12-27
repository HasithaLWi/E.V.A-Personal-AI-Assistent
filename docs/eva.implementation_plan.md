# E.V.A. — Evolving Virtual Assistant: Master Architecture & Implementation Plan

> [!NOTE]
> **Aligned with [descussion.md](file:///e:/E.V.A/docs/descussion.md) & Your Current Setup**
> This plan preserves **every core requirement** from your original design—a child-like personal brain that grows with you, solves all 7 Windows pain points, acts as a continuous background guardian, consults external AIs when needed (with multi-account/profile fallback), serves as your Coding Buddy, and improves its own weights periodically via Cloud LoRA—grounded in your verified `D:\PersonalAI` Vulkan setup (**Qwen3-1.7B @ 53+ tok/s, 4K context**) and your existing Rust core in `e:\E.V.A`.

---

## 1. Gap Check: Original Vision vs. What Exists Today

| Requirement from `docs\descussion.md` | Status in `e:\E.V.A` Today | Target in This Plan |
| :--- | :--- | :--- |
| **1. Rust-first core + allowlisted OS tools (no raw shell)** | ✅ Core loop + `PolicyGate` + `audit_log` built | Keep & expand into full **Authority Controller** (Levels 0–6) |
| **2. Continuous conversation without holding every token in RAM** | ⚠️ Only RAM sliding window (`trim_history_to_budget`) | **4-Tier Memory** (`L1` RAM window + `L2` rolling summary + `L3` disk transcript + `L4` semantic/procedural) |
| **3. "Child brain" that learns habits, facts & rules automatically** | ⚠️ Manual `eva remember` / tool calls only | **Automatic Knowledge Extractor + Validator** + **Personal World Model** (`Owner`, `PC`, `Projects`, `Dependencies`) |
| **4. Reusable Skills / Multi-Step Workflows (`Brain\Skills`)** | ❌ Not built yet | **Rust Workflow Engine** (`Task → Step → Condition → Permission → Verify → Recovery`) + versioned skills (`discovered → approved → active`) |
| **5. Solve the 7 Windows Problems (C: space, updates, dupes, bloat, notice everything, protect work)** | ⚠️ Read-only `status`, `temp`, `dupes`, `check_service` CLI | **Continuous Background Watchdog**, **Work Modes** (`Dev`, `Quiet`, `Media`), **Work Sessions**, and **Quarantine-First** cleanup (`eva restore`) |
| **6. Local Knowledge / RAG (`Brain\Knowledge`)** | ⚠️ Empty `D:\PersonalAI\Brain\Knowledge` | **SQLite FTS5 Knowledge Index** immediately (0 MB VRAM), optional CPU vector search later |
| **7. Coding Buddy + Cloud AI Consultation + Account Switching on Limits** | ❌ Not built yet | **Intelligence Router** + **Multi-Profile Provider Manager** (OpenAI/Gemini/Claude/Remote) + **Consultation History** + **Git-worktree Coding Companion** |
| **8. Periodic Real Brain Improvement (LoRA Training)** | ❌ Not built yet | **`feedback` + `training_examples` curation** → Python Cloud **QLoRA** worker → **GGUF LoRA** loaded directly via `llama-server.exe --lora` |
| **9. Desktop Interface + Voice** | ⚠️ CLI (`eva.exe`) only | Workspace split: `eva-core` library → `eva-daemon` (background) → **Tauri 2 UI** (with Cargo/target off `C:`) → Voice (`Whisper.cpp` + `Piper`) |

---

## 2. How E.V.A.'s Architecture Works Together

```mermaid
flowchart TD
    UI["Interfaces: CLI · Background Tray · Tauri 2 UI · Voice"] --> ROUTER["Intelligence Router & Brain Controller"]

    subgraph BRAIN["E.V.A. Brain (D:\\PersonalAI\\Brain)"]
        WM["Personal World Model (Owner, PC, Projects, Relations)"]
        L123["Continuous Chat: L1 RAM Window -> L2 Rolling Summary -> L3 Full Transcript (SQLite FTS5)"]
        MEM["4-Type Memory: Personal · Episodic · Semantic · Procedural"]
        RAG["Knowledge Base (Brain\\Knowledge + FTS5)"]
        SKILLS["Skill Registry (Brain\\Skills: discovered -> approved -> active)"]
    end

    ROUTER <--> BRAIN
    ROUTER -->|"Everyday OS / Memory"| LOCAL["Local Brain: Qwen3-1.7B Vulkan (127.0.0.1:18080, 53+ tok/s) + Optional GGUF LoRA"]
    ROUTER -->|"Hard Coding / Research (with Redaction Gate)"| CLOUD["External Consultants: OpenAI · Gemini · Claude · Web Research"]
    CLOUD -->|"Limit Hit -> Prompt User to Switch Profile"| CLOUD
    CLOUD -->|"Verified Lesson Saved"| CONS["Consultation History + Feedback Dataset"]

    ROUTER --> ENGINE["Rust Workflow & Policy Engine (Levels 0-6 + Global Stop)"]
    ENGINE --> OS["7 Windows Guardian Modules: Storage · File Integrity + Quarantine · Process · Watchdog · Work Sessions · Coding Buddy"]
    OS -->|"Outcomes & Corrections"| LEARN["Knowledge Extractor + Training Curator"]
    LEARN -->|"Immediate"| MEM
    LEARN -->|"Periodic Cloud QLoRA"| TRAIN["Python Cloud Trainer -> Evaluated GGUF LoRA Adapter"]
    TRAIN -->|"Approved Version (--lora)"| LOCAL
```

---

## 3. Solving Continuous Conversation + Small 4K Context Without Keeping Every Token in RAM

This directly solves how `Qwen3-1.7B` (`-c 4096 -ctk q8_0 -ctv q8_0`) stays fast (`~53 tok/s`) across endless conversations and reboots:

1. **L0 — Frozen System + Tool Prefix (~780 tok, 100% KV-cached):** Static rules and allowlisted tool schemas never change, so `llama-server` keeps them cached across turns.
2. **L1 — Ephemeral Working Window in RAM (last 3–4 turns, ~700–1,000 tok):**
   * Raw JSON tool outputs (`get_running_processes`, `scan_storage`) exist **only during the active turn**. Once E.V.A. replies, the raw JSON is archived to `audit_log` / `messages` in SQLite, and L1 keeps only `[Tools used: ...] <final answer>`. That eliminates ~70–80% of multi-turn token bloat.
3. **L2 — Rolling Session Summary (`conversations.summary` in SQLite, ~150–250 tok):**
   * When L1 exceeds 4 turns or `~1,800` tokens, the oldest 2–3 evicted turns are folded into a compact rolling summary (via a fast ~2s non-thinking `1.7B` summary call, with a deterministic Rust fallback if busy/offline).
4. **L3 — Unlimited Full Transcript on `D:` (`messages` + `messages_fts`, 0 RAM):**
   * Every single turn across days/months is persisted immediately to `D:\PersonalAI\Brain\Database\eva.db` and indexed by SQLite **FTS5**. `eva chat` auto-resumes by loading **only L2 summary + last 3 turns** (~600 tokens).
5. **L4 — Selective Long-Term Recall & World Model (~150–250 tok):**
   * `recall_memory` searches `memories_fts`, `messages_fts`, `projects`, `skills`, and `work_sessions` on demand using FTS5 `bm25` (**0 MB VRAM, <5 ms**).

---

## 4. Mapping Your `D:\PersonalAI` Folders to Real Capabilities

| Directory on `D:` | Exact Role in E.V.A. |
| :--- | :--- |
| `D:\PersonalAI\Runtime\llama.cpp-vulkan` | Primary GPU brain runtime (`Qwen3-1.7B` @ `53+ tok/s`) |
| `D:\PersonalAI\Runtime\llama.cpp` | CPU fallback runtime |
| `D:\PersonalAI\Models\Qwen3` + `Adapters\` | Base GGUF model + versioned GGUF LoRA adapters (`v1.0`, `v1.1`, `active-model.json`) |
| `D:\PersonalAI\Brain\Database\eva.db` | SQLite + FTS5: conversations, messages, memories, world model, skills, audits, feedback, training examples, model versions |
| `D:\PersonalAI\Brain\Knowledge` | Technical docs, PowerShell/Windows guides, project notes, troubleshooting logs indexed for RAG |
| `D:\PersonalAI\Brain\Memory` | Human-inspectable exports / snapshots of Personal World Model & consultations |
| `D:\PersonalAI\Brain\Skills` | Versioned JSON/TOML workflow definitions (`prepare_java_dev.json`, `work_mode_quiet.json`, etc.) |
| `D:\PersonalAI\Backups\Quarantine` | Recoverable quarantine storage + restore manifests for temp/duplicate cleanups |
| `D:\PersonalAI\Logs` | Background watchdog diffs, session logs, consultation records |
| `D:\PersonalAI\Cache` | Cargo & temp build caches (keeping `C:` clean) |

---

## 5. Phased Implementation Plan

### Phase 1 — Continuous Memory, Personal World Model & Skill Engine *(Next)*
> *Turns E.V.A. from a stateless CLI into a continuous personal brain that remembers conversations and learns workflows like a child.*

1. **Workspace Refactor (`e:\E.V.A`):** Split into a Cargo workspace (`eva-core` library + `eva-cli` binary) so the future background daemon and Tauri 2 UI share the exact same Rust engine with zero duplicated logic.
2. **Continuous Conversation & Unlimited Disk Memory ([memory.rs](file:///e:/E.V.A/src/memory.rs), [agent.rs](file:///e:/E.V.A/src/agent.rs)):**
   * Add `conversations`, `messages`, `messages_fts` (`FTS5`), `world_facts`, `skills`, `skill_steps`, and `feedback` tables to `eva.db`.
   * Implement L1 tool-JSON collapsing, L1→L2 rolling compaction, error rollback, auto-resuming `eva chat` (`--new`, `/new`, `/clear`, `/summary`), and unified `recall_memory` across past chats + facts + sessions.
3. **Automatic Knowledge Extractor & Personal World Model:**
   * After each turn, extract candidate facts/preferences/project links (`ETec` → `Java` → `IntelliJ` → `MySQL`) with `source`, `confidence`, and `approval_status` (`inferred` vs `user_approved`).
   * Normalize protected-app matching (`intellij_idea` ↔ `IntelliJ IDEA` ↔ `idea64.exe`).
4. **Rust Workflow & Skill Engine (`Brain\Skills`):**
   * Implement `Task` → `Step` → `Condition` → `Permission` → `Verify` → `Recovery`.
   * Support versioned skills (`discovered → proposed → tested → approved → active`) stored in `D:\PersonalAI\Brain\Skills`.
   * Add **Feedback capture** (`eva correct`, 👍/👎 in chat) so corrections immediately save rules **and** create candidate rows in `training_examples`.

---

### Phase 2 — Controlled OS Automation, Work Modes & Quarantine Safety
> *Solves your 7 daily Windows problems with full control and zero destructive risk.*

1. **Authority Controller (Permission Levels 0–6 + Global Stop):**
   * **Levels 0–1 (Auto):** Monitoring, disk/process/service reads, duplicate/temp scanning.
   * **Level 2 (`Y/N` Confirmation or Approved Skill):** `launch_application` (allowlisted apps & registered projects like IntelliJ + `ETec`), `close_application` (hard-blocked against `protected_apps` in Rust), `start_service` / `stop_service` (explicitly allowlisted dev services like `MySQL80`).
   * **Levels 3–6 (Strict Approval + Recovery):** Quarantine cleanup, startup item toggles, Windows Active Hours / Work Mode settings. Never auto-disable Defender or critical OS security services.
2. **File Integrity & Quarantine Guardian (`D:\PersonalAI\Backups\Quarantine`):**
   * Upgrade duplicate/temp tools with **Quarantine-first moves** + SQLite restore manifest (`eva restore <batch_id>`), plus project-backup comparison so `ETec_Backup_1.zip` vs `2.zip` are never confused.
3. **Work Modes (`Dev Mode`, `Quiet Mode`, `Media Mode`):**
   * Pre-built + learnable workflows: e.g., **Dev Mode** checks MySQL, launches IntelliJ + `ETec`, sets Windows Active Hours, and flags non-essential background hogs (`Discord`, `Steam`, updaters).

---

### Phase 3 — Continuous Background Guardian, Watchdog & Local Knowledge (RAG)
> *Solves Problem #1 ("forgot what I did") and Problem #6 ("even a fly can't fly without my notice").*

1. **Background Daemon (`eva-daemon`):**
   * Runs lightweight polling/watching on `D:` without keeping the LLM hot in VRAM unless queried (or connects to `llama-server` on `18080`).
   * Honors a **Global Stop** flag that pauses all automated actions immediately.
2. **System Watchdog (Snapshot Diffing & Alerts):**
   * Periodically diffs Windows startup entries (`HKCU`/`HKLM Run`), scheduled tasks, services, new background updaters (`wuauserv`, Chrome/Edge updaters), and `C:` free space—logging events to `D:\PersonalAI\Logs` and alerting you on unexpected changes.
3. **Automatic Work Sessions:**
   * Watches registered project folders (`ETec`, `Scanqivo`, `E.V.A.`) for modified files / `git status` + active dev tools so *"What was I doing yesterday?"* returns exact files, apps, and latest backup locations.
4. **Local RAG (`D:\PersonalAI\Brain\Knowledge`):**
   * Ingest `.md`/`.txt`/project docs/error logs into SQLite FTS5 chunk tables (`knowledge_chunks_fts`), feeding top snippets into E.V.A. during troubleshooting (*"Why isn't MySQL starting?"*).

---

### Phase 4 — Hybrid Intelligence Router, Multi-Profile Cloud Consultation & Coding Buddy
> *Gives your 1.7B brain external genius experts + coding partnership while keeping E.V.A. in charge.*

1. **`AIProvider` Trait & Multi-Profile Provider Manager:**
   * Unified trait supporting `LocalLlamaProvider`, `OpenAIProvider`, `GeminiProvider`, `ClaudeProvider`, and `CustomOpenAICompatibleProvider` (e.g., Colab/Kaggle/Groq endpoints).
   * Tracks per-profile status (`available`, `rate_limited`, `quota_exhausted`, `auth_required`). When a configured profile hits its limit, E.V.A. pauses and asks you to switch to another authorized profile/provider or fall back to local mode.
   * **Important boundary:** Uses official APIs / authorized endpoints + Windows Credential Manager + a **Mandatory Data Redaction & Preview Gate** (strips `.env`/secrets and shows outgoing context before sending). Never scrapes consumer web UIs or bypasses anti-bot/CAPTCHAs.
2. **Web Research & Consultation History:**
   * Fetches official documentation/search APIs, compares external AI suggestions against your local project environment, and records structured **`CONSULTATION #N`** outcomes in SQLite so E.V.A. retains what worked.
3. **Coding Buddy (`Development Companion`):**
   * Project scanner (`project_scanner`, `code_context`), isolated Git worktrees/branches (`patch_manager`), automated `cargo test` / Maven checks (`test_runner`), and diff explanations.

---

### Phase 5 — Desktop UI (`Tauri 2`), Voice & Periodic Cloud QLoRA Training
> *Completes the full personal companion and real weight evolution.*

1. **Tauri 2 Desktop Guardian UI (`src-tauri/`):**
   * Connects directly to `eva-core` / `eva-daemon` (System Authority dashboard, Global Stop toggle, Work Sessions view, Quarantine manager, Chat, Consultation viewer, Feedback 👍/👎 buttons). Built strictly with `CARGO_HOME` and `target` on `D:`/`E:`.
2. **Periodic Cloud QLoRA Training Pipeline (`training-worker/`):**
   * Exports anonymized, user-approved `training_examples` JSONL from `eva.db`.
   * Python `PEFT` + `TRL` QLoRA training script (run on Colab/Kaggle/RunPod) fine-tunes `Qwen3-1.7B` on your command style, tool selection, and workflows, exports GGUF LoRA (`convert_lora_to_gguf.py`), and runs an automated regression suite (extending our 10-case E.V.A. benchmark).
   * Downloads versioned adapter to `D:\PersonalAI\Models\Adapters\v1.x` and activates it cleanly via `llama-server.exe --lora <path>` with instant rollback in `model_versions`.
3. **Optional Local Voice:** `Whisper.cpp` (push-to-talk speech-to-text) + `Piper` (local TTS) on `D:\PersonalAI\Runtime`.

---

## Verification Across Phases

* **Phase 1:** `eva.cmd test` verifies non-destructive SQLite schema migration, FTS5 recall across past chat turns, L1 tool-JSON collapsing, compaction fallback, world-model fact approval, and skill state transitions; live stress test confirms 15+ turns on `-c 4096` without overflow and cross-restart resume.
* **Phase 2:** Verified policy unit tests blocking protected-app termination, interactive `Y/N` gating, and full quarantine-and-restore round-trip on test files.
* **Phases 3–5:** Watchdog diff tests, `AIProvider` failover/redaction tests, and fixed benchmark regression evaluation before activating any new GGUF LoRA adapter.
