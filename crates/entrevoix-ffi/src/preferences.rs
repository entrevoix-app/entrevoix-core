//! Preferences, cleanup library and provider catalog, as JSON matching the Swift encoder.

use std::collections::HashMap;

use entrevoix_core::domain::{
    AppPreferences, CleanupLibrary, CleanupPrompt, CleanupPromptExport, CleanupPromptLibrary,
    CleanupTransformationSelection, CleanupWorkflow, CleanupWorkflowLibrary, CodexModel,
    PreferencesMigrator, ProviderCapability, ProviderConfiguration, ProviderValidationIssue,
    RemoteProviderKind, RemoteProviderProfile, SttCapability, TttCapability, UpdateChannel,
};
use entrevoix_core::ports::{PreferencesLoadResult, RemoteModelDiscovering};
use entrevoix_net::RemoteModelCatalogClient;

use crate::types::{
    CleanupPromptImportFailure, CleanupPromptValidationFailure, CleanupWorkflowValidationFailure,
    EntrevoixError,
};

/// The store's decision for stored preferences (`PreferencesLoadResult`).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PreferencesLoad {
    /// `fresh` is true when nothing was stored (Swift `didLoadFreshPreferences`).
    /// `secret_migration_copies` maps a new profile id to the legacy id whose secret it copies.
    Loaded {
        preferences_json: String,
        fresh: bool,
        secret_migration_copies: HashMap<String, String>,
    },
    /// The stored data was invalid: keep a recovery copy of it and save these defaults.
    Recovered { preferences_json: String },
    /// Written by a newer schema: leave the stored data untouched.
    Incompatible { schema_version: i64 },
}

/// Decodes stored preferences without migrating them. Bytes that are not UTF-8 are recovered.
#[uniffi::export]
pub fn preferences_load(stored: Option<Vec<u8>>) -> PreferencesLoad {
    let Some(stored) = stored else {
        return PreferencesLoad::Loaded {
            preferences_json: encode(&AppPreferences::default()),
            fresh: true,
            secret_migration_copies: HashMap::new(),
        };
    };
    match PreferencesLoadResult::from_stored(&stored) {
        PreferencesLoadResult::Loaded(preferences) => PreferencesLoad::Loaded {
            preferences_json: encode(&preferences),
            fresh: false,
            secret_migration_copies: preferences
                .secret_migration_copies
                .iter()
                .map(|(new, old)| (upper(new), upper(old)))
                .collect(),
        },
        PreferencesLoadResult::Recovered(preferences) => PreferencesLoad::Recovered {
            preferences_json: preferences_encode_for_save(&preferences),
        },
        PreferencesLoadResult::Incompatible { schema_version } => {
            PreferencesLoad::Incompatible { schema_version }
        }
    }
}

/// `PreferencesMigrator.migrate`. The result is stamped with the current schema version
/// when the source was older; save it when it differs from the input.
#[uniffi::export]
pub fn preferences_migrate(
    preferences_json: String,
    localized_default_prompt: String,
) -> Result<String, EntrevoixError> {
    let preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    Ok(encode(&PreferencesMigrator::migrate(
        &preferences,
        &localized_default_prompt,
    )))
}

/// The bytes to store, stamped with the current schema version as `PreferencesStoring.save`.
#[uniffi::export]
pub fn preferences_encode(preferences_json: String) -> Result<String, EntrevoixError> {
    let preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    Ok(preferences_encode_for_save(&preferences))
}

#[uniffi::export]
pub fn preferences_default() -> String {
    encode(&AppPreferences::default())
}

/// Applies the catalogue and cleanup-selection normalization (`normalizeProviderReferences`
/// then `normalizeCleanupSelection`).
#[uniffi::export]
pub fn preferences_normalized(preferences_json: String) -> Result<String, EntrevoixError> {
    let mut preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    preferences.normalize_provider_references();
    preferences.normalize_cleanup_selection();
    Ok(encode(&preferences))
}

