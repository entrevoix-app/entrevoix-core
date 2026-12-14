//! Port of the app's `ProviderStore.makeDictationRequest` and `makeTranscriptionRequest`.

use entrevoix_core::application::{
    CleanupPlan, CleanupPlanKind, CleanupStep, CleanupTarget, DictationRequest,
    TranscriptionRequest, TranscriptionTarget,
};
use entrevoix_core::domain::{
    AppPreferences, CleanupApiFormat, CleanupTransformationSelection, ProviderCapability,
    ProviderCatalogEntry, ProviderConfiguration, ProviderIdentifier, ProviderValidationIssue,
    RemoteProviderKind, TranscriptionLanguage,
};

/// `api_key` returns the stored secret for a remote profile, or an empty string.
pub(crate) fn make_dictation_request(
    preferences: &AppPreferences,
    api_key: &dyn Fn(ProviderIdentifier) -> String,
) -> Option<DictationRequest> {
    let transcription = make_transcription_request(preferences, api_key)?;
    let cleanup = if preferences.cleanup_enabled {
        make_cleanup_plan(preferences, api_key)
    } else {
        None
    };
    Some(DictationRequest {
        transcription,
        cleanup,
        output_mode: preferences.output_mode,
    })
}

pub(crate) fn make_transcription_request(
    preferences: &AppPreferences,
    api_key: &dyn Fn(ProviderIdentifier) -> String,
) -> Option<TranscriptionRequest> {
    let language = preferences.stt_language.api_code().map(str::to_owned);
    match preferences.provider(preferences.selected_stt_provider_id)? {
        ProviderCatalogEntry::Apple => Some(TranscriptionRequest {
            configuration: ProviderConfiguration::openai_transcription(),
            api_key: String::new(),
            prompt: preferences.dictation_dictionary_prompt(),
            language: language.clone(),
            target: TranscriptionTarget::Apple {
                locale_identifier: apple_locale(preferences),
                dictionary_terms: preferences.dictation_dictionary.clone(),
            },
        }),
        ProviderCatalogEntry::Codex(_) => None,
        ProviderCatalogEntry::Remote(profile) => {
            let configuration = usable(profile.configuration(ProviderCapability::Stt)?)?;
            Some(TranscriptionRequest::new(
                configuration,
                api_key(ProviderIdentifier::Remote(profile.id)),
                preferences.dictation_dictionary_prompt(),
                language,
            ))
        }
    }
}

fn make_cleanup_plan(
    preferences: &AppPreferences,
    api_key: &dyn Fn(ProviderIdentifier) -> String,
) -> Option<CleanupPlan> {
    let selection = preferences.active_cleanup_selection?;
    let entry = preferences.provider(preferences.selected_ttt_provider_id)?;
    let prompts = &preferences.cleanup_prompts;
    let step = |id| {
        prompts
            .iter()
            .find(|prompt| prompt.id == id)
            .map(|prompt| CleanupStep {
                prompt_id: prompt.id,
                prompt_name: prompt.name.clone(),
                prompt: prompt.instructions.clone(),
            })
    };
    let (kind, steps) = match selection {
        CleanupTransformationSelection::Prompt(id) => (CleanupPlanKind::Prompt, vec![step(id)?]),
        CleanupTransformationSelection::Workflow(id) => {
            let workflow = preferences
                .cleanup_workflows
                .iter()
                .find(|workflow| workflow.id == id && workflow.is_valid())?;
            let steps = workflow
                .prompt_ids
                .iter()
                .map(|id| step(*id))
                .collect::<Option<Vec<_>>>()?;
            let kind = CleanupPlanKind::Workflow {
                id: workflow.id,
                name: workflow.name.clone(),
            };
            (kind, steps)
        }
    };
    let language = preferences.stt_language.api_code().map(str::to_owned);
    let (configuration, api_key, format, target, language) = match entry {
        ProviderCatalogEntry::Apple => (
            ProviderConfiguration::openai_responses(),
            String::new(),
            CleanupApiFormat::Responses,
            CleanupTarget::Apple {
                locale_identifier: apple_locale(preferences),
            },
            None,
        ),
        ProviderCatalogEntry::Codex(profile) => (
            ProviderConfiguration::codex_responses(profile.model),
            String::new(),
            CleanupApiFormat::Responses,
            CleanupTarget::Codex,
            language,
        ),
        ProviderCatalogEntry::Remote(profile) => (
            usable(profile.configuration(ProviderCapability::Ttt)?)?,
            api_key(ProviderIdentifier::Remote(profile.id)),
            profile
                .ttt
                .as_ref()
                .map_or(CleanupApiFormat::Responses, |ttt| ttt.format),
            if profile.kind == RemoteProviderKind::Anthropic {
                CleanupTarget::Anthropic
            } else {
                CleanupTarget::Remote
            },
            language,
        ),
    };
    Some(CleanupPlan {
        configuration,
        api_key,
        format,
        failure_policy: preferences.cleanup_failure_policy,
        target,
        language,
        kind,
        steps,
    })
}

