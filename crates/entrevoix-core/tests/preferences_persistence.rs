//! JSON parts of Swift `EntrevoixAdapterAPITests/PreferencesPersistenceTests.swift`, run
//! against `PreferencesLoadResult::from_stored`, the decision every platform store shares.

use entrevoix_core::domain::{
    AppPreferences, AppPreferencesInit, OutputMode, ProviderCatalogEntry, RemoteProviderProfile,
};
use entrevoix_core::ports::PreferencesLoadResult;
use serde_json::{Map, Value, json};

fn original() -> AppPreferences {
    AppPreferences::new(AppPreferencesInit {
        trim_leading_and_trailing_silence: false,
        reduce_long_internal_pauses: false,
        output_mode: OutputMode::Clipboard,
        ..Default::default()
    })
}

fn object(preferences: &AppPreferences) -> Map<String, Value> {
    match serde_json::to_value(preferences).unwrap() {
        Value::Object(map) => map,
        _ => unreachable!(),
    }
}

const REMAINDERS: [&str; 5] = [
    "triggerMode",
    "outputMode",
    "providerKind",
    "cleanupEnabled",
    "all",
];

fn future_preferences_data(variant: &str) -> Map<String, Value> {
    let mut json = object(&AppPreferences::new(AppPreferencesInit {
        schema_version: AppPreferences::CURRENT_SCHEMA_VERSION + 1,
        provider_catalog: vec![ProviderCatalogEntry::Remote(
            RemoteProviderProfile::compatible(),
        )],
        ..Default::default()
    }));
    if matches!(variant, "triggerMode" | "all") {
        json.insert("triggerMode".into(), json!("future"));
    }
    if matches!(variant, "outputMode" | "all") {
        json.insert("outputMode".into(), json!("future"));
    }
    if matches!(variant, "cleanupEnabled" | "all") {
        json.insert("cleanupEnabled".into(), json!("changed-type"));
    }
    if matches!(variant, "providerKind" | "all") {
        json["providerCatalog"][0]["remote"]["_0"]["kind"] = json!("future");
    }
    json
}

// Swift: PreferencesPersistenceTests.swift::compatiblePreferencesPreserveBytes
// Byte preservation in UserDefaults is the store adapter's job; this checks the decoding.
#[test]
fn compatible_preferences_preserve_bytes() {
    for schema in ["current", "missing", "null", "legacy"] {
        let mut json = object(&original());
        match schema {
            "missing" => {
                json.remove("schemaVersion");
            }
            "null" => {
                json.insert("schemaVersion".into(), Value::Null);
            }
            "legacy" => {
                json.insert("schemaVersion".into(), json!(8));
            }
            _ => {}
        }
        let data = serde_json::to_vec(&json).unwrap();

        let PreferencesLoadResult::Loaded(loaded) = PreferencesLoadResult::from_stored(&data)
        else {
            panic!("{schema}: expected compatible preferences");
        };
        let mut expected = original();
        if schema != "current" {
            expected.schema_version = 8;
        }
        assert_eq!(loaded, expected, "{schema}");
    }
}

// Swift: PreferencesPersistenceTests.swift::corruptCurrentPreferencesRecover
// Writing the recovery copy and the replacement defaults is the store adapter's job.
#[test]
fn corrupt_current_preferences_recover() {
    let variants = ["not-json", "invalid-header"].into_iter().chain(REMAINDERS);
    for variant in variants {
        let data = if variant == "not-json" {
            b"not-json".to_vec()
        } else {
            let mut json = if REMAINDERS.contains(&variant) {
                future_preferences_data(variant)
            } else {
                object(&original())
            };
            let schema = if variant == "invalid-header" {
                json!("invalid")
            } else {
                json!(AppPreferences::CURRENT_SCHEMA_VERSION)
            };
            json.insert("schemaVersion".into(), schema);
            serde_json::to_vec(&json).unwrap()
        };

        assert_eq!(
            PreferencesLoadResult::from_stored(&data),
            PreferencesLoadResult::Recovered(AppPreferences::default()),
            "{variant}"
        );
        let replacement = serde_json::to_vec(&AppPreferences::default()).unwrap();
        assert_eq!(
            serde_json::from_slice::<AppPreferences>(&replacement).unwrap(),
            AppPreferences::default()
        );
    }
}

// Swift: PreferencesPersistenceTests.swift::freshLoadSaveAndReset
// The absent key (ffi `preferences_load(None)`), the recovery file and reset are the store adapter's job.
#[test]
fn fresh_load_save_and_reset() {
    let mut saved = AppPreferences::new(AppPreferencesInit {
        schema_version: 1,
        output_mode: OutputMode::Clipboard,
        ..Default::default()
    });
    // What `PreferencesStoring::save` writes.
    saved.schema_version = AppPreferences::CURRENT_SCHEMA_VERSION;
    let data = serde_json::to_vec(&saved).unwrap();

    let PreferencesLoadResult::Loaded(loaded) = PreferencesLoadResult::from_stored(&data) else {
        panic!("expected saved preferences");
    };
    assert_eq!(loaded.schema_version, 16);
    assert_eq!(loaded.output_mode, OutputMode::Clipboard);
}

// Swift: PreferencesPersistenceTests.swift::futurePreferencesWithInvalidRemainderPreserveBytesAndRecovery
// Leaving the stored bytes and an existing recovery file untouched is the store adapter's job.
#[test]
fn future_preferences_with_invalid_remainder_preserve_bytes_and_recovery() {
    for variant in REMAINDERS {
        let data = serde_json::to_vec(&future_preferences_data(variant)).unwrap();
        assert!(
            serde_json::from_slice::<AppPreferences>(&data).is_err(),
            "{variant}"
        );
        assert_eq!(
            PreferencesLoadResult::from_stored(&data),
            PreferencesLoadResult::Incompatible {
                schema_version: AppPreferences::CURRENT_SCHEMA_VERSION + 1
            },
            "{variant}"
        );
    }
}
