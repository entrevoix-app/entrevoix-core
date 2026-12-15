use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::json::present;
use super::{
    AudioInputSelection, CleanupApiFormat, CleanupFailurePolicy, CleanupLibrary, CleanupPrompt,
    CleanupPromptMode, CleanupTransformationSelection, CleanupWorkflow, InterfaceLanguage,
    OutputMode, ProviderCapability, ProviderCatalogEntry, ProviderConfiguration,
    ProviderIdentifier, RemoteProviderKind, RemoteProviderProfile, SttCapability,
    TranscriptionLanguage, TriggerMode, TttCapability, UpdateChannel,
};

/// The versioned user preferences, persisted as JSON (UserDefaults key `entrevoix.preferences`).
///
/// `Default` is Swift's `AppPreferences()`. Decoding mirrors Swift's tolerant
/// `init(from:)`, whose defaults for missing keys differ from `Default`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    pub schema_version: i64,
    pub interface_language: InterfaceLanguage,
    pub provider_catalog: Vec<ProviderCatalogEntry>,
    #[serde(
        rename = "selectedSTTProviderID",
        skip_serializing_if = "Option::is_none"
    )]
    pub selected_stt_provider_id: Option<ProviderIdentifier>,
    #[serde(
        rename = "selectedTTTProviderID",
        skip_serializing_if = "Option::is_none"
    )]
    pub selected_ttt_provider_id: Option<ProviderIdentifier>,
    pub stt_language: TranscriptionLanguage,
    pub stt_favorite_languages: Vec<TranscriptionLanguage>,
    pub dictation_dictionary: Vec<String>,
    pub audio_input_selection: AudioInputSelection,
    pub trim_leading_and_trailing_silence: bool,
    pub reduce_long_internal_pauses: bool,
    pub trigger_mode: TriggerMode,
    pub cleanup_enabled: bool,
    pub cleanup_prompts: Vec<CleanupPrompt>,
    pub cleanup_workflows: Vec<CleanupWorkflow>,
    /// Always encoded, as `null` when empty.
    pub active_cleanup_selection: Option<CleanupTransformationSelection>,
    pub cleanup_prompt: String,
    pub cleanup_prompt_mode: CleanupPromptMode,
    pub cleanup_failure_policy: CleanupFailurePolicy,
    pub output_mode: OutputMode,
    pub launch_at_login: bool,
    pub play_feedback_sounds: bool,
    pub update_channel: UpdateChannel,
    pub has_completed_onboarding: bool,
    /// One-shot, in-memory secret copies (new id -> legacy id) for a malformed schema-8
    /// payload where STT and TTT shared an id. Never encoded.
    #[serde(skip)]
    pub secret_migration_copies: HashMap<Uuid, Uuid>,
}

/// The arguments of Swift's `AppPreferences.init`, with the same defaults.
/// [`AppPreferences::new`] applies the initializer's normalization.
#[derive(Clone, Debug)]
pub struct AppPreferencesInit {
    pub schema_version: i64,
    pub interface_language: InterfaceLanguage,
    pub provider_catalog: Vec<ProviderCatalogEntry>,
    pub selected_stt_provider_id: Option<ProviderIdentifier>,
    pub selected_ttt_provider_id: Option<ProviderIdentifier>,
    pub stt_language: TranscriptionLanguage,
    pub stt_favorite_languages: Vec<TranscriptionLanguage>,
    pub dictation_dictionary: Vec<String>,
    pub audio_input_selection: AudioInputSelection,
    pub trim_leading_and_trailing_silence: bool,
    pub reduce_long_internal_pauses: bool,
    pub trigger_mode: TriggerMode,
    pub cleanup_enabled: bool,
    pub cleanup_prompt: String,
    pub cleanup_prompt_mode: CleanupPromptMode,
    pub cleanup_prompts: Vec<CleanupPrompt>,
    pub cleanup_workflows: Vec<CleanupWorkflow>,
    pub active_cleanup_selection: Option<CleanupTransformationSelection>,
    pub active_cleanup_prompt_id: Option<Uuid>,
    pub cleanup_failure_policy: CleanupFailurePolicy,
    pub output_mode: OutputMode,
    pub launch_at_login: bool,
    pub play_feedback_sounds: bool,
    pub update_channel: UpdateChannel,
    pub has_completed_onboarding: bool,
}

