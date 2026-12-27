use crate::authority::{ActionProposal, ConfirmFn, PermissionLevel};
use crate::config::EvaConfig;
use crate::memory::{BrainStore, ProviderProfile};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

/// Builds a `ureq::Agent` configured with Windows SChannel (`native-tls`) so HTTPS requests
/// to official APIs (OpenAI, Gemini, Anthropic, crates.io, Stack Exchange, Wikipedia, Tavily) work.
pub fn build_https_agent(connect_secs: u64, read_secs: u64) -> Result<ureq::Agent> {
    let connector = native_tls::TlsConnector::new()
        .map_err(|e| anyhow!("Failed to initialize native TLS connector: {}", e))?;
    Ok(ureq::AgentBuilder::new()
        .tls_connector(Arc::new(connector))
        .timeout_connect(Duration::from_secs(connect_secs))
        .timeout_read(Duration::from_secs(read_secs))
        .user_agent("EVA-Personal-Assistant/0.3 (local official-API client)")
        .build())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderRequest {
    pub system: String,
    pub prompt: String,
    pub max_tokens: u32,
    pub temperature: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderResponse {
    pub provider_id: String,
    pub model: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ProviderHealth {
    Available,
    MissingKey,
    RateLimited,
    QuotaExhausted,
    AuthRequired,
    Unavailable(String),
}

pub trait AIProvider {
    fn id(&self) -> &str;
    fn generate(&self, req: &ProviderRequest) -> Result<ProviderResponse>;
    fn status(&self) -> ProviderHealth;
}

/// Strips obvious secrets, API keys, bearer tokens, private keys, and `.env`-style assignments
/// before showing the outgoing payload to the user for mandatory preview & approval.
pub fn redact_sensitive_text(input: &str) -> (String, usize) {
    let mut redactions = 0usize;
    let mut out_lines = Vec::new();
    let mut in_pem = false;

    for line in input.lines() {
        let lower = line.to_lowercase();
        if lower.contains("-----begin ") && lower.contains("private key-----") {
            in_pem = true;
            redactions += 1;
            out_lines.push("[REDACTED_PRIVATE_KEY_BLOCK]".to_string());
            continue;
        }
        if in_pem {
            if lower.contains("-----end ") {
                in_pem = false;
            }
            continue;
        }

        // Redact .env-style secret assignments
        let is_env_secret = [
            "api_key=",
            "apikey=",
            "secret=",
            "password=",
            "passwd=",
            "token=",
            "access_key=",
            "private_key=",
        ]
        .iter()
        .any(|k| lower.contains(k));
        if is_env_secret {
            if let Some(eq_idx) = line.find('=') {
                redactions += 1;
                out_lines.push(format!("{}=[REDACTED]", &line[..eq_idx]));
                continue;
            }
        }

        // Redact inline token prefixes
        let mut sanitized = String::new();
        for tok in line.split_whitespace() {
            let clean = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';'));
            let looks_secret = clean.starts_with("sk-")
                || clean.starts_with("AIza")
                || clean.starts_with("ghp_")
                || clean.starts_with("xoxb-");
            if looks_secret && clean.len() >= 16 {
                redactions += 1;
                sanitized.push_str("[REDACTED_KEY] ");
            } else {
                sanitized.push_str(tok);
                sanitized.push(' ');
            }
        }
        out_lines.push(sanitized.trim_end().to_string());
    }

    (out_lines.join("\n"), redactions)
}

/// Decides whether a request fits E.V.A.'s local brain or benefits from external consultation.
pub fn recommend_route(prompt: &str) -> &'static str {
    let lower = prompt.to_lowercase();
    let complex_signals = [
        "architecture",
        "design pattern",
        "refactor",
        "debug complex",
        "borrow checker",
        "lifetime error",
        "compare frameworks",
        "research",
    ];
    if complex_signals.iter().any(|k| lower.contains(k)) {
        return "cloud_consult";
    }
    let local_signals = [
        "disk", "drive", "ram", "memory", "process", "temp", "cache", "duplicate", "service",
        "mysql", "paint", "notepad", "quarantine", "backup", "session", "skill", "remember",
    ];
    if local_signals.iter().any(|k| lower.contains(k)) {
        return "local";
    }
    if prompt.len() > 350 {
        return "cloud_consult";
    }
    "local"
}

