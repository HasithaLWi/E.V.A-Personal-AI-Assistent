const EVA_IN_TAURI = Boolean(window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke);
const tInvoke = (cmd, args = {}) => window.__TAURI__.core.invoke(cmd, args);

hydrateEvaIcons();

let activeConvId = null;
let globalStop = false;
let lastPrompt = "";
let activeMoveBatchIds = new Set();
let activeQuarantineBatchIds = new Set();
let liveProgressEl = null;
let liveProgressSteps = [];

function reportStudioError(msg) {
  if (!EVA_IN_TAURI) return;
  tInvoke("log_ui_error", { msg: String(msg) }).catch(() => {});
}

window.addEventListener("error", ev => {
  const msg = `JS Error: ${ev.message || ev.error || "unknown"} (${ev.filename || ""}:${ev.lineno || 0})`;
  const tm = document.getElementById("topMeta");
  if (tm && tm.textContent === "Initializing...") tm.textContent = msg;
  reportStudioError(msg);
});
window.addEventListener("unhandledrejection", ev => {
  const msg = `Async Error: ${String(ev.reason || "rejected")}`;
  const cs = document.getElementById("chatStatus");
  if (cs) cs.textContent = msg;
  reportStudioError(msg);
});

if (!EVA_IN_TAURI) {
  document.querySelectorAll(".tauri-only").forEach(el => { el.style.display = "none"; });
}

function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, m => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;"
  }[m]));
}

