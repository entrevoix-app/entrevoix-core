> **Decisions taken after the plan was written (2026-12-15)**
> - D0 / Q1: option B. FLAC was already removed in the study; stored `flac` migrates to `wav`, and the picker row goes away. G11 is dropped.
> - Q2: hotkey semantics stay in Swift for now.
> - Q3: Rust `allows_transport` already mirrors ATS `NSAllowsLocalNetworking` (private IPv4, link-local, ULA, dotless and `.local` hosts). No change.
> - Q4: the watchdog event order change is accepted.
> - Q7: iOS slices wait for phase 3.
> - Q6: decided at K12.
> - Releases: the user authorized pushing to `main`, tagging and publishing GitHub releases of entrevoix-core for phase 2.

**Phase 2 plan (macOS on the Rust core)**

## Decision

**Approach: FACADE, with grafts.** FACADE won 2 of the 3 judgments, and DIRECT won the third.

- The vendored Swift API moves into `entrevoix-core` as two targets. `EntrevoixKit` is Foundation-only. `EntrevoixAppleKit` holds the Apple adapters. Each implementation is then replaced behind its unchanged public API by FFI calls.
- Why FACADE:
  - It is the only plan where the UserDefaults and CloudKit bytes stay identical. The Swift encoders stay: vendored `AppPreferences.swift:286-298` and `CleanupLibraryCloudSync.swift:258-259`.
  - Views and tests stay unchanged after one mechanical import switch. App `Package.swift:18,34-36` forces that switch to be atomic, because SwiftPM rejects duplicate target names.
  - iOS gets the same mechanical switch in phase 3.
- Grafts:
  1. **From HYBRID: release early and pin by URL.** Do not use an interim SHA-clone CI. App CI cannot resolve `../entrevoix-core` today (`Package.swift:19-20`, `ci.yml:11-12`), and the core `releaseURL` is empty (core `Package.swift:6-7`). The local loop is `swift package edit entrevoix-core --path ../entrevoix-core` plus `ENTREVOIX_CORE_LOCAL=1`.
  2. **From HYBRID and DIRECT: lock-protected `PreferencesSnapshot` and `MemorySecretStore`.** Use these instead of `MainActor.assumeIsolated`, because Rust calls these ports synchronously from UiExecutor and tokio threads (`coordinator.rs:39-40,67-81`).
  3. **From DIRECT: `secretMigrationCopies` lives only in the load result** (`preferences.rs:26`). It is passed out of band into `PreferencesStore.init` and removed from the facade's `AppPreferences`. This removes the fragile "restore after JSON round-trip" helper.
  4. **From HYBRID: port Swift-only tests to Rust before deleting anything.** Each port carries a `// Swift:` tag.
  5. **The logic-free audit (step K11) is a hard gate, not cleanup.** EntrevoixKit ends as values, ports and bridges only. This answers the "renamed shared core" objection from the DIRECT judge.
  6. **Lessons kept from all three plans:**
     - FLAC is decided before preferences move.
     - Exactly one `CodexAccount`, on a dedicated `codex-oauth` store.
     - Every foreign adapter maps its errors explicitly.
     - The connection test gets a separate `PlatformServices` with the bare recorder.
     - Check `safe_client` LAN cleartext before the dictation flip.
     - Check Sparkle rollback in the dry run.
- Hotkey semantics stay in Swift `DictationStore`. The FFI `key_down/key_up/escape` (`coordinator.rs:174-221`) is unused on macOS. Rust still exposes a Clock for the 250 ms minimum and the watchdog. See Open question 2.

End state:
- The app depends on `entrevoix-core` at an exact version.
- Products: `EntrevoixFFI`, `EntrevoixKit` (logic-free values, ports and FFI-backed coordinator shells) and `EntrevoixAppleKit` (Keychain, UserDefaults, Apple Speech, Foundation Models, Speech trimmer, m4a/FLAC encoder, export reader).
- `Vendor/` is gone, and `EntrevoixCoreTests` becomes `EntrevoixKitTests` in core CI.

## FFI gaps to close in entrevoix-core first

