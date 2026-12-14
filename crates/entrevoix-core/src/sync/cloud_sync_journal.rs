use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize, Serializer};
use uuid::Uuid;

use crate::domain::json::upper_uuids;
use crate::domain::{AppPreferences, CleanupLibrary, CleanupPrompt, CleanupWorkflow};
use crate::ports::LogWriting;

/// The subset of `UserDefaults` the journal needs. Missing values read as `None`/`false`.
pub trait KeyValueStoring: Send + Sync {
    fn data(&self, key: &str) -> Option<Vec<u8>>;
    fn set_data(&self, key: &str, data: Vec<u8>);
    fn bool(&self, key: &str) -> bool;
    fn set_bool(&self, key: &str, value: bool);
}

/// Swift `CloudSyncJournal.CleanupState`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalCleanupState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<CleanupLibrary>,
    pub desired: CleanupLibrary,
    pub revision: u64,
    pub pending_prompt_upserts: Vec<CleanupPrompt>,
    #[serde(serialize_with = "upper_uuids")]
    pub pending_prompt_deletes: Vec<Uuid>,
    pub pending_workflow_upserts: Vec<CleanupWorkflow>,
    #[serde(serialize_with = "upper_uuids")]
    pub pending_workflow_deletes: Vec<Uuid>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_upper_uuids"
    )]
    pub prompt_order: Option<Vec<Uuid>>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "optional_upper_uuids"
    )]
    pub workflow_order: Option<Vec<Uuid>>,
}

impl JournalCleanupState {
    fn new(confirmed: Option<CleanupLibrary>, desired: CleanupLibrary, revision: u64) -> Self {
        Self {
            confirmed,
            desired,
            revision,
            pending_prompt_upserts: Vec::new(),
            pending_prompt_deletes: Vec::new(),
            pending_workflow_upserts: Vec::new(),
            pending_workflow_deletes: Vec::new(),
            prompt_order: None,
            workflow_order: None,
        }
    }
}

/// Swift `CloudSyncJournal.DictionaryState`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalDictionaryState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<Vec<String>>,
    pub desired: Vec<String>,
    pub revision: u64,
    pub pending_upserts: Vec<String>,
    pub pending_deletes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
}

impl JournalDictionaryState {
    fn new(confirmed: Option<Vec<String>>, desired: Vec<String>, revision: u64) -> Self {
        Self {
            confirmed,
            desired,
            revision,
            pending_upserts: Vec::new(),
            pending_deletes: Vec::new(),
            order: None,
        }
    }
}

/// Swift `CloudSyncJournal.Payload`, stored under [`CloudSyncJournal::KEY`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalPayload {
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<JournalCleanupState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dictionary: Option<JournalDictionaryState>,
}

impl Default for JournalPayload {
    fn default() -> Self {
        Self {
            version: 1,
            cleanup: None,
            dictionary: None,
        }
    }
}

fn optional_upper_uuids<S: Serializer>(
    ids: &Option<Vec<Uuid>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match ids {
        Some(ids) => upper_uuids(ids, serializer),
        None => serializer.serialize_none(),
    }
}

pub type JournalEncoder =
    Box<dyn Fn(&JournalPayload) -> Result<Vec<u8>, serde_json::Error> + Send + Sync>;

struct JournalInner {
    payload: JournalPayload,
    is_available: bool,
}

/// Durable record of local cleanup-library and dictionary edits not yet confirmed by the
/// cloud store. Once disabled (unreadable payload or a failed write) every mutation fails.
pub struct CloudSyncJournal {
    defaults: Option<Arc<dyn KeyValueStoring>>,
    logger: Arc<dyn LogWriting>,
    encoder: JournalEncoder,
    inner: Mutex<JournalInner>,
}

impl CloudSyncJournal {
    pub const KEY: &str = "entrevoix.cloud-sync-journal.v1";
    pub const DISABLED_KEY: &str = "entrevoix.cloud-sync-journal.disabled.v1";

    /// `defaults: None` keeps the journal in memory only.
    pub fn new(defaults: Option<Arc<dyn KeyValueStoring>>, logger: Arc<dyn LogWriting>) -> Self {
        Self::with_encoder(defaults, logger, Box::new(serde_json::to_vec))
    }

