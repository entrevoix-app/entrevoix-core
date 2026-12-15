import Foundation
import Testing
@testable import EntrevoixKit

@Suite("Provider catalogue")
struct ProviderCatalogTests {
    @Test func identifiersAndCapabilities() {
        let id = UUID()
        #expect(ProviderIdentifier.apple.id == "apple")
        #expect(ProviderIdentifier.codex.id == "codex")
        #expect(ProviderIdentifier.remote(id).id == id.uuidString)

        let speechOnly = RemoteProviderProfile.compatible()
        let openAI = RemoteProviderProfile.openAI(id: id)
        #expect(openAI.id == id)
        #expect(openAI.name == "OpenAI")
        #expect(ProviderCatalogEntry.apple.supportsSTT && ProviderCatalogEntry.apple.supportsTTT)
        #expect(!ProviderCatalogEntry.codex(CodexProviderProfile()).supportsSTT)
        #expect(ProviderCatalogEntry.codex(CodexProviderProfile()).supportsTTT)
        #expect(ProviderCatalogEntry.remote(speechOnly).supportsSTT)
        #expect(!ProviderCatalogEntry.remote(speechOnly).supportsTTT)
        #expect(ProviderCatalogEntry.remote(openAI).supportsTTT)
        #expect(RemoteProviderKind.anthropic.id == .anthropic)
    }

    @Test func remoteProfileValidationReportsEveryIssue() {
        let incomplete = RemoteProviderProfile(
            kind: .openAICompatible, name: " ", baseURL: "http://",
            authentication: .apiKey, customHeaderName: "",
            stt: STTCapability(path: "", model: "")
        )
        #expect(incomplete.validationIssues(apiKey: "") == [
            .missingName, .invalidEndpoint, .missingRoute, .missingModel, .missingHeaderName, .missingAPIKey,
        ])

        let duplicate = RemoteProviderProfile(
            kind: .openAICompatible, name: "Local", baseURL: "http://127.0.0.1:8001", authentication: .none
        )
        #expect(duplicate.validationIssues(apiKey: "", existingNames: ["local"]) == [.duplicateName, .missingCapability])

        #expect(RemoteProviderProfile.openAI().validationIssues(apiKey: "secret").isEmpty)
    }

    @Test func unavailableErrorMessagesNameTheCapabilityAndReason() {
        let error = ProviderUnavailableError(capability: .ttt, reason: .modelNotReady)
        #expect(error.logMessage == "Apple ttt unavailable (modelNotReady).")
        #expect(error.userFacingMessage == .verbatim("The selected Apple model is unavailable."))
    }

    @Test func configurationDecodingFillsMissingFields() throws {
        let configuration = try JSONDecoder().decode(ProviderConfiguration.self, from: Data("{}".utf8))
        #expect(configuration.name == "")
        #expect(configuration.baseURL == "")
        #expect(configuration.path == "")
        #expect(configuration.model == "")
        #expect(configuration.authentication == .bearer)
        #expect(configuration.customHeaderName == "Authorization")
        #expect(configuration.timeout == 60)
        #expect(configuration.audioUploadFormat == .wav)
        #expect(AuthenticationMode.none.id == .none)
    }

    @Test func codexConfigurationUsesTheChatGPTBackendWithoutAuthentication() {
        let configuration = ProviderConfiguration.codexResponses(model: .gpt55)
        #expect(configuration.baseURL == "https://chatgpt.com/backend-api/codex")
        #expect(configuration.path == "responses")
        #expect(configuration.model == "gpt-5.5")
        #expect(configuration.authentication == .none)
        #expect(CodexModel.gpt55.id == "gpt-5.5")
    }
}
