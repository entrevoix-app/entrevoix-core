public import EntrevoixFFI
import Foundation

/// The native services behind a dictation or connection-test coordinator. The core builds
/// each request from `preferences` and `secrets` when a session starts.
@MainActor
public struct DictationDependencies {
    public let audioRecorder: any AudioRecording
    public let audioCaptureTrimmer: any AudioCaptureTrimming
    public let microphonePermission: any MicrophonePermissionRequesting
    public let textDelivery: any TextDelivering
    public let logger: any LogWriting
    public let preferences: PreferencesSnapshot
    public let secrets: MemorySecretStore
    /// Needed only for the m4a upload format.
    public let uploadEncoder: (any AudioUploadEncoder)?
    /// Apple Speech; without it the Apple STT provider reports itself unavailable.
    public let localSpeech: (any LocalSpeechProvider)?
    /// Foundation Models; without it Apple cleanup reports itself unavailable.
    public let localCleanup: (any LocalCleanupProvider)?
    /// Enables Codex cleanup; without it Codex reports "not connected".
    public let codex: CodexAccount?

    public init(
        audioRecorder: any AudioRecording,
        audioCaptureTrimmer: any AudioCaptureTrimming = PassthroughAudioCaptureTrimmer(),
        microphonePermission: any MicrophonePermissionRequesting,
        textDelivery: any TextDelivering,
        logger: any LogWriting,
        preferences: PreferencesSnapshot,
        secrets: MemorySecretStore,
        uploadEncoder: (any AudioUploadEncoder)? = nil,
        localSpeech: (any LocalSpeechProvider)? = nil,
        localCleanup: (any LocalCleanupProvider)? = nil,
        codex: CodexAccount? = nil
    ) {
        self.audioRecorder = audioRecorder
        self.audioCaptureTrimmer = audioCaptureTrimmer
        self.microphonePermission = microphonePermission
        self.textDelivery = textDelivery
        self.logger = logger
        self.preferences = preferences
        self.secrets = secrets
        self.uploadEncoder = uploadEncoder
        self.localSpeech = localSpeech
        self.localCleanup = localCleanup
        self.codex = codex
    }

    /// `now` and `sleep` replace the core's clock and timers; `nil` keeps the system ones.
    func platformServices(
        now: (() -> Date)?,
        sleep: ((Duration) async throws -> Void)?
    ) -> PlatformServices {
        PlatformServices(
            uiExecutor: MainUiExecutor(),
            recorder: RecorderBridge(audioRecorder),
            microphonePermission: MicrophonePermissionBridge(microphonePermission),
            logger: LoggerBridge(logger),
            preferences: preferences,
            secrets: secrets,
            uploadEncoder: uploadEncoder,
            localSpeech: localSpeech,
            localCleanup: localCleanup,
            audioCaptureTrimmer: AudioCaptureTrimmerBridge(audioCaptureTrimmer),
            clock: now.map(ClockBridge.init),
            sleeper: sleep.map(SleeperBridge.init)
        )
    }
}
