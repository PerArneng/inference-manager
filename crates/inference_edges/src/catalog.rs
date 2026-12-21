use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use inference_core::{validate_inference_yaml, ModelCatalog};
use inference_types::{DomainError, ModelEntry, ValidationIssue};
use tracing::debug;

const CONFIG_FILE_NAME: &str = "inference.yaml";

/// Filesystem-backed [`ModelCatalog`] that scans immediate subdirectories of a
/// base directory for `<subdir>/inference.yaml` files.
#[derive(Debug, Clone)]
pub struct FsModelCatalog {
    inference_dir: PathBuf,
}

impl FsModelCatalog {
    pub fn new(inference_dir: impl Into<PathBuf>) -> Self {
        Self {
            inference_dir: inference_dir.into(),
        }
    }

    pub fn inference_dir(&self) -> &Path {
        &self.inference_dir
    }
}

impl ModelCatalog for FsModelCatalog {
    fn list(&self) -> Result<Vec<ModelEntry>, DomainError> {
        let read_dir = match fs::read_dir(&self.inference_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                debug!(
                    dir = %self.inference_dir.display(),
                    "inference directory does not exist; returning empty catalog"
                );
                return Ok(Vec::new());
            }
            Err(err) => {
                return Err(DomainError::Catalog(format!(
                    "failed to read inference directory `{}`: {err}",
                    self.inference_dir.display()
                )));
            }
        };

        let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
        for entry_result in read_dir {
            let dir_entry = entry_result.map_err(|err| {
                DomainError::Catalog(format!(
                    "failed to read entry in `{}`: {err}",
                    self.inference_dir.display()
                ))
            })?;
            let path = dir_entry.path();
            if !path.is_dir() {
                continue;
            }
            let id = dir_entry.file_name().to_string_lossy().into_owned();
            subdirs.push((id, path));
        }

        subdirs.sort_by(|(id_a, _), (id_b, _)| id_a.cmp(id_b));

        let mut models = Vec::new();
        for (id, subdir) in subdirs {
            let config_path = subdir.join(CONFIG_FILE_NAME);
            if !config_path.exists() {
                continue;
            }

            let dir_str = subdir.to_string_lossy().into_owned();
            let config_path_str = config_path.to_string_lossy().into_owned();

            let size_bytes = directory_size_bytes(&subdir);

            let raw_yaml = match fs::read_to_string(&config_path) {
                Ok(contents) => contents,
                Err(err) => {
                    models.push(
                        ModelEntry::invalid(
                            id,
                            dir_str,
                            config_path_str,
                            vec![ValidationIssue::new(
                                "$",
                                format!("failed to read {CONFIG_FILE_NAME}: {err}"),
                            )],
                        )
                        .with_size_bytes(size_bytes),
                    );
                    continue;
                }
            };

            match validate_inference_yaml(&raw_yaml) {
                Ok(config) => models.push(
                    ModelEntry::valid(id, dir_str, config_path_str, config)
                        .with_size_bytes(size_bytes),
                ),
                Err(issues) => models.push(
                    ModelEntry::invalid(id, dir_str, config_path_str, issues)
                        .with_size_bytes(size_bytes),
                ),
            }
        }

        Ok(models)
    }
}

/// Recursively sum file sizes inside `root` without following symlinks (preventing cycles).
fn directory_size_bytes(root: &Path) -> u64 {
    let mut total: u64 = 0;
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }

    total
}