pub struct ProfiledHttpProvider {
    pub profile: ProviderProfile,
}

// --- Windows Credential Manager (native advapi32 FFI; zero extra crates) ---

pub fn cred_target_for(profile_id: &str) -> String {
    format!("EVA/{}", profile_id.trim())
}

#[cfg(windows)]
mod credman {
    use anyhow::{bail, Result};
    use std::ffi::c_void;
    use std::ptr;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    #[repr(C)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    struct CredentialW {
        flags: u32,
        cred_type: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CredentialW,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn write_secret(target: &str, user_name: &str, secret: &str) -> Result<()> {
        let mut target_w = to_wide(target);
        let mut user_w = to_wide(user_name);
        let mut bytes = secret.as_bytes().to_vec();
        if bytes.is_empty() || bytes.len() > 2560 {
            bail!("API key length must be between 1 and 2560 bytes.");
        }
        let cred = CredentialW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: target_w.as_mut_ptr(),
            comment: ptr::null_mut(),
            last_written: FileTime {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: bytes.len() as u32,
            credential_blob: bytes.as_mut_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: ptr::null_mut(),
            target_alias: ptr::null_mut(),
            user_name: user_w.as_mut_ptr(),
        };
        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            bail!("CredWriteW failed for '{}': {}", target, err);
        }
        Ok(())
    }

    pub fn read_secret(target: &str) -> Option<String> {
        let target_w = to_wide(target);
        let mut cred_ptr: *mut CredentialW = ptr::null_mut();
        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if ok == 0 || cred_ptr.is_null() {
            return None;
        }
        let result = unsafe {
            let cred = &*cred_ptr;
            if cred.credential_blob.is_null() || cred.credential_blob_size == 0 || cred.credential_blob_size > 2560 {
                None
            } else {
                let slice = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                );
                String::from_utf8(slice.to_vec()).ok()
            }
        };
        unsafe { CredFree(cred_ptr as *mut c_void) };
        result.filter(|s| !s.trim().is_empty())
    }

    pub fn delete_secret(target: &str) -> bool {
        let target_w = to_wide(target);
        unsafe { CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 }
    }
}

#[cfg(not(windows))]
mod credman {
    use anyhow::{bail, Result};
    pub fn write_secret(_target: &str, _user_name: &str, _secret: &str) -> Result<()> {
        bail!("Windows Credential Manager is only available on Windows.");
    }
    pub fn read_secret(_target: &str) -> Option<String> {
        None
    }
    pub fn delete_secret(_target: &str) -> bool {
        false
    }
}

pub fn store_provider_key(profile_id: &str, secret: &str) -> Result<()> {
    let clean_id = profile_id.trim();
    if clean_id.is_empty() {
        bail!("Profile id cannot be empty.");
    }
    credman::write_secret(&cred_target_for(clean_id), "eva-api-key", secret.trim())
}

pub fn read_provider_key_from_credman(profile_id: &str) -> Option<String> {
    credman::read_secret(&cred_target_for(profile_id))
}

pub fn delete_provider_key(profile_id: &str) -> bool {
    credman::delete_secret(&cred_target_for(profile_id))
}

/// Reports where a profile's API key is resolved from without ever returning the secret itself.
pub fn provider_key_source(profile: &ProviderProfile) -> &'static str {
    if profile.provider.eq_ignore_ascii_case("local") {
        return "local";
    }
    if read_provider_key_from_credman(&profile.id).is_some() {
        return "credman";
    }
    if !profile.api_key_env.trim().is_empty()
        && std::env::var(&profile.api_key_env)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .is_some()
    {
        return "env";
    }
    "missing"
}

impl ProfiledHttpProvider {
    fn read_key(&self) -> Option<String> {
        if let Some(k) = read_provider_key_from_credman(&self.profile.id) {
            return Some(k);
        }
        if self.profile.api_key_env.trim().is_empty() {
            return None;
        }
        std::env::var(&self.profile.api_key_env)
            .ok()
            .filter(|k| !k.trim().is_empty())
    }