| # | Gap | Rust files |
|---|---|---|
| G1 | `preferences_load(stored: Option<Vec<u8>>)`, so non-UTF-8 input yields `Recovered` (today it takes a `String`, `preferences.rs:36`) | `crates/entrevoix-ffi/src/preferences.rs` |
| G2 | `preferences_normalized(json)` runs `normalize_provider_references` and `normalize_cleanup_selection` (`app_preferences.rs:247,326`). Also `preferences_cleanup_fallback`. | `entrevoix-ffi/src/preferences.rs`, `entrevoix-core/src/domain/app_preferences.rs` |
| G3 | `dictation_dictionary_normalized(Vec<String>)` (`app_preferences.rs:404`) | `entrevoix-ffi/src/preferences.rs` |
| G4 | `preferences_applying_remote_cleanup_library(prefs, library)`, ported from `CloudSyncLifecycleStore.swift:16-30` | same |
| G5 | `cleanup_library_reset(prefs, localized_default_prompt)` using `DEFAULT_CLEANUP_PROMPT_ID` (`app_preferences.rs:137`) | same |
| G6 | `cleanup_workflow_validated_saving` gains `prompts_json` and returns `MissingPrompt` (Swift does this check at `PromptLibraryStore.swift:140-142`) | `entrevoix-ffi/src/preferences.rs`, `entrevoix-core/src/domain/cleanup.rs` |
| G7 | `remote_provider_validated(profile, api_key, names) -> {normalized_profile_json, issues}` calls `normalize_fixed_provider_fields` (`provider_catalog.rs:252`) first. The duplicate-name check must fold case the way Swift `caseInsensitiveCompare` does (`ProviderCatalog.swift:281` vs `provider_catalog.rs:325-331`). | `entrevoix-ffi/src/preferences.rs`, `entrevoix-core/src/domain/provider_catalog.rs` |
| G8 | `remote_provider_capability_default(ProviderCapability) -> String` (`provider_catalog.rs:86-149`) | `entrevoix-ffi/src/preferences.rs` |
| G9 | `update_channel_sparkle_name` and `update_channel_requires_confirmation` (`update_channel.rs:18,35`) | `entrevoix-ffi/src/preferences.rs`, `entrevoix-core/src/domain/update_channel.rs` |
| G10 | `codex_models()`, `codex_model_default()` (`domain/codex.rs:6-18`) and `codex_credentials_secret_id()` (`credential_vault.rs:15`) | `entrevoix-ffi/src/preferences.rs`, `entrevoix-ffi/src/codex.rs` |
| G11 | FLAC end to end, if D0 picks option A: a real `Flac` case with no wav alias (`audio.rs:93-99`), `audio.flac`/`audio/flac`, and the FFI enum case (`types.rs:61-64`) | `entrevoix-core/src/domain/audio.rs`, `entrevoix-protocol/src/lib.rs`, `entrevoix-ffi/src/types.rs`, `entrevoix-net/src/openai_transcription_service.rs` |
| G12 | Optional `PlatformServices` ports: `LocalSpeechProvider{preflight, transcribe}` and `LocalCleanupProvider{preflight, respond(instructions,input)}`. Rust applies `CleanupTransformationPolicy` (`cleanup_transformation_policy.rs:25,41,48`). The Apple arms at `ports.rs:348,364,409,423` route to these, with fallback to `apple_unavailable`. | `entrevoix-ffi/src/ports.rs`, `coordinator.rs:40-51`, `lib.rs:17-20` |
| G13 | Optional `AudioCaptureTrimmer` port, falling back to the energy trimmer (`coordinator.rs:83-85,120,328`) | `entrevoix-ffi/src/ports.rs`, `coordinator.rs`, `types.rs:513-518` |
| G14 | Optional `Clock.now_millis` and `Sleeper.sleep(ms)` ports, used by the runtime and the debounce (`ports.rs:284-289`, `coordinator.rs:175`) | `entrevoix-ffi/src/ports.rs`, `entrevoix-core/src/application/runtime.rs` |
| G15 | Log grapheme counts (`dictation_dictionary_coordinator.rs:692-695,737-740`). Add SessionArbiter unit tests (`session_arbiter.rs:1-35`). | `entrevoix-core/src/application/{dictation_coordinator,session_arbiter}.rs` |
| G16 | Codex: `cancel_connect()` holding an `AbortHandle`, `disconnect` cancels first, and `save_if_generation` (`codex.rs:147-188`, `credential_vault.rs:89-119`) | `entrevoix-ffi/src/codex.rs`, `entrevoix-net/src/codex/credential_vault.rs` |
| G17 | Sync journal over FFI: `KeyValueStore` foreign trait and a `CloudSyncJournal` object mirroring `cloud_sync_journal.rs:184-375`, with libraries passed as JSON | `entrevoix-ffi/src/sync.rs` (new), `lib.rs:6-21` |
| G18 | Log instead of a silent `unwrap_or_default` when the PreferencesSource JSON fails to decode (`coordinator.rs:66-69`) | `entrevoix-ffi/src/coordinator.rs` |
| G19 | `core_version()`, and Security/CoreFoundation `linkerSettings` on the `EntrevoixFFI` target | `entrevoix-ffi/src/lib.rs`, `Package.swift` |

