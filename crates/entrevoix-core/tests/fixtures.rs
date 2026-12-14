//! Golden fixtures written by the Swift encoder (see fixtures/README.md). JSON is compared
//! as parsed values because Foundation's key order is random per process.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use entrevoix_core::domain::{
    AppPreferences, AudioUploadFormat, CleanupLibrary, CleanupPrompt, CleanupPromptExport,
    CleanupPromptImportError, CleanupWorkflow, PreferencesMigrator, ProviderCatalogEntry,
    ProviderConfiguration, SttCapability,
};
use entrevoix_core::ports::{CodexCredentials, PreferencesLoadResult};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(fixture_path(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn value(name: &str) -> Value {
    serde_json::from_slice(&bytes(name)).unwrap()
}

fn decode<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_slice(&bytes(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn encode<T: Serialize>(value: &T) -> Value {
    serde_json::from_slice(&serde_json::to_vec(value).unwrap()).unwrap()
}

/// Asserts `T` decodes the fixture and re-encodes to the same JSON value.
fn assert_round_trip<T: Serialize + DeserializeOwned>(name: &str) -> T {
    let decoded: T = decode(name);
    assert_eq!(encode(&decoded), value(name), "{name}");
    decoded
}

const MINTED_PREFIX: &str = "FFFFFFFF-FFFF-FFFF-FFFF-";

fn uuid_strings(value: &Value, into: &mut HashSet<String>) {
    match value {
        Value::String(text) if Uuid::parse_str(text).is_ok() => {
            into.insert(text.to_uppercase());
        }
        Value::Array(items) => items.iter().for_each(|item| uuid_strings(item, into)),
        Value::Object(map) => map.values().for_each(|item| uuid_strings(item, into)),
        _ => {}
    }
}

/// Compares JSON values. An expected `FFFFFFFF-FFFF-FFFF-FFFF-0000000000NN` stands for an id
/// minted while decoding: it must be a fresh uppercase UUID, not an input id, and the same
/// N must map to the same id everywhere (`bindings` is shared across files of one fixture).
fn assert_matches(
    actual: &Value,
    expected: &Value,
    inputs: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    at: &str,
) {
    match (actual, expected) {
        (Value::String(actual), Value::String(expected)) if expected.starts_with(MINTED_PREFIX) => {
            assert!(
                Uuid::parse_str(actual).is_ok(),
                "{at}: {actual} is not a UUID"
            );
            assert_eq!(
                actual,
                &actual.to_uppercase(),
                "{at}: UUIDs are encoded uppercase"
            );
            assert!(
                !inputs.contains(actual),
                "{at}: {actual} reuses an input id"
            );
            match bindings.get(expected) {
                Some(bound) => assert_eq!(bound, actual, "{at}: {expected} bound to two ids"),
                None => {
                    assert!(
                        !bindings.values().any(|bound| bound == actual),
                        "{at}: {actual} bound twice"
                    );
                    bindings.insert(expected.clone(), actual.clone());
                }
            }
        }
        (Value::Object(actual), Value::Object(expected)) => {
            let actual_keys: HashSet<_> = actual.keys().collect();
            let expected_keys: HashSet<_> = expected.keys().collect();
            assert_eq!(actual_keys, expected_keys, "{at}: keys differ");
            for (key, expected) in expected {
                assert_matches(
                    &actual[key],
                    expected,
                    inputs,
                    bindings,
                    &format!("{at}.{key}"),
                );
            }
        }
        (Value::Array(actual), Value::Array(expected)) => {
            assert_eq!(actual.len(), expected.len(), "{at}: lengths differ");
            for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
                assert_matches(
                    actual,
                    expected,
                    inputs,
                    bindings,
                    &format!("{at}[{index}]"),
                );
            }
        }
        _ => assert_eq!(actual, expected, "{at}"),
    }
}

#[test]
fn current_preferences_round_trip_unchanged() {
    let names = [
        "preferences_default.json",
        "preferences_full.json",
        "preferences_case_0.json",
        "preferences_case_1.json",
        "preferences_case_2.json",
        "preferences_case_3.json",
        "preferences_case_4.json",
        "preferences_case_5.json",
        "preferences_case_6.json",
        "upload_format_wav.json",
        "upload_format_m4aAAC.json",
    ];
    for name in names {
        assert_round_trip::<AppPreferences>(name);
    }
}

#[test]
fn default_preferences_match_swift_initializer() {
    assert_eq!(
        encode(&AppPreferences::default()),
        value("preferences_default.json")
    );
    assert_eq!(
        decode::<AppPreferences>("preferences_default.json"),
        AppPreferences::default()
    );
}

#[test]
fn stored_flac_upload_format_decodes_and_reencodes_as_wav() {
    let decoded: AppPreferences = decode("upload_format_flac.json");
    let stt = decoded
        .remote_profile(decoded.selected_stt_provider_id)
        .and_then(|profile| profile.stt.clone());
    assert_eq!(
        stt.map(|stt| stt.upload_format),
        Some(AudioUploadFormat::Wav)
    );
    assert_eq!(encode(&decoded), value("upload_format_flac.expected.json"));
}

#[test]
fn legacy_preferences_decode_and_migrate_like_swift() {
    let bases = [
        "legacy_schema8",
        "legacy_schema8_collision",
        "legacy_schema12_minimal",
        "legacy_schema4_minimal",
        "legacy_schema6_languages",
        "legacy_schema4_default_prompt",
        "legacy_schema4_custom_prompt",
        "legacy_schema5_custom_prompt",
        "legacy_schema3_minimal",
        "legacy_schema10_unknown_channel",
        "legacy_schema10_minimal",
        "legacy_schema6_dangling_selection",
        "legacy_schema12_constructed",
        "legacy_schema10_constructed",
    ];
    for base in bases {
        let input = format!("{base}.json");
        let mut inputs = HashSet::new();
        uuid_strings(&value(&input), &mut inputs);
        let mut bindings = HashMap::new();

        let decoded: AppPreferences = decode(&input);
        assert_matches(
            &encode(&decoded),
            &value(&format!("{base}.decoded.json")),
            &inputs,
            &mut bindings,
            &input,
        );

        let mut migrated =
            PreferencesMigrator::migrate(&decoded, AppPreferences::DEFAULT_CLEANUP_PROMPT);
        migrated.schema_version = AppPreferences::CURRENT_SCHEMA_VERSION;
        assert_matches(
            &encode(&migrated),
            &value(&format!("{base}.expected.json")),
            &inputs,
            &mut bindings,
            &input,
        );
    }
}

#[test]
fn legacy_stt_capability_fills_defaults() {
    let decoded: SttCapability = decode("legacy_stt_capability.json");
    assert_eq!(
        encode(&decoded),
        value("legacy_stt_capability.decoded.json")
    );
}

#[test]
fn compatible_stored_preferences_load_unchanged() {
    for base in [
        "store_schema_missing",
        "store_schema_null",
        "store_schema_legacy",
    ] {
        let PreferencesLoadResult::Loaded(loaded) =
            PreferencesLoadResult::from_stored(&bytes(&format!("{base}.json")))
        else {
            panic!("{base}: expected loaded preferences");
        };
        assert_eq!(loaded.schema_version, 8, "{base}");
        assert_eq!(
            encode(&loaded),
            value(&format!("{base}.decoded.json")),
            "{base}"
        );
    }
}

#[test]
fn future_stored_preferences_are_incompatible() {
    for variant in [
        "triggerMode",
        "outputMode",
        "providerKind",
        "cleanupEnabled",
        "all",
    ] {
        let name = format!("store_future_{variant}.json");
        assert!(
            serde_json::from_slice::<AppPreferences>(&bytes(&name)).is_err(),
            "{name}"
        );
        assert_eq!(
            PreferencesLoadResult::from_stored(&bytes(&name)),
            PreferencesLoadResult::Incompatible { schema_version: 17 },
            "{name}"
        );
    }
}

#[test]
fn invalid_stored_preferences_recover_to_defaults() {
    let variants = [
        "triggerMode",
        "outputMode",
        "providerKind",
        "cleanupEnabled",
        "all",
    ];
    let names = variants
        .iter()
        .map(|variant| format!("store_invalid_{variant}.json"))
        .chain(["store_invalid_header.json".to_owned()]);
    for name in names {
        assert!(
            serde_json::from_slice::<AppPreferences>(&bytes(&name)).is_err(),
            "{name}"
        );
        assert_eq!(
            PreferencesLoadResult::from_stored(&bytes(&name)),
            PreferencesLoadResult::Recovered(AppPreferences::default()),
            "{name}"
        );
    }
}

#[test]
fn cleanup_prompt_export_is_byte_identical() {
    let decoded = CleanupPromptExport::decoded_json(&bytes("cleanup_prompt_export.json")).unwrap();
    assert_eq!(decoded.prompts.len(), 5);
    assert_eq!(
        String::from_utf8(decoded.encoded_json()).unwrap(),
        String::from_utf8(bytes("cleanup_prompt_export.json")).unwrap()
    );
}

#[test]
fn cleanup_prompt_export_escapes_slashes_like_foundation() {
    let prompt = CleanupPrompt::with_id(Uuid::from_u128(1), "In/Out", "terminal", "and/or");
    let export = CleanupPromptExport::new(vec![prompt]);
    let json = String::from_utf8(export.encoded_json()).unwrap();
    assert!(json.contains(r#""name" : "In\/Out""#), "{json}");
    assert!(json.contains(r#""instructions" : "and\/or""#), "{json}");
    assert_eq!(
        CleanupPromptExport::decoded_json(json.as_bytes()).unwrap(),
        export
    );
}

#[test]
fn cleanup_prompt_export_rejects_unsupported_fixtures() {
    assert_eq!(
        CleanupPromptExport::decoded_json(&bytes("cleanup_prompt_export_unsupported_format.json")),
        Err(CleanupPromptImportError::UnsupportedFormat)
    );
    assert_eq!(
        CleanupPromptExport::decoded_json(&bytes("cleanup_prompt_export_unsupported_version.json")),
        Err(CleanupPromptImportError::UnsupportedVersion)
    );
}

#[test]
fn cleanup_library_items_round_trip() {
    assert_round_trip::<CleanupPrompt>("cleanup_prompt.json");
    assert_round_trip::<CleanupWorkflow>("cleanup_workflow.json");
    assert_round_trip::<CleanupLibrary>("cleanup_library.json");
    assert_eq!(
        assert_round_trip::<String>("dictionary_term.json"),
        "Café “Symfony”"
    );
}

#[test]
fn provider_values_round_trip() {
    let configurations =
        assert_round_trip::<Vec<ProviderConfiguration>>("provider_configurations.json");
    assert_eq!(configurations.len(), 14);
    let entries = assert_round_trip::<Vec<ProviderCatalogEntry>>("provider_catalog_entries.json");
    assert_eq!(entries.len(), 5);
}

#[test]
fn codex_credentials_round_trip() {
    let full = assert_round_trip::<CodexCredentials>("codex_credentials.json");
    assert_eq!(full.expires_at, 800_000_000.125);
    assert_eq!(full.account_id.as_deref(), Some("fake-account"));
    let minimal = assert_round_trip::<CodexCredentials>("codex_credentials_minimal.json");
    assert_eq!(minimal.account_id, None);
    assert_eq!(minimal.compute_residency, None);
}

#[test]
fn keychain_secrets_map_decodes_by_profile_id() {
    let secrets: HashMap<Uuid, String> = decode("keychain_secrets.json");
    assert_eq!(
        secrets.get(&Uuid::from_u128(0x20)).map(String::as_str),
        Some("fake-openai-key")
    );
    assert_eq!(
        secrets.get(&Uuid::from_u128(0x23)).map(String::as_str),
        Some("fake-gateway-key")
    );
}

#[test]
fn uuids_with_letters_encode_uppercase() {
    let id = Uuid::parse_str("abcdef01-2345-6789-abcd-ef0123456789").unwrap();
    let prompt = CleanupPrompt::with_id(id, "Name", "sparkles", "Text");
    assert_eq!(
        encode(&prompt)["id"],
        "ABCDEF01-2345-6789-ABCD-EF0123456789"
    );
    assert_eq!(
        encode(&CleanupWorkflow {
            id,
            name: "W".into(),
            prompt_ids: vec![id]
        })["promptIDs"][0],
        "ABCDEF01-2345-6789-ABCD-EF0123456789"
    );
}