impl Default for AppPreferencesInit {
    fn default() -> Self {
        Self {
            schema_version: AppPreferences::CURRENT_SCHEMA_VERSION,
            interface_language: InterfaceLanguage::Automatic,
            provider_catalog: Vec::new(),
            selected_stt_provider_id: None,
            selected_ttt_provider_id: None,
            stt_language: TranscriptionLanguage::Automatic,
            stt_favorite_languages: vec![
                TranscriptionLanguage::French,
                TranscriptionLanguage::English,
            ],
            dictation_dictionary: Vec::new(),
            audio_input_selection: AudioInputSelection::SystemDefault,
            trim_leading_and_trailing_silence: true,
            reduce_long_internal_pauses: true,
            trigger_mode: TriggerMode::PushToTalk,
            cleanup_enabled: false,
            cleanup_prompt: AppPreferences::DEFAULT_CLEANUP_PROMPT.to_owned(),
            cleanup_prompt_mode: CleanupPromptMode::LocalizedDefault,
            cleanup_prompts: vec![AppPreferences::default_cleanup_prompt_entry()],
            cleanup_workflows: Vec::new(),
            active_cleanup_selection: None,
            active_cleanup_prompt_id: None,
            cleanup_failure_policy: CleanupFailurePolicy::UseRawTranscript,
            output_mode: OutputMode::Paste,
            launch_at_login: false,
            play_feedback_sounds: true,
            update_channel: UpdateChannel::Stable,
            has_completed_onboarding: false,
        }
    }
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self::new(AppPreferencesInit::default())
    }
}

impl AppPreferences {
    pub const CURRENT_SCHEMA_VERSION: i64 = 16;
    pub const DEFAULT_CLEANUP_PROMPT_ID: Uuid = Uuid::from_u128(1);
    pub const DEFAULT_CLEANUP_PROMPT: &str = "Clean up the transcript without changing its meaning. Correct punctuation, mistakes, and hesitations. Return only the final text.";

    fn default_cleanup_prompt_entry() -> CleanupPrompt {
        CleanupPrompt::with_id(
            Self::DEFAULT_CLEANUP_PROMPT_ID,
            "Standard",
            "wand.and.stars",
            Self::DEFAULT_CLEANUP_PROMPT,
        )
    }

    pub fn new(init: AppPreferencesInit) -> Self {
        let mut favorites = normalized_favorite_languages(init.stt_favorite_languages);
        if init.stt_language != TranscriptionLanguage::Automatic
            && !favorites.contains(&init.stt_language)
        {
            favorites.push(init.stt_language);
        }
        let active_cleanup_selection = init
            .active_cleanup_selection
            .or(init
                .active_cleanup_prompt_id
                .map(CleanupTransformationSelection::Prompt))
            .or(init
                .cleanup_prompts
                .first()
                .map(|prompt| CleanupTransformationSelection::Prompt(prompt.id)));
        let mut preferences = Self {
            schema_version: init.schema_version,
            interface_language: init.interface_language,
            provider_catalog: init.provider_catalog,
            selected_stt_provider_id: init.selected_stt_provider_id,
            selected_ttt_provider_id: init.selected_ttt_provider_id,
            stt_language: init.stt_language,
            stt_favorite_languages: favorites,
            dictation_dictionary: Self::normalized_dictation_dictionary(&init.dictation_dictionary),
            audio_input_selection: init.audio_input_selection,
            trim_leading_and_trailing_silence: init.trim_leading_and_trailing_silence,
            reduce_long_internal_pauses: init.reduce_long_internal_pauses,
            trigger_mode: init.trigger_mode,
            cleanup_enabled: init.cleanup_enabled && init.selected_ttt_provider_id.is_some(),
            cleanup_prompts: init.cleanup_prompts,
            cleanup_workflows: init.cleanup_workflows,
            active_cleanup_selection,
            cleanup_prompt: init.cleanup_prompt,
            cleanup_prompt_mode: init.cleanup_prompt_mode,
            cleanup_failure_policy: init.cleanup_failure_policy,
            output_mode: init.output_mode,
            launch_at_login: init.launch_at_login,
            play_feedback_sounds: init.play_feedback_sounds,
            update_channel: init.update_channel,
            has_completed_onboarding: init.has_completed_onboarding,
            secret_migration_copies: HashMap::new(),
        };
        preferences.normalize_provider_references();
        preferences
    }

