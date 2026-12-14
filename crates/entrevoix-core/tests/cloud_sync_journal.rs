use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use entrevoix_core::domain::{CleanupLibrary, CleanupPrompt, CleanupWorkflow};
use entrevoix_core::sync::{CloudSyncJournal, JournalPayload, KeyValueStoring};
use entrevoix_core::test_support::TestLogStore;
use serde::ser::Error as _;
use uuid::Uuid;

const JOURNAL_KEY: &str = "entrevoix.cloud-sync-journal.v1";
const DISABLED_KEY: &str = "entrevoix.cloud-sync-journal.disabled.v1";

#[derive(Default)]
struct MemoryDefaults {
    data: Mutex<HashMap<String, Vec<u8>>>,
    bools: Mutex<HashMap<String, bool>>,
}

impl KeyValueStoring for MemoryDefaults {
    fn data(&self, key: &str) -> Option<Vec<u8>> {
        self.data.lock().unwrap().get(key).cloned()
    }
    fn set_data(&self, key: &str, data: Vec<u8>) {
        self.data.lock().unwrap().insert(key.to_owned(), data);
    }
    fn bool(&self, key: &str) -> bool {
        self.bools
            .lock()
            .unwrap()
            .get(key)
            .copied()
            .unwrap_or(false)
    }
    fn set_bool(&self, key: &str, value: bool) {
        self.bools.lock().unwrap().insert(key.to_owned(), value);
    }
}

struct Fixture {
    defaults: Arc<MemoryDefaults>,
    logger: Arc<TestLogStore>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            defaults: Arc::default(),
            logger: Arc::default(),
        }
    }

    fn journal(&self) -> CloudSyncJournal {
        CloudSyncJournal::new(Some(self.defaults.clone()), self.logger.clone())
    }

    fn failing_journal(&self) -> CloudSyncJournal {
        CloudSyncJournal::with_encoder(
            Some(self.defaults.clone()),
            self.logger.clone(),
            Box::new(|_| Err(serde_json::Error::custom("private-instructions"))),
        )
    }

    fn messages(&self) -> Vec<String> {
        self.logger
            .entries()
            .into_iter()
            .map(|entry| entry.message)
            .collect()
    }

    fn assert_only_unavailable_logged(&self) {
        let messages = self.messages();
        assert!(!messages.is_empty());
        assert_eq!(
            messages.into_iter().collect::<HashSet<_>>(),
            HashSet::from(["Cloud sync journal unavailable.".to_owned()])
        );
    }
}

struct Values {
    p: CleanupPrompt,
    q: CleanupPrompt,
}

impl Values {
    fn new() -> Self {
        Self {
            p: CleanupPrompt::with_id(
                Uuid::from_u128(1),
                "private-p",
                "quote.bubble",
                "private-instructions",
            ),
            q: CleanupPrompt::with_id(
                Uuid::from_u128(2),
                "private-q",
                "quote.bubble",
                "private-instructions",
            ),
        }
    }
    fn edited_p(&self) -> CleanupPrompt {
        let mut result = self.p.clone();
        result.name = "private-p-edited".to_owned();
        result
    }
    fn w(&self) -> CleanupWorkflow {
        CleanupWorkflow {
            id: Uuid::from_u128(3),
            name: "private-w".to_owned(),
            prompt_ids: vec![self.p.id],
        }
    }
    fn original(&self) -> CleanupLibrary {
        library(vec![self.p.clone(), self.q.clone()], vec![self.w()])
    }
    fn intermediate(&self) -> CleanupLibrary {
        library(vec![self.edited_p()], vec![])
    }
    fn desired(&self) -> CleanupLibrary {
        library(vec![self.q.clone(), self.edited_p()], vec![self.w()])
    }
}

fn library(prompts: Vec<CleanupPrompt>, workflows: Vec<CleanupWorkflow>) -> CleanupLibrary {
    CleanupLibrary { prompts, workflows }
}

