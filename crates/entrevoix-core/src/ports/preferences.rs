use serde::Deserialize;

use crate::domain::AppPreferences;

#[derive(Clone, Debug, PartialEq)]
pub enum PreferencesLoadResult {
    Loaded(AppPreferences),
    Recovered(AppPreferences),
    Incompatible { schema_version: i64 },
}

impl PreferencesLoadResult {
    /// The store's decision for stored bytes, shared by every platform store.
    ///
    /// On `Recovered`, the store must keep a recovery copy of `data` and save the defaults.
    /// On `Incompatible`, it must leave `data` untouched. Missing data is `Loaded(default)`.
    pub fn from_stored(data: &[u8]) -> Self {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Header {
            schema_version: Option<i64>,
        }
        if let Ok(Header {
            schema_version: Some(schema_version),
        }) = serde_json::from_slice(data)
            && schema_version > AppPreferences::CURRENT_SCHEMA_VERSION
        {
            return Self::Incompatible { schema_version };
        }
        match serde_json::from_slice(data) {
            Ok(preferences) => Self::Loaded(preferences),
            Err(_) => Self::Recovered(AppPreferences::default()),
        }
    }
}

/// Persists preferences. `save` stamps the current schema version.
pub trait PreferencesStoring: Send + Sync {
    fn load(&self) -> PreferencesLoadResult;
    fn save(&self, preferences: &AppPreferences);
    fn reset(&self);
}
