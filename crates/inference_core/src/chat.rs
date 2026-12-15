use inference_types::{ChatMessage, ChatResponse, DomainError};

/// Returns `true` when `api_type` denotes an OpenAI-compatible inference API
/// (case-insensitive substring check for `"openai"`).
pub fn is_openai_api_type(api_type: &str) -> bool {
    api_type.to_ascii_lowercase().contains("openai")
}

/// Edge interface for probing and invoking a local OpenAI-compatible HTTP API.
pub trait OpenAiChatClient: Send + Sync {
    /// Probe `GET http://127.0.0.1:{port}/v1/models` and return `Some(model_id)`
    /// (or `Some(String::new())` if 2xx with no model list) when reachable, or `None` otherwise.
    fn check_available(&self, port: u16) -> Option<String>;

    /// Send a non-streaming chat completion request to `POST http://127.0.0.1:{port}/v1/chat/completions`.
    fn chat(
        &self,
        port: u16,
        model: &str,
        messages: &[ChatMessage],
    ) -> Result<ChatResponse, DomainError>;
}

#[cfg(test)]
mod tests {
    use super::is_openai_api_type;

    #[test]
    fn recognizes_openai_api_types_case_insensitively() {
        assert!(is_openai_api_type("OpenAI"));
        assert!(is_openai_api_type("openai"));
        assert!(is_openai_api_type("OPENAI"));
        assert!(is_openai_api_type("OpenAI-compatible"));
        assert!(is_openai_api_type("vLLM / OpenAI API"));
    }

    #[test]
    fn rejects_non_openai_api_types() {
        assert!(!is_openai_api_type("Ollama"));
        assert!(!is_openai_api_type("Anthropic"));
        assert!(!is_openai_api_type("gRPC"));
        assert!(!is_openai_api_type(""));
        assert!(!is_openai_api_type("   "));
    }
}