/// Only `normalizeProviderReferences`, as `AppPreferences.init` runs it: the cleanup
/// selection is kept as given.
#[uniffi::export]
pub fn preferences_provider_references_normalized(
    preferences_json: String,
) -> Result<String, EntrevoixError> {
    let mut preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    preferences.normalize_provider_references();
    Ok(encode(&preferences))
}

/// `cleanupFallbackSelection()`: the selection JSON, or `None` when there is no prompt.
#[uniffi::export]
pub fn preferences_cleanup_fallback(
    preferences_json: String,
) -> Result<Option<String>, EntrevoixError> {
    let preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    Ok(preferences.cleanup_fallback_selection().map(|s| encode(&s)))
}

/// `isValidCleanupSelection(_:)`; `None` is never valid.
#[uniffi::export]
pub fn preferences_is_valid_cleanup_selection(
    preferences_json: String,
    selection_json: Option<String>,
) -> Result<bool, EntrevoixError> {
    let preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    let selection: Option<CleanupTransformationSelection> = selection_json
        .map(|json| serde_json::from_str(&json))
        .transpose()?;
    Ok(preferences.is_valid_cleanup_selection(selection))
}

/// `AppPreferences.normalizedDictationDictionary`.
#[uniffi::export]
pub fn dictation_dictionary_normalized(terms: Vec<String>) -> Vec<String> {
    AppPreferences::normalized_dictation_dictionary(&terms)
}

/// The preferences after adopting a synchronized cleanup library (`{prompts, workflows}`).
#[uniffi::export]
pub fn preferences_applying_remote_cleanup_library(
    preferences_json: String,
    library_json: String,
) -> Result<String, EntrevoixError> {
    let mut preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    let library: CleanupLibrary = serde_json::from_str(&library_json)?;
    preferences.apply_remote_cleanup_library(library);
    Ok(encode(&preferences))
}

/// The preferences with the cleanup library reset to the localized default prompt.
#[uniffi::export]
pub fn cleanup_library_reset(
    preferences_json: String,
    localized_default_prompt: String,
) -> Result<String, EntrevoixError> {
    let mut preferences: AppPreferences = serde_json::from_str(&preferences_json)?;
    preferences.reset_cleanup_library(&localized_default_prompt);
    Ok(encode(&preferences))
}

fn preferences_encode_for_save(preferences: &AppPreferences) -> String {
    let mut stamped = preferences.clone();
    stamped.schema_version = AppPreferences::CURRENT_SCHEMA_VERSION;
    encode(&stamped)
}

fn encode<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("Entrevoix values always serialize")
}

fn upper(id: &uuid::Uuid) -> String {
    id.to_string().to_uppercase()
}