function renderMarkdown(raw) {
  const safe = esc(raw);
  const withBlocks = safe.replace(/```(\w*)\n([\s\S]*?)```/g, (_, _lang, code) => `<pre><code>${code}</code></pre>`);
  return withBlocks
    .replace(/`([^`\n]+)`/g, "<code>$1</code>")
    .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>")
    .replace(/\n/g, "<br>");
}

async function httpJson(url, opts = {}) {
  const r = await fetch(url, opts);
  const data = await r.json();
  if (!r.ok) throw new Error(data.error || `HTTP ${r.status}`);
  return data;
}

function switchTab(name, btn) {
  document.querySelectorAll(".tab-pane").forEach(el => el.classList.remove("active"));
  document.querySelectorAll(".nav-btn").forEach(b => b.classList.remove("active"));
  const pane = document.getElementById(`tab-${name}`);
  if (pane) pane.classList.add("active");
  if (btn) btn.classList.add("active");

  if (name === "vault") { browseVault(""); loadQuarantineAndMoves(); }
  if (name === "guardian") loadGuardian();
  if (name === "brain") loadBrainData();
  if (name === "code") loadCodingData();
  if (name === "skills") loadCodingData();
  if (name === "cloud") loadCloudData();
  if (name === "train") loadTrainingModels();
}

function syncModelSelect(st) {
  const sel = document.getElementById("modelSelect");
  if (!sel || !EVA_IN_TAURI) return;
  const localModels = st.brain_process?.available_models || [];
  const cloudModels = st.cloud_models || [];
  const curActive = st.brain_process?.active_model || "";

  const opts = [];
  for (const m of localModels) {
    opts.push(`<option value="${esc(m.path)}">${esc(m.name)} (${m.size_gb} GB)</option>`);
  }
  for (const c of cloudModels) {
    opts.push(`<option value="${esc(c.id)}">Cloud: ${esc(c.name)}</option>`);
  }
  if (!opts.length) {
    opts.push(`<option value="">No models found under D:\\PersonalAI\\Models</option>`);
  }
  const nextHtml = opts.join("");
  if (sel.innerHTML !== nextHtml) sel.innerHTML = nextHtml;
  if (curActive && Array.from(sel.options).some(o => o.value === curActive)) {
    sel.value = curActive;
  }
}

async function onModelChange() {
  if (!EVA_IN_TAURI) return;
  const sel = document.getElementById("modelSelect");
  const target = sel.value;
  if (!target) return;
  sel.disabled = true;
  document.getElementById("chatStatus").textContent = "Switching model...";
  try {
    const st = await tInvoke("select_model_ui", { target, mode: "vulkan" });
    document.getElementById("chatStatus").textContent = st.note || "Model switched.";
    await refreshStatus();
  } catch (e) {
    document.getElementById("chatStatus").textContent = `Model switch error: ${String(e)}`;
  } finally {
    sel.disabled = false;
  }
}

async function refreshStatus() {
  try {
    const st = EVA_IN_TAURI ? await tInvoke("get_studio_status") : await httpJson("/api/status");
    globalStop = !!st.global_stop;
    const bp = document.getElementById("brainPill");
    const online = !!st.llm_online;
    bp.textContent = online ? "Brain: ONLINE" : (st.brain_process ? `Brain: ${st.brain_process.note}` : "Brain: OFFLINE");
    bp.className = "badge " + (online ? "ok" : "warn");

    const sp = document.getElementById("stopPill");
    sp.textContent = globalStop ? "GLOBAL STOP" : "Authority: Normal";
    sp.className = "badge " + (globalStop ? "bad" : "ok");

    const sb = document.getElementById("btnGlobalStop");
    sb.textContent = globalStop ? "Resume" : "Global Stop";
    sb.className = "sm " + (globalStop ? "ok" : "danger");

    document.getElementById("topMeta").textContent =
      `RAM ${st.ram_used_gb}/${st.ram_total_gb} GB • C: ${(st.drives?.[0]?.free_gb ?? "-")} GB free`;

    syncModelSelect(st);

    if (st.drives && document.getElementById("driveList")) {
      document.getElementById("driveList").innerHTML = st.drives.map(d =>
        `<div class="row"><span>${esc(d.mount)} (${d.free_percent}%)</span><span class="badge ${d.low_space_warning ? "bad" : "ok"}">${d.free_gb} / ${d.total_gb} GB</span></div>`
      ).join("");
    }
    if (st.top_processes && document.getElementById("procList")) {
      document.getElementById("procList").innerHTML = st.top_processes.map(p =>
        `<div class="row">
          <span>${esc(p.name)} <span class="mono">(${p.instances} proc, ${p.total_memory_mb} MB)</span></span>
          <span>
            ${p.protected ? `<span class="badge ok">Protected</span>` :
              `<button class="sm" onclick="protectApp('${esc(p.name)}')">Protect</button> <button class="sm danger" onclick="closeApp('${esc(p.name)}')">Close</button>`}
          </span>
        </div>`
      ).join("");
    }
  } catch (e) {
    const msg = String(e?.message || e);
    document.getElementById("topMeta").textContent = msg;
    reportStudioError(`refreshStatus: ${msg}`);
  }
}

async function startBrain(mode) {
  if (!EVA_IN_TAURI) return;
  const st = await tInvoke("start_local_brain", { mode });
  document.getElementById("chatStatus").textContent = st.note || "Starting brain...";
  setTimeout(refreshStatus, 1200);
}

async function stopBrain() {
  if (!EVA_IN_TAURI) return;
  const st = await tInvoke("stop_local_brain");
  document.getElementById("chatStatus").textContent = st.note || "Stopped brain.";
  await refreshStatus();
}

async function toggleStop() {
  if (EVA_IN_TAURI) await tInvoke("toggle_global_stop", { stop: !globalStop });
  else await httpJson(globalStop ? "/api/resume" : "/api/stop", { method: "POST" });
  await refreshStatus();
}

// --- TAB 1: CHAT, IN-CHAT PROGRESS & RESTORE ---
function appendBubble(role, text, extraHtml = "") {
  const box = document.getElementById("chatMessages");
  const div = document.createElement("div");
  div.className = `msg ${role}`;
  div.innerHTML = `<div>${renderMarkdown(text)}</div>${extraHtml}`;
  box.appendChild(div);
  box.scrollTop = box.scrollHeight;
  return div;
}

function buildRestoreHtmlForText(text) {
  const hits = new Set();
  const orgRe = /\borg-\d{8}-\d{6}-\d+\b/g;
  const qRe = /\bq-\d{8}-\d{6}-\d+\b/g;
  for (const m of String(text || "").matchAll(orgRe)) hits.add(m[0]);
  for (const m of String(text || "").matchAll(qRe)) hits.add(m[0]);
  if (!hits.size) return "";

  const out = [];
  for (const bid of hits) {
    const isOrg = bid.startsWith("org-");
    const isActive = isOrg ? activeMoveBatchIds.has(bid) : activeQuarantineBatchIds.has(bid);
    if (isActive) {
      out.push(`<div class="restore-bar" data-batch="${esc(bid)}">
        <span class="mono">Batch <strong>${esc(bid)}</strong> moved files safely</span>
        <button class="sm ok" onclick="restoreBatchFromChat('${esc(bid)}', this.closest('.restore-bar'))">${evaIcon("restore", 12)} Restore Files</button>
      </div>`);
    } else {
      out.push(`<div class="restore-bar"><span class="mono">Batch ${esc(bid)}</span><span class="badge ok">${evaIcon("check", 11)} Restored</span></div>`);
    }
  }
  return out.join("");
}

async function restoreBatchFromChat(batchId, barEl) {
  try {
    if (barEl) {
      const btn = barEl.querySelector("button");
      if (btn) { btn.disabled = true; btn.textContent = "Restoring..."; }
    }
    if (batchId.startsWith("org-")) {
      const res = EVA_IN_TAURI
        ? await tInvoke("undo_organize_ui", { batchId })
        : await httpJson("/api/organize/undo", {
            method: "POST", headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ batch_id: batchId })
          });
      activeMoveBatchIds.delete(batchId);
      if (barEl) barEl.innerHTML = `<span class="mono">Batch ${esc(batchId)}</span><span class="badge ok">${evaIcon("check", 11)} Restored ${res.restored ?? 0} file(s)</span>`;
    } else {
      const res = EVA_IN_TAURI
        ? await tInvoke("restore_quarantine_ui", { batchId })
        : await httpJson("/api/quarantine/restore", {
            method: "POST", headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ batch_id: batchId })
          });
      activeQuarantineBatchIds.delete(batchId);
      if (barEl) barEl.innerHTML = `<span class="mono">Batch ${esc(batchId)}</span><span class="badge ok">${evaIcon("check", 11)} Restored ${res.restored ?? 0} item(s)</span>`;
    }
    await refreshStatus();
  } catch (e) {
    if (barEl) barEl.innerHTML += `<span class="badge bad">${esc(e?.message || e)}</span>`;
  }
}

async function loadChat() {
  try {
    const data = EVA_IN_TAURI ? await tInvoke("get_chat_history") : await httpJson("/api/chat/history");
    activeConvId = data.conversation_id;
    activeMoveBatchIds = new Set((data.active_move_batches || []).map(b => b.batch_id));
    activeQuarantineBatchIds = new Set(data.active_quarantine_batches || []);

    const cl = document.getElementById("convList");
    const convs = data.conversations || [{ id: data.conversation_id, title: data.title || `Session #${data.conversation_id}` }];
    cl.innerHTML = convs.map(c =>
      `<div class="conv-item ${c.id === activeConvId ? "active" : ""}" onclick="switchConv(${c.id})">
        <span>${esc(c.title)}</span>
      </div>`
    ).join("");

    const box = document.getElementById("chatMessages");
    box.innerHTML = "";
    const pendingList = data.pending_actions || [];
    let prevU = "";
    for (const m of (data.messages || [])) {
      if (m.role === "user") {
        prevU = m.content;
        lastPrompt = m.content;
        appendBubble("user", m.content);
      } else {
        const restoreHtml = buildRestoreHtmlForText(m.content);
        const footer = `<div class="msg-footer">
          ${m.tool_summary ? `<span class="mono">tools: ${esc(m.tool_summary)}</span>` : ""}
          <button class="sm ok" data-p="${esc(prevU)}" onclick="sendFeedback('good', this.dataset.p)" title="Good reply">${evaIcon("thumbsUp", 12)}</button>
          <button class="sm danger" data-p="${esc(prevU)}" onclick="sendFeedback('bad', this.dataset.p)">${evaIcon("thumbsDown", 12)} Fix</button>
        </div>`;
        appendBubble("assistant", m.content, restoreHtml + footer);
      }
    }
    for (const p of pendingList) {
      appendBubble("assistant", `Pending approval: **${p.target}** (\`${p.action}\`)`, buildPendingHtml(p));
    }
  } catch (e) {
    const msg = String(e?.message || e);
    document.getElementById("chatStatus").textContent = `Chat error: ${msg}`;
    reportStudioError(`loadChat: ${msg}`);
  }
}