## Ordered steps

Core steps are K*, app steps are A*. "∥" marks steps that can run in parallel. Every core step regenerates `entrevoix_ffi.swift`, so rebase and regenerate on merge. That generated file is the only shared file between parallel core steps.

**D0. Product decision on FLAC.** This blocks K5.
- Option A (recommended): G11. The UI and stored bytes stay as they are.
- Option B: drop the picker row (`ProvidersSettingsView.swift:506,561-572`) and accept that stored `flac` is rewritten as `wav`.
- Acceptance: the decision is recorded in `entrevoix-core/docs/apple-migration-map.md`.

**K1. Core CI hardening.** G19 plus an `apple-bindings` job (macos-26) and a coverage job.
- Core files: `.github/workflows/ci.yml`, `Package.swift`, `crates/entrevoix-ffi/src/lib.rs`.
- Acceptance:
  - `scripts/build-xcframework.sh && git diff --exit-code apple/Sources/EntrevoixFFI/ && ENTREVOIX_CORE_LOCAL=1 swift build -Xswiftc -warnings-as-errors`
  - `cargo llvm-cov --locked -p entrevoix-core -p entrevoix-protocol --fail-under-lines 85 && cargo llvm-cov --locked -p entrevoix-net -p entrevoix-audio --fail-under-lines 80`
  - Add tests until both gates pass. Never lower the thresholds.

**K2. Host the facade.** ∥ K1.
- Core files:
  - New `apple/Sources/EntrevoixKit/**`: a verbatim copy of `Vendor/entrevoix-shared/Sources/EntrevoixCore`.
  - New `apple/Sources/EntrevoixAppleKit/**`: the 6 vendored AppleAdapters files.
  - New `apple/Tests/EntrevoixKitTests/**`: from the app's `Tests/EntrevoixCoreTests`.
  - New `apple/Tests/EntrevoixAppleKitTests/**`.
  - `Package.swift`: the two new products. Platforms stay macOS-only for now.
- Acceptance: `diff -r <app>/Vendor/entrevoix-shared/Sources/EntrevoixCore apple/Sources/EntrevoixKit` shows no difference, and `ENTREVOIX_CORE_LOCAL=1 swift test -Xswiftc -warnings-as-errors` passes.

**K3. Release workflow and v0.1.0.** Depends on K1 and K2.
- Core file: `.github/workflows/release.yml`.
- The workflow:
  - runs only from main;
  - requires the version to equal `Cargo.toml:6`;
  - refuses an existing tag;
  - runs `cargo test`, then `build-xcframework.sh`, then a bindings diff;
  - zips with `ditto`, then runs `swift package compute-checksum`;
  - seds `Package.swift:6-7` and asserts exactly one rewrite;
  - tags, then runs `gh release create --verify-tag` with no draft (draft assets return 404 to SwiftPM);
  - builds a scratch consumer with `exact:`.
- Acceptance: `curl -fLo z.zip "$(git show v0.1.0:Package.swift | sed -n 's/.*releaseURL = "\(.*\)"/\1/p')" && swift package compute-checksum z.zip` equals `releaseChecksum`.

