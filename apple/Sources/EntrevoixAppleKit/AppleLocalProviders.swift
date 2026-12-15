import EntrevoixFFI
import EntrevoixKit
import Foundation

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
            try AppleFoundationCleanupService.preflight(localeIdentifier: localeIdentifier)
        } catch {
            throw error.bridgedFFIError
        }
    }

    public func respond(instructions: String, input: String) async throws -> String {
        do {
            return try await AppleFoundationCleanupService.respond(instructions: instructions, input: input)
        } catch {
            throw error.bridgedFFIError
        }
    }
}