function buildPendingHtml(p) {
  return `<div class="action-card" data-pid="${esc(p.proposal_id)}">
    <div><span class="badge warn">Level ${p.level}: ${esc(p.action)}</span> <strong>${esc(p.target)}</strong></div>
    <div class="mono">${esc(p.details)}</div>
    <div class="toolbar" style="margin:0">
      <button class="sm ok" onclick="resolveAction('${esc(p.proposal_id)}', true, this.closest('.action-card'))">Approve</button>
      <button class="sm danger" onclick="resolveAction('${esc(p.proposal_id)}', false, this.closest('.action-card'))">Deny</button>
    </div>
  </div>`;
}

async function resolveAction(proposalId, approve, el) {
  const res = EVA_IN_TAURI
    ? await tInvoke("resolve_pending_action", { proposalId, approve })
    : await httpJson("/api/actions/resolve", {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ proposal_id: proposalId, approve })
      });
  if (el) {
    let extra = `<span class="badge ${approve ? "ok" : "warn"}">${esc(res.message)}</span>`;
    const m = String(res.message || "").match(/\b(org-\d{8}-\d{6}-\d+|q-\d{8}-\d{6}-\d+)\b/);
    if (approve && m) {
      const bid = m[1];
      if (bid.startsWith("org-")) activeMoveBatchIds.add(bid);
      else activeQuarantineBatchIds.add(bid);
      extra += buildRestoreHtmlForText(bid);
    }
    el.innerHTML = extra;
  }
  await refreshStatus();
}

async function switchConv(id) {
  if (!EVA_IN_TAURI) return;
  await tInvoke("switch_conversation", { id });
  await loadChat();
}

async function newChat() {
  if (EVA_IN_TAURI) await tInvoke("new_conversation", { title: null });
  else await httpJson("/api/chat/new", { method: "POST" });
  await loadChat();
}

function quickPrompt(txt) {
  document.getElementById("chatInput").value = txt;
  sendChat();
}

function onChatKey(ev) {
  if (ev.key === "Enter" && !ev.shiftKey) {
    ev.preventDefault();
    sendChat();
  }
}

function createLiveProgressBubble(initialLabel) {
  const box = document.getElementById("chatMessages");
  const div = document.createElement("div");
  div.className = "msg assistant progress-bubble";
  liveProgressSteps = [initialLabel];
  div.innerHTML = renderProgressInner(initialLabel, []);
  box.appendChild(div);
  box.scrollTop = box.scrollHeight;
  return div;
}

function renderProgressInner(current, past) {
  const pastHtml = past.length
    ? `<div class="progress-steps">${past.map(s => `<div>${evaIcon("check", 11)} ${esc(s)}</div>`).join("")}</div>`
    : "";
  return `<div class="progress-row">${evaIcon("spinner", 14, "eva-spin")} <span>${esc(current)}</span></div>${pastHtml}`;
}

function updateLiveProgress(detail) {
  if (!liveProgressEl || !detail) return;
  const last = liveProgressSteps[liveProgressSteps.length - 1];
  if (last === detail) return;
  const past = liveProgressSteps.slice(-3);
  liveProgressSteps.push(detail);
  liveProgressEl.innerHTML = renderProgressInner(detail, past);
  const box = document.getElementById("chatMessages");
  if (box) box.scrollTop = box.scrollHeight;
}

