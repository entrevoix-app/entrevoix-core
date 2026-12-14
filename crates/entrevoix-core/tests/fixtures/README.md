# Golden JSON fixtures

All `.json` files here are bytes written by the Swift encoder of `entrevoix-macos/Vendor/entrevoix-shared` (schema 16). Never edit them by hand.

## Regenerate

```bash
G=$(mktemp -d); cp -R ../../../../../entrevoix-macos/Vendor/entrevoix-shared/Sources "$G"/; mkdir -p "$G/Sources/FixturesGen"; cp generator/main.swift "$G/Sources/FixturesGen/"
printf '%s\n' '// swift-tools-version: 6.2' 'import PackageDescription' 'let package = Package(name: "G", platforms: [.macOS(.v26)], targets: [.target(name: "EntrevoixCore"), .executableTarget(name: "FixturesGen", dependencies: ["EntrevoixCore"])])' > "$G/Package.swift"
(cd "$G" && swift build --product FixturesGen) && SWIFT_DETERMINISTIC_HASHING=1 "$G/.build/debug/FixturesGen" "$PWD"
```

Run it from this directory. `SWIFT_DETERMINISTIC_HASHING=1` only keeps reruns byte-stable. Real stored data has a different object key order on every save.

## Conventions

- **Encoder.** Every file uses a bare `JSONEncoder()`, as the app does for UserDefaults, the Keychain and CloudKit payloads. That means compact output with no sorted keys. The exceptions are:
  - `cleanup_prompt_export.json`, which uses `CleanupPromptExport.encodedJSON()` (pretty-printed, sorted keys).
  - `store_*.json`, which are built through `JSONSerialization` with sorted keys, exactly as `PreferencesPersistenceTests` builds them.
- **`<name>.decoded.json`** is `JSONDecoder().decode(AppPreferences.self, from: <name>.json)` encoded again, with no migration.
- **`<name>.expected.json`** follows the app's load path:
  1. Decode.
  2. Run `PreferencesMigrator.migrate(_, localizedDefaultPrompt: AppPreferences.defaultCleanupPrompt)`.
  3. Set `schemaVersion = 16`, as `UserDefaultsPreferencesStore.save` does.
  4. Encode.
- **Fixed ids.** Ids look like `00000000-0000-0000-0000-0000000000NN`. The prompt id `…0001` is `AppPreferences.defaultCleanupPromptID`.
- **Ids minted during decoding.** These are `UUID()` values Swift creates while decoding legacy data: the legacy STT/TTT profiles, the schema-8 collision cleanup id and the prompt created when `cleanupPrompts` is absent. The generator rewrites them to `FFFFFFFF-FFFF-FFFF-FFFF-0000000000NN`. Within one fixture, the same N means the same id in both `.decoded` and `.expected`. A Rust port mints its own random ids, so compare those values only for "is a fresh UUID", "is not one of the input ids" and "every reference to it agrees".
- **Secret-copy mapping not stored.** `secretMigrationCopies` (the schema-8 collision secret copy) is never encoded, so it is absent from every file.

## Files

### Current preferences (schema 16)

| File | Covers |
|---|---|
| `preferences_default.json` | `AppPreferences()` |
| `preferences_full.json` | Every field customised. The catalogue holds apple, codex, an openAI remote, an anthropic remote and two openAICompatible remotes, which covers auth modes `none` and `apiKey`, every `CleanupAPIFormat`, a fractional timeout and the `m4aAAC` upload format. Also: all 18 languages, a `device` audio input, a `workflow` selection, `custom`, `stop`, `toggle`, `dev`, French text with escapes (`’ “ ” é \n \t \" \\`), and `/` written as `\/` |
| `preferences_case_0.json` … `preferences_case_6.json` | Case i of every scalar enum (modulo its count): `CodexModel` (all 7), `InterfaceLanguage`, `TriggerMode`, `CleanupPromptMode` (including `legacyDefaultPendingChoice`), `CleanupFailurePolicy`, `OutputMode`, `UpdateChannel` (`stable`/`rc`/`dev`), `TranscriptionLanguage`, both `AudioInputSelection` shapes, and `activeCleanupSelection` as `null`, `prompt` or `workflow` |
| `upload_format_wav.json`, `upload_format_m4aAAC.json`, `upload_format_flac.json` | One openAI STT profile per `AudioUploadFormat` |
| `upload_format_flac.expected.json` | Swift output for the same preferences with `.wav`. The Rust-only rule is that a stored `flac` decodes as `wav` (AGENTS.md); Swift itself still keeps `flac` |

### Legacy preferences (input, `.decoded`, `.expected`)

The inputs are verbatim copies of literals from the Swift tests. Random `UUID()` values there are replaced by fixed ids.

