import EntrevoixFFI
import EntrevoixKit
import Foundation
import FoundationModels

/// Apple Speech behind the core's `LocalSpeechProvider` port.
public final class AppleSpeechLocalProvider: LocalSpeechProvider {
    private let service: AppleSpeechTranscriptionService

    public init(service: AppleSpeechTranscriptionService = AppleSpeechTranscriptionService()) {
        self.service = service
    }

    public func preflight(localeIdentifier: String?) async throws {
        do {
            try await service.preflight(localeIdentifier: localeIdentifier)
        } catch {
            throw error.bridgedFFIError
        }
    }

    public func transcribe(audioPath: String, localeIdentifier: String?, dictionaryTerms: [String]) async throws -> String {
        do {
            return try await service.transcribe(
                audioURL: URL(fileURLWithPath: audioPath),
                localeIdentifier: localeIdentifier,
                dictionary: dictionaryTerms
            )
        } catch {
            throw error.bridgedFFIError
        }
    }
}

/// Foundation Models behind the core's `LocalCleanupProvider` port. The core builds the
/// instructions and input and checks the response.
public final class AppleFoundationLocalProvider: LocalCleanupProvider {
    public init() {}

    public func preflight(localeIdentifier: String?) async throws {
        do {
            try Self.preflight(localeIdentifier: localeIdentifier)
        } catch {
            throw error.bridgedFFIError
        }
    }

    public func respond(instructions: String, input: String) async throws -> String {
        do {
            return try await Self.respond(instructions: instructions, input: input)
        } catch {
            throw error.bridgedFFIError
        }
    }

    static func preflight(localeIdentifier: String?) throws {
        let model = SystemLanguageModel.default
        switch model.availability {
        case .available: break
        case .unavailable(let reason):
            switch reason {
            case .deviceNotEligible: throw AppleProviderError(capability: .ttt, reason: .unsupportedDevice)
            case .appleIntelligenceNotEnabled: throw AppleProviderError(capability: .ttt, reason: .appleIntelligenceDisabled)
            case .modelNotReady: throw AppleProviderError(capability: .ttt, reason: .modelNotReady)
            @unknown default: throw AppleProviderError(capability: .ttt, reason: .modelNotReady)
            }
        }
        if let localeIdentifier, !model.supportsLocale(Locale(identifier: localeIdentifier)) { throw AppleProviderError(capability: .ttt, reason: .unsupportedLocale) }
    }

    /// One greedy answer from the on-device model, in a session started with `instructions`.
    static func respond(instructions: String, input: String) async throws -> String {
        let model = SystemLanguageModel(useCase: .general, guardrails: .permissiveContentTransformations)
        let session = LanguageModelSession(model: model, instructions: instructions)
        #if compiler(>=6.4)
        let options = GenerationOptions(samplingMode: .greedy)
        #else
        let options = GenerationOptions(sampling: .greedy)
        #endif
        return try await session.respond(to: input, options: options).content
    }
}