    pub fn with_encoder(
        defaults: Option<Arc<dyn KeyValueStoring>>,
        logger: Arc<dyn LogWriting>,
        encoder: JournalEncoder,
    ) -> Self {
        let journal = Self {
            defaults,
            logger,
            encoder,
            inner: Mutex::new(JournalInner {
                payload: JournalPayload::default(),
                is_available: true,
            }),
        };
        {
            let mut inner = journal.inner();
            let defaults = journal.defaults.as_deref();
            if defaults.is_some_and(|defaults| defaults.bool(Self::DISABLED_KEY)) {
                journal.disable(&mut inner);
            } else if let Some(data) = defaults.and_then(|defaults| defaults.data(Self::KEY)) {
                match serde_json::from_slice::<JournalPayload>(&data) {
                    Ok(decoded) if decoded.version == 1 => inner.payload = decoded,
                    _ => journal.disable(&mut inner),
                }
            }
        }
        journal
    }

    pub fn is_available(&self) -> bool {
        self.inner().is_available
    }

    pub fn cleanup(&self) -> Option<JournalCleanupState> {
        self.inner().payload.cleanup.clone()
    }

    pub fn dictionary(&self) -> Option<JournalDictionaryState> {
        self.inner().payload.dictionary.clone()
    }

    pub fn prepare_cleanup(&self) -> bool {
        let mut inner = self.inner();
        if !inner.is_available {
            return false;
        }
        if inner.payload.cleanup.is_some() {
            return true;
        }
        let mut candidate = inner.payload.clone();
        candidate.cleanup = Some(JournalCleanupState::new(
            None,
            CleanupLibrary {
                prompts: Vec::new(),
                workflows: Vec::new(),
            },
            0,
        ));
        self.persist(&mut inner, candidate)
    }

    pub fn prepare_dictionary(&self) -> bool {
        let mut inner = self.inner();
        if !inner.is_available {
            return false;
        }
        if inner.payload.dictionary.is_some() {
            return true;
        }
        let mut candidate = inner.payload.clone();
        candidate.dictionary = Some(JournalDictionaryState::new(None, Vec::new(), 0));
        self.persist(&mut inner, candidate)
    }

    pub fn record_cleanup(&self, previous: &CleanupLibrary, desired: &CleanupLibrary) -> bool {
        let mut inner = self.inner();
        if !inner.is_available {
            return false;
        }
        if previous == desired {
            return true;
        }
        let mut state = inner
            .payload
            .cleanup
            .clone()
            .unwrap_or_else(|| JournalCleanupState::new(None, previous.clone(), 0));
        // shortcut: Swift traps on revision overflow; Rust refuses the record instead. Revisit if revisions are ever reset.
        let Some(revision) = state.revision.checked_add(1) else {
            return false;
        };
        for prompt in &desired.prompts {
            if previous.prompts.iter().find(|p| p.id == prompt.id) == Some(prompt) {
                continue;
            }
            state.pending_prompt_deletes.retain(|id| *id != prompt.id);
            upsert(&mut state.pending_prompt_upserts, prompt, |p| p.id);
        }
        for prompt in &previous.prompts {
            if desired.prompts.iter().any(|p| p.id == prompt.id) {
                continue;
            }
            state.pending_prompt_upserts.retain(|p| p.id != prompt.id);
            if !state.pending_prompt_deletes.contains(&prompt.id) {
                state.pending_prompt_deletes.push(prompt.id);
            }
        }
        for workflow in &desired.workflows {
            if previous.workflows.iter().find(|w| w.id == workflow.id) == Some(workflow) {
                continue;
            }
            state
                .pending_workflow_deletes
                .retain(|id| *id != workflow.id);
            upsert(&mut state.pending_workflow_upserts, workflow, |w| w.id);
        }
        for workflow in &previous.workflows {
            if desired.workflows.iter().any(|w| w.id == workflow.id) {
                continue;
            }
            state
                .pending_workflow_upserts
                .retain(|w| w.id != workflow.id);
            if !state.pending_workflow_deletes.contains(&workflow.id) {
                state.pending_workflow_deletes.push(workflow.id);
            }
        }
        let prompt_ids = |library: &CleanupLibrary| -> Vec<Uuid> {
            library.prompts.iter().map(|p| p.id).collect()
        };
        let workflow_ids = |library: &CleanupLibrary| -> Vec<Uuid> {
            library.workflows.iter().map(|w| w.id).collect()
        };
        if prompt_ids(previous) != prompt_ids(desired) {
            state.prompt_order = Some(prompt_ids(desired));
        }
        if workflow_ids(previous) != workflow_ids(desired) {
            state.workflow_order = Some(workflow_ids(desired));
        }
        state.desired = desired.clone();
        state.revision = revision;
        let mut candidate = inner.payload.clone();
        candidate.cleanup = Some(state);
        self.persist(&mut inner, candidate)
    }