/// `CleanupPromptLibrary.validatedSaving`: the prompt as it should be saved.
#[uniffi::export]
pub fn cleanup_prompt_validated_saving(
    prompt_json: String,
    prompts_json: String,
) -> Result<String, CleanupPromptValidationFailure> {
    let prompt: CleanupPrompt = serde_json::from_str(&prompt_json)?;
    let prompts: Vec<CleanupPrompt> = serde_json::from_str(&prompts_json)?;
    Ok(encode(&CleanupPromptLibrary::validated_saving(
        &prompt, &prompts,
    )?))
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct CleanupPromptImport {
    pub imported_prompts_json: String,
    pub skipped_count: u64,
}

/// Reads a prompt export file and merges its valid prompts (`CleanupPromptLibrary.importing`).
#[uniffi::export]
pub fn cleanup_prompts_import(
    export_json: String,
    existing_prompts_json: String,
) -> Result<CleanupPromptImport, CleanupPromptImportFailure> {
    let export = CleanupPromptExport::decoded_json(export_json.as_bytes())?;
    let existing: Vec<CleanupPrompt> = serde_json::from_str(&existing_prompts_json)
        .map_err(|_| CleanupPromptImportFailure::InvalidFile)?;
    let result = CleanupPromptLibrary::importing(&export.prompts, &existing);
    Ok(CleanupPromptImport {
        imported_prompts_json: encode(&result.imported_prompts),
        skipped_count: result.skipped_count as u64,
    })
}

/// The prompt export file contents (pretty-printed, sorted keys).
#[uniffi::export]
pub fn cleanup_prompts_export(prompts_json: String) -> Result<String, EntrevoixError> {
    let prompts: Vec<CleanupPrompt> = serde_json::from_str(&prompts_json)?;
    let bytes = CleanupPromptExport::new(prompts).encoded_json();
    Ok(String::from_utf8(bytes).expect("JSON is UTF-8"))
}

/// `CleanupWorkflowLibrary.validatedSaving`: the workflow as it should be saved.
#[uniffi::export]
pub fn cleanup_workflow_validated_saving(
    workflow_json: String,
    workflows_json: String,
    prompts_json: String,
) -> Result<String, CleanupWorkflowValidationFailure> {
    let workflow: CleanupWorkflow = serde_json::from_str(&workflow_json)?;
    let workflows: Vec<CleanupWorkflow> = serde_json::from_str(&workflows_json)?;
    let prompts: Vec<CleanupPrompt> = serde_json::from_str(&prompts_json)?;
    Ok(encode(&CleanupWorkflowLibrary::validated_saving(
        &workflow, &workflows, &prompts,
    )?))
}

/// A new remote profile with a fresh id, from the OpenAI, compatible or Anthropic preset.
#[uniffi::export]
pub fn remote_provider_profile_new(kind: RemoteProviderKind) -> String {
    encode(&match kind {
        RemoteProviderKind::OpenAI => RemoteProviderProfile::openai(),
        RemoteProviderKind::OpenAICompatible => RemoteProviderProfile::compatible(),
        RemoteProviderKind::Anthropic => RemoteProviderProfile::anthropic(),
    })
}

/// A remote profile draft with its preset fields locked, and what blocks saving it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RemoteProviderValidation {
    pub normalized_profile_json: String,
    pub issues: Vec<ProviderValidationIssue>,
}

/// Normalizes the preset fields first, then validates (Swift `validationIssues`).
#[uniffi::export]
pub fn remote_provider_validated(
    profile_json: String,
    api_key: String,
    existing_names: Vec<String>,
) -> Result<RemoteProviderValidation, EntrevoixError> {
    let mut profile: RemoteProviderProfile = serde_json::from_str(&profile_json)?;
    profile.normalize_fixed_provider_fields();
    Ok(RemoteProviderValidation {
        issues: profile.validation_issues(&api_key, &existing_names),
        normalized_profile_json: encode(&profile),
    })
}

/// What blocks a schema-8 `ProviderConfiguration` (Swift `ProviderConfiguration.validationIssues`).
#[uniffi::export]
pub fn provider_configuration_validation_issues(
    configuration_json: String,
    api_key: String,
) -> Result<Vec<ProviderValidationIssue>, EntrevoixError> {
    let configuration: ProviderConfiguration = serde_json::from_str(&configuration_json)?;
    Ok(configuration.validation_issues(&api_key))
}

/// The JSON of a new `STTCapability()` or `TTTCapability()`.
#[uniffi::export]
pub fn remote_provider_capability_default(capability: ProviderCapability) -> String {
    match capability {
        ProviderCapability::Stt => encode(&SttCapability::default()),
        ProviderCapability::Ttt => encode(&TttCapability::default()),
    }
}

/// The Sparkle appcast channel; stable has none.
#[uniffi::export]
pub fn update_channel_sparkle_name(channel: UpdateChannel) -> Option<String> {
    channel.sparkle_channel_name().map(str::to_owned)
}

/// Whether switching from `current` to `channel` takes a riskier channel.
#[uniffi::export]
pub fn update_channel_requires_confirmation(
    channel: UpdateChannel,
    current: UpdateChannel,
) -> bool {
    channel.requires_confirmation(current)
}

/// The Codex model identifiers, in picker order.
#[uniffi::export]
pub fn codex_models() -> Vec<String> {
    CodexModel::ALL
        .iter()
        .map(|m| m.raw_value().to_owned())
        .collect()
}

#[uniffi::export]
pub fn codex_model_default() -> String {
    CodexModel::default().raw_value().to_owned()
}