    fn build_agent(&self) -> Result<ureq::Agent> {
        build_https_agent(10, 90)
    }
}

impl AIProvider for ProfiledHttpProvider {
    fn id(&self) -> &str {
        &self.profile.id
    }

    fn status(&self) -> ProviderHealth {
        if self.profile.provider != "local" && self.read_key().is_none() {
            return ProviderHealth::MissingKey;
        }
        match self.profile.status.as_str() {
            "rate_limited" => ProviderHealth::RateLimited,
            "quota_exhausted" => ProviderHealth::QuotaExhausted,
            "auth_required" => ProviderHealth::AuthRequired,
            "available" => ProviderHealth::Available,
            other => ProviderHealth::Unavailable(other.to_string()),
        }
    }

    fn generate(&self, req: &ProviderRequest) -> Result<ProviderResponse> {
        let agent = self.build_agent()?;
        let kind = self.profile.provider.to_lowercase();
        let base = self.profile.base_url.trim_end_matches('/');

        match kind.as_str() {
            "anthropic" => {
                let key = self.read_key().ok_or_else(|| {
                    anyhow!(
                        "Environment variable '{}' is not set for profile '{}'.",
                        self.profile.api_key_env,
                        self.profile.id
                    )
                })?;
                let url = format!("{}/messages", base);
                let body = json!({
                    "model": self.profile.model,
                    "max_tokens": req.max_tokens,
                    "system": req.system,
                    "messages": [{"role": "user", "content": req.prompt}]
                });
                let resp = agent
                    .post(&url)
                    .set("Content-Type", "application/json")
                    .set("x-api-key", &key)
                    .set("anthropic-version", "2023-06-01")
                    .send_json(body)
                    .map_err(|e| classify_http_error(e, &self.profile.id))?;
                let data: Value = resp.into_json()?;
                let text = data["content"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                Ok(ProviderResponse {
                    provider_id: self.profile.id.clone(),
                    model: self.profile.model.clone(),
                    content: text,
                })
            }
            "gemini" => {
                let key = self.read_key().ok_or_else(|| {
                    anyhow!(
                        "Environment variable '{}' is not set for profile '{}'.",
                        self.profile.api_key_env,
                        self.profile.id
                    )
                })?;
                let url = format!("{}/models/{}:generateContent", base, self.profile.model);
                let body = json!({
                    "contents": [{"parts": [{"text": format!("{}\n\n{}", req.system, req.prompt)}]}],
                    "generationConfig": {"maxOutputTokens": req.max_tokens, "temperature": req.temperature}
                });
                let resp = agent
                    .post(&url)
                    .set("Content-Type", "application/json")
                    .set("x-goog-api-key", &key)
                    .send_json(body)
                    .map_err(|e| classify_http_error(e, &self.profile.id))?;
                let data: Value = resp.into_json()?;
                let text = data["candidates"][0]["content"]["parts"][0]["text"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                Ok(ProviderResponse {
                    provider_id: self.profile.id.clone(),
                    model: self.profile.model.clone(),
                    content: text,
                })
            }
            _ => {
                // OpenAI-compatible (OpenAI, Groq, Gemini OpenAI compat, local llama-server, Colab/Kaggle)
                let url = format!("{}/chat/completions", base);
                let mut post = agent.post(&url).set("Content-Type", "application/json");
                if kind != "local" {
                    let key = self.read_key().ok_or_else(|| {
                        anyhow!(
                            "Environment variable '{}' is not set for profile '{}'.",
                            self.profile.api_key_env,
                            self.profile.id
                        )
                    })?;
                    post = post.set("Authorization", &format!("Bearer {}", key));
                }
                let body = json!({
                    "model": self.profile.model,
                    "messages": [
                        {"role": "system", "content": req.system},
                        {"role": "user", "content": req.prompt}
                    ],
                    "max_tokens": req.max_tokens,
                    "temperature": req.temperature
                });
                let resp = post
                    .send_json(body)
                    .map_err(|e| classify_http_error(e, &self.profile.id))?;
                let data: Value = resp.into_json()?;
                let text = data["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                Ok(ProviderResponse {
                    provider_id: self.profile.id.clone(),
                    model: self.profile.model.clone(),
                    content: text,
                })
            }
        }
    }
}

fn classify_http_error(err: ureq::Error, profile_id: &str) -> anyhow::Error {
    match err {
        ureq::Error::Status(429, r) => anyhow!(
            "RATE_LIMITED: Profile '{}' hit HTTP 429 ({}). Switch to another authorized profile or fall back to local.",
            profile_id,
            r.into_string().unwrap_or_default()
        ),
        ureq::Error::Status(402, _) => anyhow!(
            "QUOTA_EXHAUSTED: Profile '{}' returned HTTP 402 (quota/billing required).",
            profile_id
        ),
        ureq::Error::Status(401 | 403, _) => anyhow!(
            "AUTH_REQUIRED: Profile '{}' failed authentication (check its env var API key).",
            profile_id
        ),
        other => anyhow!("Provider '{}' error: {}", profile_id, other),
    }
}

/// Executes an external consultation with mandatory secret redaction, explicit user preview/confirmation,
/// automatic status updates on rate limits/quota exhaustion, and persistent Consultation History.
pub fn consult_provider(
    cfg: &EvaConfig,
    store: &BrainStore,
    profile_id: &str,
    problem: &str,
    raw_question: &str,
    confirm: ConfirmFn<'_>,
) -> Result<(i64, ProviderResponse)> {
    let profiles = store.list_provider_profiles()?;
    let Some(profile) = profiles.into_iter().find(|p| p.id == profile_id) else {
        bail!(
            "Provider profile '{}' not found. Add one with `eva provider add ...`.",
            profile_id
        );
    };

    let (redacted, redaction_count) = redact_sensitive_text(raw_question);
    let preview: String = redacted.chars().take(400).collect();

    let proposal = ActionProposal {
        level: PermissionLevel::L3InstallOrUpdate,
        action: "cloud_consult".into(),
        target: format!("{} ({} / {})", profile.label, profile.provider, profile.model),
        details: format!(
            "Redacted {} secret(s). Outgoing preview:\n    {}",
            redaction_count,
            preview.replace('\n', "\n    ")
        ),
    };
    if !confirm(&proposal) {
        bail!("External consultation cancelled by user.");
    }

    let provider = ProfiledHttpProvider {
        profile: profile.clone(),
    };
    let req = ProviderRequest {
        system: "You are an external technical consultant assisting E.V.A., a local Rust/Windows personal AI. Be concise and accurate.".to_string(),
        prompt: redacted.clone(),
        max_tokens: 800,
        temperature: 0.2,
    };

    let resp = match provider.generate(&req) {
        Ok(r) => {
            let _ = store.set_provider_status(&profile.id, "available", None);
            r
        }
        Err(e) => {
            let msg = e.to_string();
            if msg.starts_with("RATE_LIMITED") {
                let _ = store.set_provider_status(&profile.id, "rate_limited", Some(&msg));
            } else if msg.starts_with("QUOTA_EXHAUSTED") {
                let _ = store.set_provider_status(&profile.id, "quota_exhausted", Some(&msg));
            } else if msg.starts_with("AUTH_REQUIRED") {
                let _ = store.set_provider_status(&profile.id, "auth_required", Some(&msg));
            }
            let others: Vec<String> = store
                .list_provider_profiles()?
                .into_iter()
                .filter(|p| p.id != profile.id && p.status == "available")
                .map(|p| p.id)
                .collect();
            if !others.is_empty() {
                bail!("{} Other available profile(s): {}", msg, others.join(", "));
            }
            bail!("{} No other cloud profiles available — you can add another authorized profile or fall back to local Qwen3-1.7B.", msg);
        }
    };

    let cid = store.record_consultation(
        problem,
        &profile.id,
        &redacted,
        &resp.content,
        "pending_local_verification",
        "completed",
    )?;

    let _ = std::fs::create_dir_all(&cfg.log_dir);
    let log_path = cfg.log_dir.join("consultations.jsonl");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = serde_json::to_writer(
            &mut f,
            &json!({
                "id": cid,
                "problem": problem,
                "provider_profile": profile.id,
                "redacted_question": redacted,
                "external_advice": resp.content,
            }),
        );
        let _ = f.write_all(b"\n");
    }

