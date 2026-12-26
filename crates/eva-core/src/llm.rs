use crate::config::EvaConfig;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            name: None,
        }
    }

    pub fn tool_result(
        id: impl Into<String>,
        name: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(id.into()),
            name: Some(name.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub call_type: String,
    pub function: ToolFunctionCall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolFunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone)]
pub struct LlmResponse {
    pub content: String,
    pub reasoning_content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    pub finish_reason: String,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub completion_tokens: u64,
    pub tg_tokens_per_sec: Option<f64>,
}

pub struct LlmClient {
    agent: ureq::Agent,
    base_url: String,
    model_name: String,
}

impl LlmClient {
    pub fn new(config: &EvaConfig) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(5))
            .timeout_read(Duration::from_secs(120))
            .build();

        Self {
            agent,
            base_url: config.llm_base_url.trim_end_matches('/').to_string(),
            model_name: config.model_name.clone(),
        }
    }

    pub fn health_check(&self) -> bool {
        let root = self.base_url.strip_suffix("/v1").unwrap_or(&self.base_url);
        let url = format!("{}/health", root);
        let quick = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(800))
            .timeout_read(Duration::from_millis(800))
            .build();
        matches!(quick.get(&url).call(), Ok(resp) if resp.status() == 200)
    }

    pub fn chat_completion(
        &self,
        messages: &[ChatMessage],
        tools: &[Value],
        enable_thinking: bool,
        temperature: f32,
        max_tokens: u32,
    ) -> Result<LlmResponse> {
        let url = format!("{}/chat/completions", self.base_url);
        let mut payload = json!({
            "model": self.model_name,
            "messages": messages,
            "temperature": temperature,
            "max_tokens": max_tokens,
            "chat_template_kwargs": {
                "enable_thinking": enable_thinking
            }
        });
        if !tools.is_empty() {
            payload["tools"] = Value::Array(tools.to_vec());
            payload["tool_choice"] = json!("auto");
        }

        let resp = match self
            .agent
            .post(&url)
            .set("Content-Type", "application/json")
            .send_json(payload)
        {
            Ok(r) => r,
            Err(ureq::Error::Transport(t)) => {
                let port = self
                    .base_url
                    .trim_end_matches("/v1")
                    .rsplit(':')
                    .next()
                    .filter(|p| p.chars().all(|c| c.is_ascii_digit()))
                    .unwrap_or("18080");
                bail!(
                    "Cannot reach local llama-server at {} ({}).\nStart it with:\n  e:\\E.V.A\\start-brain.cmd {}",
                    url,
                    t,
                    port
                );
            }
            Err(ureq::Error::Status(code, r)) => {
                let body = r.into_string().unwrap_or_default();
                bail!("llama-server returned HTTP {}: {}", code, body);
            }
        };

        let data: Value = resp
            .into_json()
            .map_err(|e| anyhow!("Invalid JSON from llama-server: {}", e))?;

        let choice = data["choices"]
            .get(0)
            .ok_or_else(|| anyhow!("Missing choices[0] in llama-server response"))?;

        let finish_reason = choice["finish_reason"]
            .as_str()
            .unwrap_or("unknown")
            .to_string();

        if finish_reason == "length" {
            bail!(
                "Response hit max_tokens ({}) and was truncated (finish_reason=length). Re-run with --think or increase token budget.",
                max_tokens
            );
        }

        let msg = &choice["message"];
        let content = msg["content"].as_str().unwrap_or("").trim().to_string();
        let reasoning_content = msg["reasoning_content"]
            .as_str()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let tool_calls: Vec<ToolCall> = if msg["tool_calls"].is_array() {
            serde_json::from_value(msg["tool_calls"].clone())
                .map_err(|e| anyhow!("Failed to parse tool_calls from llama-server: {}", e))?
        } else {
            Vec::new()
        };

        let prompt_tokens = data["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
        let cached_tokens = data["usage"]["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or_else(|| data["timings"]["cache_n"].as_u64())
            .unwrap_or(0);
        let completion_tokens = data["usage"]["completion_tokens"].as_u64().unwrap_or(0);
        let tg_tokens_per_sec = data["timings"]["predicted_per_second"].as_f64();

        Ok(LlmResponse {
            content,
            reasoning_content,
            tool_calls,
            finish_reason,
            prompt_tokens,
            cached_tokens,
            completion_tokens,
            tg_tokens_per_sec,
        })
    }
}
