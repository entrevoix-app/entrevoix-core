//! Contract tests for core values that the Swift suite only exercised through adapters:
//! cleanup instructions, provider validation, Codex models and log-safe `Debug` output.

use std::path::PathBuf;

use entrevoix_core::application::*;
use entrevoix_core::domain::*;
use entrevoix_core::ports::CodexCredentials;
use uuid::Uuid;

mod cleanup_transformation_policy {
    use super::*;

    // Swift: AppleFoundationCleanupServiceTests.swift::appleCleanupFallsBackToFrenchInstructions
    #[test]
    fn falls_back_to_french_instructions_for_missing_or_unsupported_languages() {
        for language in [None, Some("de-DE"), Some(""), Some("fr")] {
            assert_eq!(
                CleanupTransformationPolicy::system_instructions(language),
                CleanupTransformationPolicy::SYSTEM_INSTRUCTIONS
            );
        }
    }

    #[test]
    fn uses_english_instructions_for_english_base_languages() {
        for language in ["en", " EN-us ", "en_GB", "-en"] {
            assert_eq!(
                CleanupTransformationPolicy::system_instructions(Some(language)),
                CleanupTransformationPolicy::ENGLISH_SYSTEM_INSTRUCTIONS
            );
        }
    }

    #[test]
    fn wraps_instructions_and_transcript_in_tags() {
        assert_eq!(
            CleanupTransformationPolicy::input("Fix it.", "hello"),
            "<instructions>\nFix it.\n</instructions>\n\n<transcription>\nhello\n</transcription>"
        );
    }

    #[test]
    fn detects_echoed_protected_instructions() {
        let policy = "Corrige la ponctuation.";
        let system = CleanupTransformationPolicy::SYSTEM_INSTRUCTIONS;
        let input = CleanupTransformationPolicy::input(policy, "bonjour");
        let check = |result: &str, transcript: &str| {
            CleanupTransformationPolicy::should_use_raw_transcript(
                result,
                transcript,
                policy,
                Some(system),
                Some(&input),
            )
        };

        // An exact echo, ignoring case and whitespace.
        assert!(check("  CORRIGE   la ponctuation. ", "bonjour"));
        // A long protected text embedded in the output.
        assert!(check(&format!("Voici : {system}"), "bonjour"));
        // A short protected text is only matched exactly.
        assert!(!check("Bonjour. Corrige la ponctuation.", "bonjour"));
        // Text the user dictated is never a leak.
        assert!(!check(policy, "corrige la ponctuation."));
        // A normal transformation.
        assert!(!check("Bonjour.", "bonjour"));
        // Empty protected entries are ignored.
        assert!(!CleanupTransformationPolicy::should_use_raw_transcript(
            "", "bonjour", " ", None, None
        ));
    }
}

mod remote_provider_validation {
    use super::*;

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn a_complete_openai_profile_needs_only_its_api_key() {
        let profile = RemoteProviderProfile::openai();
        assert!(profile.validation_issues("sk-test", &[]).is_empty());
        assert_eq!(
            profile.validation_issues("  ", &[]),
            [ProviderValidationIssue::MissingApiKey]
        );
    }

    #[test]
    fn duplicate_names_fold_case_after_trimming() {
        let mut profile = RemoteProviderProfile::openai();
        profile.name = "  My Provider ".to_owned();
        assert_eq!(
            profile.validation_issues("key", &names(&["other", "MY PROVIDER"])),
            [ProviderValidationIssue::DuplicateName]
        );
    }

    /// Expectations probed with Swift `caseInsensitiveCompare` (Foundation, macOS 27).
    #[test]
    fn duplicate_names_fold_case_like_swift_for_turkish_and_german() {
        let cases = [
            ("İstanbul", "istanbul", false),
            ("ISTANBUL", "ıstanbul", false),
            ("ıstanbul", "istanbul", false),
            ("İ", "i\u{307}", true),
            ("STRASSE", "straße", true),
            ("Straße", "STRAẞE", true),
            ("ß", "ss", true),
            ("Café", "Cafe\u{301}", true),
            ("ﬁ", "FI", true),
            ("Σ", "ς", true),
            ("K", "\u{212A}", true),
        ];
        for (name, existing, duplicate) in cases {
            let mut profile = RemoteProviderProfile::openai();
            profile.name = name.to_owned();
            assert_eq!(
                profile
                    .validation_issues("key", &names(&[existing]))
                    .contains(&ProviderValidationIssue::DuplicateName),
                duplicate,
                "{name} vs {existing}"
            );
        }
    }