async function sendChat() {
  const inp = document.getElementById("chatInput");
  const text = inp.value.trim();
  if (!text) return;
  inp.value = "";
  lastPrompt = text;
  document.getElementById("btnSend").disabled = true;
  appendBubble("user", text);

  const thinkLevel = document.getElementById("thinkLevel")?.value || "off";
  const modelTarget = document.getElementById("modelSelect")?.value || null;
  document.getElementById("chatStatus").textContent = `Processing (think: ${thinkLevel})...`;
  liveProgressEl = createLiveProgressBubble("Starting turn...");

  try {
    const attachClipboard = document.getElementById("chkClipCtx").checked;
    const attachWindow = document.getElementById("chkWinCtx").checked;
    const res = EVA_IN_TAURI
      ? await tInvoke("send_chat_message", {
          message: text,
          thinkLevel,
          think: thinkLevel !== "off",
          modelTarget,
          attachClipboard,
          attachWindow
        })
      : await httpJson("/api/chat", {
          method: "POST", headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ message: text, think_level: thinkLevel })
        });

    if (liveProgressEl) { liveProgressEl.remove(); liveProgressEl = null; }

    let extra = buildRestoreHtmlForText(res.answer);
    if (res.pending_actions && res.pending_actions.length) {
      extra += res.pending_actions.map(buildPendingHtml).join("");
    }
    const badges = [];
    if (res.route_hint === "cloud_consult") badges.push(`<span class="badge warn">hint: cloud_consult</span>`);
    if (res.tool_trace && res.tool_trace.length) badges.push(`<span class="mono">${esc(res.tool_trace.join(" • "))}</span>`);
    extra += `<div class="msg-footer">
      ${badges.join(" ")}
      <button class="sm ok" data-p="${esc(text)}" onclick="sendFeedback('good', this.dataset.p)" title="Good reply">${evaIcon("thumbsUp", 12)}</button>
      <button class="sm danger" data-p="${esc(text)}" onclick="sendFeedback('bad', this.dataset.p)">${evaIcon("thumbsDown", 12)} Fix</button>
    </div>`;
    appendBubble("assistant", res.answer, extra);
    document.getElementById("chatStatus").textContent = `Ready (${res.speed_tps ? res.speed_tps.toFixed(1) + " t/s" : "done"}).`;
    if (EVA_IN_TAURI && document.getElementById("chkAutoSpeak").checked) {
      tInvoke("voice_speak_ui", { text: res.answer, play: true }).catch(() => {});
    }
    await loadChat();
    await refreshStatus();
  } catch (e) {
    if (liveProgressEl) { liveProgressEl.remove(); liveProgressEl = null; }
    document.getElementById("chatStatus").textContent = `Error: ${e.message || e}`;
    appendBubble("assistant", `Error: ${e.message || e}`);
  } finally {
    document.getElementById("btnSend").disabled = false;
    inp.focus();
  }
}

async function sendFeedback(rating, promptText) {
  let correction = null;
  if (rating === "bad") {
    correction = window.prompt("What should E.V.A. have done instead?");
    if (correction === null) return;
  }
  const res = EVA_IN_TAURI
    ? await tInvoke("submit_feedback", { conversationId: activeConvId, prompt: promptText || lastPrompt, rating, correction })
    : await httpJson("/api/feedback", {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ conversation_id: activeConvId, prompt: promptText || lastPrompt, rating, correction })
      });
  document.getElementById("chatStatus").textContent = `Saved feedback #${res.feedback_id}.`;
}

// --- TAB 2: D:\ VAULT, CLEANER & ORGANIZER ---
async function browseVault(rel) {
  document.getElementById("vaultBreadcrumb").textContent = `D:\\PersonalAI${rel ? "\\" + rel : ""}`;
  if (!EVA_IN_TAURI) {
    document.getElementById("vaultList").innerHTML = `<div class="mono">Vault folder browser runs inside E.V.A. Desktop Studio (or use CLI).</div>`;
    return;
  }
  try {
    const items = await tInvoke("browse_vault", { relPath: rel });
    document.getElementById("vaultList").innerHTML = items.map(it => {
      const childRel = rel ? `${rel}\\${it.name}` : it.name;
      const click = it.is_dir ? `data-rel="${esc(childRel)}" onclick="browseVault(this.dataset.rel)"` : "";
      const kb = it.is_dir ? "DIR" : `${(it.size_bytes / 1024).toFixed(1)} KB`;
      const icon = it.is_dir ? evaIcon("folder", 14) : evaIcon("file", 14);
      return `<div class="row" ${click} style="${it.is_dir ? "cursor:pointer" : ""}">
        <span style="display:inline-flex;align-items:center;gap:7px">${icon} ${esc(it.name)}</span><span class="mono">${kb}</span>
      </div>`;
    }).join("") || `<div class="mono">Empty folder.</div>`;
  } catch (e) {
    document.getElementById("vaultList").innerHTML = `<div class="mono">Error: ${esc(e?.message || e)}</div>`;
  }
}

