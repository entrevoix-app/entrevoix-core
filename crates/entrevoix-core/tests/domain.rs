//! Ports of the Swift `EntrevoixCoreTests/Domain` tests.

use entrevoix_core::domain::*;
use uuid::Uuid;

fn round_trip(preferences: &AppPreferences) -> AppPreferences {
    serde_json::from_slice(&serde_json::to_vec(preferences).unwrap()).unwrap()
}

fn decode(json: &str) -> AppPreferences {
    serde_json::from_str(json).unwrap()
}

mod persistence_and_logging {
    use super::*;

    // Swift: PersistenceAndLoggingTests.swift::testFreshPreferencesStartWithAnEmptyProviderCatalog
    #[test]
    fn fresh_preferences_start_with_an_empty_provider_catalog() {
        let preferences = AppPreferences::default();
        assert!(preferences.provider_catalog.is_empty());
        assert_eq!(preferences.selected_stt_provider_id, None);
        assert_eq!(preferences.selected_ttt_provider_id, None);
        assert!(!preferences.cleanup_enabled);
    }

    // Swift: PersistenceAndLoggingTests.swift::testCodexProviderRoundTripsWithItsSelectedModelAndCannotBeAnSTTProfile
    #[test]
    fn codex_provider_round_trips_with_its_selected_model_and_cannot_be_an_stt_profile() {
        let preferences = AppPreferences::new(AppPreferencesInit {
            provider_catalog: vec![ProviderCatalogEntry::Codex(CodexProviderProfile {
                model: CodexModel::Gpt56Luna,
            })],
            selected_ttt_provider_id: Some(ProviderIdentifier::Codex),
            cleanup_enabled: true,
            ..Default::default()
        });

        let decoded = round_trip(&preferences);

        let codex = Some(ProviderIdentifier::Codex);
        assert_eq!(
            decoded
                .provider(codex)
                .and_then(|entry| entry.codex_profile())
                .map(|p| p.model),
            Some(CodexModel::Gpt56Luna)
        );
        assert!(decoded.remote_profile(codex).is_none());
        assert_eq!(decoded.selected_stt_provider_id, None);
        assert_eq!(decoded.selected_ttt_provider_id, codex);
        assert!(decoded.cleanup_enabled);
    }

    // Swift: PersistenceAndLoggingTests.swift::testSchemaEightPreferencesMigrateToTwoSelectedCompatibleProfiles
    #[test]
    fn schema_eight_preferences_migrate_to_two_selected_compatible_profiles() {
        let stt_id = Uuid::new_v4();
        let ttt_id = Uuid::new_v4();
        let json = format!(
            r#"{{"schemaVersion":8,"stt":{{"id":"{stt_id}","name":"Old STT","baseURL":"https://stt.example","path":"audio/transcriptions","model":"stt-model","authentication":"bearer","customHeaderName":"Authorization","timeout":20}},"cleanupProvider":{{"id":"{ttt_id}","name":"Old TTT","baseURL":"https://ttt.example","path":"chat/completions","model":"ttt-model","authentication":"apiKey","customHeaderName":"X-Key","timeout":30}},"cleanupFormat":"chatCompletions","cleanupEnabled":true}}"#
        );
        let preferences = decode(&json);
        assert_eq!(
            preferences.selected_stt_provider_id,
            Some(ProviderIdentifier::Remote(stt_id))
        );
        assert_eq!(
            preferences.selected_ttt_provider_id,
            Some(ProviderIdentifier::Remote(ttt_id))
        );
        let stt = preferences
            .remote_profile(Some(ProviderIdentifier::Remote(stt_id)))
            .and_then(|p| p.stt.as_ref());
        assert_eq!(stt.map(|stt| stt.model.as_str()), Some("stt-model"));
        let ttt = preferences
            .remote_profile(Some(ProviderIdentifier::Remote(ttt_id)))
            .and_then(|p| p.ttt.as_ref());
        assert_eq!(
            ttt.map(|ttt| ttt.format),
            Some(CleanupApiFormat::ChatCompletions)
        );
        assert!(preferences.cleanup_enabled);
    }

