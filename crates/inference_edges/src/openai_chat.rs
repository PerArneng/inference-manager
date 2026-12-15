use std::time::{Duration, Instant};

use inference_core::OpenAiChatClient;
use inference_types::{ChatMessage, ChatResponse, DomainError};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use tracing::debug;

const DEFAULT_PROBE_TIMEOUT: Duration = Duration::from_millis(250);
const DEFAULT_CHAT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_ERROR_BODY_LEN: usize = 300;

/// Loopback HTTP implementation of [`OpenAiChatClient`] using `reqwest::blocking`.
///
/// Connects exclusively to `http://127.0.0.1:{port}` with `no_proxy()` so no TLS
/// libraries or external proxy settings interfere with local inference servers.
#[derive(Debug, Clone)]
pub struct HttpOpenAiChatClient {
    probe_client: Client,
    chat_client: Client,
}

impl Default for HttpOpenAiChatClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpOpenAiChatClient {
    /// Construct a client with the default 250ms availability probe timeout and 120s chat timeout.
    pub fn new() -> Self {
        Self::with_timeouts(DEFAULT_PROBE_TIMEOUT, DEFAULT_CHAT_TIMEOUT)
    }

    /// Construct a client with explicit probe and chat timeouts.
    pub fn with_timeouts(probe_timeout: Duration, chat_timeout: Duration) -> Self {
        let probe_client = Client::builder()
            .timeout(probe_timeout)
            .no_proxy()
            .build()
            .unwrap_or_else(|_| Client::new());
        let chat_client = Client::builder()
            .timeout(chat_timeout)
            .no_proxy()
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            probe_client,
            chat_client,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ModelsListResponse {
    #[serde(default)]
    data: Vec<ModelObject>,
}

#[derive(Debug, Deserialize)]
struct ModelObject {
    #[serde(default)]
    id: String,
}

#[derive(Debug, Serialize)]
struct ChatCompletionsRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    stream: bool,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionsResponse {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: Option<ChatChoiceMessage>,
}

#[derive(Debug, Deserialize)]
struct ChatChoiceMessage {
    #[serde(default)]
    content: Option<String>,
}

impl OpenAiChatClient for HttpOpenAiChatClient {
    fn check_available(&self, port: u16) -> Option<String> {
        let url = format!("http://127.0.0.1:{port}/v1/models");
        let resp = match self.probe_client.get(&url).send() {
            Ok(resp) => resp,
            Err(err) => {
                debug!(port, error = %err, "OpenAI /v1/models probe failed");
                return None;
            }
        };

        if !resp.status().is_success() {
            debug!(port, status = %resp.status(), "OpenAI /v1/models returned non-2xx");
            return None;
        }

        let first_id = resp
            .json::<ModelsListResponse>()
            .ok()
            .and_then(|body| {
                body.data
                    .into_iter()
                    .map(|m| m.id)
                    .find(|id| !id.trim().is_empty())
            })
            .unwrap_or_default();

        Some(first_id)
    }

    #[allow(clippy::disallowed_methods)]
    fn chat(
        &self,
        port: u16,
        model: &str,
        messages: &[ChatMessage],
    ) -> Result<ChatResponse, DomainError> {
        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
        let payload = ChatCompletionsRequest {
            model,
            messages,
            stream: false,
        };

        let start = Instant::now();
        let resp = self
            .chat_client
            .post(&url)
            .json(&payload)
            .send()
            .map_err(|err| {
                DomainError::Chat(format!(
                    "failed to reach OpenAI API at 127.0.0.1:{port}: {err}"
                ))
            })?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().unwrap_or_default();
            let snippet = truncate_snippet(&body, MAX_ERROR_BODY_LEN);
            return Err(DomainError::Chat(format!(
                "OpenAI API at 127.0.0.1:{port} returned HTTP {status}: {snippet}"
            )));
        }

        let parsed: ChatCompletionsResponse = resp.json().map_err(|err| {
            DomainError::Chat(format!("failed to parse OpenAI chat response JSON: {err}"))
        })?;

        let reply = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.message)
            .and_then(|msg| msg.content)
            .ok_or_else(|| {
                DomainError::Chat(
                    "OpenAI chat response did not contain choices[0].message.content".to_string(),
                )
            })?;

        let resolved_model = parsed
            .model
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| model.to_string());

        let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

        Ok(ChatResponse {
            reply,
            model: resolved_model,
            latency_ms,
        })
    }
}

fn truncate_snippet(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "(empty response body)".to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}