    /// Compatibility projection for call sites that operate on a prompt-only selection.
    pub fn active_cleanup_prompt_id(&self) -> Option<Uuid> {
        match self.active_cleanup_selection {
            Some(CleanupTransformationSelection::Prompt(id)) => Some(id),
            _ => None,
        }
    }

    pub fn set_active_cleanup_prompt_id(&mut self, id: Option<Uuid>) {
        self.active_cleanup_selection = id.map(CleanupTransformationSelection::Prompt);
    }

    pub fn active_cleanup_workflow_id(&self) -> Option<Uuid> {
        match self.active_cleanup_selection {
            Some(CleanupTransformationSelection::Workflow(id)) => Some(id),
            _ => None,
        }
    }

    pub fn is_valid_cleanup_selection(
        &self,
        selection: Option<CleanupTransformationSelection>,
    ) -> bool {
        match selection {
            None => false,
            Some(CleanupTransformationSelection::Prompt(id)) => {
                self.cleanup_prompts.iter().any(|p| p.id == id)
            }
            Some(CleanupTransformationSelection::Workflow(id)) => self
                .cleanup_workflows
                .iter()
                .any(|w| w.id == id && w.is_valid()),
        }
    }

    pub fn cleanup_fallback_selection(&self) -> Option<CleanupTransformationSelection> {
        if self
            .cleanup_prompts
            .iter()
            .any(|p| p.id == Self::DEFAULT_CLEANUP_PROMPT_ID)
        {
            return Some(CleanupTransformationSelection::Prompt(
                Self::DEFAULT_CLEANUP_PROMPT_ID,
            ));
        }
        self.cleanup_prompts
            .first()
            .map(|p| CleanupTransformationSelection::Prompt(p.id))
    }

    /// Replaces a dangling selection with the fallback, disabling cleanup when there is none.
    pub fn normalize_cleanup_selection(&mut self) {
        if self.active_cleanup_selection.is_none()
            || self.is_valid_cleanup_selection(self.active_cleanup_selection)
        {
            return;
        }
        self.active_cleanup_selection = self.cleanup_fallback_selection();
        if self.active_cleanup_selection.is_none() {
            self.cleanup_enabled = false;
        }
    }

    /// Adopts a synchronized library (Swift `CloudSyncLifecycleStore.onRemoteLibrary`).
    pub fn apply_remote_cleanup_library(&mut self, library: CleanupLibrary) {
        self.cleanup_prompts = library.prompts;
        self.cleanup_workflows = library.workflows;
        if let Some(workflow) = self
            .active_cleanup_workflow_id()
            .and_then(|id| self.cleanup_workflows.iter().find(|w| w.id == id))
        {
            let complete = workflow
                .prompt_ids
                .iter()
                .all(|id| self.cleanup_prompts.iter().any(|p| p.id == *id));
            if !complete {
                self.active_cleanup_selection = self.cleanup_fallback_selection();
                if self.active_cleanup_selection.is_none() {
                    self.cleanup_enabled = false;
                }
            }
        }
        self.normalize_cleanup_selection();
        if let Some(prompt) = self
            .active_cleanup_prompt_id()
            .and_then(|id| self.cleanup_prompts.iter().find(|p| p.id == id))
        {
            self.cleanup_prompt.clone_from(&prompt.instructions);
            self.cleanup_prompt_mode = CleanupPromptMode::Custom;
        }
    }

