//! Preferences, cleanup library and provider catalog, as JSON matching the Swift encoder.

use std::collections::HashMap;

use entrevoix_core::domain::{
    AppPreferences, CleanupPrompt, CleanupPromptExport, CleanupPromptLibrary, CleanupWorkflow,
    CleanupWorkflowLibrary, PreferencesMigrator, ProviderCapability, ProviderConfiguration,
    ProviderValidationIssue, RemoteProviderKind, RemoteProviderProfile,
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

/// Decodes stored preferences without migrating them.
#[uniffi::export]
pub fn preferences_load(stored_json: Option<String>) -> PreferencesLoad {
    let Some(stored) = stored_json else {
        return PreferencesLoad::Loaded {
            preferences_json: encode(&AppPreferences::default()),
            fresh: true,
            secret_migration_copies: HashMap::new(),
        };
    };
    match PreferencesLoadResult::from_stored(stored.as_bytes()) {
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
) -> Result<String, CleanupWorkflowValidationFailure> {
    let workflow: CleanupWorkflow = serde_json::from_str(&workflow_json)?;
    let workflows: Vec<CleanupWorkflow> = serde_json::from_str(&workflows_json)?;
    Ok(encode(&CleanupWorkflowLibrary::validated_saving(
        &workflow, &workflows,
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

#[uniffi::export]
pub fn remote_provider_validation_issues(
    profile_json: String,
    api_key: String,
    existing_names: Vec<String>,
) -> Result<Vec<ProviderValidationIssue>, EntrevoixError> {
    let profile: RemoteProviderProfile = serde_json::from_str(&profile_json)?;
    Ok(profile.validation_issues(&api_key, &existing_names))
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

    fn value(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn load_migrate_encode_matches_swift_fixture() {
        let PreferencesLoad::Loaded {
            preferences_json,
            fresh,
            ..
        } = preferences_load(Some(fixture("legacy_schema12_constructed.json")))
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
            preferences_load(Some(fixture("store_future_all.json"))),
            PreferencesLoad::Incompatible { schema_version: 17 }
        );
        let PreferencesLoad::Recovered { preferences_json } =
            preferences_load(Some(fixture("store_invalid_all.json")))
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
        } = preferences_load(Some(fixture("legacy_schema8_collision.json")))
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
            cleanup_workflow_validated_saving(workflow.to_string(), "[]".into()),
            Err(CleanupWorkflowValidationFailure::EmptyWorkflow)
        );
    }

    #[test]
    fn new_profiles_use_presets_and_report_validation_issues() {
        let profile = remote_provider_profile_new(RemoteProviderKind::Anthropic);
        assert_eq!(value(&profile)["baseURL"], "https://api.anthropic.com/v1");
        assert_eq!(
            remote_provider_validation_issues(profile, String::new(), vec![]).unwrap(),
            vec![ProviderValidationIssue::MissingApiKey]
        );
    }

    #[test]
    fn model_discovery_uses_the_models_path() {
        let profile = RemoteProviderProfile::anthropic();
        let configuration = model_discovery_configuration(&profile).unwrap();
        assert_eq!(configuration.path, profile.models_path);
        assert_eq!(configuration.base_url, profile.base_url);
    }
}
