package import EntrevoixFFI
import Foundation

// Conversions between the FFI values and the facade's Swift values. The `bridging:` label keeps
// them apart from any other FFI initializer.

extension UserFacingErrorMessage {
    init(bridging message: EntrevoixFFI.UserFacingErrorMessage) {
        switch message {
        case .recordingCouldNotStart: self = .recordingCouldNotStart
        case .sttInvalidEndpoint: self = .sttInvalidEndpoint
        case .sttInvalidHeader: self = .sttInvalidHeader
        case .sttMissingApiKey: self = .sttMissingAPIKey
        case .sttFileTooLarge: self = .sttFileTooLarge
        case .sttAudioEncodingFailed: self = .sttAudioEncodingFailed
        case .sttInvalidResponse: self = .sttInvalidResponse
        case .sttEmptyResult: self = .sttEmptyResult
        case .sttHttp(let statusCode, let providerMessage):
            self = .sttHTTP(statusCode: Int(statusCode), providerMessage: providerMessage)
        case .tttInvalidEndpoint: self = .tttInvalidEndpoint
        case .tttMissingApiKey: self = .tttMissingAPIKey
        case .tttInvalidHeader: self = .tttInvalidHeader
        case .tttEmptyInput: self = .tttEmptyInput
        case .tttEmptyPrompt: self = .tttEmptyPrompt
        case .tttInvalidResponse: self = .tttInvalidResponse
        case .tttEmptyResult: self = .tttEmptyResult
        case .tttHttp(let statusCode, let providerMessage):
            self = .tttHTTP(statusCode: Int(statusCode), providerMessage: providerMessage)
        case .codexNotConnected: self = .codexNotConnected
        case .codexInvalidRequest: self = .codexInvalidRequest
        case .codexConnectionFailed: self = .codexConnectionFailed
        case .verbatim(let text): self = .verbatim(text)
        }
    }
}

extension ProviderCapability {
    init(bridging capability: EntrevoixFFI.ProviderCapability) {
        switch capability {
        case .stt: self = .stt
        case .ttt: self = .ttt
        }
    }

    var bridged: EntrevoixFFI.ProviderCapability {
        switch self {
        case .stt: .stt
        case .ttt: .ttt
        }
    }
}

extension ProviderUnavailabilityReason {
    init(bridging reason: EntrevoixFFI.ProviderUnavailabilityReason) {
        switch reason {
        case .missingConfiguration: self = .missingConfiguration
        case .missingApiKey: self = .missingAPIKey
        case .invalidEndpoint: self = .invalidEndpoint
        case .unsupportedDevice: self = .unsupportedDevice
        case .appleIntelligenceDisabled: self = .appleIntelligenceDisabled
        case .modelNotReady: self = .modelNotReady
        case .unsupportedLocale: self = .unsupportedLocale
        case .speechAssetsRequired: self = .speechAssetsRequired
        case .speechAssetsUnavailable: self = .speechAssetsUnavailable
        case .preparationFailed: self = .preparationFailed
        }
    }

    var bridged: EntrevoixFFI.ProviderUnavailabilityReason {
        switch self {
        case .missingConfiguration: .missingConfiguration
        case .missingAPIKey: .missingApiKey
        case .invalidEndpoint: .invalidEndpoint
        case .unsupportedDevice: .unsupportedDevice
        case .appleIntelligenceDisabled: .appleIntelligenceDisabled
        case .modelNotReady: .modelNotReady
        case .unsupportedLocale: .unsupportedLocale
        case .speechAssetsRequired: .speechAssetsRequired
        case .speechAssetsUnavailable: .speechAssetsUnavailable
        case .preparationFailed: .preparationFailed
        }
    }
}

extension ProviderValidationIssue {
    init(bridging issue: EntrevoixFFI.ProviderValidationIssue) {
        switch issue {
        case .missingName: self = .missingName
        case .duplicateName: self = .duplicateName
        case .invalidEndpoint: self = .invalidEndpoint
        case .missingCapability: self = .missingCapability
        case .missingRoute: self = .missingRoute
        case .missingModel: self = .missingModel
        case .missingHeaderName: self = .missingHeaderName
        case .missingApiKey: self = .missingAPIKey
        }
    }
}

package extension Error {
    /// Maps a native adapter error onto the FFI error: Apple provider errors stay
    /// `providerUnavailable`, cancellation stays `cancelled`, anything else fails with its
    /// user-facing message and only its log-safe message.
    var bridgedFFIError: EntrevoixFFI.EntrevoixError {
        if let error = self as? EntrevoixFFI.EntrevoixError { return error }
        if self is CancellationError { return .Cancelled }
        if let error = self as? ProviderUnavailableError {
            return .ProviderUnavailable(capability: error.capability.bridged, reason: error.reason.bridged)
        }
        // Native adapters only produce verbatim messages (`userFacingMessage(for:)`).
        let message = userFacingMessage(for: self)
        let text = if case .verbatim(let text) = message { text } else { localizedDescription }
        return .Failed(message: .verbatim(text), logMessage: safeLogMessage(for: self))
    }
}