    /// Restores the single default prompt and empties every workflow
    /// (Swift `PromptLibraryStore.reset`).
    pub fn reset_cleanup_library(&mut self, localized_default_prompt: &str) {
        self.cleanup_prompts = vec![CleanupPrompt::with_id(
            Self::DEFAULT_CLEANUP_PROMPT_ID,
            "Standard",
            "wand.and.stars",
            localized_default_prompt,
        )];
        for workflow in &mut self.cleanup_workflows {
            workflow.prompt_ids.clear();
        }
        self.active_cleanup_selection = Some(CleanupTransformationSelection::Prompt(
            Self::DEFAULT_CLEANUP_PROMPT_ID,
        ));
        localized_default_prompt.clone_into(&mut self.cleanup_prompt);
        self.cleanup_prompt_mode = CleanupPromptMode::LocalizedDefault;
    }

    pub fn dictation_dictionary_prompt(&self) -> Option<String> {
        (!self.dictation_dictionary.is_empty()).then(|| self.dictation_dictionary.join(", "))
    }

    pub fn provider(
        &self,
        identifier: Option<ProviderIdentifier>,
    ) -> Option<&ProviderCatalogEntry> {
        let identifier = identifier?;
        self.provider_catalog
            .iter()
            .find(|entry| entry.id() == identifier)
    }

    pub fn remote_profile(
        &self,
        identifier: Option<ProviderIdentifier>,
    ) -> Option<&RemoteProviderProfile> {
        self.provider(identifier)?.remote_profile()
    }

    /// Transitional projection used by the STT client.
    pub fn stt(&self) -> ProviderConfiguration {
        self.remote_profile(self.selected_stt_provider_id)
            .and_then(|profile| profile.configuration(ProviderCapability::Stt))
            .unwrap_or_else(ProviderConfiguration::openai_transcription)
    }

    pub fn set_stt(&mut self, configuration: &ProviderConfiguration) {
        self.replace_remote_capability(
            self.selected_stt_provider_id,
            configuration,
            ProviderCapability::Stt,
        );
    }

    /// Transitional projection used by the cleanup client.
    pub fn cleanup_provider(&self) -> ProviderConfiguration {
        self.remote_profile(self.selected_ttt_provider_id)
            .and_then(|profile| profile.configuration(ProviderCapability::Ttt))
            .unwrap_or_else(ProviderConfiguration::openai_responses)
    }

    pub fn set_cleanup_provider(&mut self, configuration: &ProviderConfiguration) {
        self.replace_remote_capability(
            self.selected_ttt_provider_id,
            configuration,
            ProviderCapability::Ttt,
        );
    }

    pub fn cleanup_format(&self) -> CleanupApiFormat {
        self.remote_profile(self.selected_ttt_provider_id)
            .and_then(|profile| profile.ttt.as_ref())
            .map_or(CleanupApiFormat::Responses, |ttt| ttt.format)
    }

    pub fn set_cleanup_format(&mut self, format: CleanupApiFormat) {
        let Some(profile) = self.selected_remote_profile_mut(self.selected_ttt_provider_id) else {
            return;
        };
        let Some(ttt) = &mut profile.ttt else { return };
        ttt.format = format;
        profile.normalize_fixed_provider_fields();
    }

    /// Removes duplicate catalogue ids, locks preset fields and clears dangling selections.
    pub fn normalize_provider_references(&mut self) {
        let mut catalog: Vec<ProviderCatalogEntry> =
            Vec::with_capacity(self.provider_catalog.len());
        for mut entry in std::mem::take(&mut self.provider_catalog) {
            if catalog.iter().any(|existing| existing.id() == entry.id()) {
                continue;
            }
            if let ProviderCatalogEntry::Remote(profile) = &mut entry {
                profile.normalize_fixed_provider_fields();
            }
            catalog.push(entry);
        }
        self.provider_catalog = catalog;
        if self.provider(self.selected_stt_provider_id).is_none() {
            self.selected_stt_provider_id = None;
        }
        if self.provider(self.selected_ttt_provider_id).is_none() {
            self.selected_ttt_provider_id = None;
        }
        if self.selected_ttt_provider_id.is_none() {
            self.cleanup_enabled = false;
        }
    }

