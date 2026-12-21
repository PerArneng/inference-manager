use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use inference_types::{DomainError, ValidationIssue};
use serde::Serialize;
use thiserror::Error;
use tracing::error;

/// Errors returned when binding or serving the HTTP server.
#[derive(Debug, Error)]
pub enum WebError {
    #[error("invalid bind address `{addr}`: {source}")]
    InvalidAddress {
        addr: String,
        #[source]
        source: std::net::AddrParseError,
    },

    #[error("failed to bind TCP listener on `{addr}`: {source}")]
    Bind {
        addr: String,
        #[source]
        source: std::io::Error,
    },

    #[error("HTTP server error: {0}")]
    Serve(#[source] std::io::Error),
}

/// Structured JSON error body returned by REST API endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiErrorBody {
    pub error: &'static str,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ValidationIssue>,
}

/// HTTP error adapter mapping [`DomainError`] (and internal task join failures)
/// into deterministic HTTP status codes and JSON payloads.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: ApiErrorBody,
}

impl ApiError {
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: ApiErrorBody {
                error: "internal_error",
                message: message.into(),
                issues: Vec::new(),
            },
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            body: ApiErrorBody {
                error: "not_found",
                message: message.into(),
                issues: Vec::new(),
            },
        }
    }
}

impl From<DomainError> for ApiError {
    fn from(err: DomainError) -> Self {
        let message = err.to_string();
        match err {
            DomainError::ModelNotFound { .. } => Self {
                status: StatusCode::NOT_FOUND,
                body: ApiErrorBody {
                    error: "model_not_found",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::InvalidModelConfig { issues, .. } => Self {
                status: StatusCode::BAD_REQUEST,
                body: ApiErrorBody {
                    error: "invalid_model_config",
                    message,
                    issues,
                },
            },
            DomainError::AlreadyRunning { .. } => Self {
                status: StatusCode::CONFLICT,
                body: ApiErrorBody {
                    error: "already_running",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::NotRunning { .. } => Self {
                status: StatusCode::CONFLICT,
                body: ApiErrorBody {
                    error: "not_running",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::PortConflict { .. } => Self {
                status: StatusCode::CONFLICT,
                body: ApiErrorBody {
                    error: "port_conflict",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::Validation(_) => Self {
                status: StatusCode::BAD_REQUEST,
                body: ApiErrorBody {
                    error: "validation_error",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::Chat(_) => Self {
                status: StatusCode::BAD_GATEWAY,
                body: ApiErrorBody {
                    error: "chat_error",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::Settings(_) => Self {
                status: StatusCode::BAD_REQUEST,
                body: ApiErrorBody {
                    error: "settings_error",
                    message,
                    issues: Vec::new(),
                },
            },
            DomainError::Catalog(_) | DomainError::Process(_) | DomainError::Telemetry(_) => {
                error!(error = %message, "internal domain error in HTTP handler");
                Self {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    body: ApiErrorBody {
                        error: "internal_error",
                        message,
                        issues: Vec::new(),
                    },
                }
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}