extension DictationFailure {
    init(bridging failure: EntrevoixFFI.DictationFailure) {
        switch failure {
        case .microphonePermissionDenied: self = .microphonePermissionDenied
        case .recordingFailed(let message): self = .recordingFailed(message: .init(bridging: message))
        case .audioUnavailable: self = .audioUnavailable
        case .noSpeechDetected: self = .noSpeechDetected
        case .sessionUnavailable: self = .sessionUnavailable
        case .transcriptionFailed(let message): self = .transcriptionFailed(message: .init(bridging: message))
        case .cleanupFailed(let message): self = .cleanupFailed(message: .init(bridging: message))
        case .cleanupWorkflowFailed(let step, let promptName, let message):
            self = .cleanupWorkflowFailed(step: Int(step), promptName: promptName, message: .init(bridging: message))
        }
    }
}

extension DictationState {
    init(bridging state: EntrevoixFFI.DictationState) {
        switch state {
        case .idle: self = .idle
        case .requestingPermission: self = .requestingPermission
        case .recording: self = .recording
        case .transcribing: self = .transcribing
        case .error(let failure): self = .error(.init(bridging: failure))
        }
    }
}

extension DictationSnapshot {
    init(bridging snapshot: EntrevoixFFI.DictationSnapshot) {
        self.init(
            state: .init(bridging: snapshot.state),
            lastAudioURL: snapshot.lastAudioPath.map { URL(fileURLWithPath: $0) },
            lastTranscript: snapshot.lastTranscript
        )
    }
}

extension ConnectionTestFailure {
    init(bridging failure: EntrevoixFFI.ConnectionTestFailure) {
        switch failure {
        case .invalidConfiguration(let issues): self = .invalidConfiguration(issues.map { .init(bridging: $0) })
        case .microphonePermissionDenied: self = .microphonePermissionDenied
        case .recordingFailed(let message): self = .recordingFailed(message: .init(bridging: message))
        case .insufficientAudio: self = .insufficientAudio
        case .noSpeechDetected: self = .noSpeechDetected
        case .transcriptionFailed(let message): self = .transcriptionFailed(message: .init(bridging: message))
        }
    }
}

extension ConnectionTestState {
    init(bridging state: EntrevoixFFI.ConnectionTestState) {
        switch state {
        case .idle: self = .idle
        case .requestingPermission: self = .requestingPermission
        case .recording: self = .recording
        case .testing: self = .testing
        case .succeeded(let characterCount): self = .succeeded(characterCount: Int(characterCount))
        case .failed(let failure): self = .failed(.init(bridging: failure))
        }
    }
}

extension ConnectionTestEvent {
    init(bridging event: EntrevoixFFI.ConnectionTestEvent) {
        switch event {
        case .recordingStarted: self = .recordingStarted
        case .recordingStopped: self = .recordingStopped
        case .succeeded: self = .succeeded
        case .failed: self = .failed
        }
    }
}

extension AudioInputSelection {
    init(bridging input: EntrevoixFFI.AudioInput) {
        switch input {
        case .systemDefault: self = .systemDefault
        case .device(let uid, let name): self = .device(AudioInputDeviceReference(uid: uid, name: name))
        }
    }
}

extension OutputMode {
    init(bridging mode: EntrevoixFFI.OutputMode) {
        switch mode {
        case .clipboard: self = .clipboard
        case .paste: self = .paste
        }
    }
}

extension TextDeliveryResult {
    var bridged: EntrevoixFFI.TextDeliveryResult {
        switch self {
        case .copied: .copied
        case .inserted: .inserted
        case .fallbackCopied(let reason): .fallbackCopied(reason: reason)
        case .secureFieldCopied: .secureFieldCopied
        }
    }
}

extension AudioInputStartResult {
    var bridged: EntrevoixFFI.AudioInputStartResult {
        switch self {
        case .requestedInput: .requestedInput
        case .fellBackToSystemDefault: .fellBackToSystemDefault
        }
    }
}

extension AudioCaptureTrimResult {
    var bridged: EntrevoixFFI.AudioCaptureTrimResult {
        switch self {
        case .unchanged(let url): .unchanged(path: url.path)
        case .trimmed(let url): .trimmed(path: url.path)
        case .noSpeechDetected: .noSpeechDetected
        }
    }
}