fn terms(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

// Swift: CloudSyncJournalTests.swift::testM06R3
#[test]
fn m06_r3() {
    let fixture = Fixture::new();
    let journal = fixture.journal();
    let values = Values::new();
    let x = CleanupWorkflow::new("Removed workflow", vec![values.q.id]);
    let mut renamed_p = values.p.clone();
    renamed_p.name = "Renamed prompt".to_owned();
    let new_p = CleanupPrompt::new("New prompt", "sparkles", "New instructions");
    let mut renamed_w = values.w();
    renamed_w.name = "Renamed workflow".to_owned();
    let new_w = CleanupWorkflow::new("New workflow", vec![new_p.id]);
    let confirmed = library(
        vec![values.p.clone(), values.q.clone()],
        vec![values.w(), x.clone()],
    );
    let desired = library(
        vec![renamed_p.clone(), new_p.clone()],
        vec![renamed_w.clone(), new_w.clone()],
    );
    assert!(journal.record_cleanup(&library(vec![], vec![]), &confirmed));
    assert!(journal.acknowledge_cleanup(&confirmed, journal.cleanup().unwrap().revision));
    assert!(journal.record_cleanup(&confirmed, &desired));
    let revision = journal.cleanup().unwrap().revision;

    let restarted = fixture.journal();
    let state = restarted.cleanup().unwrap();
    assert!(restarted.is_available());
    assert_eq!(state.confirmed, Some(confirmed));
    assert_eq!(state.desired, desired);
    assert_eq!(state.revision, revision);
    assert_eq!(
        state.pending_prompt_upserts,
        vec![renamed_p.clone(), new_p.clone()]
    );
    assert_eq!(state.pending_prompt_deletes, vec![values.q.id]);
    assert_eq!(
        state.pending_workflow_upserts,
        vec![renamed_w.clone(), new_w.clone()]
    );
    assert_eq!(state.pending_workflow_deletes, vec![x.id]);
    assert_eq!(state.prompt_order, Some(vec![renamed_p.id, new_p.id]));
    assert_eq!(state.workflow_order, Some(vec![renamed_w.id, new_w.id]));
    assert!(fixture.messages().is_empty());
}

// Swift: CloudSyncJournalTests.swift::testCleanupRestart
#[test]
fn cleanup_restart() {
    let fixture = Fixture::new();
    let journal = fixture.journal();
    let values = Values::new();

    assert!(journal.record_cleanup(&values.original(), &values.intermediate()));
    assert!(journal.record_cleanup(&values.intermediate(), &values.desired()));

    let restarted = fixture.journal();
    assert!(restarted.is_available());
    let state = restarted.cleanup().unwrap();
    assert_eq!(state.revision, 2);
    assert_eq!(state.desired, values.desired());
    assert_eq!(state.confirmed, None);
    assert_eq!(
        state.pending_prompt_upserts,
        vec![values.edited_p(), values.q.clone()]
    );
    assert_eq!(state.pending_workflow_upserts, vec![values.w()]);
    assert!(state.pending_prompt_deletes.is_empty());
    assert!(state.pending_workflow_deletes.is_empty());
    assert_eq!(state.prompt_order, Some(vec![values.q.id, values.p.id]));
    assert_eq!(state.workflow_order, Some(vec![values.w().id]));
    assert!(fixture.messages().is_empty());
}

// Swift: CloudSyncJournalTests.swift::testDictionaryRestart
#[test]
fn dictionary_restart() {
    let fixture = Fixture::new();
    let journal = fixture.journal();
    assert!(journal.record_dictionary(&terms(&[" old ", "keep"]), &terms(&["new", "keep"])));
    assert!(journal.record_dictionary(&terms(&["new", "keep"]), &terms(&["keep", "new"])));

    let restarted = fixture.journal();
    assert!(restarted.is_available());
    let state = restarted.dictionary().unwrap();
    assert_eq!(state.revision, 2);
    assert_eq!(state.desired, terms(&["keep", "new"]));
    assert_eq!(state.confirmed, None);
    assert_eq!(state.pending_upserts, terms(&["new"]));
    assert_eq!(state.pending_deletes, terms(&["old"]));
    assert_eq!(state.order, Some(terms(&["keep", "new"])));
    assert!(fixture.messages().is_empty());
}

// Swift: CloudSyncJournalTests.swift::testRevisionAcknowledgment
#[test]
fn revision_acknowledgment() {
    let fixture = Fixture::new();
    let journal = fixture.journal();
    let values = Values::new();
    assert!(journal.record_cleanup(&values.original(), &values.intermediate()));
    assert!(journal.record_cleanup(&values.intermediate(), &values.desired()));
    assert!(journal.record_dictionary(&terms(&[" old ", "keep"]), &terms(&["new", "keep"])));
    assert!(journal.record_dictionary(&terms(&["new", "keep"]), &terms(&["keep", "new"])));
    let bytes = fixture.defaults.data(JOURNAL_KEY).unwrap();
    let cleanup_before = journal.cleanup();
    let dictionary_before = journal.dictionary();

    assert!(!journal.acknowledge_cleanup(&values.intermediate(), 1));
    assert_eq!(fixture.defaults.data(JOURNAL_KEY), Some(bytes.clone()));
    assert_eq!(journal.cleanup(), cleanup_before);
    assert_eq!(journal.dictionary(), dictionary_before);
    assert!(!journal.acknowledge_dictionary(&terms(&["new", "keep"]), 1));
    assert_eq!(fixture.defaults.data(JOURNAL_KEY), Some(bytes));
    assert_eq!(journal.cleanup(), cleanup_before);
    assert_eq!(journal.dictionary(), dictionary_before);

    assert!(journal.acknowledge_cleanup(&values.desired(), 2));
    assert!(journal.acknowledge_dictionary(&terms(&["keep", "new"]), 2));
    let restarted = fixture.journal();
    assert!(restarted.is_available());
    let cleanup = restarted.cleanup().unwrap();
    assert_eq!(cleanup.revision, 2);
    assert_eq!(cleanup.desired, values.desired());
    assert_eq!(cleanup.confirmed, Some(values.desired()));
    assert!(cleanup.pending_prompt_upserts.is_empty());
    assert!(cleanup.pending_prompt_deletes.is_empty());
    assert!(cleanup.pending_workflow_upserts.is_empty());
    assert!(cleanup.pending_workflow_deletes.is_empty());
    assert_eq!(cleanup.prompt_order, None);
    assert_eq!(cleanup.workflow_order, None);
    let dictionary = restarted.dictionary().unwrap();
    assert_eq!(dictionary.revision, 2);
    assert_eq!(dictionary.desired, terms(&["keep", "new"]));
    assert_eq!(dictionary.confirmed, Some(terms(&["keep", "new"])));
    assert!(dictionary.pending_upserts.is_empty());
    assert!(dictionary.pending_deletes.is_empty());
    assert_eq!(dictionary.order, None);
}

// Swift: CloudSyncJournalTests.swift::testInvalidRoot
#[test]
fn invalid_root() {
    for text in ["{\"version\":2}", "not-json"] {
        let fixture = Fixture::new();
        let bytes = text.as_bytes().to_vec();
        fixture.defaults.set_data(JOURNAL_KEY, bytes.clone());
        let journal = fixture.journal();
        assert!(!journal.is_available());
        let values = Values::new();
        assert!(!journal.record_cleanup(&values.original(), &values.desired()));
        assert!(!journal.record_dictionary(&terms(&["old"]), &terms(&["new"])));
        assert_eq!(fixture.defaults.data(JOURNAL_KEY), Some(bytes));
        fixture.assert_only_unavailable_logged();
    }
}

// Swift: CloudSyncJournalTests.swift::testEncodingFailure
#[test]
fn encoding_failure() {
    for library in ["cleanup", "dictionary"] {
        let fixture = Fixture::new();
        let values = Values::new();
        let initial = fixture.journal();
        if library == "cleanup" {
            assert!(initial.record_cleanup(&values.original(), &values.intermediate()));
        } else {
            assert!(initial.record_dictionary(&terms(&["old", "keep"]), &terms(&["new", "keep"])));
        }
        let bytes = fixture.defaults.data(JOURNAL_KEY).unwrap();
        let journal = fixture.failing_journal();
        assert!(journal.is_available());
        if library == "cleanup" {
            assert!(!journal.record_cleanup(&values.intermediate(), &values.desired()));
            assert_eq!(journal.cleanup().map(|state| state.revision), Some(2));
            assert_eq!(
                journal.cleanup().map(|state| state.desired),
                Some(values.desired())
            );
        } else {
            assert!(!journal.record_dictionary(&terms(&["new", "keep"]), &terms(&["keep", "new"])));
            assert_eq!(journal.dictionary().map(|state| state.revision), Some(2));
            assert_eq!(
                journal.dictionary().map(|state| state.desired),
                Some(terms(&["keep", "new"]))
            );
        }
        assert!(!journal.is_available());
        assert_eq!(fixture.defaults.data(JOURNAL_KEY), Some(bytes.clone()));
        assert!(fixture.defaults.bool(DISABLED_KEY));
        let restarted = fixture.journal();
        assert!(!restarted.is_available());
        assert!(!restarted.record_cleanup(&values.original(), &values.desired()));
        assert!(!restarted.record_dictionary(&terms(&["old"]), &terms(&["new"])));
        assert_eq!(fixture.defaults.data(JOURNAL_KEY), Some(bytes));
        fixture.assert_only_unavailable_logged();
    }
}

// Swift: CloudSyncJournalTests.swift::testUnavailableWrappers
// Not ported: exercises the CloudKit sync wrappers (CleanupLibraryCloudSync, DictationDictionaryCloudSync), which stay native.

// Swift: CloudSyncJournalTests.swift::testInjectionIsolation
// Not ported: checks how the CloudKit sync wrappers share an injected journal and leave UserDefaults.standard untouched.

#[test]
fn golden_payloads_round_trip() {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    for name in ["cloud_sync_journal.json", "cloud_sync_journal_empty.json"] {
        let bytes = std::fs::read(format!("{fixtures}{name}")).unwrap();
        let payload: JournalPayload = serde_json::from_slice(&bytes).unwrap();
        let expected: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json::to_value(&payload).unwrap(), expected, "{name}");
    }
    let payload: JournalPayload = serde_json::from_slice(
        &std::fs::read(format!("{fixtures}cloud_sync_journal.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(payload.dictionary.unwrap().revision, u64::MAX);

    let defaults = Arc::new(MemoryDefaults::default());
    defaults.set_data(
        JOURNAL_KEY,
        std::fs::read(format!("{fixtures}cloud_sync_journal.json")).unwrap(),
    );
    let journal = CloudSyncJournal::new(Some(defaults), Arc::new(TestLogStore::default()));
    assert!(journal.is_available());
    assert!(!journal.record_dictionary(&terms(&["Symfony"]), &terms(&["Other"])));
}