| Base name | Swift source |
|---|---|
| `legacy_schema8` | `PersistenceAndLoggingTests.testSchemaEightPreferencesMigrateToTwoSelectedCompatibleProfiles` |
| `legacy_schema8_collision` | `…testSchemaEightCollisionAllocatesACleanupIdentifierAndRecordsSecretCopy`. The TTT profile gets a fresh id (`FFFF…0001`) |
| `legacy_schema12_minimal` | `…testMissingAudioInputSelectionDefaultsToMacOSSystemInput` |
| `legacy_schema4_minimal` | `…testMissingFieldsUseCurrentDefaults` |
| `legacy_schema6_languages` | `…testTranscriptionLanguageCodesAndLegacyMigration`. The input contains the dropped key `sttPrompt` |
| `legacy_schema4_default_prompt` | `…testLocalizationDefaultsAndLegacyPromptMigration` and `…testPreferencesMigratorRepairsLegacyAndLocalizedPrompts` |
| `legacy_schema4_custom_prompt` | `…testLocalizationDefaultsAndLegacyPromptMigration` |
| `legacy_schema5_custom_prompt` | `…testSchemaFiveCustomPromptDecodesAsEditableLibraryEntry` |
| `legacy_schema3_minimal` | `…testLegacyPreferencesSkipOnboarding` |
| `legacy_schema10_unknown_channel`, `legacy_schema10_minimal` | `UpdateChannelTests.testUnknownOrMissingChannelFallsBackToStable` |
| `legacy_schema6_dangling_selection` | `…testPreferencesMigratorPreservesCustomPromptAndRepairsReference`. The input was built by Swift's initializer and its selection points to a missing prompt |
| `legacy_schema12_constructed` | `…testSchemaTwelvePreferencesMigrateToCurrentAudioInputSchema` (`AppPreferences(schemaVersion: 12)`) |
| `legacy_schema10_constructed` | `UpdateChannelTests.testSchemaTenPreferencesMigrateToCurrentSchemaWithStableChannel` |
| `legacy_stt_capability` (+ `.decoded`) | `ProviderConfigurationTests.testSTTUploadFormatDefaultsToWAVAndFlowsIntoRequestConfiguration`. The type is `STTCapability`, not `AppPreferences` |

### Preferences store (`PreferencesPersistenceTests`)

| File | Expected `load()` result |
|---|---|
| `store_schema_missing.json`, `store_schema_null.json`, `store_schema_legacy.json` (+ `.decoded`) | `loaded`, with `schemaVersion` 8 and the stored bytes untouched |
| `store_future_{triggerMode,outputMode,providerKind,cleanupEnabled,all}.json` | `incompatible(schemaVersion: 17)`. These do not decode as `AppPreferences` |
| `store_invalid_{triggerMode,outputMode,providerKind,cleanupEnabled,all}.json` | The same payloads stamped with schema 16. The result is `recovered(AppPreferences())` plus a recovery copy |
| `store_invalid_header.json` | `"schemaVersion":"invalid"`. The result is `recovered` |

### Other persisted Codables

| File | Type, and where the app stores it |
|---|---|
| `cleanup_prompt_export.json` | `CleanupPromptExport` file (5 prompts, including the default prompt, French text and slashes) |
| `cleanup_prompt_export_unsupported_format.json` | Verbatim test literal. Decoding throws `unsupportedFormat` |
| `cleanup_prompt_export_unsupported_version.json` | Verbatim test literal. Decoding throws `unsupportedVersion` |
| `cleanup_prompt.json`, `cleanup_workflow.json` | CloudKit v2 item payloads (`CleanupPrompt`, `CleanupWorkflow`) |
| `cleanup_library.json` | `CleanupLibrary`, the legacy CloudKit `library-v1` payload |
| `dictionary_term.json` | CloudKit dictionary item payload: a bare JSON string |
| `cloud_sync_journal.json` | `CloudSyncJournal.Payload` in UserDefaults `entrevoix.cloud-sync-journal.v1`. All fields are set except `workflowOrder` and `dictionary.confirmed`, which are absent; revision is `UInt64::MAX`. The structs are copied from the app target |
| `cloud_sync_journal_empty.json` | `Payload()`, which encodes as `{"version":1}` |
| `provider_configurations.json` | `[ProviderConfiguration]` in this order: openAI stt, openAI ttt, anthropic ttt, compatible stt, `openAITranscription`, `openAIResponses`, `codexResponses` for each `CodexModel` (7), and a custom `apiKey`/`m4aAAC` configuration with timeout 0.25. `flac` is left out here because `ProviderConfiguration` is persisted only by schema 8, which has no upload format; `flac` is covered by the `upload_format_*` files |
| `provider_catalog_entries.json` | `[ProviderCatalogEntry]`: apple, the default codex entry, and the openAI, anthropic and compatible factories |
| `codex_credentials.json`, `codex_credentials_minimal.json` | Keychain `CodexCredentials` with fake tokens, with and without the optional fields |
| `keychain_secrets.json` | Keychain secrets map `{uuidString: secret}` with fake values |
