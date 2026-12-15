use inference_types::{DomainError, ModelEntry};

/// Discovers and validates `inference.yaml` entries from a backing store.
pub trait ModelCatalog: Send + Sync {
    /// Return all discovered model entries (both valid and invalid), deterministically ordered.
    fn list(&self) -> Result<Vec<ModelEntry>, DomainError>;

    /// Look up a single model entry by its directory identifier.
    fn get(&self, id: &str) -> Result<Option<ModelEntry>, DomainError> {
        let entries = self.list()?;
        Ok(entries.into_iter().find(|entry| entry.id == id))
    }
}