/// Lists the models of a remote profile (Swift `ProviderStore.loadModels`).
#[uniffi::export(async_runtime = "tokio")]
pub async fn remote_provider_discover_models(
    profile_json: String,
    api_key: String,
) -> Result<Vec<String>, EntrevoixError> {
    let profile: RemoteProviderProfile = serde_json::from_str(&profile_json)?;
    let configuration = model_discovery_configuration(&profile).ok_or(EntrevoixError::from(
        entrevoix_core::domain::PortError::unloggable("The provider has no capability."),
    ))?;
    Ok(RemoteModelCatalogClient::new()
        .discover_models(&configuration, &api_key)
        .await?)
}

fn model_discovery_configuration(profile: &RemoteProviderProfile) -> Option<ProviderConfiguration> {
    let capability = if profile.stt.is_none() {
        ProviderCapability::Ttt
    } else {
        ProviderCapability::Stt
    };
    let mut configuration = profile.configuration(capability)?;
    configuration.path.clone_from(&profile.models_path);
    Some(configuration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture(name: &str) -> String {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../entrevoix-core/tests/fixtures/"
        );
        std::fs::read_to_string(format!("{path}{name}")).unwrap()
    }

    fn fixture_bytes(name: &str) -> Vec<u8> {
        fixture(name).into_bytes()
    }

    fn value(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn load_migrate_encode_matches_swift_fixture() {
        let PreferencesLoad::Loaded {
            preferences_json,
            fresh,
            ..
        } = preferences_load(Some(fixture_bytes("legacy_schema12_constructed.json")))
        else {
            panic!("expected loaded");
        };
        assert!(!fresh);
        assert_eq!(
            value(&preferences_json),
            value(&fixture("legacy_schema12_constructed.decoded.json"))
        );
        let migrated = preferences_migrate(
            preferences_json,
            AppPreferences::DEFAULT_CLEANUP_PROMPT.into(),
        )
        .unwrap();
        assert_eq!(
            value(&preferences_encode(migrated).unwrap()),
            value(&fixture("legacy_schema12_constructed.expected.json"))
        );
    }

    #[test]
    fn missing_preferences_load_fresh_defaults() {
        assert_eq!(
            preferences_load(None),
            PreferencesLoad::Loaded {
                preferences_json: preferences_default(),
                fresh: true,
                secret_migration_copies: HashMap::new(),
            }
        );
    }

    #[test]
    fn future_and_invalid_preferences_follow_the_store_contract() {
        assert_eq!(
            preferences_load(Some(fixture_bytes("store_future_all.json"))),
            PreferencesLoad::Incompatible { schema_version: 17 }
        );
        let PreferencesLoad::Recovered { preferences_json } =
            preferences_load(Some(fixture_bytes("store_invalid_all.json")))
        else {
            panic!("expected recovered");
        };
        assert_eq!(value(&preferences_json), value(&preferences_default()));
    }

    #[test]
    fn schema_eight_collision_reports_the_secret_copy() {
        let PreferencesLoad::Loaded {
            preferences_json,
            secret_migration_copies,
            ..
        } = preferences_load(Some(fixture_bytes("legacy_schema8_collision.json")))
        else {
            panic!("expected loaded");
        };
        let preferences: AppPreferences = serde_json::from_str(&preferences_json).unwrap();
        let (new, old) = secret_migration_copies.into_iter().next().unwrap();
        assert_eq!(
            preferences.selected_ttt_provider_id.unwrap().id(),
            new,
            "the copy targets the fresh cleanup profile"
        );
        assert_ne!(new, old);
    }

    #[test]
    fn invalid_json_is_reported_without_echoing_it() {
        let error = preferences_migrate("{\"secret\":".into(), String::new()).unwrap_err();
        assert_eq!(error, EntrevoixError::InvalidJson);
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn prompt_library_round_trips_through_export_and_import() {
        let prompts = value(&fixture("cleanup_prompt_export.json"))["prompts"].clone();
        let count = prompts.as_array().unwrap().len() as u64;
        let prompts = prompts.to_string();
        let export = cleanup_prompts_export(prompts.clone()).unwrap();
        assert_eq!(export, fixture("cleanup_prompt_export.json"));
        let import = cleanup_prompts_import(export, prompts).unwrap();
        assert_eq!(import.skipped_count, count, "every name is already taken");
        assert_eq!(
            cleanup_prompts_import(
                fixture("cleanup_prompt_export_unsupported_version.json"),
                "[]".into()
            ),
            Err(CleanupPromptImportFailure::UnsupportedVersion)
        );
    }

    #[test]
    fn prompt_and_workflow_validation_map_errors() {
        let prompt = fixture("cleanup_prompt.json");
        assert_eq!(
            cleanup_prompt_validated_saving(prompt.clone(), format!("[{prompt}]")).map(|_| ()),
            Ok(())
        );
        let mut renamed = value(&prompt);
        renamed["id"] = "00000000-0000-0000-0000-0000000000AA".into();
        assert_eq!(
            cleanup_prompt_validated_saving(renamed.to_string(), format!("[{prompt}]")),
            Err(CleanupPromptValidationFailure::DuplicateName)
        );
        let mut workflow = value(&fixture("cleanup_workflow.json"));
        workflow["promptIDs"] = Value::Array(vec![]);
        assert_eq!(
            cleanup_workflow_validated_saving(workflow.to_string(), "[]".into(), "[]".into()),
            Err(CleanupWorkflowValidationFailure::EmptyWorkflow)
        );
    }

    #[test]
    fn new_profiles_use_presets_and_report_validation_issues() {
        let profile = remote_provider_profile_new(RemoteProviderKind::Anthropic);
        assert_eq!(value(&profile)["baseURL"], "https://api.anthropic.com/v1");
        assert_eq!(
            remote_provider_validated(profile, String::new(), vec![])
                .unwrap()
                .issues,
            vec![ProviderValidationIssue::MissingApiKey]
        );
    }

    #[test]
    fn configuration_validation_checks_the_endpoint_and_key() {
        let configuration = encode(&ProviderConfiguration::openai_transcription());
        assert_eq!(
            provider_configuration_validation_issues(configuration, String::new()).unwrap(),
            vec![ProviderValidationIssue::MissingApiKey]
        );
        assert_eq!(
            provider_configuration_validation_issues(
                r#"{"baseURL":"ftp://example.com","model":"m"}"#.into(),
                "key".into()
            )
            .unwrap(),
            vec![ProviderValidationIssue::InvalidEndpoint]
        );
        assert!(provider_configuration_validation_issues("{".into(), String::new()).is_err());
    }

    #[test]
    fn model_discovery_uses_the_models_path() {
        let profile = RemoteProviderProfile::anthropic();
        let configuration = model_discovery_configuration(&profile).unwrap();
        assert_eq!(configuration.path, profile.models_path);
        assert_eq!(configuration.base_url, profile.base_url);
    }

    #[test]
    fn non_utf8_bytes_are_recovered_with_defaults() {
        let PreferencesLoad::Recovered { preferences_json } =
            preferences_load(Some(vec![0xff, 0xfe, b'{']))
        else {
            panic!("expected recovered");
        };
        assert_eq!(value(&preferences_json), value(&preferences_default()));
    }

    #[test]
    fn full_preferences_are_value_unchanged_through_encode() {
        let full = fixture("preferences_full.json");
        assert_eq!(
            value(&preferences_encode(full.clone()).unwrap()),
            value(&full)
        );
    }

    // D0 option B: a stored "flac" is rewritten as "wav" and never written back.
    #[test]
    fn stored_flac_upload_format_is_saved_as_wav() {
        let PreferencesLoad::Loaded {
            preferences_json, ..
        } = preferences_load(Some(fixture_bytes("upload_format_flac.json")))
        else {
            panic!("expected loaded");
        };
        let migrated = preferences_migrate(
            preferences_json,
            AppPreferences::DEFAULT_CLEANUP_PROMPT.into(),
        )
        .unwrap();
        let saved = preferences_encode(migrated).unwrap();
        assert!(!saved.contains("flac"));
        assert_eq!(
            value(&saved),
            value(&fixture("upload_format_flac.expected.json"))
        );
        assert!(!remote_provider_capability_default(ProviderCapability::Stt).contains("flac"));
    }

    #[test]
    fn normalization_drops_dangling_references_and_selections() {
        let mut full = value(&fixture("preferences_full.json"));
        full["selectedSTTProviderID"] =
            serde_json::json!({"remote": {"_0": "00000000-0000-0000-0000-0000000000FF"}});
        full["activeCleanupSelection"] =
            serde_json::json!({"prompt": {"_0": "00000000-0000-0000-0000-0000000000FF"}});
        // Decoding already normalizes the catalogue; the explicit call fixes the selection.
        let normalized: AppPreferences =
            serde_json::from_str(&preferences_normalized(full.to_string()).unwrap()).unwrap();
        assert_eq!(normalized.selected_stt_provider_id, None);
        let references_only: AppPreferences = serde_json::from_str(
            &preferences_provider_references_normalized(full.to_string()).unwrap(),
        )
        .unwrap();
        assert_eq!(references_only.selected_stt_provider_id, None);
        assert_eq!(
            references_only.active_cleanup_selection.map(|s| encode(&s)),
            Some(full["activeCleanupSelection"].to_string())
        );
        let fallback = preferences_cleanup_fallback(full.to_string()).unwrap();
        assert_eq!(
            normalized.active_cleanup_selection.map(|s| encode(&s)),
            fallback
        );
        assert!(
            preferences_is_valid_cleanup_selection(full.to_string(), fallback.clone()).unwrap()
        );
        assert!(!preferences_is_valid_cleanup_selection(full.to_string(), None).unwrap());
        assert_eq!(
            dictation_dictionary_normalized(vec![" a ".into(), "".into(), "a".into(), "b".into()]),
            ["a", "b"]
        );
    }

    // Swift: CloudSyncLifecycleStoreTests.swift:288 testSelection
    #[test]
    fn remote_library_keeps_valid_selections_and_falls_back_otherwise() {
        use entrevoix_core::domain::{
            CleanupTransformationSelection as Selection, ProviderCatalogEntry,
        };
        let p = CleanupPrompt::new("Clean", "sparkles", "Remote instructions");
        let valid = CleanupWorkflow::new("Valid", vec![p.id]);
        let missing = CleanupWorkflow::new("Missing", vec![uuid::Uuid::new_v4()]);
        let openai = ProviderCatalogEntry::Remote(RemoteProviderProfile::openai());
        let library = |prompts: Vec<CleanupPrompt>, workflows: Vec<CleanupWorkflow>| {
            encode(&CleanupLibrary { prompts, workflows })
        };
        for selection in [
            Selection::Prompt(p.id),
            Selection::Workflow(valid.id),
            Selection::Workflow(missing.id),
            Selection::Prompt(uuid::Uuid::new_v4()),
        ] {
            let initial = encode(&AppPreferences {
                selected_ttt_provider_id: Some(openai.id()),
                provider_catalog: vec![openai.clone()],
                active_cleanup_selection: Some(selection),
                cleanup_enabled: true,
                ..AppPreferences::default()
            });
            let applied = preferences_applying_remote_cleanup_library(
                initial.clone(),
                library(vec![p.clone()], vec![valid.clone(), missing.clone()]),
            )
            .unwrap();
            let decoded: AppPreferences = serde_json::from_str(&applied).unwrap();
            let expected = if selection == Selection::Workflow(valid.id) {
                selection
            } else {
                Selection::Prompt(p.id)
            };
            assert_eq!(decoded.active_cleanup_selection, Some(expected));
            assert_eq!(decoded.cleanup_workflows, [valid.clone(), missing.clone()]);
            assert!(decoded.cleanup_enabled);
            if expected == Selection::Prompt(p.id) {
                assert_eq!(decoded.cleanup_prompt, p.instructions);
            }
            let initial: AppPreferences = serde_json::from_str(&initial).unwrap();
            assert_eq!(decoded.provider_catalog, initial.provider_catalog);

            let emptied = preferences_applying_remote_cleanup_library(
                applied,
                library(vec![], vec![missing.clone()]),
            )
            .unwrap();
            let decoded: AppPreferences = serde_json::from_str(&emptied).unwrap();
            assert_eq!(decoded.active_cleanup_selection, None);
            assert!(!decoded.cleanup_enabled);
            assert_eq!(decoded.cleanup_workflows, std::slice::from_ref(&missing));
        }
    }

    #[test]
    fn reset_restores_the_localized_default_prompt_and_empties_workflows() {
        let reset: AppPreferences = serde_json::from_str(
            &cleanup_library_reset(fixture("preferences_full.json"), "Nettoie.".into()).unwrap(),
        )
        .unwrap();
        assert_eq!(reset.cleanup_prompts.len(), 1);
        assert_eq!(
            reset.cleanup_prompts[0].id,
            AppPreferences::DEFAULT_CLEANUP_PROMPT_ID
        );
        assert_eq!(reset.cleanup_prompts[0].instructions, "Nettoie.");
        assert_eq!(reset.cleanup_workflows.len(), 1, "workflows are kept");
        assert!(reset.cleanup_workflows[0].prompt_ids.is_empty());
        assert_eq!(
            reset.active_cleanup_prompt_id(),
            Some(AppPreferences::DEFAULT_CLEANUP_PROMPT_ID)
        );
        assert_eq!(reset.cleanup_prompt, "Nettoie.");
        assert_eq!(
            reset.cleanup_prompt_mode,
            entrevoix_core::domain::CleanupPromptMode::LocalizedDefault
        );
    }

    // Swift: CloudSyncLifecycleStoreTests.swift:405 testValidation
    #[test]
    fn workflow_referencing_a_missing_prompt_is_rejected() {
        let prompt = fixture("cleanup_prompt.json");
        let workflow = fixture("cleanup_workflow.json");
        assert_eq!(
            cleanup_workflow_validated_saving(workflow.clone(), "[]".into(), format!("[{prompt}]")),
            Err(CleanupWorkflowValidationFailure::MissingPrompt)
        );
        let mut both = value(&prompt);
        both["id"] = "00000000-0000-0000-0000-000000000011".into();
        assert!(
            cleanup_workflow_validated_saving(workflow, "[]".into(), format!("[{prompt},{both}]"))
                .is_ok()
        );
    }

    #[test]
    fn remote_provider_is_normalized_before_validation() {
        let mut draft = value(&remote_provider_profile_new(RemoteProviderKind::OpenAI));
        draft["baseURL"] = "http://[".into();
        draft["stt"]["path"] = "".into();
        let validated = remote_provider_validated(draft.to_string(), "key".into(), vec![]).unwrap();
        assert_eq!(validated.issues, []);
        let normalized = value(&validated.normalized_profile_json);
        assert_eq!(normalized["baseURL"], "https://api.openai.com/v1");
        assert_eq!(normalized["stt"]["path"], "audio/transcriptions");
    }

    #[test]
    fn small_catalogue_values_cross_the_ffi() {
        assert_eq!(
            value(&remote_provider_capability_default(ProviderCapability::Stt)),
            serde_json::json!({"path": "audio/transcriptions", "model": "gpt-transcribe", "uploadFormat": "wav"})
        );
        assert_eq!(
            value(&remote_provider_capability_default(ProviderCapability::Ttt)),
            serde_json::json!({"path": "responses", "model": "gpt-5-mini", "format": "responses"})
        );
        assert_eq!(update_channel_sparkle_name(UpdateChannel::Stable), None);
        assert_eq!(
            update_channel_sparkle_name(UpdateChannel::ReleaseCandidate).as_deref(),
            Some("rc")
        );
        assert!(update_channel_requires_confirmation(
            UpdateChannel::Development,
            UpdateChannel::Stable
        ));
        assert!(!update_channel_requires_confirmation(
            UpdateChannel::Stable,
            UpdateChannel::Development
        ));
        assert_eq!(codex_models().len(), 7);
        assert_eq!(codex_models()[0], codex_model_default());
        assert_eq!(codex_model_default(), "gpt-5.6-luna");
    }
}
