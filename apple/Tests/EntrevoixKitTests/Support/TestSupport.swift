import Foundation
import XCTest
@testable import EntrevoixKit

enum StubError: LocalizedError, LogSafeError, Sendable {
    case failure

    var errorDescription: String? { "Visible failure" }
    var logMessage: String { "Safe failure" }
}

@MainActor
final class RecorderSpy: AudioRecording {
    var startError: (any Error)?
    var startResult: AudioInputStartResult = .requestedInput
    var stopURL: URL?
    var recordingURL: URL?
    private(set) var startCount = 0
    private(set) var stopCount = 0
    private(set) var cancelCount = 0
    private(set) var deleteCount = 0
    private(set) var startedInputs: [AudioInputSelection] = []

    @discardableResult
    func start(input: AudioInputSelection) throws -> AudioInputStartResult {
        startCount += 1
        startedInputs.append(input)
        if let startError { throw startError }
        return startResult
    }

    func stop() -> URL? {
        stopCount += 1
        recordingURL = nil
        return stopURL
    }

    func cancel() {
        cancelCount += 1
        if let recordingURL { try? FileManager.default.removeItem(at: recordingURL) }
        recordingURL = nil
    }
    func deleteLastCapture() {
        deleteCount += 1
        stopURL = nil
    }
    func captureSize(at url: URL) -> Int { 0 }
    func deleteCapture(at url: URL) {
        deleteCount += 1
        try? FileManager.default.removeItem(at: url)
        if stopURL == url { stopURL = nil }
    }
}

@MainActor
final class PendingPermissionRecorder: AudioRecording {
    private(set) var startCount = 0
    private(set) var cancelCount = 0

    @discardableResult
    func start(input: AudioInputSelection) throws -> AudioInputStartResult {
        startCount += 1
        return .requestedInput
    }
    func stop() -> URL? { nil }
    func cancel() { cancelCount += 1 }
    func deleteLastCapture() {}
    func captureSize(at url: URL) -> Int { 0 }
    func deleteCapture(at url: URL) {}
}

actor AudioCaptureTrimmerSpy: AudioCaptureTrimming {
    struct Call: Sendable {
        let audioURL: URL
        let language: String?
        let removeEdgeSilence: Bool
        let reduceInternalPauses: Bool
    }

    private(set) var calls: [Call] = []
    var result: AudioCaptureTrimResult

    init(result: AudioCaptureTrimResult) {
        self.result = result
    }

    func processCapture(
        in audioURL: URL,
        language: String?,
        removeEdgeSilence: Bool,
        reduceInternalPauses: Bool
    ) async -> AudioCaptureTrimResult {
        calls.append(Call(
            audioURL: audioURL,
            language: language,
            removeEdgeSilence: removeEdgeSilence,
            reduceInternalPauses: reduceInternalPauses
        ))
        return result
    }
}

@MainActor
final class PermissionSpy: MicrophonePermissionRequesting {
    var permission = true

    func requestMicrophonePermission() async -> Bool {
        return permission
    }
}

@MainActor
final class PendingPermissionProvider: MicrophonePermissionRequesting {
    private var continuation: CheckedContinuation<Bool, Never>?
    var isPending: Bool { continuation != nil }

    func requestMicrophonePermission() async -> Bool {
        await withCheckedContinuation { continuation = $0 }
    }

    func resolvePermission(_ granted: Bool) {
        continuation?.resume(returning: granted)
        continuation = nil
    }
}

struct TestLogEntry: Equatable, Sendable {
    let message: String
}

@MainActor
final class TestLogStore: LogWriting {
    private(set) var entries: [TestLogEntry] = []

    func log(_ message: String) {
        entries.append(TestLogEntry(message: message))
    }
}

actor ControlledCaptureTrimmer: AudioCaptureTrimming {
    private var continuation: CheckedContinuation<AudioCaptureTrimResult, Never>?
    private(set) var calls: [AudioCaptureTrimmerSpy.Call] = []

    func processCapture(in audioURL: URL, language: String?, removeEdgeSilence: Bool, reduceInternalPauses: Bool) async -> AudioCaptureTrimResult {
        calls.append(.init(audioURL: audioURL, language: language, removeEdgeSilence: removeEdgeSilence, reduceInternalPauses: reduceInternalPauses))
        return await withCheckedContinuation { continuation = $0 }
    }

    func resolve(_ result: AudioCaptureTrimResult) {
        continuation?.resume(returning: result)
        continuation = nil
    }
}

@MainActor
final class DeliverySpy: TextDelivering {
    var result: TextDeliveryResult = .copied
    private(set) var copiedTexts: [String] = []
    private(set) var pastedTexts: [String] = []
    private(set) var deliveries: [(String, OutputMode)] = []

    func copy(_ text: String) { copiedTexts.append(text) }
    func copyAndPaste(_ text: String) { pastedTexts.append(text) }

    func deliver(_ text: String, mode: OutputMode) -> TextDeliveryResult {
        deliveries.append((text, mode))
        return result
    }
}

@MainActor
final class MutableDate {
    var value = Date(timeIntervalSince1970: 1_000)
    func advance(by interval: TimeInterval) { value.addTimeInterval(interval) }
}

actor SuspendedTestClock {
    private var pending: [UUID: CheckedContinuation<Void, any Error>] = [:]
    private var deadlines: [UUID: Duration] = [:]
    private var elapsed: Duration = .zero
    var pendingCount: Int { pending.count }

    func sleep(for duration: Duration = .seconds(600)) async throws {
        let id = UUID()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, any Error>) in
                if Task.isCancelled { continuation.resume(throwing: CancellationError()) }
                else {
                    pending[id] = continuation
                    deadlines[id] = elapsed + duration
                }
            }
        } onCancel: {
            Task { await self.cancel(id) }
        }
    }

    private func cancel(_ id: UUID) {
        deadlines.removeValue(forKey: id)
        pending.removeValue(forKey: id)?.resume(throwing: CancellationError())
    }

    func advance(by duration: Duration) {
        elapsed += duration
        let ready = deadlines.filter { $0.value <= elapsed }.map(\.key)
        for id in ready {
            deadlines.removeValue(forKey: id)
            pending.removeValue(forKey: id)?.resume()
        }
    }
}

@MainActor
func waitUntil(
    _ description: String,
    iterations: Int = 1_000,
    condition: @escaping @MainActor () async -> Bool
) async {
    // The core runs providers on its own threads, so wait by time rather than by yields.
    let deadline = Date().addingTimeInterval(TimeInterval(iterations) / 100)
    while Date() < deadline {
        if await condition() { return }
        await Task.yield()
        try? await Task.sleep(for: .milliseconds(1))
    }
    XCTFail("Timed out waiting for \(description)")
}

func temporaryAudioFile(contents: Data = Data("audio".utf8)) throws -> URL {
    let url = FileManager.default.temporaryDirectory
        .appendingPathComponent("entrevoix-tests-\(UUID().uuidString)")
        .appendingPathExtension("wav")
    try contents.write(to: url)
    return url
}

/// Stored or legacy preferences bytes, decoded by the core as `UserDefaultsPreferencesStore` does.
func loadedPreferences(_ data: Data) throws -> AppPreferences {
    guard case .loaded(let preferences) = StoredPreferences(decoding: data).result else {
        throw StubError.failure
    }
    return preferences
}