async function cleanCacheTemp() {
  if (!EVA_IN_TAURI) return;
  const r = await tInvoke("clean_personalai_temp");
  document.getElementById("chatStatus").textContent = `Cleaned ${r.removed_entries} temp item(s) from D:\\PersonalAI\\Cache\\temp.`;
  await browseVault("Cache");
}

async function scanTemp() {
  const rep = EVA_IN_TAURI ? await tInvoke("scan_temp_storage", { path: null }) : null;
  if (!rep) return;
  document.getElementById("storageResults").innerHTML =
    `<div class="row"><strong>Temp total: ${rep.total_mb} MB (${rep.file_count} files)</strong></div>` +
    (rep.largest_files || []).slice(0, 8).map(f => `<div class="row"><span class="mono">${esc(f.path)}</span><span>${f.size_mb} MB</span></div>`).join("");
}

async function scanDupes() {
  const p = document.getElementById("dupePath").value.trim();
  if (!p || !EVA_IN_TAURI) return;
  try {
    const rep = await tInvoke("scan_duplicates", { path: p });
    document.getElementById("storageResults").innerHTML =
      `<div class="row"><strong>${rep.duplicate_group_count} duplicate group(s), ${rep.total_reclaimable_mb} MB reclaimable</strong></div>` +
      (rep.groups || []).map(g => `<div class="row"><span class="mono">${esc(g.paths.join(" | "))}</span><button class="sm danger" onclick="quarantineGroup(${esc(JSON.stringify(g.paths.slice(1)))})">Quarantine Extras</button></div>`).join("");
  } catch (e) {
    document.getElementById("storageResults").innerHTML = `<div class="mono">Error: ${esc(e?.message || e)}</div>`;
  }
}

async function quarantineGroup(paths) {
  await tInvoke("quarantine_files_ui", { paths, reason: "duplicate cleanup" });
  await loadQuarantineAndMoves();
}

async function organizeFolder() {
  const dir = document.getElementById("orgDir").value.trim();
  if (!dir) return;
  try {
    const rep = EVA_IN_TAURI
      ? await tInvoke("organize_folder_ui", { dir, reason: "studio organize" })
      : await httpJson("/api/organize", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ dir }) });
    document.getElementById("chatStatus").textContent = `Organized ${rep.moved_count} file(s) -> batch ${rep.batch_id}`;
    await loadQuarantineAndMoves();
  } catch (e) {
    document.getElementById("chatStatus").textContent = `Organize error: ${esc(e?.message || e)}`;
  }
}

async function loadQuarantineAndMoves() {
  const data = EVA_IN_TAURI ? await tInvoke("list_quarantine_and_moves") : { quarantine: await httpJson("/api/quarantine"), file_moves: await httpJson("/api/organize/moves") };
  const qHtml = (data.quarantine || []).map(b =>
    `<div class="row"><span>Quarantine ${esc(b.batch_id)} (${b.file_count} files, ${b.status})</span>
      ${b.status === "active" && EVA_IN_TAURI ? `<button class="sm ok" onclick="restoreQ('${esc(b.batch_id)}')">Restore</button>` : ""}</div>`
  ).join("");
  const seenOrg = new Set();
  const orgBars = [];
  for (const m of (data.file_moves || [])) {
    if (m.status === "moved" && !seenOrg.has(m.batch_id)) {
      seenOrg.add(m.batch_id);
      orgBars.push(`<div class="row"><span>Move Batch ${esc(m.batch_id)}</span>${EVA_IN_TAURI ? `<button class="sm ok" onclick="undoOrg('${esc(m.batch_id)}')">${evaIcon("restore", 12)} Undo</button>` : ""}</div>`);
    }
  }
  const mHtml = (data.file_moves || []).slice(0, 8).map(m =>
    `<div class="row"><span class="mono">${esc(m.batch_id)}: ${esc(m.source_path)} -> ${esc(m.dest_path)}</span><span class="badge">${esc(m.status)}</span></div>`
  ).join("");
  document.getElementById("quarantineList").innerHTML = orgBars.join("") + qHtml + mHtml || `<div class="mono">No quarantine or move records.</div>`;
}

async function undoOrg(batchId) {
  await tInvoke("undo_organize_ui", { batchId });
  await loadQuarantineAndMoves();
}

async function restoreQ(batchId) {
  await tInvoke("restore_quarantine_ui", { batchId });
  await loadQuarantineAndMoves();
}

