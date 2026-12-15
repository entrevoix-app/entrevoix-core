public import EntrevoixFFI
import Foundation

/// The dictation session, run by the Rust core. Each session reads its request, audio input
/// and trimming options from `DictationDependencies.preferences` when it starts.
@MainActor
public final class DictationCoordinator {
    public var state: DictationState { snapshot.state }
    public var lastAudioURL: URL? { snapshot.lastAudioURL }
    public var lastTranscript: String? { snapshot.lastTranscript }

    public var onRecordingTimeout: (() -> Void)?
    public var onRecordingStarted: (() -> Void)?
    public var onRecordingStopped: (() -> Void)?
    public var onTextCleanupStarted: (() -> Void)?
    public var onProcessingFinished: (() -> Void)?
    public var onEvent: ((DictationEvent) -> Void)?
    public var onSnapshot: ((DictationSnapshot) -> Void)? {
        didSet { onSnapshot?(snapshot) }
    }

    public var snapshot: DictationSnapshot {
        DictationSnapshot(bridging: core.snapshot())
    }

    /// Shared with the connection test, which uses its session arbiter.
    let core: EntrevoixFFI.DictationCoordinator

    public convenience init(dependencies: DictationDependencies) {
        self.init(dependencies: dependencies, clock: nil, sleep: nil)
    }

    package convenience init(
        dependencies: DictationDependencies,
        now: @escaping () -> Date,
        sleep: @escaping (Duration) async throws -> Void
    ) {
        self.init(dependencies: dependencies, clock: now, sleep: sleep)
    }

    private init(
        dependencies: DictationDependencies,
        clock: (() -> Date)?,
        sleep: ((Duration) async throws -> Void)?
    ) {
        let presenter = DictationPresenterBox()
        core = EntrevoixFFI.DictationCoordinator(
            services: dependencies.platformServices(now: clock, sleep: sleep),
            textDelivery: TextDeliveryBridge(dependencies.textDelivery),
            presenter: presenter,
            codex: dependencies.codex
        )
        presenter.owner = self
    }

    isolated deinit {
        // The core holds the presenter box; close it so neither outlives this facade.
        core.close()
    }

    public func startRecording() {
        // The vendored contract: only idle starts; the core would dismiss an error first.
        guard state == .idle else { return }
        core.startRecording()
    }

    public func dismissError() {
        core.dismissError()
    }

    public func stopRecording() {
        core.stopRecording()
    }

    public func cancelRecording() {
        core.cancelRecording()
    }

    public func deleteLastCapture() {
        core.deleteLastCapture()
    }

    fileprivate func receive(_ snapshot: EntrevoixFFI.DictationSnapshot) {
        onSnapshot?(DictationSnapshot(bridging: snapshot))
    }

    fileprivate func receive(_ event: EntrevoixFFI.DictationEvent) {
        switch event {
        case .recordingStarted:
            onRecordingStarted?()
            onEvent?(.recordingStarted)
        case .recordingStopped:
            onRecordingStopped?()
            onEvent?(.recordingStopped)
        case .cleanupStarted:
            onTextCleanupStarted?()
            onEvent?(.cleanupStarted)
        case .cleanupStepStarted(let current, let total):
            if current == 1 { onTextCleanupStarted?() }
            onEvent?(.cleanupStepStarted(current: Int(current), total: Int(total)))
        case .recordingTimedOut:
            onRecordingTimeout?()
            onEvent?(.recordingTimedOut)
        case .providerUnavailable(let capability, let reason):
            onEvent?(.providerUnavailable(capability: .init(bridging: capability), reason: .init(bridging: reason)))
        case .sessionEnded:
            onEvent?(.sessionEnded)
        case .processingFinished:
            // The core decides, after `sessionEnded`; reading `state` here would race a restart.
            onProcessingFinished?()
        case .recordingCancelled:
            // The shell already plays the cancel sound when it cancels.
            break
        }
    }
}

/// Holds the facade weakly: the core owns this box, and the facade owns the core.
private final class DictationPresenterBox: EntrevoixFFI.DictationPresenter, @unchecked Sendable {
    @MainActor weak var owner: DictationCoordinator?

    func onSnapshot(snapshot: EntrevoixFFI.DictationSnapshot) {
        onMain { self.owner?.receive(snapshot) }
    }

    func onEvent(event: EntrevoixFFI.DictationEvent) {
        onMain { self.owner?.receive(event) }
    }

    /// The shell checks `canStart` before it calls `startRecording`.
    func canStart() -> Bool { true }
}
