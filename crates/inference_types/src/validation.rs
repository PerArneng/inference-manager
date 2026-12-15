use serde::{Deserialize, Serialize};

/// A single schema or YAML syntax validation problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationIssue {
    pub path: String,
    pub message: String,
}

impl ValidationIssue {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

/// Validation result for a single discovered model directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelValidationEntry {
    pub id: String,
    pub config_path: String,
    pub valid: bool,
    pub issues: Vec<ValidationIssue>,
}

/// Aggregate validation report across all discovered `inference.yaml` files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationReport {
    pub total: usize,
    pub valid: usize,
    pub invalid: usize,
    pub entries: Vec<ModelValidationEntry>,
}

impl ValidationReport {
    pub fn is_all_valid(&self) -> bool {
        self.invalid == 0
    }
}