// --- TAB 3: GUARDIAN, WINDOWS & APPS ---
async function loadGuardian() {
  await refreshStatus();
  if (EVA_IN_TAURI) {
    const g = await tInvoke("get_guardian_data");
    document.getElementById("watchdogList").innerHTML = (g.watchdog || []).map(e =>
      `<div class="row"><span>${esc(e.summary)}</span><span class="badge ${e.severity === "warn" ? "warn" : "ok"}">${esc(e.category)}</span></div>`
    ).join("");
    document.getElementById("winList").innerHTML = (g.open_windows || []).map(w =>
      `<div class="row"><span>${esc(w.title)} <span class="mono">(${esc(w.process_name)})</span></span>
        <span>
          <button class="sm" onclick="pinWin(${w.hwnd}, ${!w.is_topmost})">${w.is_topmost ? "Unpin" : "Pin"}</button>
          <button class="sm" onclick="snapWin(${w.hwnd}, 'left')">L</button>
          <button class="sm" onclick="snapWin(${w.hwnd}, 'right')">R</button>
        </span></div>`
    ).join("");
    document.getElementById("allowedAndDevices").innerHTML =
      (g.devices || []).map(d => `<div class="row"><span class="badge warn">${esc(d.kind)}</span><span>${esc(d.name)}</span></div>`).join("") +
      (g.allowed_apps || []).map(a => `<div class="row"><span>${esc(a.description)} <span class="mono">(${esc(a.alias)})</span></span><span class="mono">${esc(a.executable)}</span></div>`).join("");
  } else {
    const wd = await httpJson("/api/watchdog");
    document.getElementById("watchdogList").innerHTML = wd.map(e =>
      `<div class="row"><span>${esc(e.summary)}</span><span class="badge ${e.severity === "warn" ? "warn" : "ok"}">${esc(e.category)}</span></div>`
    ).join("");
  }
}

async function runWatchdog() {
  if (EVA_IN_TAURI) await tInvoke("run_watchdog_now");
  else await httpJson("/api/watchdog/tick", { method: "POST" });
  await loadGuardian();
}

async function discoverApps() {
  const apps = EVA_IN_TAURI ? await tInvoke("discover_installed_apps") : await httpJson("/api/apps/discover");
  document.getElementById("discoveredApps").innerHTML = apps.map(a =>
    `<div class="row"><span>${esc(a.name)} <span class="mono">(${esc(a.alias)})</span></span>
      <button class="sm ok" onclick="allowApp('${esc(a.alias)}','${esc(a.executable.replace(/\\/g,"\\\\"))}','${esc(a.name)}')">Allow</button></div>`
  ).join("");
}

async function allowApp(alias, executable, name) {
  if (EVA_IN_TAURI) await tInvoke("allow_app_ui", { alias, executable, name });
  else await httpJson("/api/apps/allow", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ alias, executable, name }) });
  await loadGuardian();
}

async function protectApp(name) { await tInvoke("protect_app_ui", { name, reason: "User protected from Guardian tab" }); await refreshStatus(); }
async function closeApp(target) { await tInvoke("close_process_ui", { target }); await refreshStatus(); }
async function pinWin(hwnd, topmost) { await tInvoke("pin_window_ui", { hwnd, topmost }); await loadGuardian(); }
async function snapWin(hwnd, preset) { await tInvoke("snap_window_ui", { hwnd, preset }); }
async function resetWindows() { await tInvoke("restore_all_windows_ui"); await loadGuardian(); }

// --- TAB 4: BRAIN, WORLD MODEL & RAG ---
async function loadBrainData() {
  const d = EVA_IN_TAURI ? await tInvoke("get_brain_data") : { world_facts: await httpJson("/api/world"), memories: [], knowledge_docs: [] };
  document.getElementById("worldList").innerHTML = (d.world_facts || []).map(f =>
    `<div class="row"><span><strong>${esc(f.subject)}.${esc(f.predicate)}</strong> = ${esc(f.object_value)}</span>
      <span>${f.approval_status === "inferred_pending"
        ? `<button class="sm ok" onclick="approveFact(${f.id}, 'verified_user')">Approve</button> <button class="sm danger" onclick="approveFact(${f.id}, 'rejected')">Reject</button>`
        : `<span class="badge ok">${esc(f.approval_status)}</span>`}</span></div>`
  ).join("") || `<div class="mono">No facts yet.</div>`;
  document.getElementById("memoryList").innerHTML = (d.memories || []).map(m =>
    `<div class="row"><span>[${esc(m.kind)}] ${esc(m.key)}</span><span class="mono">${esc(m.value)}</span></div>`
  ).join("");
  document.getElementById("ragList").innerHTML = (d.knowledge_docs || []).map(p =>
    `<div class="row"><span class="mono">${esc(p)}</span></div>`
  ).join("");
}

async function approveFact(id, status) {
  if (EVA_IN_TAURI) await tInvoke("approve_world_fact", { id, status });
  else await httpJson("/api/world/approve", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ id }) });
  await loadBrainData();
}

async function addWorldFact() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("add_world_fact_ui", {
    category: document.getElementById("wfCat").value,
    subject: document.getElementById("wfSub").value,
    predicate: document.getElementById("wfPred").value,
    value: document.getElementById("wfVal").value,
  });
  await loadBrainData();
}

async function saveKnowledgeNote() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("save_knowledge_note", {
    filename: document.getElementById("noteName").value,
    content: document.getElementById("noteBody").value,
  });
  await loadBrainData();
}

async function searchRag() {
  if (!EVA_IN_TAURI) return;
  const hits = await tInvoke("search_knowledge_ui", { query: document.getElementById("ragQuery").value });
  document.getElementById("ragList").innerHTML = hits.map(h =>
    `<div class="row"><span><strong>${esc(h.path)}</strong><br><span class="mono">${esc(h.content.slice(0,180))}</span></span></div>`
  ).join("") || `<div class="mono">No hits.</div>`;
}

async function runBrainGc() {
  if (!EVA_IN_TAURI) return;
  const rep = await tInvoke("run_brain_gc_ui");
  document.getElementById("chatStatus").textContent = `Brain GC complete: pruned ${rep.chatter_messages_pruned} chatter, ${rep.old_messages_pruned} old msgs.`;
  await loadBrainData();
}