fn apple_locale(preferences: &AppPreferences) -> Option<String> {
    (preferences.stt_language != TranscriptionLanguage::Automatic)
        .then(|| preferences.stt_language.api_code().map(str::to_owned))
        .flatten()
}

/// Valid apart from the API key, which the request carries separately.
fn usable(configuration: ProviderConfiguration) -> Option<ProviderConfiguration> {
    configuration
        .validation_issues("")
        .iter()
        .all(|issue| *issue == ProviderValidationIssue::MissingApiKey)
        .then_some(configuration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use entrevoix_core::domain::{
        CleanupFailurePolicy, CleanupPrompt, CleanupTransformationPolicy, CleanupWorkflow,
        CodexModel, CodexProviderProfile, OutputMode, RemoteProviderProfile,
    };

    fn key(id: ProviderIdentifier) -> String {
        format!("key-{}", id.id())
    }

    fn preferences(stt: ProviderCatalogEntry, ttt: ProviderCatalogEntry) -> AppPreferences {
        let mut preferences = AppPreferences {
            selected_stt_provider_id: Some(stt.id()),
            selected_ttt_provider_id: Some(ttt.id()),
            provider_catalog: vec![stt, ttt],
            cleanup_enabled: true,
            ..AppPreferences::default()
        };
        preferences.active_cleanup_selection = Some(CleanupTransformationSelection::Prompt(
            AppPreferences::DEFAULT_CLEANUP_PROMPT_ID,
        ));
        preferences
    }

    #[test]
    fn remote_profiles_build_a_remote_request_with_their_keys() {
        let openai = RemoteProviderProfile::openai();
        let anthropic = RemoteProviderProfile::anthropic();
        let mut preferences = preferences(
            ProviderCatalogEntry::Remote(openai.clone()),
            ProviderCatalogEntry::Remote(anthropic.clone()),
        );
        preferences.stt_language = TranscriptionLanguage::French;
        preferences.dictation_dictionary = vec!["Entrevoix".into()];
        preferences.output_mode = OutputMode::Clipboard;
        preferences.cleanup_failure_policy = CleanupFailurePolicy::Stop;

        let request = make_dictation_request(&preferences, &key).unwrap();

        let transcription = request.transcription;
        assert_eq!(transcription.target, TranscriptionTarget::Remote);
        assert_eq!(
            transcription.api_key,
            key(ProviderIdentifier::Remote(openai.id))
        );
        assert_eq!(transcription.language.as_deref(), Some("fr"));
        assert_eq!(transcription.prompt.as_deref(), Some("Entrevoix"));
        assert_eq!(request.output_mode, OutputMode::Clipboard);
        let cleanup = request.cleanup.unwrap();
        assert_eq!(cleanup.target, CleanupTarget::Anthropic);
        assert_eq!(cleanup.format, CleanupApiFormat::AnthropicMessages);
        assert_eq!(
            cleanup.api_key,
            key(ProviderIdentifier::Remote(anthropic.id))
        );
        assert_eq!(cleanup.failure_policy, CleanupFailurePolicy::Stop);
        assert_eq!(cleanup.language.as_deref(), Some("fr"));
        assert_eq!(cleanup.kind, CleanupPlanKind::Prompt);
        assert_eq!(cleanup.steps.len(), 1);
    }

    #[test]
    fn apple_and_codex_entries_select_their_targets() {
        let mut preferences = preferences(
            ProviderCatalogEntry::Apple,
            ProviderCatalogEntry::Codex(CodexProviderProfile {
                model: CodexModel::ALL[0],
            }),
        );
        preferences.stt_language = TranscriptionLanguage::English;
        let request = make_dictation_request(&preferences, &key).unwrap();
        assert_eq!(
            request.transcription.target,
            TranscriptionTarget::Apple {
                locale_identifier: Some("en".into()),
                dictionary_terms: vec![],
            }
        );
        assert_eq!(request.transcription.api_key, "");
        let cleanup = request.cleanup.unwrap();
        assert_eq!(cleanup.target, CleanupTarget::Codex);
        assert_eq!(
            cleanup.configuration.model,
            ProviderConfiguration::codex_responses(CodexModel::ALL[0]).model
        );
    }

    #[test]
    fn codex_cannot_transcribe_and_cleanup_can_be_disabled() {
        let codex = ProviderCatalogEntry::Codex(CodexProviderProfile {
            model: CodexModel::ALL[0],
        });
        assert!(
            make_dictation_request(&preferences(codex, ProviderCatalogEntry::Apple), &key)
                .is_none()
        );

        let mut preferences = preferences(ProviderCatalogEntry::Apple, ProviderCatalogEntry::Apple);
        preferences.cleanup_enabled = false;
        assert!(
            make_dictation_request(&preferences, &key)
                .unwrap()
                .cleanup
                .is_none()
        );
    }

    #[test]
    fn workflows_need_every_prompt() {
        let mut preferences = preferences(ProviderCatalogEntry::Apple, ProviderCatalogEntry::Apple);
        let second = CleanupPrompt::new("Second", "wand.and.stars", "Shorten.");
        let workflow = CleanupWorkflow::new(
            "Flow",
            vec![AppPreferences::DEFAULT_CLEANUP_PROMPT_ID, second.id],
        );
        preferences.active_cleanup_selection =
            Some(CleanupTransformationSelection::Workflow(workflow.id));
        preferences.cleanup_workflows = vec![workflow.clone()];
        assert!(
            make_dictation_request(&preferences, &key)
                .unwrap()
                .cleanup
                .is_none()
        );

        preferences.cleanup_prompts.push(second);
        let cleanup = make_dictation_request(&preferences, &key)
            .unwrap()
            .cleanup
            .unwrap();
        assert_eq!(
            cleanup.kind,
            CleanupPlanKind::Workflow {
                id: workflow.id,
                name: "Flow".into()
            }
        );
        assert_eq!(cleanup.steps.len(), 2);
        assert_eq!(
            cleanup.target,
            CleanupTarget::Apple {
                locale_identifier: None
            }
        );
        assert_eq!(cleanup.language, None);
    }

    #[test]
    fn invalid_remote_configuration_builds_no_request() {
        let mut compatible = RemoteProviderProfile::compatible();
        compatible.base_url = "http://[".into();
        let preferences = preferences(
            ProviderCatalogEntry::Remote(compatible),
            ProviderCatalogEntry::Apple,
        );
        assert!(make_transcription_request(&preferences, &key).is_none());
    }

    /// OpenAI transcription with `ttt` as the cleanup provider.
    fn cleanup_language(
        ttt: ProviderCatalogEntry,
        language: TranscriptionLanguage,
    ) -> Option<String> {
        let mut preferences = preferences(
            ProviderCatalogEntry::Remote(RemoteProviderProfile::openai()),
            ttt,
        );
        preferences.stt_language = language;
        make_dictation_request(&preferences, &key)
            .unwrap()
            .cleanup
            .unwrap()
            .language
    }

    fn codex() -> ProviderCatalogEntry {
        ProviderCatalogEntry::Codex(CodexProviderProfile {
            model: CodexModel::ALL[0],
        })
    }

    // Swift: AppStoreTests.swift::testFrenchSTTLanguagePropagatesToRemoteCleanupPlan
    #[test]
    fn french_stt_language_propagates_to_remote_cleanup_plan() {
        let remote = ProviderCatalogEntry::Remote(RemoteProviderProfile::openai());
        assert_eq!(
            cleanup_language(remote, TranscriptionLanguage::French).as_deref(),
            Some("fr")
        );
    }

    // Swift: AppStoreTests.swift::testFrenchSTTLanguagePropagatesToAnthropicCleanupPlan
    #[test]
    fn french_stt_language_propagates_to_anthropic_cleanup_plan() {
        let anthropic = ProviderCatalogEntry::Remote(RemoteProviderProfile::anthropic());
        assert_eq!(
            cleanup_language(anthropic, TranscriptionLanguage::French).as_deref(),
            Some("fr")
        );
    }

    // Swift: AppStoreTests.swift::testFrenchSTTLanguagePropagatesToCodexCleanupPlan
    #[test]
    fn french_stt_language_propagates_to_codex_cleanup_plan() {
        assert_eq!(
            cleanup_language(codex(), TranscriptionLanguage::French).as_deref(),
            Some("fr")
        );
    }

    // Swift: AppStoreTests.swift::testAutomaticSTTLanguagePropagatesNilToEveryRemoteCleanupPlan
    #[test]
    fn automatic_stt_language_propagates_nil_to_every_remote_cleanup_plan() {
        for ttt in [
            ProviderCatalogEntry::Remote(RemoteProviderProfile::openai()),
            ProviderCatalogEntry::Remote(RemoteProviderProfile::anthropic()),
            codex(),
        ] {
            assert_eq!(
                cleanup_language(ttt, TranscriptionLanguage::Automatic),
                None
            );
        }
    }

    // The native Apple cleanup adapter picks its instructions with
    // `CleanupTransformationPolicy::system_instructions(locale_identifier)`.
    // Swift: AppleFoundationCleanupServiceTests.swift::appleCleanupSelectsEnglishInstructions
    #[test]
    fn apple_cleanup_selects_english_instructions() {
        assert_eq!(
            CleanupTransformationPolicy::system_instructions(Some("en-US")),
            CleanupTransformationPolicy::ENGLISH_SYSTEM_INSTRUCTIONS
        );
    }

    // Swift: AppleFoundationCleanupServiceTests.swift::appleCleanupFallsBackToFrenchInstructions
    #[test]
    fn apple_cleanup_falls_back_to_french_instructions() {
        for locale in [None, Some("de-DE")] {
            assert_eq!(
                CleanupTransformationPolicy::system_instructions(locale),
                CleanupTransformationPolicy::SYSTEM_INSTRUCTIONS
            );
        }
    }
}