**A1. Atomic switch to the facade.** Depends on K3.
- App files:
  - `Package.swift:18-20,34-37,45-50,55-58`: URL pin `exact: "0.1.0"`, products `EntrevoixKit` and `EntrevoixAppleKit`. The EntrevoixCoreTests target is deleted, because those tests now live in core.
  - `Package.resolved`.
  - Sed across 84 files: `(@testable )?import EntrevoixCore` becomes `EntrevoixKit`, and `EntrevoixAppleAdapters` becomes `EntrevoixAppleKit`.
  - Delete the dead imports at `SettingsView.swift:1` and `LogsView.swift:1`.
  - The 5 `EntrevoixOpenAIAdapters` files move temporarily to new `Sources/Entrevoix/Adapters/LegacyNetwork/`.
  - Delete `Vendor/entrevoix-shared/**`.
  - Update `RustCoreLinkTests.swift` to assert `coreVersion()`.
  - Update `Scripts/check-coverage.sh:23,45,50`, `coverage-report.py:11,50,61-64`, `test-coverage.py:16,18,116-138,196,237,261-266,301,381,461,463` and `check-architecture.sh:8-18`.
- Acceptance:
  - `swift test -Xswiftc -warnings-as-errors` passes with the same count as before, minus the EntrevoixCoreTests that moved.
  - `grep -rnE '^(@testable )?import Entrevoix(Core|OpenAIAdapters|AppleAdapters)\b' Sources Tests` prints nothing.
  - `python3 Scripts/test-coverage.py && ./Scripts/check-coverage.sh && ./Scripts/check-architecture.sh` passes.
  - App CI is green on a fresh clone.

**K4. Port the Swift-only tests to Rust.** ∥ K2.
- Core files: `entrevoix-net/tests/adapters.rs` (the 15 tests in `OpenAITextCleanupServiceTests.swift:8-340`, plus `OpenAITranscriptionServiceTests.swift:9-193`), `entrevoix-core/tests/connection_test_coordinator.rs` (`ConnectionTestCoordinatorTests.swift:232,256`), `tests/dictation_coordinator.rs` (one untagged case).
- Acceptance: a parity script finds every `func test*` in the app's `Tests/EntrevoixCoreTests` and the listed EntrevoixTests files referenced by a `// Swift:` tag. Only `TestSupport.swift:411` and `DictationCoordinatorTests.swift:984` are allow-listed.

**K5. Close the rule gaps G1-G10 and G18** in `entrevoix-ffi/src/preferences.rs`, `coordinator.rs` and the domain files listed in the table. Depends on D0.
- Acceptance: `cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings` passes. New tests cover:
  - non-UTF-8 input gives `Recovered`;
  - `MissingPrompt`;
  - normalize-then-validate;
  - Turkish and German duplicate names match Swift;
  - remote-library fallback with `cleanupEnabled=false`;
  - `preferences_full.json` value-unchanged through `preferences_encode`;
  - with option A, `"uploadFormat":"flac"` round-trips.

**K6. Coordinator ports G12-G15.** ∥ K5 (different files: `ports.rs`, `coordinator.rs`, `runtime.rs`, `dictation_coordinator.rs`, `session_arbiter.rs`).
- Acceptance: `cargo test --workspace` passes with these new tests:
  - an Apple STT stub returns its text;
  - with `None`, the coordinator emits `DictationEvent::ProviderUnavailable`;
  - cleanup echo returns the trimmed raw transcript;
  - a foreign trimmer returning `Unchanged` is used;
  - a fake Clock and Sleeper drive the 250 ms minimum and the watchdog;
  - the arbiter tests pass.
- Also: `grep -c 'protocol LocalSpeechProvider\|protocol LocalCleanupProvider\|protocol AudioCaptureTrimmer\|protocol Clock\|protocol Sleeper' apple/Sources/EntrevoixFFI/entrevoix_ffi.swift` returns 5.

**K7. Codex G16.** ∥ K5 and K6 (`codex.rs`, `credential_vault.rs`).
- Acceptance: with `PendingBrowser`, `cancel_connect` makes `connect` return `Cancelled`, the browser is dropped, and nothing is saved. An authorize that resolves after disconnect leaves `last_saved()==None`.

**K8. Sync journal G17.** ∥ K5, K6 and K7 (new `sync.rs`).
- Acceptance: a fake `KeyValueStore` seeded with the `tests/fixtures/cloud_sync_journal.json` bytes reads cleanup revision 3 and dictionary revision `u64::MAX`, and its JSON is equal to the fixture.

**K9. Facade over FFI: rules.** Depends on K5. Edits only core `apple/Sources/EntrevoixKit` and `EntrevoixAppleKit`.
- `UserDefaultsPreferencesStore.swift:31-75`:
  - `preferencesLoad(Data)`.
  - `.recovered` writes the original bytes to `preferences-recovery.json`.
  - `.incompatible` writes nothing.
  - Saving keeps the Swift `JSONEncoder`.
  - The load result carries `secretMigrationCopies` and `fresh`.