    Ok((cid, resp))
}

pub fn is_failover_error(msg: &str) -> bool {
    msg.starts_with("RATE_LIMITED")
        || msg.starts_with("QUOTA_EXHAUSTED")
        || msg.starts_with("AUTH_REQUIRED")
}

/// Consults the preferred profile and, if it hits a rate limit / quota / auth failure,
/// pauses and asks the user via `confirm` before switching to another authorized available profile.
pub fn consult_with_failover(
    cfg: &EvaConfig,
    store: &BrainStore,
    preferred_profile_id: &str,
    problem: &str,
    raw_question: &str,
    confirm: ConfirmFn<'_>,
) -> Result<(i64, ProviderResponse)> {
    let mut tried = vec![preferred_profile_id.to_string()];
    let mut current_id = preferred_profile_id.to_string();

    loop {
        match consult_provider(cfg, store, &current_id, problem, raw_question, confirm) {
            Ok(ok) => return Ok(ok),
            Err(e) => {
                let msg = e.to_string();
                if !is_failover_error(&msg) {
                    return Err(e);
                }
                let next_opt = store
                    .list_provider_profiles()?
                    .into_iter()
                    .find(|p| p.status == "available" && !tried.iter().any(|t| t == &p.id));
                let Some(next) = next_opt else {
                    bail!(
                        "{} No remaining available cloud profiles — fall back to local Qwen3-1.7B or add another authorized profile.",
                        msg
                    );
                };
                let switch_proposal = ActionProposal {
                    level: PermissionLevel::L3InstallOrUpdate,
                    action: "switch_provider".into(),
                    target: format!("{} ({} / {})", next.id, next.provider, next.model),
                    details: format!(
                        "Profile '{}' failed ({}). Switch to '{}'?",
                        current_id,
                        msg.lines().next().unwrap_or("limit reached"),
                        next.id
                    ),
                };
                if !confirm(&switch_proposal) {
                    bail!(
                        "{} User declined switching to '{}'. Falling back to local mode.",
                        msg,
                        next.id
                    );
                }
                tried.push(next.id.clone());
                current_id = next.id;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_strips_api_keys_env_secrets_and_pem() {
        let raw = "OPENAI_API_KEY=sk-1234567890abcdef1234\npassword=mySecretPass\nKey sk-abcdef1234567890123456 here\n-----BEGIN PRIVATE KEY-----\nabc\n-----END PRIVATE KEY-----\nnormal line";
        let (clean, count) = redact_sensitive_text(raw);
        assert!(count >= 4);
        assert!(!clean.contains("1234567890abcdef"));
        assert!(!clean.contains("mySecretPass"));
        assert!(!clean.contains("BEGIN PRIVATE KEY"));
        assert!(clean.contains("normal line"));
    }

    #[test]
    fn router_sends_os_tasks_local_and_complex_arch_to_cloud() {
        assert_eq!(recommend_route("Check C drive disk space"), "local");
        assert_eq!(recommend_route("Design architecture for distributed cache"), "cloud_consult");
    }

    #[test]
    fn failover_classifier_matches_limit_errors() {
        assert!(is_failover_error("RATE_LIMITED: HTTP 429"));
        assert!(is_failover_error("QUOTA_EXHAUSTED: HTTP 402"));
        assert!(is_failover_error("AUTH_REQUIRED: HTTP 401"));
        assert!(!is_failover_error("External consultation cancelled by user."));
    }

    #[cfg(windows)]
    #[test]
    fn credman_roundtrip_writes_reads_and_deletes() {
        let id = format!("_eva_unit_test_{}", std::process::id());
        let target = cred_target_for(&id);
        let _ = credman::delete_secret(&target);
        assert!(read_provider_key_from_credman(&id).is_none());
        store_provider_key(&id, "test-secret-value-123").unwrap();
        assert_eq!(
            read_provider_key_from_credman(&id).as_deref(),
            Some("test-secret-value-123")
        );
        assert!(delete_provider_key(&id));
        assert!(read_provider_key_from_credman(&id).is_none());
    }
}