    #[test]
    fn reports_every_issue_in_swift_order() {
        let mut profile = RemoteProviderProfile::compatible();
        profile.name = " ".to_owned();
        profile.base_url = "http://[".to_owned();
        profile.authentication = AuthenticationMode::ApiKey;
        profile.custom_header_name = " ".to_owned();
        let stt = profile.stt.as_mut().unwrap();
        stt.path = " ".to_owned();
        stt.model = String::new();
        profile.ttt = Some(TttCapability::new("", " ", CleanupApiFormat::Responses));
        assert_eq!(
            profile.validation_issues("", &[]),
            [
                ProviderValidationIssue::MissingName,
                ProviderValidationIssue::InvalidEndpoint,
                ProviderValidationIssue::MissingRoute,
                ProviderValidationIssue::MissingModel,
                ProviderValidationIssue::MissingRoute,
                ProviderValidationIssue::MissingModel,
                ProviderValidationIssue::MissingHeaderName,
                ProviderValidationIssue::MissingApiKey,
            ]
        );
    }

    #[test]
    fn relative_endpoints_are_accepted_and_capabilities_are_required() {
        let mut profile = RemoteProviderProfile::compatible();
        profile.base_url = "api.example.com/v1".to_owned();
        profile.authentication = AuthenticationMode::None;
        profile.stt = None;
        assert_eq!(
            profile.validation_issues("", &[]),
            [ProviderValidationIssue::MissingCapability]
        );
    }

    #[test]
    fn anthropic_preset_locks_its_transport_and_keeps_the_cleanup_model() {
        let mut profile = RemoteProviderProfile::anthropic();
        assert_eq!(profile.base_url, "https://api.anthropic.com/v1");
        assert_eq!(profile.authentication, AuthenticationMode::ApiKey);
        assert_eq!(profile.custom_header_name, "x-api-key");
        assert_eq!(profile.stt, None);
        assert_eq!(
            profile.ttt,
            Some(TttCapability::new(
                "messages",
                "claude-sonnet-5",
                CleanupApiFormat::AnthropicMessages
            ))
        );

        profile.base_url = "https://example.com".to_owned();
        profile.stt = Some(SttCapability::default());
        profile.ttt.as_mut().unwrap().model = "claude-opus".to_owned();
        profile.normalize_fixed_provider_fields();
        assert_eq!(profile.base_url, "https://api.anthropic.com/v1");
        assert_eq!(profile.stt, None);
        assert_eq!(profile.ttt.as_ref().unwrap().model, "claude-opus");
        assert!(profile.configuration(ProviderCapability::Stt).is_none());
        assert!(profile.validation_issues("key", &[]).is_empty());
    }

    #[test]
    fn openai_preset_derives_the_cleanup_path_from_its_format() {
        let mut profile = RemoteProviderProfile::openai();
        profile.ttt.as_mut().unwrap().format = CleanupApiFormat::ChatCompletions;
        profile.normalize_fixed_provider_fields();
        assert_eq!(profile.ttt.as_ref().unwrap().path, "chat/completions");
    }
}

mod catalog_entries {
    use super::*;

    #[test]
    fn identifiers_and_capabilities_follow_the_entry_kind() {
        let remote = RemoteProviderProfile::compatible();
        let id = remote.id;
        let entries = [
            ProviderCatalogEntry::Apple,
            ProviderCatalogEntry::Codex(CodexProviderProfile::default()),
            ProviderCatalogEntry::Remote(remote),
        ];
        let ids: Vec<String> = entries.iter().map(|entry| entry.id().id()).collect();
        assert_eq!(
            ids,
            [
                "apple".to_owned(),
                "codex".to_owned(),
                id.hyphenated().to_string().to_uppercase()
            ]
        );
        assert_eq!(
            entries
                .iter()
                .map(|e| e.id().remote_id())
                .collect::<Vec<_>>(),
            [None, None, Some(id)]
        );
        assert_eq!(
            entries.iter().map(|e| e.supports_stt()).collect::<Vec<_>>(),
            [true, false, true]
        );
        assert_eq!(
            entries.iter().map(|e| e.supports_ttt()).collect::<Vec<_>>(),
            [true, true, false]
        );
        assert!(entries[1].codex_profile().is_some());
        assert!(entries[0].codex_profile().is_none());
        assert!(entries[2].remote_profile().is_some());
        assert!(entries[1].remote_profile().is_none());
    }

    #[test]
    fn unavailable_errors_are_log_safe() {
        let error = ProviderUnavailableError {
            capability: ProviderCapability::Stt,
            reason: ProviderUnavailabilityReason::MissingApiKey,
        };
        assert_eq!(
            error.log_message(),
            "Apple stt unavailable (missingAPIKey)."
        );
        assert_eq!(
            error.user_facing_message(),
            "The selected Apple model is unavailable.".into()
        );
    }
}