- `PreferencesMigrator` becomes `preferencesMigrate`.
- Delete the legacy decode in `AppPreferences.swift:227-283`. Keep the hand-written encode at `:286-298`. Remove the `secretMigrationCopies` field (graft 3).
- Rule methods call G2-G9: normalize, isValidSelection, fallback, dictionary, validatedSaving, reset, provider presets and validation, capability defaults, update channel.
- Export and import go through `cleanupPromptsExport` and `cleanupPromptsImport` (`preferences.rs:116-145`).
- FFI case renames are mapped back to the vendored names: `missingApiKey`→`missingAPIKey`, `sttHttp`→`sttHTTP`, `u16`/`u64`→`Int`.
- Acceptance: `ENTREVOIX_CORE_LOCAL=1 swift test` passes. A new test decodes each `legacy_schema*.json` and compares its value to `.expected.json`. Exporting the `cleanup_prompt_export.json` prompts is byte-equal to the fixture.

**K10. Facade over FFI: coordinators and bridges.** Depends on K6 and K7. Core files: `apple/Sources/EntrevoixKit/Bridges/*.swift` and `Application/{DictationCoordinator,ConnectionTestCoordinator,DictationDependencies}.swift`; delete `SessionArbiter.swift`. In `EntrevoixAppleKit`: the upload encoder (m4a and FLAC from vendored `OpenAITranscriptionService.swift:96-240`) and the Apple Speech, Foundation Models and trimmer conformances.
- Bridges:
  - `MainUiExecutor` always runs `DispatchQueue.main.async { job.run() }`.
  - `RecorderBridge` maps `RecorderError` to `.failed(.recordingCouldNotStart, "Could not start recording.")`.
  - `PreferencesSnapshot` and `MemorySecretStore` are locked and nonisolated.
  - The Logger and TextDelivery bridges.
- Coordinators:
  - A weak presenter box, with `close()` in `deinit` (`coordinator.rs:100,152-154`).
  - The FFI `recordingCancelled` event is dropped, so the cancel sound still plays once.
  - The `package init(dependencies:now:sleep:)` signature is preserved and backed by the Clock and Sleeper ports.
- Error mapping: `AppleProviderError`→`.providerUnavailable` and `CancellationError`→`.cancelled`. Keep `analyzer.cancelAndFinishNow` (vendored `AppleSpeechTranscriptionService.swift:94-99`).
- Acceptance: the moved `DictationCoordinatorTests` pass against the facade. The encoder round-trips 16 kHz mono through `AVAudioFile`, and an unreadable path throws `.sttAudioEncodingFailed`. The executor never runs a job inline.

**K11. v0.2.0 release** (K4-K10) through K3's workflow. Acceptance: the scratch consumer build is green, and the tag's CI ran `fixtures.rs`, `preferences_persistence.rs` and `cloud_sync_journal.rs` green.

**A2. Bump to v0.2.0, preferences and rule call-site fixups.** Depends on K11.
- App files:
  - `CompositionRoot.swift:17-62`: `LegacyMurmureMigration` first; save only when the migrated value differs.
  - `PreferencesStore.swift:38-46,159-176`: init takes `secretMigrationCopies`; drop the manual stamp at `:161`; refresh the snapshot in `update`.
  - The `InvalidJson` fallback at `SettingsFeatureViews.swift:1181` and `WorkflowLibraryView.swift:619`, only if the facade gained a case.
- Acceptance: `swift test --filter 'PersistenceAndLoggingTests|IncompatibleStartupActionTests|PreferencesModelTests|AppStoreTests|CloudSyncLifecycleStoreTests|UpdateStoreTests|SparkleUpdateServiceTests'` passes, including `PreferencesModelTests:275` fed from `legacy_schema8_collision.json`.