    pub fn record_dictionary(&self, previous: &[String], desired: &[String]) -> bool {
        let mut inner = self.inner();
        if !inner.is_available {
            return false;
        }
        let previous = AppPreferences::normalized_dictation_dictionary(previous);
        let desired = AppPreferences::normalized_dictation_dictionary(desired);
        if previous == desired {
            return true;
        }
        let mut state = inner
            .payload
            .dictionary
            .clone()
            .unwrap_or_else(|| JournalDictionaryState::new(None, previous.clone(), 0));
        // shortcut: Swift traps on revision overflow; Rust refuses the record instead. Revisit if revisions are ever reset.
        let Some(revision) = state.revision.checked_add(1) else {
            return false;
        };
        for term in desired.iter().filter(|term| !previous.contains(term)) {
            state.pending_deletes.retain(|t| t != term);
            if !state.pending_upserts.contains(term) {
                state.pending_upserts.push(term.clone());
            }
        }
        for term in previous.iter().filter(|term| !desired.contains(term)) {
            state.pending_upserts.retain(|t| t != term);
            if !state.pending_deletes.contains(term) {
                state.pending_deletes.push(term.clone());
            }
        }
        state.order = Some(desired.clone());
        state.desired = desired;
        state.revision = revision;
        let mut candidate = inner.payload.clone();
        candidate.dictionary = Some(state);
        self.persist(&mut inner, candidate)
    }

    pub fn update_cleanup_desired(&self, library: &CleanupLibrary, revision: u64) -> bool {
        let mut inner = self.inner();
        let Some(mut state) = inner.payload.cleanup.clone() else {
            return false;
        };
        if !inner.is_available || state.revision != revision {
            return false;
        }
        state.desired = library.clone();
        let mut candidate = inner.payload.clone();
        candidate.cleanup = Some(state);
        self.persist(&mut inner, candidate)
    }

    pub fn update_dictionary_desired(&self, terms: &[String], revision: u64) -> bool {
        let mut inner = self.inner();
        let Some(mut state) = inner.payload.dictionary.clone() else {
            return false;
        };
        if !inner.is_available || state.revision != revision {
            return false;
        }
        state.desired = AppPreferences::normalized_dictation_dictionary(terms);
        let mut candidate = inner.payload.clone();
        candidate.dictionary = Some(state);
        self.persist(&mut inner, candidate)
    }

    pub fn acknowledge_cleanup(&self, library: &CleanupLibrary, revision: u64) -> bool {
        let mut inner = self.inner();
        let matches = inner
            .payload
            .cleanup
            .as_ref()
            .is_some_and(|state| state.revision == revision);
        if !inner.is_available || !matches {
            return false;
        }
        let mut candidate = inner.payload.clone();
        candidate.cleanup = Some(JournalCleanupState::new(
            Some(library.clone()),
            library.clone(),
            revision,
        ));
        self.persist(&mut inner, candidate)
    }

    pub fn acknowledge_dictionary(&self, terms: &[String], revision: u64) -> bool {
        let mut inner = self.inner();
        let matches = inner
            .payload
            .dictionary
            .as_ref()
            .is_some_and(|state| state.revision == revision);
        if !inner.is_available || !matches {
            return false;
        }
        let terms = AppPreferences::normalized_dictation_dictionary(terms);
        let mut candidate = inner.payload.clone();
        candidate.dictionary = Some(JournalDictionaryState::new(
            Some(terms.clone()),
            terms,
            revision,
        ));
        self.persist(&mut inner, candidate)
    }

    fn inner(&self) -> MutexGuard<'_, JournalInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // The in-memory payload changes even when the write fails, as in Swift.
    fn persist(&self, inner: &mut JournalInner, candidate: JournalPayload) -> bool {
        let encoded = (self.encoder)(&candidate);
        inner.payload = candidate;
        match encoded {
            Ok(data) => {
                if let Some(defaults) = &self.defaults {
                    defaults.set_data(Self::KEY, data);
                }
                true
            }
            Err(_) => {
                if let Some(defaults) = &self.defaults {
                    defaults.set_bool(Self::DISABLED_KEY, true);
                }
                self.disable(inner);
                false
            }
        }
    }

    fn disable(&self, inner: &mut JournalInner) {
        inner.is_available = false;
        self.logger.log("Cloud sync journal unavailable.");
    }
}

fn upsert<T: Clone>(items: &mut Vec<T>, item: &T, id: impl Fn(&T) -> Uuid) {
    match items.iter_mut().find(|existing| id(existing) == id(item)) {
        Some(existing) => *existing = item.clone(),
        None => items.push(item.clone()),
    }
}
