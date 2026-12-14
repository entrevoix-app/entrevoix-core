# Apple apps → Rust core: migration map (phases 2 and 3)

Snapshot of how the macOS app (`entrevoix-macos/Sources/Entrevoix`) and the iOS app (`entrevoix-ios`) use the Swift core today (`entrevoix-macos/Vendor/entrevoix-shared`). Counts come from grep; re-run per type when porting.

## Where the core is composed

- macOS: `App/CompositionRoot.swift:64-157`.
- iOS: `Entrevoix/DictationBridge.swift:30-40`, `Entrevoix/PreferencesModel.swift:23-31`.
- Volume: macOS ~500 core-symbol occurrences in 43 files (heaviest: `ProviderStore.swift`, `AppStoreDependencies.swift`, `AppStore.swift`, `PromptLibraryStore.swift`, `CompositionRoot.swift`); iOS ~160 in 8 files (`PreferencesModel.swift`, `CleanupLibraryCloudSync.swift`, `CodexOAuth.swift`, `DictationBridge.swift`).

## Ports implemented by the apps (future UniFFI foreign traits)

| Port | macOS | iOS |
|---|---|---|
| AudioRecording | `Adapters/Audio/AudioRecorder.swift:43`, `DictationAudioRetentionRecorder.swift:5` | `DictationBridge.swift:288` (KeyboardAudioRecorder) |
| AudioInputDeviceDiscovering | `Adapters/Audio/CoreAudioInputDeviceCatalog.swift:8` | — |
| CodexAuthenticating | `Adapters/Codex/CodexOAuth.swift:147` | `CodexOAuth.swift:154` (ASWebAuthenticationSession) |
| CodexCredentialsStoring / AccessTokenProviding | `CodexOAuth.swift:165` (actor vault) | `CodexOAuth.swift:215` |
| TextCleaning | `Adapters/Codex/CodexCleanupService.swift:5`, `Adapters/Providers/ProviderRouters.swift:28` | `DictationBridge.swift:449` |
| SpeechTranscribing | `ProviderRouters.swift:5` | `DictationBridge.swift:410` |
| TextDelivering | `Adapters/Delivery/TextDelivery.swift:5` | `DictationBridge.swift:395` |
| HotkeyHandling | `Adapters/Hotkeys/HotkeyService.swift:53` | — |
| LogWriting | `Presentation/Features/Logs/AppLogStore.swift:7` | `DictationBridge.swift:402` |
| Microphone permission / PermissionProviding | `Adapters/System/PermissionService.swift:49` | `DictationBridge.swift:373` |
| LaunchAtLoginControlling | `Adapters/System/LaunchAtLoginService.swift:5` | — |
| FeedbackPlaying | `Adapters/System/SoundFeedback.swift:12` | — |
| ApplicationUpdating | `Adapters/System/SparkleUpdateService.swift:5` | — |
| PreferencesStoring, SecretStoring | shared `UserDefaultsPreferencesStore`, `KeychainStore` | same |
| AudioCaptureTrimming | shared `AppleSpeechAudioCaptureTrimmer` (replaced by `entrevoix-audio`) | same |

Stays native, outside the core: CloudKit stores (`CleanupLibraryCloudStoring`, `DictationDictionaryCloudStoring`), audio level metering (`AudioLevelProviding`).

## Duplicated logic the Rust core replaces

| Area | macOS | iOS |
|---|---|---|
| Codex OAuth client, PKCE, JWT claims | `Adapters/Codex/CodexOAuth.swift:10-262` | `CodexOAuth.swift:54-340` |
| Codex loopback callback server | `CodexOAuth.swift:263-511` | `CodexOAuth.swift:345-441` |
| Codex cleanup request | `Adapters/Codex/CodexCleanupService.swift` | — |
| CloudSyncJournal | `Adapters/Persistence/CloudSyncJournal.swift` | — (direct CloudKit) |
| WAV writing | `AudioRecorder.swift:815-1082` (16 kHz Int16 mono) | `DictationBridge.swift:288-362` (own format) |
| Preferences migration | `CompositionRoot.swift:42-51`, `LegacyMurmureMigration.swift` | `PreferencesModel.swift:40-46, 565-570` |

## Hard parts across the FFI

- **Main-actor ports and coordinators.** Most ports and both coordinators are `@MainActor`; Rust callbacks must hop to the main actor. Several ports are `AnyObject`-bound.
- **Closure callbacks.** `DictationCoordinator` (`onRecordingStarted/Stopped/TimedOut/onEvent/onSnapshot`), `ConnectionTestCoordinator`, hotkey `onKeyDown/onKeyUp/onEscape`, `onInputDevicesChanged` become callback interfaces.
- **Snapshot observation.** `DictationStore`, `ConnectionTestStore`, `AudioInputStore` mirror core snapshots into `@Observable` state; this is the main glue to rewrite. No AsyncStream or Combine publishers of core state.
- **SwiftUI key-path bindings on `AppPreferences`** (iOS `PreferencesModel.swift:74`, macOS `SettingsFeatureViews.swift:42-61`): generated records need `var` fields, or a Swift wrapper type.
- **Persisted formats** (preferences JSON, cleanup library and export, sync journal payload, Codex credentials in Keychain, legacy Murmure keys) must stay byte-compatible; golden fixtures live in `crates/entrevoix-core/tests/fixtures`.
- **Errors.** Core errors cross as enums; localized messages stay in the app bundles.