**A3. Dictation, connection test and routing flip.** Depends on A2.
- App files:
  - `CompositionRoot.swift:84-125,138`. Dictation services use the retention recorder, the Apple trimmer, `appleSpeech`/`appleCleanup`, the snapshot and secrets, and the encoder. The connection test uses a second `PlatformServices` with the bare recorder (`:107` vs `:118`).
  - `DictationStore.swift:117-131,192-198,236`: `startRecording()` takes no request; delete `makeRequest` and the duplicate log.
  - `ConnectionTestStore.swift:41-60`.
  - `ProviderStore.swift:317-426`: delete `make*Request` and `makeCleanupPlan`.
  - Delete `Adapters/Providers/ProviderRouters.swift`.
  - Test fixtures: `AppStoreTests.swift:1341-1430`, `FrozenStopTests.swift:343-351`, `CloudSyncLifecycleStoreTests.swift:577`, `FoundationContractsTests.swift:30-38`. Each selects an Apple provider with fake Local*Providers and a test Clock.
  - Delete `SessionArbiterTests.swift` and `ConnectionTestCoordinatorTests.swift`.
- Prerequisite: compare `safe_client` (`safe_network_session.rs:106-110`) with Swift `SafeNetworkSession` for LAN `http://` endpoints. Record the result under Open question 3.
- Acceptance: `swift test -Xswiftc -warnings-as-errors` passes, including:
  - `testPushToTalkHandlesRepeatDebounceAndKeyUp`, `testDictationCancellationPlaysFeedbackOnceWhileActive`, `testEscapeCancelsRecordingAndInFlightTranscription` and the indicator, connection (`:736-860`) and retention (`:1228-1301`) tests;
  - FrozenStopTests.
  - `grep -rn 'SessionArbiter\|DictationDependencies(.*transcriber\|makeDictationRequest' Sources` is empty.

**A4. Codex.** ∥ A3 only if the A3 PR does not touch `CompositionRoot.swift:85,94-97,136-137`; otherwise merge A4 right after A3. Depends on K11.
- App files:
  - New `Adapters/Codex/CodexSecretStore.swift`: single slot on `com.d9beuD.Entrevoix`/`codex-oauth` over `CodexKeychainAccess.swift:20-67`.
  - `CodexOAuth.swift:327-510`: the browser on `CodexCallbackRequest`. Delete `:44-325` and the vault at `:165-224`.
  - Delete `CodexCleanupService.swift`.
  - `ProviderStore.swift:131-149,434-478`: `isConnected` / `connect` inside `withTaskCancellationHandler{cancelConnect}` / `disconnect`. `.cancelled` is treated as `CancellationError`.
  - `AppStoreDependencies.swift:14-15,40-41,81-92`.
  - Exactly one `CodexAccount` in `CompositionRoot`, also passed to the dictation coordinator.
  - Tests: `CodexOAuthTests` loopback (`:230,275,309,353`), `KeychainStoreTests:9-29`, `AppStoreTests:146-171,1459-1487`.
- Acceptance:
  - `grep -c 'CodexAccount(' Sources/Entrevoix/App/CompositionRoot.swift` == 1.
  - An item seeded with `codex_credentials.json` gives `isConnected` true, and `disconnect` deletes only `codex-oauth`.
  - A cancel during a pending connect ends in `.disconnected`.

**A5. Sync journal.** ∥ A3 and A4 (disjoint files). Depends on K11.
- App files: `Adapters/Persistence/CloudSyncJournal.swift` (same API, backed by the FFI journal plus a UserDefaults `KeyValueStore`; drop `encoder:` at `:37,44`), `CompositionRoot.swift:72`, `CloudSyncJournalTests.swift:162-216`.
- Acceptance: `swift test --filter 'CloudSyncJournalTests|CleanupLibraryCloudSyncTests|CloudKitCleanupLibraryStoreTests|CloudKitDictationDictionaryStoreTests|DictationDictionaryCloudSyncTests'` passes. A new test loads the Swift-written fixture bytes and reads revisions 3 and `UInt64.max`.

**A6. Delete the legacy networking.** Depends on A3, A4 and K4.
- App files: delete `Adapters/LegacyNetwork/**`, `ProviderRoutingAndCatalogTests`, `NetworkSafetyTests`, `OpenAI*ServiceTests` (keep the `:254-335` encoder tests, which moved to core), `CodexCleanupServiceTests`, `TestSupport.swift:437`. Model discovery goes through the facade's `FFIModelCatalog` (`preferences.rs:180-203`), and `ModelCatalogSpy` stays.
- Acceptance: `grep -rn 'HTTPTransporting\|SafeNetworkSession\|ProviderSpeechRouter\|RemoteModelCatalogClient' Sources Tests` is empty.

