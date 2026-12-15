//! The cloud sync journal (`entrevoix_core::sync`) over a foreign key-value store. Libraries
//! and journal states cross as JSON matching the Swift `CloudSyncJournal` `Codable` types.

use std::sync::Arc;

use entrevoix_core::domain::CleanupLibrary;
use entrevoix_core::sync as core;

use crate::ports::{Log, Logger};
use crate::types::EntrevoixError;

/// The subset of `UserDefaults` the journal needs. Missing values read as `None`/`false`.
#[uniffi::export(with_foreign)]
pub trait KeyValueStore: Send + Sync {
    fn data(&self, key: String) -> Option<Vec<u8>>;
    fn set_data(&self, key: String, data: Vec<u8>);
    fn get_bool(&self, key: String) -> bool;
    fn set_bool(&self, key: String, value: bool);
}

struct Store(Arc<dyn KeyValueStore>);

impl core::KeyValueStoring for Store {
    fn data(&self, key: &str) -> Option<Vec<u8>> {
        self.0.data(key.to_owned())
    }
    fn set_data(&self, key: &str, data: Vec<u8>) {
        self.0.set_data(key.to_owned(), data);
    }
    fn bool(&self, key: &str) -> bool {
        self.0.get_bool(key.to_owned())
    }
    fn set_bool(&self, key: &str, value: bool) {
        self.0.set_bool(key.to_owned(), value);
    }
}

/// Swift `CloudSyncJournal`: local cleanup-library and dictionary edits not yet confirmed by
/// the cloud store. Once unavailable every mutation returns false.
#[derive(uniffi::Object)]
pub struct CloudSyncJournal(core::CloudSyncJournal);

#[uniffi::export]
impl CloudSyncJournal {
    /// `store: None` keeps the journal in memory only.
    #[uniffi::constructor]
    pub fn new(store: Option<Arc<dyn KeyValueStore>>, logger: Arc<dyn Logger>) -> Arc<Self> {
        let store = store.map(|store| Arc::new(Store(store)) as Arc<dyn core::KeyValueStoring>);
        Arc::new(Self(core::CloudSyncJournal::new(
            store,
            Arc::new(Log(logger)),
        )))
    }

    pub fn is_available(&self) -> bool {
        self.0.is_available()
    }

    /// The `CleanupState` JSON, if any.
    pub fn cleanup_json(&self) -> Option<String> {
        self.0.cleanup().map(|state| encode(&state))
    }

    /// The `DictionaryState` JSON, if any.
    pub fn dictionary_json(&self) -> Option<String> {
        self.0.dictionary().map(|state| encode(&state))
    }

    pub fn prepare_cleanup(&self) -> bool {
        self.0.prepare_cleanup()
    }

    pub fn prepare_dictionary(&self) -> bool {
        self.0.prepare_dictionary()
    }

    pub fn record_cleanup(
        &self,
        previous_json: String,
        desired_json: String,
    ) -> Result<bool, EntrevoixError> {
        Ok(self
            .0
            .record_cleanup(&library(&previous_json)?, &library(&desired_json)?))
    }

    pub fn record_dictionary(&self, previous: Vec<String>, desired: Vec<String>) -> bool {
        self.0.record_dictionary(&previous, &desired)
    }

    pub fn update_cleanup_desired(
        &self,
        library_json: String,
        revision: u64,
    ) -> Result<bool, EntrevoixError> {
        Ok(self
            .0
            .update_cleanup_desired(&library(&library_json)?, revision))
    }

    pub fn update_dictionary_desired(&self, terms: Vec<String>, revision: u64) -> bool {
        self.0.update_dictionary_desired(&terms, revision)
    }

    pub fn acknowledge_cleanup(
        &self,
        library_json: String,
        revision: u64,
    ) -> Result<bool, EntrevoixError> {
        Ok(self
            .0
            .acknowledge_cleanup(&library(&library_json)?, revision))
    }

    pub fn acknowledge_dictionary(&self, terms: Vec<String>, revision: u64) -> bool {
        self.0.acknowledge_dictionary(&terms, revision)
    }
}

fn library(json: &str) -> Result<CleanupLibrary, serde_json::Error> {
    serde_json::from_str(json)
}

fn encode<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("journal states always serialize")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use serde_json::Value;

    use super::*;

    const KEY: &str = "entrevoix.cloud-sync-journal.v1";

    #[derive(Default)]
    struct MemoryStore {
        data: Mutex<HashMap<String, Vec<u8>>>,
        bools: Mutex<HashMap<String, bool>>,
    }

    impl KeyValueStore for MemoryStore {
        fn data(&self, key: String) -> Option<Vec<u8>> {
            self.data.lock().unwrap().get(&key).cloned()
        }
        fn set_data(&self, key: String, data: Vec<u8>) {
            self.data.lock().unwrap().insert(key, data);
        }
        fn get_bool(&self, key: String) -> bool {
            self.bools
                .lock()
                .unwrap()
                .get(&key)
                .copied()
                .unwrap_or(false)
        }
        fn set_bool(&self, key: String, value: bool) {
            self.bools.lock().unwrap().insert(key, value);
        }
    }

    #[derive(Default)]
    struct Logs(Mutex<Vec<String>>);

    impl Logger for Logs {
        fn log(&self, message: String) {
            self.0.lock().unwrap().push(message);
        }
    }

    fn value(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }

    #[test]
    fn swift_fixture_round_trips_through_the_foreign_store() {
        let fixture = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../entrevoix-core/tests/fixtures/cloud_sync_journal.json"
        ))
        .unwrap();
        let store = Arc::new(MemoryStore::default());
        store.set_data(KEY.into(), fixture.clone());
        let logs = Arc::new(Logs::default());
        let journal = CloudSyncJournal::new(Some(store.clone()), logs.clone());

        assert!(journal.is_available());
        let cleanup = value(journal.cleanup_json().unwrap().as_bytes());
        let dictionary = value(journal.dictionary_json().unwrap().as_bytes());
        assert_eq!(cleanup["revision"], 3);
        assert_eq!(dictionary["revision"], u64::MAX);

        // Rewriting the unchanged desired library persists the whole payload again.
        let desired = cleanup["desired"].to_string();
        assert!(journal.update_cleanup_desired(desired, 3).unwrap());
        assert_eq!(value(&store.data(KEY.into()).unwrap()), value(&fixture));
        assert!(logs.0.lock().unwrap().is_empty());
    }

    #[test]
    fn unreadable_payload_disables_and_invalid_library_json_errors() {
        let store = Arc::new(MemoryStore::default());
        store.set_data(KEY.into(), b"[]".to_vec());
        let logs = Arc::new(Logs::default());
        let journal = CloudSyncJournal::new(Some(store), logs.clone());

        assert!(!journal.is_available());
        assert!(!journal.prepare_dictionary());
        assert_eq!(*logs.0.lock().unwrap(), ["Cloud sync journal unavailable."]);
        assert!(journal.record_cleanup("{}".into(), "{}".into()).is_err());
    }
}