// --- TAB 5 & 6: CODING & SKILLS ---
async function loadCodingData() {
  const d = EVA_IN_TAURI ? await tInvoke("get_coding_data") : { projects: [], sessions: await httpJson("/api/sessions"), skills: await httpJson("/api/skills") };
  document.getElementById("projList").innerHTML = (d.projects || []).map(p =>
    `<div class="row"><span><strong>${esc(p.name)}</strong> (${esc(p.language || "-")})</span><span class="mono">${esc(p.path)}</span></div>`
  ).join("") || `<div class="mono">No projects registered.</div>`;
  document.getElementById("sessionList").innerHTML = (d.sessions || []).map(s =>
    `<div class="row"><span>[${esc(s.project_name || "general")}] ${esc(s.summary)}</span></div>`
  ).join("") || `<div class="mono">No sessions yet.</div>`;
  document.getElementById("skillList").innerHTML = (d.skills || []).map(s =>
    `<div class="row"><span><strong>${esc(s.name)}</strong> <span class="mono">(${esc(s.status)})</span></span>
      ${EVA_IN_TAURI ? `<button class="sm primary" onclick="runSkill('${esc(s.id)}')">Run</button>` : ""}</div>`
  ).join("");
}

async function addProject() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("add_project_ui", {
    name: document.getElementById("projName").value,
    path: document.getElementById("projPath").value,
    lang: document.getElementById("projLang").value || null,
    ide: null,
  });
  await loadCodingData();
}

async function loadGitDiff() {
  if (!EVA_IN_TAURI) return;
  try {
    const d = await tInvoke("project_git_diff_ui", { path: document.getElementById("codeTarget").value, staged: false });
    document.getElementById("codeOutput").textContent = `${d.stat}\n\n${d.redacted_diff}`;
  } catch (e) {
    document.getElementById("codeOutput").textContent = `Error: ${e?.message || e}`;
  }
}

async function runTests() {
  if (!EVA_IN_TAURI) return;
  document.getElementById("codeOutput").textContent = "Running allowlisted test suite...";
  try {
    const r = await tInvoke("run_project_tests_ui", { path: document.getElementById("codeTarget").value });
    document.getElementById("codeOutput").textContent = `${r.runner} (succeeded=${r.succeeded})\n\n${r.output_preview}`;
  } catch (e) {
    document.getElementById("codeOutput").textContent = `Error: ${e?.message || e}`;
  }
}

async function runSkill(id) {
  try {
    const rep = await tInvoke("run_skill_ui", { id });
    document.getElementById("skillOutput").textContent = JSON.stringify(rep, null, 2);
  } catch (e) {
    document.getElementById("skillOutput").textContent = `Error: ${e?.message || e}`;
  }
}

// --- TAB 7: WEB SCRAPER & CLOUD ---
async function scrapeUrl() {
  const url = document.getElementById("scrapeUrl").value.trim();
  const headless = document.getElementById("chkHeadless").checked;
  const saveToRag = document.getElementById("chkScrapeRag").checked;
  document.getElementById("scrapeOutput").textContent = "Scraping public webpage...";
  try {
    const rep = EVA_IN_TAURI
      ? await tInvoke("scrape_webpage_ui", { url, headless, saveToRag })
      : await httpJson("/api/research/scrape", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ url, headless, save_to_rag: saveToRag }) });
    document.getElementById("scrapeOutput").textContent =
      `URL: ${rep.url} (headless_edge=${rep.used_headless_edge}, saved=${rep.saved_knowledge_path || "no"})\n\n${rep.markdown}`;
  } catch (e) {
    document.getElementById("scrapeOutput").textContent = `Error: ${e.message || e}`;
  }
}

async function loadCloudData() {
  const d = EVA_IN_TAURI ? await tInvoke("get_cloud_data") : { providers: [], consultations: await httpJson("/api/consultations") };
  document.getElementById("providerList").innerHTML = (d.providers || []).map(p =>
    `<div class="row"><span><strong>${esc(p.id)}</strong> (${esc(p.provider)} / ${esc(p.model)})</span><span class="badge ok">${esc(p.key_source)} • ${esc(p.status)}</span></div>`
  ).join("") || `<div class="mono">No provider profiles added.</div>`;
  document.getElementById("consultList").innerHTML = (d.consultations || []).map(c =>
    `<div class="row"><span>#${c.id} <strong>${esc(c.problem)}</strong> (${esc(c.provider_profile)})<br><span class="mono">${esc((c.external_advice || "").slice(0,140))}</span></span></div>`
  ).join("") || `<div class="mono">No consultations logged.</div>`;
}

async function addProvider() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("add_provider_ui", {
    id: document.getElementById("pvId").value,
    provider: document.getElementById("pvKind").value,
    label: document.getElementById("pvId").value,
    baseUrl: document.getElementById("pvUrl").value,
    model: document.getElementById("pvModel").value,
    apiKeyEnv: "",
  });
  await loadCloudData();
}

async function saveCredKey() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("set_provider_key_ui", {
    id: document.getElementById("keyProfId").value,
    secret: document.getElementById("keySecret").value,
  });
  document.getElementById("keySecret").value = "";
  await loadCloudData();
}