    fn selected_remote_profile_mut(
        &mut self,
        identifier: Option<ProviderIdentifier>,
    ) -> Option<&mut RemoteProviderProfile> {
        let Some(ProviderIdentifier::Remote(id)) = identifier else {
            return None;
        };
        self.provider_catalog
            .iter_mut()
            .find_map(|entry| match entry {
                ProviderCatalogEntry::Remote(profile) if profile.id == id => Some(profile),
                _ => None,
            })
    }

    fn replace_remote_capability(
        &mut self,
        identifier: Option<ProviderIdentifier>,
        configuration: &ProviderConfiguration,
        capability: ProviderCapability,
    ) {
        let Some(profile) = self.selected_remote_profile_mut(identifier) else {
            return;
        };
        profile.name.clone_from(&configuration.name);
        profile.base_url.clone_from(&configuration.base_url);
        profile.authentication = configuration.authentication;
        profile
            .custom_header_name
            .clone_from(&configuration.custom_header_name);
        profile.timeout = configuration.timeout;
        match capability {
            ProviderCapability::Stt => {
                profile.stt = Some(SttCapability::new(
                    &configuration.path,
                    &configuration.model,
                ));
            }
            ProviderCapability::Ttt => {
                let format = profile
                    .ttt
                    .as_ref()
                    .map_or(CleanupApiFormat::Responses, |ttt| ttt.format);
                profile.ttt = Some(TttCapability::new(
                    &configuration.path,
                    &configuration.model,
                    format,
                ));
            }
        }
        profile.normalize_fixed_provider_fields();
    }

    /// Trims terms and drops empty and duplicate ones, keeping the first occurrence.
    /// Duplicates are canonically equivalent strings, as Swift `String ==` compares them.
    pub fn normalized_dictation_dictionary(terms: &[String]) -> Vec<String> {
        let mut result: Vec<String> = Vec::new();
        for term in terms.iter().map(|term| term.trim()) {
            if !term.is_empty() && !result.iter().any(|existing| existing.nfd().eq(term.nfd())) {
                result.push(term.to_owned());
            }
        }
        result
    }
}

fn normalized_favorite_languages(
    languages: Vec<TranscriptionLanguage>,
) -> Vec<TranscriptionLanguage> {
    let mut result = Vec::new();
    for language in languages {
        if language != TranscriptionLanguage::Automatic && !result.contains(&language) {
            result.push(language);
        }
    }
    result
}

/// Every key as Swift's decoder sees it. Keys read with `try?` or only on one legacy
/// branch stay raw `Value`s so their errors are ignored or deferred like in Swift.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredPreferences {
    schema_version: Option<i64>,
    interface_language: Option<InterfaceLanguage>,
    provider_catalog: Option<Vec<ProviderCatalogEntry>>,
    #[serde(rename = "selectedSTTProviderID")]
    selected_stt_provider_id: Option<Value>,
    #[serde(rename = "selectedTTTProviderID")]
    selected_ttt_provider_id: Option<Value>,
    stt_language: Option<Value>,
    stt_favorite_languages: Option<Value>,
    dictation_dictionary: Option<Vec<String>>,
    audio_input_selection: Option<AudioInputSelection>,
    trim_leading_and_trailing_silence: Option<bool>,
    reduce_long_internal_pauses: Option<bool>,
    trigger_mode: Option<TriggerMode>,
    cleanup_enabled: Option<bool>,
    cleanup_prompts: Option<Vec<CleanupPrompt>>,
    cleanup_workflows: Option<Vec<CleanupWorkflow>>,
    #[serde(default, deserialize_with = "present")]
    active_cleanup_selection: Option<Option<CleanupTransformationSelection>>,
    #[serde(rename = "activeCleanupPromptID")]
    active_cleanup_prompt_id: Option<Value>,
    cleanup_prompt: Option<String>,
    cleanup_prompt_mode: Option<CleanupPromptMode>,
    cleanup_failure_policy: Option<CleanupFailurePolicy>,
    output_mode: Option<OutputMode>,
    launch_at_login: Option<bool>,
    play_feedback_sounds: Option<bool>,
    update_channel: Option<Value>,
    has_completed_onboarding: Option<bool>,
    // Schema 8 keys, decode-only.
    stt: Option<Value>,
    cleanup_provider: Option<Value>,
    cleanup_format: Option<Value>,
}