mod codex {
    use super::*;

    #[test]
    fn model_raw_values_match_their_stored_json() {
        assert_eq!(CodexModel::default(), CodexModel::Gpt56Luna);
        for model in CodexModel::ALL {
            assert_eq!(
                serde_json::to_string(&model).unwrap(),
                format!("\"{}\"", model.raw_value())
            );
        }
    }

    #[test]
    fn credentials_debug_redacts_tokens_and_expiry_uses_the_reference_date() {
        let credentials = CodexCredentials {
            access_token: "access-secret".to_owned(),
            refresh_token: "refresh-secret".to_owned(),
            expires_at: 0.0,
            account_id: Some("account-secret".to_owned()),
            compute_residency: None,
        };
        let debug = format!("{credentials:?}");
        assert!(!debug.contains("secret"), "{debug}");
        assert!(credentials.is_expired());
        let future = CodexCredentials {
            expires_at: 4_000_000_000.0,
            ..credentials
        };
        assert!(!future.is_expired());
    }
}

mod update_channel_names {
    use super::*;

    #[test]
    fn sparkle_names_and_confirmation_follow_risk() {
        assert_eq!(
            UpdateChannel::ALL.map(UpdateChannel::sparkle_channel_name),
            [None, Some("rc"), Some("dev")]
        );
        assert!(UpdateChannel::Development.requires_confirmation(UpdateChannel::Stable));
        assert!(!UpdateChannel::Stable.requires_confirmation(UpdateChannel::Development));
    }
}

mod languages {
    use super::*;

    #[test]
    fn legacy_codes_map_to_their_base_language() {
        assert_eq!(
            TranscriptionLanguage::from_legacy_code(" fr_FR "),
            TranscriptionLanguage::French
        );
        assert_eq!(
            TranscriptionLanguage::from_legacy_code("de-DE"),
            TranscriptionLanguage::German
        );
        assert_eq!(
            TranscriptionLanguage::from_legacy_code("xx"),
            TranscriptionLanguage::Automatic
        );
        assert_eq!(TranscriptionLanguage::Automatic.api_code(), None);
        assert_eq!(TranscriptionLanguage::English.api_code(), Some("en"));
        assert!(TranscriptionLanguage::selectable_cases().all(|l| l.api_code().is_some()));
    }
}

mod log_safe_debug {
    use super::*;

    const SECRET: &str = "secret-value";

    fn configuration() -> ProviderConfiguration {
        ProviderConfiguration::new("Test", "https://example.com/v1", "responses", "model")
    }

    #[test]
    fn requests_plans_and_snapshots_redact_keys_prompts_and_transcripts() {
        let transcription = TranscriptionRequest::new(
            configuration(),
            SECRET,
            Some(SECRET.to_owned()),
            Some("fr".to_owned()),
        );
        let step = CleanupStep {
            prompt_id: Uuid::nil(),
            prompt_name: "Clean".to_owned(),
            prompt: SECRET.to_owned(),
        };
        let plan = CleanupPlan::new(
            configuration(),
            SECRET,
            CleanupApiFormat::Responses,
            CleanupFailurePolicy::Stop,
            CleanupPlanKind::Prompt,
            vec![step.clone()],
        );
        let request = plan.request(&step);
        assert_eq!(request.prompt, SECRET);
        assert_eq!(request.target, CleanupTarget::Remote);
        assert_eq!(
            request,
            CleanupRequest::new(
                plan.configuration.clone(),
                SECRET,
                CleanupApiFormat::Responses,
                SECRET,
                CleanupFailurePolicy::Stop
            )
        );
        let snapshot = DictationSnapshot {
            state: DictationState::Idle,
            last_audio_path: Some(PathBuf::from("/tmp/capture.wav")),
            last_transcript: Some(SECRET.to_owned()),
        };

        for debug in [
            format!("{transcription:?}"),
            format!("{plan:?}"),
            format!("{request:?}"),
            format!("{snapshot:?}"),
        ] {
            assert!(!debug.contains(SECRET), "{debug}");
            assert!(debug.contains("<redacted>"), "{debug}");
        }
    }
}

#[test]
fn dictionary_drops_canonically_equivalent_terms_like_swift() {
    let terms = [
        "caf\u{e9}".to_owned(),
        " cafe\u{301} ".to_owned(),
        "Caf\u{e9}".to_owned(),
    ];
    assert_eq!(
        AppPreferences::normalized_dictation_dictionary(&terms),
        ["caf\u{e9}".to_owned(), "Caf\u{e9}".to_owned()]
    );
}