    // Swift: PersistenceAndLoggingTests.swift::testSchemaEightCollisionAllocatesACleanupIdentifierAndRecordsSecretCopy
    #[test]
    fn schema_eight_collision_allocates_a_cleanup_identifier_and_records_secret_copy() {
        let shared_id = Uuid::new_v4();
        let json = format!(
            r#"{{"schemaVersion":8,"stt":{{"id":"{shared_id}","name":"STT","baseURL":"https://example.com","path":"audio/transcriptions","model":"stt","authentication":"bearer","customHeaderName":"Authorization","timeout":20}},"cleanupProvider":{{"id":"{shared_id}","name":"TTT","baseURL":"https://example.com","path":"responses","model":"ttt","authentication":"bearer","customHeaderName":"Authorization","timeout":20}}}}"#
        );
        let preferences = decode(&json);
        let cleanup_id = preferences
            .selected_ttt_provider_id
            .and_then(|id| id.remote_id())
            .unwrap();
        assert_ne!(cleanup_id, shared_id);
        assert_eq!(
            preferences.secret_migration_copies.get(&cleanup_id),
            Some(&shared_id)
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testPreferencesDefaultsAndRoundTrip
    #[test]
    fn preferences_defaults_and_round_trip() {
        let dictionary = ["  Symfony ", "CapRover", "Symfony", "  "]
            .map(String::from)
            .to_vec();
        let mut preferences = AppPreferences::new(AppPreferencesInit {
            dictation_dictionary: dictionary,
            ..Default::default()
        });
        assert_eq!(
            preferences.schema_version,
            AppPreferences::CURRENT_SCHEMA_VERSION
        );
        assert!(!preferences.has_completed_onboarding);
        assert!(!preferences.cleanup_enabled);
        assert_eq!(preferences.stt_language, TranscriptionLanguage::Automatic);
        assert_eq!(
            preferences.stt_favorite_languages,
            [
                TranscriptionLanguage::French,
                TranscriptionLanguage::English
            ]
        );
        assert_eq!(preferences.dictation_dictionary, ["Symfony", "CapRover"]);
        assert_eq!(
            preferences.dictation_dictionary_prompt().as_deref(),
            Some("Symfony, CapRover")
        );
        assert!(preferences.trim_leading_and_trailing_silence);
        assert!(preferences.reduce_long_internal_pauses);

        preferences.stt_language = TranscriptionLanguage::French;
        preferences.audio_input_selection = AudioInputSelection::Device(
            AudioInputDeviceReference::new("usb-microphone", "USB Microphone"),
        );
        preferences.trim_leading_and_trailing_silence = false;
        preferences.reduce_long_internal_pauses = true;
        preferences.dictation_dictionary = vec!["Symfony".into(), "CapRover".into()];
        preferences.trigger_mode = TriggerMode::Toggle;
        preferences.set_cleanup_format(CleanupApiFormat::ChatCompletions);
        preferences.cleanup_failure_policy = CleanupFailurePolicy::Stop;
        preferences.output_mode = OutputMode::Paste;
        preferences.launch_at_login = true;
        preferences.play_feedback_sounds = false;
        preferences.has_completed_onboarding = true;

        assert_eq!(round_trip(&preferences), preferences);
    }

    // Swift: PersistenceAndLoggingTests.swift::testMissingAudioInputSelectionDefaultsToMacOSSystemInput
    #[test]
    fn missing_audio_input_selection_defaults_to_macos_system_input() {
        let preferences = decode(r#"{"schemaVersion":12}"#);
        assert_eq!(
            preferences.audio_input_selection,
            AudioInputSelection::SystemDefault
        );
        assert!(preferences.trim_leading_and_trailing_silence);
        assert!(!preferences.reduce_long_internal_pauses);
        assert_eq!(preferences.schema_version, 12);
    }

    // Swift: PersistenceAndLoggingTests.swift::testSchemaTwelvePreferencesMigrateToCurrentAudioInputSchema
    #[test]
    fn schema_twelve_preferences_migrate_to_current_audio_input_schema() {
        let legacy = AppPreferences::new(AppPreferencesInit {
            schema_version: 12,
            ..Default::default()
        });
        let migrated =
            PreferencesMigrator::migrate(&legacy, AppPreferences::DEFAULT_CLEANUP_PROMPT);
        assert_eq!(
            migrated.schema_version,
            AppPreferences::CURRENT_SCHEMA_VERSION
        );
        assert_eq!(
            migrated.audio_input_selection,
            AudioInputSelection::SystemDefault
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testAudioInputDeviceIdentityUsesStableUIDRatherThanDisplayName
    #[test]
    fn audio_input_device_identity_uses_stable_uid_rather_than_display_name() {
        assert_eq!(
            AudioInputDeviceReference::new("usb-mic", "USB Microphone"),
            AudioInputDeviceReference::new("usb-mic", "Studio Mic")
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testPromptLibraryRoundTripAndEmptyLibrary
    #[test]
    fn prompt_library_round_trip_and_empty_library() {
        let first = CleanupPrompt::new("Writing", "quote.bubble", "Improve writing.");
        let second = CleanupPrompt::new("Code", "terminal", "Keep code exact.");
        let mut preferences = AppPreferences::new(AppPreferencesInit {
            cleanup_prompts: vec![first.clone(), second.clone()],
            active_cleanup_prompt_id: Some(second.id),
            ..Default::default()
        });
        let decoded = round_trip(&preferences);
        assert_eq!(decoded.cleanup_prompts, [first, second.clone()]);
        assert_eq!(decoded.active_cleanup_prompt_id(), Some(second.id));

        preferences.cleanup_prompts.clear();
        preferences.set_active_cleanup_prompt_id(None);
        let empty = round_trip(&preferences);
        assert!(empty.cleanup_prompts.is_empty());
        assert_eq!(empty.active_cleanup_prompt_id(), None);
    }

    // Swift: PersistenceAndLoggingTests.swift::testCleanupPromptExportEncodesOnlyAVersionedPromptLibrary
    #[test]
    fn cleanup_prompt_export_encodes_only_a_versioned_prompt_library() {
        let first = CleanupPrompt::with_id(
            Uuid::from_u128(0x10),
            "Writing",
            "quote.bubble",
            "Improve writing.",
        );
        let second = CleanupPrompt::with_id(
            Uuid::from_u128(0x11),
            "Code",
            "terminal",
            "Keep code exact.",
        );
        let exported = CleanupPromptExport::new(vec![first, second]);

        let data = exported.encoded_json();
        let decoded: CleanupPromptExport = serde_json::from_slice(&data).unwrap();
        let object: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&data).unwrap();

        assert_eq!(decoded, exported);
        assert_eq!(object["format"], "entrevoix.cleanup-prompts");
        assert_eq!(object["version"], 1);
        let mut keys: Vec<_> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["format", "prompts", "version"]);
        assert_eq!(object["prompts"].as_array().map(Vec::len), Some(2));
        assert!(!object.contains_key("activeCleanupSelection"));
        assert!(!object.contains_key("providerCatalog"));
    }

    // Swift: PersistenceAndLoggingTests.swift::testCleanupPromptExportRejectsUnsupportedFiles
    #[test]
    fn cleanup_prompt_export_rejects_unsupported_files() {
        let unsupported_format = br#"{"format":"other.prompts","version":1,"prompts":[]}"#;
        let unsupported_version =
            br#"{"format":"entrevoix.cleanup-prompts","version":2,"prompts":[]}"#;
        assert_eq!(
            CleanupPromptExport::decoded_json(unsupported_format),
            Err(CleanupPromptImportError::UnsupportedFormat)
        );
        assert_eq!(
            CleanupPromptExport::decoded_json(unsupported_version),
            Err(CleanupPromptImportError::UnsupportedVersion)
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testMissingFieldsUseCurrentDefaults
    #[test]
    fn missing_fields_use_current_defaults() {
        let preferences = decode(r#"{"schemaVersion":4}"#);
        assert_eq!(
            preferences.stt(),
            ProviderConfiguration::openai_transcription()
        );
        assert_eq!(
            preferences.cleanup_provider(),
            ProviderConfiguration::openai_responses()
        );
        assert_eq!(
            preferences.cleanup_prompt,
            AppPreferences::DEFAULT_CLEANUP_PROMPT
        );
        assert!(!preferences.has_completed_onboarding);
        assert_eq!(preferences.stt_language, TranscriptionLanguage::Automatic);
        assert_eq!(
            preferences.stt_favorite_languages,
            [
                TranscriptionLanguage::French,
                TranscriptionLanguage::English
            ]
        );
        assert!(preferences.dictation_dictionary.is_empty());
    }

    // Swift: PersistenceAndLoggingTests.swift::testTranscriptionLanguageCodesAndLegacyMigration
    #[test]
    fn transcription_language_codes_and_legacy_migration() {
        assert_eq!(TranscriptionLanguage::French.api_code(), Some("fr"));
        assert_eq!(TranscriptionLanguage::Automatic.api_code(), None);
        assert_eq!(
            TranscriptionLanguage::from_legacy_code("fr-FR"),
            TranscriptionLanguage::French
        );
        assert_eq!(
            TranscriptionLanguage::from_legacy_code("unknown"),
            TranscriptionLanguage::Automatic
        );

        let migrated = decode(
            r#"{"schemaVersion":6,"sttPrompt":"legacy context","dictationDictionary":["  Symfony ","CapRover","Symfony","  "],"sttLanguage":"de-DE","sttFavoriteLanguages":["fr","fr","automatic","invalid","en"]}"#,
        );
        assert_eq!(migrated.stt_language, TranscriptionLanguage::German);
        assert_eq!(
            migrated.stt_favorite_languages,
            [
                TranscriptionLanguage::French,
                TranscriptionLanguage::English,
                TranscriptionLanguage::German
            ]
        );
        assert_eq!(migrated.dictation_dictionary, ["Symfony", "CapRover"]);
        assert_ne!(
            migrated.dictation_dictionary_prompt().as_deref(),
            Some("legacy context")
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testLocalizationDefaultsAndLegacyPromptMigration
    #[test]
    fn localization_defaults_and_legacy_prompt_migration() {
        let fresh = AppPreferences::default();
        assert_eq!(fresh.interface_language, InterfaceLanguage::Automatic);
        assert_eq!(
            fresh.cleanup_prompt_mode,
            CleanupPromptMode::LocalizedDefault
        );

        let legacy = decode(&format!(
            r#"{{"schemaVersion":4,"cleanupPrompt":"{}"}}"#,
            AppPreferences::DEFAULT_CLEANUP_PROMPT
        ));
        assert_eq!(
            legacy.cleanup_prompt_mode,
            CleanupPromptMode::LegacyDefaultPendingChoice
        );

        let custom = decode(r#"{"schemaVersion":4,"cleanupPrompt":"Keep my wording"}"#);
        assert_eq!(custom.cleanup_prompt_mode, CleanupPromptMode::Custom);
    }

    // Swift: PersistenceAndLoggingTests.swift::testSchemaFiveCustomPromptDecodesAsEditableLibraryEntry
    #[test]
    fn schema_five_custom_prompt_decodes_as_editable_library_entry() {
        let preferences = decode(
            r#"{"schemaVersion":5,"cleanupPrompt":"Keep my wording","cleanupPromptMode":"custom"}"#,
        );
        assert_eq!(preferences.cleanup_prompts.len(), 1);
        assert_eq!(preferences.cleanup_prompts[0].name, "Existing Prompt");
        assert_eq!(
            preferences.cleanup_prompts[0].instructions,
            "Keep my wording"
        );
        assert_eq!(
            preferences.active_cleanup_prompt_id(),
            Some(preferences.cleanup_prompts[0].id)
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testLegacyPreferencesSkipOnboarding
    #[test]
    fn legacy_preferences_skip_onboarding() {
        assert!(decode(r#"{"schemaVersion":3}"#).has_completed_onboarding);
    }

    // Swift: PersistenceAndLoggingTests.swift::testPreferencesMigratorRepairsLegacyAndLocalizedPrompts
    #[test]
    fn preferences_migrator_repairs_legacy_and_localized_prompts() {
        let legacy = decode(&format!(
            r#"{{"schemaVersion":4,"cleanupPrompt":"{}"}}"#,
            AppPreferences::DEFAULT_CLEANUP_PROMPT
        ));
        let migrated = PreferencesMigrator::migrate(&legacy, "Prompt localized");

        assert_eq!(
            migrated.schema_version,
            AppPreferences::CURRENT_SCHEMA_VERSION
        );
        assert_eq!(migrated.cleanup_prompts.len(), 1);
        assert_eq!(migrated.cleanup_prompts[0].name, "Standard");
        assert_eq!(migrated.cleanup_prompts[0].instructions, "Prompt localized");
        assert_eq!(
            migrated.active_cleanup_prompt_id(),
            Some(migrated.cleanup_prompts[0].id)
        );
    }

    // Swift: PersistenceAndLoggingTests.swift::testPreferencesMigratorPreservesCustomPromptAndRepairsReference
    #[test]
    fn preferences_migrator_preserves_custom_prompt_and_repairs_reference() {
        let prompt = CleanupPrompt::new("Custom", "quote.bubble", "Keep wording");
        let preferences = AppPreferences::new(AppPreferencesInit {
            schema_version: 6,
            cleanup_prompts: vec![prompt.clone()],
            active_cleanup_prompt_id: Some(Uuid::new_v4()),
            ..Default::default()
        });
        let migrated = PreferencesMigrator::migrate(&preferences, "Localized");

        assert_eq!(migrated.cleanup_prompts, std::slice::from_ref(&prompt));
        assert_eq!(migrated.active_cleanup_prompt_id(), Some(prompt.id));
        assert_ne!(migrated.cleanup_prompt, "Localized");
        let preferences = AppPreferences::default();
        let unchanged =
            PreferencesMigrator::migrate(&preferences, AppPreferences::DEFAULT_CLEANUP_PROMPT);
        assert_eq!(unchanged, preferences);
    }

    // Swift: PersistenceAndLoggingTests.swift::testSafeLogMessages
    #[test]
    fn safe_log_messages() {
        // Swift's `SensitiveError` is a LocalizedError that is not log-safe.
        let sensitive = PortError::unloggable("secret transcript");
        assert_eq!(
            entrevoix_core::test_support::stub_error().safe_log_message(),
            "Safe failure"
        );
        assert_eq!(
            sensitive.safe_log_message(),
            "Operation failed with no exportable details."
        );
        assert!(!sensitive.safe_log_message().contains("secret"));
    }
}

mod provider_configuration {
    use super::*;

    // Swift: ProviderConfigurationTests.swift::testSTTUploadFormatDefaultsToWAVAndFlowsIntoRequestConfiguration
    #[test]
    fn stt_upload_format_defaults_to_wav_and_flows_into_request_configuration() {
        let legacy: SttCapability =
            serde_json::from_str(r#"{"path":"audio/transcriptions","model":"whisper-1"}"#).unwrap();
        assert_eq!(legacy.upload_format, AudioUploadFormat::Wav);

        // Swift uses `.flac`, which this port removes: m4a is the only non-default format,
        // and a stored flac decodes as WAV.
        let mut profile = RemoteProviderProfile::compatible();
        profile.stt.as_mut().unwrap().upload_format = AudioUploadFormat::M4aAac;
        let configuration = profile.configuration(ProviderCapability::Stt).unwrap();
        assert_eq!(configuration.audio_upload_format, AudioUploadFormat::M4aAac);
        let flac: SttCapability = serde_json::from_str(r#"{"uploadFormat":"flac"}"#).unwrap();
        assert_eq!(flac.upload_format, AudioUploadFormat::Wav);
    }

    fn endpoint(base_url: &str, path: &str) -> Option<String> {
        let mut configuration = ProviderConfiguration::new("Test", base_url, path, "model");
        configuration.authentication = AuthenticationMode::None;
        configuration.endpoint_url().map(|url| url.to_string())
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:18 testNormalizesKnownOpenAIRoutes
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:6 testNormalizesKnownOpenAIRoutes
    #[test]
    fn normalizes_known_openai_routes() {
        let cases = [
            (
                " http://127.0.0.1:8001 ",
                "//audio/transcriptions//",
                "http://127.0.0.1:8001/v1/audio/transcriptions",
            ),
            (
                "https://example.com",
                "responses",
                "https://example.com/v1/responses",
            ),
            (
                "https://example.com/api",
                "chat/completions",
                "https://example.com/api/v1/chat/completions",
            ),
        ];
        for (base_url, path, expected) in cases {
            assert_eq!(endpoint(base_url, path).as_deref(), Some(expected));
        }
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:37 testDoesNotDuplicateVersionOrExistingRoute
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:25 testDoesNotDuplicateVersionOrExistingRoute
    #[test]
    fn does_not_duplicate_version_or_existing_route() {
        assert_eq!(
            endpoint("https://api.openai.com/v1", "responses").as_deref(),
            Some("https://api.openai.com/v1/responses")
        );
        assert_eq!(
            endpoint(
                "https://api.openai.com/v1/audio/transcriptions",
                "audio/transcriptions"
            )
            .as_deref(),
            Some("https://api.openai.com/v1/audio/transcriptions")
        );
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:55 testCustomPathIsKeptOutsideV1
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:43 testCustomPathIsKeptOutsideV1
    #[test]
    fn custom_path_is_kept_outside_v1() {
        assert_eq!(
            endpoint("https://example.com/api", "/speech/recognize/").as_deref(),
            Some("https://example.com/api/speech/recognize")
        );
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:66 testRejectsInvalidBaseURLs
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:54 testRejectsInvalidBaseURLs
    #[test]
    fn rejects_invalid_base_urls() {
        for base_url in ["", "api.example.com", "ftp://example.com"] {
            assert_eq!(endpoint(base_url, "responses"), None, "{base_url}");
        }
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:78 testProviderDefaults
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:66 testProviderDefaults
    #[test]
    fn provider_defaults() {
        assert_eq!(
            ProviderConfiguration::openai_transcription().path,
            "audio/transcriptions"
        );
        assert_eq!(ProviderConfiguration::openai_responses().path, "responses");
    }

    // Swift: ProviderConfigurationTests.swift::testAnthropicPresetLocksTransportFieldsAndKeepsItsModelEditable
    #[test]
    fn anthropic_preset_locks_transport_fields_and_keeps_its_model_editable() {
        let mut profile = RemoteProviderProfile::anthropic();
        profile.name = "Writing".into();
        profile.base_url = "https://example.com".into();
        profile.authentication = AuthenticationMode::Bearer;
        profile.custom_header_name = "Authorization".into();
        profile.stt = Some(SttCapability::new("audio/transcriptions", "wrong"));
        profile.ttt = Some(TttCapability::new(
            "responses",
            "claude-custom",
            CleanupApiFormat::Responses,
        ));
        profile.normalize_fixed_provider_fields();

        assert_eq!(profile.name, "Writing");
        assert_eq!(profile.base_url, "https://api.anthropic.com/v1");
        assert_eq!(profile.authentication, AuthenticationMode::ApiKey);
        assert_eq!(profile.custom_header_name, "x-api-key");
        assert_eq!(profile.stt, None);
        assert_eq!(
            profile.ttt,
            Some(TttCapability::new(
                "messages",
                "claude-custom",
                CleanupApiFormat::AnthropicMessages
            ))
        );
        let url = profile
            .configuration(ProviderCapability::Ttt)
            .and_then(|c| c.endpoint_url());
        assert_eq!(
            url.map(|url| url.to_string()).as_deref(),
            Some("https://api.anthropic.com/v1/messages")
        );
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:101 testValidationIssuesAreStableAndOrdered
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:71 testValidationIssuesAreStableAndOrdered
    #[test]
    fn validation_issues_are_stable_and_ordered() {
        let mut configuration =
            ProviderConfiguration::new("Invalid", "not a URL", "responses", " ");
        configuration.authentication = AuthenticationMode::ApiKey;
        configuration.custom_header_name = " ".into();
        assert_eq!(
            configuration.validation_issues(""),
            [
                ProviderValidationIssue::InvalidEndpoint,
                ProviderValidationIssue::MissingModel,
                ProviderValidationIssue::MissingHeaderName,
                ProviderValidationIssue::MissingApiKey,
            ]
        );
    }

    // Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:109 testValidationAuthenticationModes
    // Swift: Tests/EntrevoixCoreTests/Domain/ProviderConfigurationTests.swift:79 testValidationAuthenticationModes
    #[test]
    fn validation_authentication_modes() {
        let base = ProviderConfiguration::new("Test", "https://example.com", "responses", "model");
        assert!(
            base.validation_issues("")
                .contains(&ProviderValidationIssue::MissingApiKey)
        );
        let mut api_key = base.clone();
        api_key.authentication = AuthenticationMode::ApiKey;
        api_key.custom_header_name = "X-API-Key".into();
        assert!(api_key.validation_issues("secret").is_empty());
        let mut none = base;
        none.authentication = AuthenticationMode::None;
        assert!(none.validation_issues("").is_empty());
    }
}

mod cleanup_prompt_library {
    use super::*;

    // Swift: CleanupPromptLibraryTests.swift::testSavingTrimsNameAndRejectsDuplicateNamesIgnoringWhitespaceAndCase
    #[test]
    fn saving_trims_name_and_rejects_duplicate_names_ignoring_whitespace_and_case() {
        let existing = CleanupPrompt::new("Standard", "wand.and.stars", "Useful");
        let candidate = CleanupPrompt::new(" standard ", "sparkles", "Other");
        assert_eq!(
            CleanupPromptLibrary::validated_saving(&candidate, &[existing]),
            Err(CleanupPromptValidationError::DuplicateName)
        );
    }

    // Swift: CleanupPromptLibraryTests.swift::testSavingRejectsEmptyValuesAndUnsupportedIcons
    #[test]
    fn saving_rejects_empty_values_and_unsupported_icons() {
        let validate = |name, icon, instructions| {
            CleanupPromptLibrary::validated_saving(
                &CleanupPrompt::new(name, icon, instructions),
                &[],
            )
        };
        assert_eq!(
            validate(" ", "sparkles", "Text"),
            Err(CleanupPromptValidationError::EmptyName)
        );
        assert_eq!(
            validate("Name", "sparkles", " "),
            Err(CleanupPromptValidationError::EmptyInstructions)
        );
        assert_eq!(
            validate("Name", "invalid", "Text"),
            Err(CleanupPromptValidationError::InvalidIcon)
        );
    }

    // Swift: CleanupPromptLibraryTests.swift::testImportingMergesValidPromptsWithoutOverwritingExistingEntries
    #[test]
    fn importing_merges_valid_prompts_without_overwriting_existing_entries() {
        let existing = CleanupPrompt::with_id(
            Uuid::from_u128(1),
            "Existing",
            "wand.and.stars",
            "Keep existing.",
        );
        let duplicate_name = CleanupPrompt::new(" existing ", "sparkles", "Do not import.");
        let colliding_id =
            CleanupPrompt::with_id(existing.id, "Imported", "quote.bubble", "Import this.");
        let invalid = CleanupPrompt::new("Invalid", "circle", "Do not import.");

        let result = CleanupPromptLibrary::importing(
            &[duplicate_name, colliding_id, invalid],
            std::slice::from_ref(&existing),
        );

        assert_eq!(result.imported_prompts.len(), 1);
        assert_eq!(result.imported_prompts[0].name, "Imported");
        assert_ne!(result.imported_prompts[0].id, existing.id);
        assert_eq!(result.skipped_count, 2);
    }

    #[test]
    fn duplicate_names_ignore_diacritics() {
        let existing = CleanupPrompt::new("Écriture", "sparkles", "Text");
        let candidate = CleanupPrompt::new("ecri ture", "sparkles", "Text");
        assert_eq!(
            CleanupPromptLibrary::validated_saving(&candidate, &[existing]),
            Err(CleanupPromptValidationError::DuplicateName)
        );
    }
}

mod cleanup_workflow {
    use super::*;

    // Swift: CleanupWorkflowTests.swift::validatesNameAndKeepsRepeatedPromptReferences
    #[test]
    fn validates_name_and_keeps_repeated_prompt_references() {
        let prompt_id = Uuid::new_v4();
        let prompts = [CleanupPrompt::with_id(
            prompt_id, "Clean", "sparkles", "Clean it",
        )];
        let valid = CleanupWorkflow::new(" Publish ", vec![prompt_id, prompt_id]);

        let saved = CleanupWorkflowLibrary::validated_saving(&valid, &[], &prompts)
            .expect("a valid workflow");

        assert_eq!(saved.name, "Publish");
        assert_eq!(saved.prompt_ids, [prompt_id, prompt_id]);
        assert_eq!(
            CleanupWorkflowLibrary::validated_saving(
                &CleanupWorkflow::new("publish", vec![prompt_id]),
                &[saved],
                &prompts
            ),
            Err(CleanupWorkflowValidationError::DuplicateName)
        );
        assert_eq!(
            CleanupWorkflowLibrary::validated_saving(
                &CleanupWorkflow::new("Empty", vec![]),
                &[],
                &prompts
            ),
            Err(CleanupWorkflowValidationError::EmptyWorkflow)
        );
    }

    // Swift: App/CloudSyncLifecycleStoreTests.swift:405 testValidation
    #[test]
    fn workflow_with_a_missing_prompt_is_rejected_before_other_checks() {
        let known = CleanupPrompt::new("Clean", "sparkles", "Clean it");
        let workflow = CleanupWorkflow::new("", vec![known.id, Uuid::new_v4()]);
        assert_eq!(
            CleanupWorkflowLibrary::validated_saving(&workflow, &[], &[known]),
            Err(CleanupWorkflowValidationError::MissingPrompt)
        );
    }

    // Swift: CleanupWorkflowTests.swift::preferencesRoundTripWorkflowAndExclusiveSelection
    #[test]
    fn preferences_round_trip_workflow_and_exclusive_selection() {
        let prompt = CleanupPrompt::new("Clean", "sparkles", "Clean it");
        let workflow = CleanupWorkflow::new("Publish", vec![prompt.id, prompt.id]);
        let preferences = AppPreferences::new(AppPreferencesInit {
            cleanup_prompts: vec![prompt],
            cleanup_workflows: vec![workflow.clone()],
            active_cleanup_selection: Some(CleanupTransformationSelection::Workflow(workflow.id)),
            ..Default::default()
        });

        let decoded = round_trip(&preferences);

        assert_eq!(decoded.cleanup_workflows, std::slice::from_ref(&workflow));
        assert_eq!(
            decoded.active_cleanup_selection,
            Some(CleanupTransformationSelection::Workflow(workflow.id))
        );
        assert_eq!(decoded.active_cleanup_prompt_id(), None);
    }

    // Swift: CleanupWorkflowTests.swift::migratesLocalizedDefaultToReservedIdentifier
    #[test]
    fn migrates_localized_default_to_reserved_identifier() {
        let legacy_id = Uuid::new_v4();
        let preferences = AppPreferences::new(AppPreferencesInit {
            schema_version: 11,
            cleanup_prompts: vec![CleanupPrompt::with_id(
                legacy_id,
                "Standard",
                "wand.and.stars",
                AppPreferences::DEFAULT_CLEANUP_PROMPT,
            )],
            active_cleanup_prompt_id: Some(legacy_id),
            ..Default::default()
        });

        let migrated = PreferencesMigrator::migrate(&preferences, "Prompt localisé");

        assert_eq!(
            migrated.schema_version,
            AppPreferences::CURRENT_SCHEMA_VERSION
        );
        assert_eq!(
            migrated.cleanup_prompts[0].id,
            AppPreferences::DEFAULT_CLEANUP_PROMPT_ID
        );
        assert_eq!(migrated.cleanup_prompts[0].instructions, "Prompt localisé");
        assert_eq!(
            migrated.active_cleanup_selection,
            Some(CleanupTransformationSelection::Prompt(
                AppPreferences::DEFAULT_CLEANUP_PROMPT_ID
            ))
        );
        assert!(migrated.cleanup_workflows.is_empty());
    }
}

mod update_channel {
    use super::*;

    // Swift: UpdateChannelTests.swift::testPreferencesDefaultToStableAndRoundTripTheChannel
    #[test]
    fn preferences_default_to_stable_and_round_trip_the_channel() {
        assert_eq!(
            AppPreferences::default().update_channel,
            UpdateChannel::Stable
        );

        let mut preferences = AppPreferences::new(AppPreferencesInit {
            update_channel: UpdateChannel::Development,
            ..Default::default()
        });
        assert_eq!(
            round_trip(&preferences).update_channel,
            UpdateChannel::Development
        );

        preferences.update_channel = UpdateChannel::ReleaseCandidate;
        assert_eq!(
            round_trip(&preferences).update_channel,
            UpdateChannel::ReleaseCandidate
        );
    }

    // Swift: UpdateChannelTests.swift::testUnknownOrMissingChannelFallsBackToStable
    #[test]
    fn unknown_or_missing_channel_falls_back_to_stable() {
        assert_eq!(
            decode(r#"{"schemaVersion":10,"updateChannel":"nightly"}"#).update_channel,
            UpdateChannel::Stable
        );
        assert_eq!(
            decode(r#"{"schemaVersion":10}"#).update_channel,
            UpdateChannel::Stable
        );
        assert_eq!(AppPreferences::CURRENT_SCHEMA_VERSION, 16);
    }

    // Swift: UpdateChannelTests.swift::testSchemaTenPreferencesMigrateToCurrentSchemaWithStableChannel
    #[test]
    fn schema_ten_preferences_migrate_to_current_schema_with_stable_channel() {
        let legacy = AppPreferences::new(AppPreferencesInit {
            schema_version: 10,
            ..Default::default()
        });
        let migrated =
            PreferencesMigrator::migrate(&legacy, AppPreferences::DEFAULT_CLEANUP_PROMPT);
        assert_eq!(
            migrated.schema_version,
            AppPreferences::CURRENT_SCHEMA_VERSION
        );
        assert_eq!(migrated.update_channel, UpdateChannel::Stable);
    }

    // Swift: UpdateChannelTests.swift::testOnlyIncreasingRiskRequiresConfirmation
    #[test]
    fn only_increasing_risk_requires_confirmation() {
        assert!(UpdateChannel::ReleaseCandidate.requires_confirmation(UpdateChannel::Stable));
        assert!(UpdateChannel::Development.requires_confirmation(UpdateChannel::ReleaseCandidate));
        assert!(!UpdateChannel::ReleaseCandidate.requires_confirmation(UpdateChannel::Development));
        assert!(!UpdateChannel::Stable.requires_confirmation(UpdateChannel::Development));
    }
}

/// Provider selection when adding a provider is shell store logic (macOS `ProviderStore`,
/// iOS `PreferencesModel`), not `AppPreferences`; the two platforms also differ.
mod provider_selection {
    use super::*;

    // Swift: AppStoreTests.swift::testCodexProviderIsTTTOnlyAndPersistsItsModelChoice
    // Rejecting `.codex` as STT is ProviderStore's `supportsSTT` guard; this checks the entry it reads.
    // Model persistence: codex_provider_round_trips_with_its_selected_model_and_cannot_be_an_stt_profile.
    #[test]
    fn codex_provider_is_ttt_only_and_persists_its_model_choice() {
        let entry = ProviderCatalogEntry::Codex(CodexProviderProfile {
            model: CodexModel::Gpt56Luna,
        });
        assert!(entry.supports_ttt());
        assert!(!entry.supports_stt());
        assert_eq!(entry.id(), ProviderIdentifier::Codex);
        assert_eq!(
            entry.codex_profile().map(|p| p.model),
            Some(CodexModel::Gpt56Luna)
        );
    }

    // Swift: AppStoreTests.swift::testFirstProvidersAutoSelectEachCapabilityWithoutReplacingExistingSelections
    // Not ported: macOS ProviderStore logic keyed on its `initialPreferencesAreFresh` shell state.

    // Swift: PreferencesModelTests.swift::addingCodexProviderSelectsTextCleanup
    // Not ported: iOS PreferencesModel logic (selects Codex for TTT and enables cleanup unconditionally, unlike macOS); entry capabilities are covered by codex_provider_is_ttt_only_and_persists_its_model_choice.

    // Swift: PreferencesModelTests.swift::addingAppleProviderPreservesSelectionsAndAvoidsDuplicates
    // Not ported: iOS PreferencesModel logic (append once, keep selections, persist through its store spy).
}