**K12. Logic-free audit, a hard gate.** Depends on A6.
- Core files: `apple/Sources/EntrevoixKit/**`. Delete the Swift rule copies such as `CleanupTransformationPolicy` and the request builders.
- What stays:
  - values;
  - the hand-written encode;
  - uid-only `==` and `hash` for `AudioInputDeviceReference` (vendored `AudioInputSelection.swift:18-24`);
  - `LogSafeError`, `UserFacingErrorProviding` and the system ports (`SystemPresentationPorts.swift:20-50`, `ApplicationUpdating.swift:4`);
  - `AudioCaptureTrimmingResourceState`;
  - the bridges.
- New `apple/Tests/EntrevoixKitTests/FixtureContractTests.swift`.
- Acceptance:
  - For every `preferences_*`, `upload_format_*`, `provider_catalog_entries`, `cleanup_*`, `keychain_secrets` and `codex_credentials*` fixture, facade decode then encode is value-equal to `preferencesEncode(fixture)` or to the fixture.
  - A grep script over `apple/Sources/EntrevoixKit` finds no deleted rule symbol.
  - Release v0.3.0.

**A7. Finalize the app gates.** Depends on K12 (pin v0.3.0).
- App files: `Scripts/verify-app-bundle.sh:59-70`, `coverage-report.py` (`APPLICATION_PATTERN` covers `Adapters/Codex/CodexSecretStore.swift`, `CloudSyncJournal.swift` and the new adapters), `AGENTS.md:85,91,148-157`, `README.md:195`.
- `verify-app-bundle.sh` fails if `otool -L` shows `libentrevoix_ffi` and requires a `uniffi_entrevoix_ffi_` symbol.
- Acceptance: `swift build -Xswiftc -warnings-as-errors && swift test && ./Scripts/check-architecture.sh && python3 Scripts/test-coverage.py --gate-sequence && ./Scripts/check-coverage.sh && ENTREVOIX_ALLOW_ADHOC_SIGNING=1 ENTREVOIX_SKIP_OPEN=1 ./Scripts/run-app.sh && ./Scripts/verify-app-bundle.sh "$(swift build --show-bin-path)/Entrevoix.app"` passes. `grep -rn 'entrevoix-shared\|Vendor/' Package.swift Scripts .github` is empty.

**A8. Release dry run.** Run `release.yml` with `draft=true` on `0.5.0-dev.1`. Acceptance: notarization passes and the DMG and appcast are produced. The manual checks are listed below.

Parallel lanes:
- K1 ∥ K2 ∥ K4.
- K5 ∥ K6 ∥ K7 ∥ K8.
- K9 can start once K5 is done, while K6 and K7 are still running.
- A4 ∥ A5, and A3 ∥ A5.

## Build, CI and release changes

- **Core:**
  - `ci.yml` gains the `apple-bindings` freshness job, `swift test` for EntrevoixKit and EntrevoixAppleKit, and cargo-llvm-cov at 85 (core, protocol) and 80 (net, audio).
  - New `release.yml` (K3).
  - `Package.swift` gains the products EntrevoixKit and EntrevoixAppleKit, plus `linkerSettings` Security and CoreFoundation.
- **App:**
  - URL plus `exact:` pin tracked in `Package.resolved` (AGENTS.md:148-152). No sibling path, no `Vendor/`.
  - The coverage gate becomes one package with an 80% application bucket. The 85% Swift core gate moves to core CI.
  - `check-architecture.sh` bans the old module imports and `Vendor/`.
  - The bundle check confirms static linking.
  - The ci.yml and release.yml stages are textually unchanged (`test-coverage.py:427-434` stays green), because the SwiftPM cache key picks up `Package.resolved`.
- Every FFI fix needs a core patch release and a pin bump. Bindings that drift from the binary fail at the first FFI call; the K1 freshness job prevents that.

## Compatibility checks

Before A1, capture real blobs into `Tests/EntrevoixTests/Fixtures/real/` (secrets redacted, never committed with live tokens):
- `defaults export com.d9beuD.Entrevoix -`, which contains `entrevoix.preferences` and `entrevoix.cloud-sync-journal.v1`;
- a recovery file, if one exists;
- one CloudKit prompt and workflow item payload, and a legacy `library-v1` payload.