async function askCloud() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("consult_provider_ui", {
    profileId: document.getElementById("cProf").value,
    problem: document.getElementById("cProb").value,
    question: document.getElementById("cPrompt").value,
  });
  await loadCloudData();
}

// --- TAB 8: TRAINING, LORA & VOICE ---
async function loadTrainingModels() {
  const d = EVA_IN_TAURI ? await tInvoke("get_training_and_models") : { training_examples: [], models: (await httpJson("/api/models")).models, voice: null };
  document.getElementById("trainList").innerHTML = (d.training_examples || []).map(ex =>
    `<div class="row"><span>#${ex.id} ${esc(ex.instruction)} <span class="mono">(${esc(ex.source)})</span></span>
      <span class="badge ${ex.approved ? "ok" : "warn"}">${ex.approved ? "approved" : "pending"}</span></div>`
  ).join("") || `<div class="mono">No training examples curated yet.</div>`;
  document.getElementById("modelList").innerHTML = (d.models || []).map(m =>
    `<div class="row"><span><strong>${esc(m.version)}</strong> score=${m.eval_score} <span class="mono">${esc(m.adapter_path)}</span></span>
      ${m.status === "active" ? `<span class="badge ok">active</span>` : `<button class="sm" onclick="activateModel('${esc(m.version)}')">Activate</button>`}</div>`
  ).join("") || `<div class="mono">No LoRA adapters registered yet.</div>`;
  if (d.voice) {
    document.getElementById("voiceStatusBox").textContent =
      `Whisper STT: ${d.voice.whisper_ready ? "READY" : "Not installed"} (${(d.voice.whisper_models || []).length} model) • Piper TTS: ${d.voice.piper_ready ? "READY" : "Not installed"} (${(d.voice.piper_models || []).length} model)`;
  }
}

async function exportDataset() {
  const res = EVA_IN_TAURI ? await tInvoke("export_training_ui") : await httpJson("/api/training/export", { method: "POST" });
  document.getElementById("chatStatus").textContent = `Exported ${res.exported} training examples -> ${res.path}`;
}

async function registerModel() {
  if (!EVA_IN_TAURI) return;
  await tInvoke("register_and_activate_model", {
    version: document.getElementById("mVer").value,
    adapterPath: document.getElementById("mPath").value,
    score: parseFloat(document.getElementById("mScore").value || "0.9"),
    notes: "Registered via Studio",
  });
  await loadTrainingModels();
}

async function activateModel(version) {
  if (EVA_IN_TAURI) await tInvoke("activate_model_ui", { version });
  else await httpJson("/api/models/activate", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ version }) });
  await loadTrainingModels();
}

async function speakTest() {
  try {
    const wav = await tInvoke("voice_speak_ui", { text: document.getElementById("ttsText").value, play: true });
    document.getElementById("voiceStatusBox").textContent = `Played TTS -> ${wav}`;
  } catch (e) {
    document.getElementById("voiceStatusBox").textContent = `TTS error: ${e?.message || e}`;
  }
}

async function micListen() {
  if (!EVA_IN_TAURI) return;
  const btn = document.getElementById("btnMic");
  btn.disabled = true;
  document.getElementById("chatStatus").textContent = "Recording 5s microphone audio...";
  try {
    const txt = await tInvoke("voice_listen_ui", { seconds: 5 });
    document.getElementById("chatInput").value = txt;
    document.getElementById("chatStatus").textContent = "Transcribed audio ready.";
  } catch (e) {
    document.getElementById("chatStatus").textContent = `Mic/Whisper: ${e}`;
  } finally {
    btn.disabled = false;
  }
}

// --- FLOATDECK WINDOWS & CAPTURES ---
function minimizeToOrb() { if (EVA_IN_TAURI) tInvoke("switch_to_orb"); }
function openCompanion(kind) { if (EVA_IN_TAURI) tInvoke("open_companion_tool", { kind }); }

async function captureScreenNow() {
  if (!EVA_IN_TAURI) return;
  try {
    const cap = await tInvoke("capture_foreground_window_ui");
    showCaptureCard(cap);
  } catch (e) {
    document.getElementById("chatStatus").textContent = String(e);
  }
}

function showCaptureCard(cap) {
  const box = document.getElementById("capturePreviewBox");
  if (!box) return;
  box.innerHTML = `<div style="margin-top:8px">
    <div><strong>${esc(cap.title)}</strong> <button class="sm primary" onclick='pinSticky(${JSON.stringify(cap.title)}, ${JSON.stringify(cap.data_url)})'>Pin Sticky Note</button></div>
    <img src="${cap.data_url}" style="max-width:100%;border-radius:6px;margin-top:6px;border:1px solid var(--border)" />
  </div>`;
}

function pinSticky(title, imageDataUrl) {
  tInvoke("open_sticky_note", { title, imageDataUrl });
}

if (window.__TAURI__ && window.__TAURI__.event) {
  window.__TAURI__.event.listen("eva://capture-ready", ev => showCaptureCard(ev.payload));
  window.__TAURI__.event.listen("eva://chat-progress", ev => updateLiveProgress(ev.payload?.detail));
}

refreshStatus();
loadChat();
setInterval(refreshStatus, 12000);
