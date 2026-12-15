use inference_types::{InferenceConfig, ValidationIssue};

/// Embedded Draft 2020-12 JSON Schema for `inference.yaml`.
pub const INFERENCE_SCHEMA_JSON: &str = include_str!("../../../inference.schema.json");

/// Return the embedded `inference.schema.json` document.
pub fn schema_json() -> &'static str {
    INFERENCE_SCHEMA_JSON
}

/// Parse and validate a raw `inference.yaml` string against `inference.schema.json`.
pub fn validate_inference_yaml(raw_yaml: &str) -> Result<InferenceConfig, Vec<ValidationIssue>> {
    let value: serde_json::Value = serde_yaml_ng::from_str(raw_yaml)
        .map_err(|err| vec![ValidationIssue::new("$", format!("invalid YAML: {err}"))])?;

    let schema_value: serde_json::Value =
        serde_json::from_str(INFERENCE_SCHEMA_JSON).map_err(|err| {
            vec![ValidationIssue::new(
                "$",
                format!("internal schema error: {err}"),
            )]
        })?;

    let validator = jsonschema::draft202012::options()
        .should_validate_formats(true)
        .build(&schema_value)
        .map_err(|err| {
            vec![ValidationIssue::new(
                "$",
                format!("internal schema compiler error: {err}"),
            )]
        })?;

    let issues: Vec<ValidationIssue> = validator
        .iter_errors(&value)
        .map(|err| {
            let path = err.instance_path.to_string();
            let normalized_path = if path.is_empty() {
                "$".to_string()
            } else {
                path
            };
            ValidationIssue::new(normalized_path, err.to_string())
        })
        .collect();

    if !issues.is_empty() {
        return Err(issues);
    }

    serde_json::from_value::<InferenceConfig>(value).map_err(|err| {
        vec![ValidationIssue::new(
            "$",
            format!("failed to deserialize inference config: {err}"),
        )]
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const VALID_FULL_YAML: &str = r#"
name: qwen-35b-a3b
description: Qwen MoE 35B-A3B running on llama.cpp
url: https://github.com/ggml-org/llama.cpp
huggingfaceUrl: https://huggingface.co/Qwen/Qwen3-30B-A3B
port: 7331
apiType: OpenAI
contextLength: 131072
maxConcurrentRequests: 4
start:
  command: ./run-server.sh
  args:
    - --port
    - "7331"
  env:
    LLAMA_ARG_CTX_SIZE: "32768"
  cwd: /opt/inference/qwen
"#;

    const VALID_MINIMAL_YAML: &str = r#"
name: minimal-model
description: Minimal valid configuration
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 1
start:
  command: ./start.sh
"#;

    #[test]
    fn embedded_schema_is_valid_json() {
        let parsed: serde_json::Value =
            serde_json::from_str(schema_json()).expect("schema should be valid JSON");
        assert_eq!(
            parsed.get("$schema").and_then(|v| v.as_str()),
            Some("https://json-schema.org/draft/2020-12/schema")
        );
    }

    #[test]
    fn validates_full_inference_yaml() {
        let config = validate_inference_yaml(VALID_FULL_YAML).expect("full config should be valid");
        assert_eq!(config.name, "qwen-35b-a3b");
        assert_eq!(config.description, "Qwen MoE 35B-A3B running on llama.cpp");
        assert_eq!(
            config.url.as_deref(),
            Some("https://github.com/ggml-org/llama.cpp")
        );
        assert_eq!(
            config.huggingface_url.as_deref(),
            Some("https://huggingface.co/Qwen/Qwen3-30B-A3B")
        );
        assert_eq!(config.port, 7331);
        assert_eq!(config.api_type, "OpenAI");
        assert_eq!(config.context_length, 131072);
        assert_eq!(config.max_concurrent_requests, 4);
        assert_eq!(config.start.command, "./run-server.sh");
        assert_eq!(config.start.args, vec!["--port", "7331"]);
        assert_eq!(
            config
                .start
                .env
                .get("LLAMA_ARG_CTX_SIZE")
                .map(String::as_str),
            Some("32768")
        );
        assert_eq!(config.start.cwd.as_deref(), Some("/opt/inference/qwen"));
    }

    #[test]
    fn validates_minimal_inference_yaml() {
        let config =
            validate_inference_yaml(VALID_MINIMAL_YAML).expect("minimal config should be valid");
        assert_eq!(config.name, "minimal-model");
        assert_eq!(config.context_length, 32768);
        assert_eq!(config.max_concurrent_requests, 1);
        assert!(config.url.is_none());
        assert!(config.huggingface_url.is_none());
        assert!(config.start.args.is_empty());
        assert!(config.start.env.is_empty());
        assert!(config.start.cwd.is_none());
    }

    #[test]
    fn rejects_invalid_yaml_syntax() {
        let issues = validate_inference_yaml("name: [unterminated").expect_err("broken YAML");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].path, "$");
        assert!(issues[0].message.contains("invalid YAML"));
    }

    #[test]
    fn rejects_missing_required_fields() {
        let yaml = r#"
name: incomplete
"#;
        let issues = validate_inference_yaml(yaml).expect_err("missing required fields");
        assert!(
            issues.len() >= 6,
            "expected multiple issues, got {issues:?}"
        );
    }

    #[test]
    fn rejects_port_out_of_range() {
        let yaml_zero = r#"
name: bad-port
description: Zero port
port: 0
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: ./run.sh
"#;
        let issues = validate_inference_yaml(yaml_zero).expect_err("port 0 should fail");
        assert!(issues.iter().any(|i| i.path == "/port"));

        let yaml_high = r#"
name: bad-port
description: Too high port
port: 70000
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: ./run.sh
"#;
        let issues = validate_inference_yaml(yaml_high).expect_err("port 70000 should fail");
        assert!(issues.iter().any(|i| i.path == "/port"));
    }

    #[test]
    fn rejects_unknown_top_level_and_start_fields() {
        let yaml = r#"
name: unknown-field-test
description: Has extra properties
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
extraTopLevel: true
start:
  command: ./run.sh
  extraStartField: nope
"#;
        let issues = validate_inference_yaml(yaml).expect_err("unknown fields should fail");
        assert!(issues.len() >= 2, "expected 2+ issues, got {issues:?}");
    }

    #[test]
    fn rejects_invalid_uri_format() {
        let yaml = r#"
name: bad-uri
description: Bad URL format
url: not-a-valid-uri
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: ./run.sh
"#;
        let issues = validate_inference_yaml(yaml).expect_err("invalid URI should fail");
        assert!(issues.iter().any(|i| i.path == "/url"));
    }

    #[test]
    fn rejects_empty_required_strings() {
        let yaml = r#"
name: ""
description: "ok"
port: 7331
apiType: ""
contextLength: 32768
maxConcurrentRequests: 4
start:
  command: ""
"#;
        let issues = validate_inference_yaml(yaml).expect_err("empty strings should fail");
        assert!(issues.iter().any(|i| i.path == "/name"));
        assert!(issues.iter().any(|i| i.path == "/apiType"));
        assert!(issues.iter().any(|i| i.path == "/start/command"));
    }

    #[test]
    fn rejects_missing_context_length() {
        let yaml = r#"
name: missing-ctx
description: Missing contextLength field
port: 7331
apiType: OpenAI
maxConcurrentRequests: 4
start:
  command: ./run.sh
"#;
        let issues = validate_inference_yaml(yaml).expect_err("missing contextLength should fail");
        assert!(
            issues.iter().any(|i| i.message.contains("contextLength")),
            "expected contextLength error, got {issues:?}"
        );
    }

    #[test]
    fn rejects_zero_negative_and_non_integer_context_length() {
        for (label, raw_value) in [
            ("zero", "0"),
            ("negative", "-4096"),
            ("float", "32768.5"),
            ("string", "\"32768\""),
        ] {
            let yaml = format!(
                r#"
name: bad-ctx-{label}
description: Invalid contextLength ({label})
port: 7331
apiType: OpenAI
contextLength: {raw_value}
maxConcurrentRequests: 4
start:
  command: ./run.sh
"#
            );
            let issues = validate_inference_yaml(&yaml)
                .expect_err("invalid contextLength should fail validation");
            assert!(
                issues.iter().any(|i| i.path == "/contextLength"),
                "expected /contextLength issue for {label}, got {issues:?}"
            );
        }
    }

    #[test]
    fn rejects_missing_max_concurrent_requests() {
        let yaml = r#"
name: missing-concurrency
description: Missing maxConcurrentRequests field
port: 7331
apiType: OpenAI
contextLength: 32768
start:
  command: ./run.sh
"#;
        let issues =
            validate_inference_yaml(yaml).expect_err("missing maxConcurrentRequests should fail");
        assert!(
            issues
                .iter()
                .any(|i| i.message.contains("maxConcurrentRequests")),
            "expected maxConcurrentRequests error, got {issues:?}"
        );
    }

    #[test]
    fn rejects_zero_negative_and_non_integer_max_concurrent_requests() {
        for (label, raw_value) in [
            ("zero", "0"),
            ("negative", "-2"),
            ("float", "4.5"),
            ("string", "\"4\""),
        ] {
            let yaml = format!(
                r#"
name: bad-concurrency-{label}
description: Invalid maxConcurrentRequests ({label})
port: 7331
apiType: OpenAI
contextLength: 32768
maxConcurrentRequests: {raw_value}
start:
  command: ./run.sh
"#
            );
            let issues = validate_inference_yaml(&yaml)
                .expect_err("invalid maxConcurrentRequests should fail validation");
            assert!(
                issues.iter().any(|i| i.path == "/maxConcurrentRequests"),
                "expected /maxConcurrentRequests issue for {label}, got {issues:?}"
            );
        }
    }
}
