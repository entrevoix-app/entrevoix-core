import EntrevoixFFI
import Foundation
import Testing
import EntrevoixAppleKit
import EntrevoixKit

@Test
func sharedAdaptersExposeConsumerConstructors() {
    let appleTranscriber: any LocalSpeechProvider = AppleSpeechLocalProvider(
        service: AppleSpeechTranscriptionService(resources: AppleSpeechResourceManager())
    )
    let appleCleaner: any LocalCleanupProvider = AppleFoundationLocalProvider()
    let trimmer: any AudioCaptureTrimming = AppleSpeechAudioCaptureTrimmer()
    let trimmingResources: any AudioCaptureTrimmingResourceManaging = AppleSpeechAudioCaptureTrimmingResourceManager()
    let preferences: any PreferencesStoring = UserDefaultsPreferencesStore(
        defaults: UserDefaults(suiteName: "EntrevoixAdapterAPITests")!,
        recoveryURL: FileManager.default.temporaryDirectory
            .appendingPathComponent("preferences-recovery.json")
    )
    let keychain: any SecretStoring = KeychainStore(service: "com.d9beuD.Entrevoix.tests")
    let exportReader: any CleanupPromptExportReading = JSONCleanupPromptExportReader()

    withExtendedLifetime((
        appleTranscriber,
        appleCleaner,
        trimmer,
        trimmingResources,
        preferences,
        keychain,
        exportReader
    )) {}
}