/// Decodes an optional raw value strictly, like Swift's `decodeIfPresent`.
fn strict<T: serde::de::DeserializeOwned>(
    value: Option<Value>,
) -> Result<Option<T>, serde_json::Error> {
    value.map(serde_json::from_value).transpose()
}

impl<'de> Deserialize<'de> for AppPreferences {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored = StoredPreferences::deserialize(deserializer)?;
        Self::from_stored(stored).map_err(D::Error::custom)
    }
}

impl AppPreferences {
    fn from_stored(c: StoredPreferences) -> Result<Self, serde_json::Error> {
        let source_version = c.schema_version.unwrap_or(8);
        let (
            provider_catalog,
            selected_stt_provider_id,
            selected_ttt_provider_id,
            secret_migration_copies,
        ) = if let Some(catalog) = c.provider_catalog {
            (
                catalog,
                strict(c.selected_stt_provider_id)?,
                strict(c.selected_ttt_provider_id)?,
                HashMap::new(),
            )
        } else {
            let legacy_stt: ProviderConfiguration =
                strict(c.stt)?.unwrap_or_else(ProviderConfiguration::openai_transcription);
            let legacy_ttt: ProviderConfiguration =
                strict(c.cleanup_provider)?.unwrap_or_else(ProviderConfiguration::openai_responses);
            let legacy_format: CleanupApiFormat = strict(c.cleanup_format)?.unwrap_or_default();
            let stt_profile = legacy_profile(
                &legacy_stt,
                legacy_stt.id,
                Some(SttCapability::new(&legacy_stt.path, &legacy_stt.model)),
                None,
            );
            // A corrupted payload can use one id for both secrets; a fresh id keeps
            // one catalogue entry from silently replacing the other.
            let cleanup_id = if legacy_ttt.id == legacy_stt.id {
                Uuid::new_v4()
            } else {
                legacy_ttt.id
            };
            let ttt = TttCapability::new(&legacy_ttt.path, &legacy_ttt.model, legacy_format);
            let cleanup_profile = legacy_profile(&legacy_ttt, cleanup_id, None, Some(ttt));
            let copies = if cleanup_id == legacy_ttt.id {
                HashMap::new()
            } else {
                HashMap::from([(cleanup_id, legacy_ttt.id)])
            };
            (
                vec![
                    ProviderCatalogEntry::Remote(stt_profile),
                    ProviderCatalogEntry::Remote(cleanup_profile),
                ],
                Some(ProviderIdentifier::Remote(legacy_stt.id)),
                Some(ProviderIdentifier::Remote(cleanup_id)),
                copies,
            )
        };

        let stt_language = c
            .stt_language
            .and_then(|raw| raw.as_str().map(TranscriptionLanguage::from_legacy_code))
            .unwrap_or(TranscriptionLanguage::Automatic);
        let mut stt_favorite_languages = c
            .stt_favorite_languages
            .and_then(|raw| serde_json::from_value::<Vec<String>>(raw).ok())
            .map(|codes| {
                normalized_favorite_languages(
                    codes
                        .iter()
                        .map(|code| TranscriptionLanguage::from_legacy_code(code))
                        .collect(),
                )
            })
            .unwrap_or_else(|| {
                vec![
                    TranscriptionLanguage::French,
                    TranscriptionLanguage::English,
                ]
            });
        if stt_language != TranscriptionLanguage::Automatic
            && !stt_favorite_languages.contains(&stt_language)
        {
            stt_favorite_languages.push(stt_language);
        }

        let cleanup_prompt = c
            .cleanup_prompt
            .unwrap_or_else(|| Self::DEFAULT_CLEANUP_PROMPT.to_owned());
        let cleanup_prompt_mode =
            c.cleanup_prompt_mode
                .unwrap_or(if cleanup_prompt == Self::DEFAULT_CLEANUP_PROMPT {
                    CleanupPromptMode::LegacyDefaultPendingChoice
                } else {
                    CleanupPromptMode::Custom
                });
        let cleanup_prompts = c.cleanup_prompts.unwrap_or_else(|| {
            let custom = cleanup_prompt_mode == CleanupPromptMode::Custom;
            vec![CleanupPrompt::new(
                if custom {
                    "Existing Prompt"
                } else {
                    "Standard"
                },
                if custom {
                    "text.badge.checkmark"
                } else {
                    "wand.and.stars"
                },
                &cleanup_prompt,
            )]
        });
        let active_cleanup_selection = match c.active_cleanup_selection {
            Some(selection) => selection,
            None => strict::<Uuid>(c.active_cleanup_prompt_id)?
                .map(CleanupTransformationSelection::Prompt)
                .or(cleanup_prompts
                    .first()
                    .map(|prompt| CleanupTransformationSelection::Prompt(prompt.id))),
        };

        let mut preferences = Self {
            schema_version: source_version,
            interface_language: c.interface_language.unwrap_or_default(),
            provider_catalog,
            selected_stt_provider_id,
            selected_ttt_provider_id,
            stt_language,
            stt_favorite_languages,
            dictation_dictionary: Self::normalized_dictation_dictionary(
                &c.dictation_dictionary.unwrap_or_default(),
            ),
            audio_input_selection: c.audio_input_selection.unwrap_or_default(),
            trim_leading_and_trailing_silence: c.trim_leading_and_trailing_silence.unwrap_or(true),
            reduce_long_internal_pauses: c.reduce_long_internal_pauses.unwrap_or(false),
            trigger_mode: c.trigger_mode.unwrap_or_default(),
            cleanup_enabled: c.cleanup_enabled.unwrap_or(true),
            cleanup_prompts,
            cleanup_workflows: c.cleanup_workflows.unwrap_or_default(),
            active_cleanup_selection,
            cleanup_prompt,
            cleanup_prompt_mode,
            cleanup_failure_policy: c.cleanup_failure_policy.unwrap_or_default(),
            output_mode: c.output_mode.unwrap_or(OutputMode::Clipboard),
            launch_at_login: c.launch_at_login.unwrap_or(false),
            play_feedback_sounds: c.play_feedback_sounds.unwrap_or(true),
            update_channel: c
                .update_channel
                .and_then(|raw| serde_json::from_value(raw).ok())
                .unwrap_or_default(),
            has_completed_onboarding: c.has_completed_onboarding.unwrap_or(source_version < 4),
            secret_migration_copies,
        };
        preferences.normalize_provider_references();
        Ok(preferences)
    }
}

/// A schema-8 configuration as an OpenAI-compatible catalogue profile.
fn legacy_profile(
    legacy: &ProviderConfiguration,
    id: Uuid,
    stt: Option<SttCapability>,
    ttt: Option<TttCapability>,
) -> RemoteProviderProfile {
    RemoteProviderProfile {
        authentication: legacy.authentication,
        custom_header_name: legacy.custom_header_name.clone(),
        timeout: legacy.timeout,
        ..RemoteProviderProfile::new(
            id,
            RemoteProviderKind::OpenAICompatible,
            &legacy.name,
            &legacy.base_url,
            stt,
            ttt,
        )
    }
}
