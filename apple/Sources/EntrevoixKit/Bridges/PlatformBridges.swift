public import EntrevoixFFI
import Foundation
import Synchronization

/// Runs coordinator jobs on the main queue. Never inline: the core may dispatch while it
/// holds its own state, and an inline run would re-enter it.
public final class MainUiExecutor: EntrevoixFFI.UiExecutor {
    public init() {}

    public func dispatch(job: UiJob) {
        DispatchQueue.main.async { job.run() }
    }
}

/// The current preferences as the JSON the core reads. Locked because the core reads it from
/// the main thread and from its runtime threads; encoded on `update`, never on read.
public final class PreferencesSnapshot: PreferencesSource {
    private let json: Mutex<String>

    public init(_ preferences: AppPreferences) {
        json = Mutex(Self.encode(preferences))
    }

    public func update(_ preferences: AppPreferences) {
        let encoded = Self.encode(preferences)
        json.withLock { $0 = encoded }
    }

    public func preferencesJson() -> String {
        json.withLock { $0 }
    }

    /// The core falls back to defaults, and logs it, when this does not decode.
    private static func encode(_ preferences: AppPreferences) -> String {
        guard let data = try? JSONEncoder().encode(preferences) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }
}

/// Provider API keys held in memory for the core, which reads them off the main thread.
public final class MemorySecretStore: SecretStoring, EntrevoixFFI.SecretStore {
    private let secrets: Mutex<[UUID: String]>

    public init(_ secrets: [UUID: String] = [:]) {
        self.secrets = Mutex(secrets)
    }

    public func read(profileIDs: [UUID]) throws -> [UUID: String] {
        secrets.withLock { secrets in secrets.filter { profileIDs.contains($0.key) } }
    }

    public func save(_ secrets: [UUID: String]) throws {
        self.secrets.withLock { $0 = secrets }
    }

    public func read(ids: [String]) throws -> [String: String] {
        let profileIDs = ids.compactMap(UUID.init(uuidString:))
        let found = try read(profileIDs: profileIDs)
        return Dictionary(uniqueKeysWithValues: found.map { ($0.key.uuidString, $0.value) })
    }

    public func save(secrets: [String: String]) throws {
        try save(Dictionary(uniqueKeysWithValues: secrets.compactMap { key, value in
            UUID(uuidString: key).map { ($0, value) }
        }))
    }
}

/// Runs `body` on the main actor: inline when already there, else queued.
func onMain(_ body: @escaping @MainActor () -> Void) {
    if Thread.isMainThread {
        MainActor.assumeIsolated(body)
    } else {
        DispatchQueue.main.async(execute: body)
    }
}

/// The core calls the recorder only from UI jobs, on the main thread.
final class RecorderBridge: EntrevoixFFI.AudioRecorder, @unchecked Sendable {
    private let recorder: any AudioRecording

    init(_ recorder: any AudioRecording) {
        self.recorder = recorder
    }

    func start(input: EntrevoixFFI.AudioInput) throws -> EntrevoixFFI.AudioInputStartResult {
        let input = AudioInputSelection(bridging: input)
        let result: Result<AudioInputStartResult, any Error> = MainActor.assumeIsolated {
            Result { try recorder.start(input: input) }
        }
        do {
            return try result.get().bridged
        } catch {
            throw EntrevoixFFI.EntrevoixError.Failed(
                message: .recordingCouldNotStart,
                logMessage: safeLogMessage(for: error)
            )
        }
    }

    func stop() -> String? {
        MainActor.assumeIsolated { recorder.stop()?.path }
    }

    func cancel() {
        onMain { self.recorder.cancel() }
    }

    func deleteLastCapture() {
        onMain { self.recorder.deleteLastCapture() }
    }

    func captureSize(path: String) -> UInt64 {
        MainActor.assumeIsolated { UInt64(max(0, recorder.captureSize(at: URL(fileURLWithPath: path)))) }
    }

    func deleteCapture(path: String) {
        onMain { self.recorder.deleteCapture(at: URL(fileURLWithPath: path)) }
    }
}

@MainActor
final class MicrophonePermissionBridge: EntrevoixFFI.MicrophonePermission {
    private let permission: any MicrophonePermissionRequesting

    init(_ permission: any MicrophonePermissionRequesting) {
        self.permission = permission
    }

    func requestMicrophonePermission() async -> Bool {
        await permission.requestMicrophonePermission()
    }
}

final class LoggerBridge: EntrevoixFFI.Logger, @unchecked Sendable {
    private let logger: any LogWriting

    init(_ logger: any LogWriting) {
        self.logger = logger
    }

    func log(message: String) {
        onMain { self.logger.log(message) }
    }
}

/// The core delivers text only from UI jobs, on the main thread.
final class TextDeliveryBridge: EntrevoixFFI.TextDelivery, @unchecked Sendable {
    private let delivery: any TextDelivering

    init(_ delivery: any TextDelivering) {
        self.delivery = delivery
    }

    func copy(text: String) {
        onMain { self.delivery.copy(text) }
    }

    func copyAndPaste(text: String) {
        onMain { self.delivery.copyAndPaste(text) }
    }

    func deliver(text: String, mode: EntrevoixFFI.OutputMode) -> EntrevoixFFI.TextDeliveryResult {
        let mode = OutputMode(bridging: mode)
        return MainActor.assumeIsolated { delivery.deliver(text, mode: mode).bridged }
    }
}

final class AudioCaptureTrimmerBridge: EntrevoixFFI.AudioCaptureTrimmer {
    private let trimmer: any AudioCaptureTrimming

    init(_ trimmer: any AudioCaptureTrimming) {
        self.trimmer = trimmer
    }

    func processCapture(
        audioPath: String,
        language: String?,
        removeEdgeSilence: Bool,
        reduceInternalPauses: Bool
    ) async -> EntrevoixFFI.AudioCaptureTrimResult {
        await trimmer.processCapture(
            in: URL(fileURLWithPath: audioPath),
            language: language,
            removeEdgeSilence: removeEdgeSilence,
            reduceInternalPauses: reduceInternalPauses
        ).bridged
    }
}

/// Milliseconds since the first reading of `now`, rounded so that a 0.25 s step stays 250 ms.
final class ClockBridge: EntrevoixFFI.Clock, @unchecked Sendable {
    private let now: () -> Date
    private let origin: Date

    init(_ now: @escaping () -> Date) {
        self.now = now
        origin = now()
    }

    func nowMillis() -> UInt64 {
        UInt64(max(0, (now().timeIntervalSince(origin) * 1000).rounded()))
    }
}

/// The core cancels a sleep by dropping it, which cancels this task: return without waiting.
final class SleeperBridge: EntrevoixFFI.Sleeper, @unchecked Sendable {
    private let sleep: (Duration) async throws -> Void

    init(_ sleep: @escaping (Duration) async throws -> Void) {
        self.sleep = sleep
    }

    func sleep(millis: UInt64) async {
        try? await sleep(.milliseconds(Int64(clamping: millis)))
    }
}