| Blob | Test | Expected |
|---|---|---|
| `entrevoix.preferences` (current schema) | load through the app adapter, no mutation | **zero writes**; UserDefaults bytes `==` the original (`testCompatiblePreferencesPreserveBytes`, `PersistenceAndLoggingTests.swift:8-39`) |
| same, after one edit and save | facade Swift encode | decodes with the **vendored** build (Sparkle rollback); `activeCleanupSelection:null` is present; nil selected IDs are absent |
| `legacy_schema*.json` and the real legacy blob | load then migrate | value-equal to `.expected.json`; `secretMigrationCopies` non-empty for `schema8_collision` |
| non-UTF-8 and corrupt bytes | load | `preferences-recovery.json` is byte-equal to the input |
| future schema | load | nothing is written (`UserDefaultsPreferencesStore.swift:38-42`) |
| Keychain `api-keys` | `SecretStore.read` with uppercase ids | every key returned; the item's bytes are unchanged after read |
| Keychain `codex-oauth` (Swift-written) | `CodexAccount.isConnected` | true; a refresh rewrites the same item in place, value-compatible, and is readable by the vendored decoder |
| Journal blob | FFI journal load | revisions match; a Rust-written payload decodes under the vendored Swift `Payload` |
| CloudKit item payloads | facade encode vs vendored encode of the same value | `JSONSerialization` value-equal. CloudKit diff-saves compare values, never bytes (`CleanupLibraryCloudSync.swift:175,178`) |
| Dictionary record names | SHA-256 of the UTF-8 term | byte-identical (`DictationDictionaryCloudSync.swift:213-215`) |
| Prompt export | `cleanupPromptsExport` | byte-equal to `cleanup_prompt_export.json` |

Byte identity is only possible where the encoder is deterministic: the no-rewrite path, the export with `sortedKeys`, and the record names. Everything else is checked for value equality, because Swift `JSONEncoder` key order varies (fixtures README).

## Needs your manual validation

1. D0, the FLAC choice.
2. `./Scripts/run-app.sh` on your real profile after A3 and A4:
   - providers and API keys present;
   - Codex shows "Connected" without logging in again;
   - push-to-talk dictation with OpenAI, with Apple Speech, and with Codex cleanup;
   - the same log lines as before ("Recording started", "Sending X kB", "Received N chars", "Inserted…");
   - Escape and cancel play one sound;
   - the listening indicator shows workflow steps.
3. Retention on: dictation is archived in `~/Library/Application Support/Entrevoix/Recordings`, and the connection test archives nothing.
4. Settings: model discovery ("Load models"), the connection test against OpenAI, and a LAN `http://` OpenAI-compatible endpoint, if you use one.
5. Cleanup library sync with a second device: macOS, and iOS while it is still on the vendored core.
6. A8: the notarized DMG on your Mac. Then downgrade to the previous release and confirm that preferences, the journal and the Codex login still read.
7. Core repo settings: whether release commits may push to main, or only tags. This decides the K3 flow.

## Open questions

1. FLAC option A or B (D0)?
2. Hotkey semantics: keep them in Swift (`AGENTS.md:104`, matching today's behaviour), or use the Rust `key_down/key_up/escape` so that Windows and Android share the same debounce? This plan keeps Swift and leaves the FFI path unused on macOS.
3. Rust `safe_client` allows cleartext only to local hosts (`safe_network_session.rs:106-110`). Is that stricter than Swift for LAN `http://`? If so, should it be relaxed to match Swift?
4. Watchdog event order changes: the FFI stops before emitting `recordingTimedOut` (`coordinator.rs:286-298`). Accept it?
5. Can an older iOS build (vendored core) still decode a Rust-written journal? The journal is macOS-only today (`apple-migration-map.md:40`), so this is probably moot. Confirm.
6. Is EntrevoixKit's retained Swift surface (values, ports, coordinator shells) an acceptable "end state without entrevoix-shared"? The alternative is DIRECT (generated Records), which costs a roughly 40-file type flip. K12 is where to decide.
7. Should iOS slices and `.iOS` platforms be added to core in phase 2 (cheap now), or in phase 3?

---
I didn't open any files myself. Every file:line citation comes from the inventory and judges you passed in, and only the 84-vs-85 import count had been corrected by a judge. Main risks: A1 must land as one commit. A3 cannot be split, and it relies on the K10 bridges being right about threading and the presenter-cycle teardown (`close()` in `deinit`).