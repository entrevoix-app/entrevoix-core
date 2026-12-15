public import EntrevoixFFI
import Foundation

public enum ConnectionTestFailure: Equatable, Sendable {
    case invalidConfiguration([ProviderValidationIssue])
    case microphonePermissionDenied
    case recordingFailed(message: UserFacingErrorMessage)
    case insufficientAudio
    case noSpeechDetected
    case transcriptionFailed(message: UserFacingErrorMessage)
}

public enum ConnectionTestState: Equatable, Sendable {
    case idle
    case requestingPermission
    case recording
    case testing
    case succeeded(characterCount: Int)
    case failed(ConnectionTestFailure)

    public var isInactive: Bool {
        switch self {
        case .idle, .succeeded, .failed: true
        case .requestingPermission, .recording, .testing: false
        }
    }
}

public enum ConnectionTestEvent: Equatable, Sendable {
    case recordingStarted
    case recordingStopped
    case succeeded
    case failed
}

public struct ConnectionTestSnapshot: Equatable, Sendable {
    public let state: ConnectionTestState

    public init(state: ConnectionTestState) { self.state = state }
}

/// Records a short sample and transcribes it with the selected STT provider, run by the Rust
/// core. It shares the dictation coordinator's session arbiter and starts only while
/// dictation is idle.
@MainActor
public final class ConnectionTestCoordinator {
    public var state: ConnectionTestState { ConnectionTestState(bridging: core.state()) }
    public var onEvent: ((ConnectionTestEvent) -> Void)?
    public var onSnapshot: ((ConnectionTestSnapshot) -> Void)? {
        didSet { onSnapshot?(snapshot) }
    }
    public var snapshot: ConnectionTestSnapshot { ConnectionTestSnapshot(state: state) }

    private let core: EntrevoixFFI.ConnectionTestCoordinator

    /// `dependencies.textDelivery` is unused; pass the bare (non-archiving) recorder.
    public convenience init(dependencies: DictationDependencies, dictation: DictationCoordinator) {
        self.init(dependencies: dependencies, dictation: dictation, clock: nil)
    }

    package convenience init(
        dependencies: DictationDependencies,
        dictation: DictationCoordinator,
        now: @escaping () -> Date
    ) {
        self.init(dependencies: dependencies, dictation: dictation, clock: now)
    }

    private init(dependencies: DictationDependencies, dictation: DictationCoordinator, clock: (() -> Date)?) {
        let presenter = ConnectionTestPresenterBox()
        core = EntrevoixFFI.ConnectionTestCoordinator(
            services: dependencies.platformServices(now: clock, sleep: nil),
            presenter: presenter,
            dictation: dictation.core
        )
        presenter.owner = self
    }

    isolated deinit {
        core.close()
    }

    public func start() {
        core.start()
    }

    public func finish() {
        core.finish()
    }

    public func cancel() {
        core.cancel()
    }

    fileprivate func receive(_ state: EntrevoixFFI.ConnectionTestState) {
        onSnapshot?(ConnectionTestSnapshot(state: ConnectionTestState(bridging: state)))
    }

    fileprivate func receive(_ event: EntrevoixFFI.ConnectionTestEvent) {
        onEvent?(ConnectionTestEvent(bridging: event))
    }
}

/// Holds the facade weakly: the core owns this box, and the facade owns the core.
private final class ConnectionTestPresenterBox: EntrevoixFFI.ConnectionTestPresenter, @unchecked Sendable {
    @MainActor weak var owner: ConnectionTestCoordinator?

    func onState(state: EntrevoixFFI.ConnectionTestState) {
        onMain { self.owner?.receive(state) }
    }

    func onEvent(event: EntrevoixFFI.ConnectionTestEvent) {
        onMain { self.owner?.receive(event) }
    }
}
