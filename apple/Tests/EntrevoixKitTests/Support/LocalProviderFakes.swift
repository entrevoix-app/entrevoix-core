import EntrevoixFFI
import Foundation
@testable import EntrevoixKit

// Fakes for the core's local provider ports. The coordinator tests select the Apple providers,
// so the core routes transcription and cleanup here. Only this file imports EntrevoixFFI: its
// value names collide with EntrevoixKit's. Test files name the ports through these aliases.

typealias LocalSpeechFake = any LocalSpeechProvider
typealias LocalCleanupFake = any LocalCleanupProvider

actor TranscriberSpy: LocalSpeechProvider {
    struct Call: Sendable {
        let audioURL: URL
        let language: String?
        let dictionaryTerms: [String]
    }

    private let result: Result<String, StubError>
    private(set) var calls: [Call] = []

    init(result: Result<String, StubError> = .success("raw transcript")) {
        self.result = result
    }

    func preflight(localeIdentifier: String?) async throws {}

    func transcribe(audioPath: String, localeIdentifier: String?, dictionaryTerms: [String]) async throws -> String {
        calls.append(Call(audioURL: URL(fileURLWithPath: audioPath), language: localeIdentifier, dictionaryTerms: dictionaryTerms))
        do { return try result.get() } catch { throw error.bridgedFFIError }
    }
}

actor ControlledTranscriber: LocalSpeechProvider {
    private var continuation: CheckedContinuation<String, any Error>?
    private(set) var calls: [TranscriberSpy.Call] = []
    var callCount: Int { calls.count }

    func preflight(localeIdentifier: String?) async throws {}

    func transcribe(audioPath: String, localeIdentifier: String?, dictionaryTerms: [String]) async throws -> String {
        calls.append(.init(audioURL: URL(fileURLWithPath: audioPath), language: localeIdentifier, dictionaryTerms: dictionaryTerms))
        return try await withCheckedThrowingContinuation { continuation = $0 }
    }

    func succeed(with text: String) {
        continuation?.resume(returning: text)
        continuation = nil
    }

    func fail(with error: any Error = StubError.failure) {
        continuation?.resume(throwing: error.bridgedFFIError)
        continuation = nil
    }
}

/// One cleanup request, read back from the input the core builds with
/// `CleanupTransformationPolicy`.
struct CleanupCall: Sendable {
    let text: String
    let prompt: String

    init(input: String) {
        func tagged(_ tag: String) -> String {
            input.components(separatedBy: "<\(tag)>\n").last?.components(separatedBy: "\n</\(tag)>").first ?? ""
        }
        text = tagged("transcription")
        prompt = tagged("instructions")
    }
}

actor CleanerSpy: LocalCleanupProvider {
    private var results: [Result<String, StubError>]
    private(set) var calls: [CleanupCall] = []

    init(result: Result<String, StubError> = .success("clean transcript")) {
        results = [result]
    }

    /// Answers each request with the next result; fails once they run out.
    init(results: [Result<String, StubError>]) {
        self.results = results
    }

    func preflight(localeIdentifier: String?) async throws {}

    func respond(instructions: String, input: String) async throws -> String {
        calls.append(CleanupCall(input: input))
        let result = results.count > 1 ? results.removeFirst() : results.first ?? .failure(.failure)
        do { return try result.get() } catch { throw error.bridgedFFIError }
    }
}

actor ControlledCleaner: LocalCleanupProvider {
    private var continuation: CheckedContinuation<String, Never>?
    private(set) var callCount = 0

    func preflight(localeIdentifier: String?) async throws {}

    func respond(instructions: String, input: String) async throws -> String {
        callCount += 1
        return await withCheckedContinuation { continuation = $0 }
    }

    func succeed(with text: String) {
        continuation?.resume(returning: text)
        continuation = nil
    }
}

/// Preferences that select Apple Speech and, with `cleanup`, Apple cleanup.
func applePreferences(
    cleanup: CleanupTransformationSelection? = nil,
    prompts: [CleanupPrompt] = [CleanupPrompt(name: "Clean", systemImageName: "wand.and.stars", instructions: "clean it")],
    workflows: [CleanupWorkflow] = [],
    failurePolicy: CleanupFailurePolicy = .useRawTranscript,
    language: TranscriptionLanguage = .french,
    outputMode: EntrevoixKit.OutputMode = .clipboard,
    audioInput: AudioInputSelection = .systemDefault,
    trimLeadingAndTrailingSilence: Bool = true,
    reduceLongInternalPauses: Bool = false
) -> AppPreferences {
    AppPreferences(
        providerCatalog: [.apple],
        selectedSTTProviderID: .apple,
        selectedTTTProviderID: cleanup == nil ? nil : .apple,
        sttLanguage: language,
        audioInputSelection: audioInput,
        trimLeadingAndTrailingSilence: trimLeadingAndTrailingSilence,
        reduceLongInternalPauses: reduceLongInternalPauses,
        cleanupEnabled: cleanup != nil,
        cleanupPrompts: prompts,
        cleanupWorkflows: workflows,
        activeCleanupSelection: cleanup,
        cleanupFailurePolicy: failurePolicy,
        outputMode: outputMode
    )
}

@MainActor
func dictationDependencies(
    recorder: any AudioRecording = RecorderSpy(),
    transcriber: any LocalSpeechProvider = TranscriberSpy(),
    cleaner: any LocalCleanupProvider = CleanerSpy(),
    trimmer: any AudioCaptureTrimming = PassthroughAudioCaptureTrimmer(),
    delivery: any TextDelivering = DeliverySpy(),
    permission: any MicrophonePermissionRequesting = PermissionSpy(),
    logs: any LogWriting = TestLogStore(),
    preferences: PreferencesSnapshot = PreferencesSnapshot(applePreferences()),
    secrets: MemorySecretStore = MemorySecretStore()
) -> DictationDependencies {
    DictationDependencies(
        audioRecorder: recorder,
        audioCaptureTrimmer: trimmer,
        microphonePermission: permission,
        textDelivery: delivery,
        logger: logs,
        preferences: preferences,
        secrets: secrets,
        localSpeech: transcriber,
        localCleanup: cleaner
    )
}
