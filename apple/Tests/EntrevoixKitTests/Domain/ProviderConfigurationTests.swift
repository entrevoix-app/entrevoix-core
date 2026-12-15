import Foundation
import XCTest
@testable import EntrevoixKit

final class ProviderConfigurationTests: XCTestCase {
    func testSTTUploadFormatDefaultsToWAVAndFlowsIntoRequestConfiguration() throws {
        let legacy = try JSONDecoder().decode(
            STTCapability.self,
            from: Data(#"{"path":"audio/transcriptions","model":"whisper-1"}"#.utf8)
        )
        XCTAssertEqual(legacy.uploadFormat, .wav)

        var profile = RemoteProviderProfile.compatible()
        profile.stt?.uploadFormat = .m4aAAC
        XCTAssertEqual(profile.configuration(for: .stt)?.audioUploadFormat, .m4aAAC)
    }

    func testRejectsInvalidBaseURLs() {
        for baseURL in ["", "api.example.com", "ftp://example.com"] {
            let configuration = ProviderConfiguration(
                name: "Invalid",
                baseURL: baseURL,
                path: "responses",
                model: "model"
            )
            XCTAssertEqual(configuration.validationIssues(apiKey: "key"), [.invalidEndpoint])
        }
    }

    func testProviderDefaults() {
        XCTAssertEqual(ProviderConfiguration.openAITranscription.path, "audio/transcriptions")
        XCTAssertEqual(ProviderConfiguration.openAIResponses.path, "responses")
    }

    func testAnthropicPresetLocksTransportFieldsAndKeepsItsModelEditable() {
        var profile = RemoteProviderProfile.anthropic(name: "Writing")
        profile.baseURL = "https://example.com"
        profile.authentication = .bearer
        profile.customHeaderName = "Authorization"
        profile.stt = STTCapability(path: "audio/transcriptions", model: "wrong")
        profile.ttt = TTTCapability(path: "responses", model: "claude-custom", format: .responses)
        profile.normalizeFixedProviderFields()

        XCTAssertEqual(profile.name, "Writing")
        XCTAssertEqual(profile.baseURL, "https://api.anthropic.com/v1")
        XCTAssertEqual(profile.authentication, .apiKey)
        XCTAssertEqual(profile.customHeaderName, "x-api-key")
        XCTAssertNil(profile.stt)
        XCTAssertEqual(profile.ttt, TTTCapability(path: "messages", model: "claude-custom", format: .anthropicMessages))
        XCTAssertEqual(profile.configuration(for: .ttt)?.path, "messages")
    }

    func testValidationIssuesAreStableAndOrdered() {
        let configuration = ProviderConfiguration(
            name: "Invalid", baseURL: "not a URL", path: "responses", model: " ",
            authentication: .apiKey, customHeaderName: " "
        )
        XCTAssertEqual(configuration.validationIssues(apiKey: ""), [.invalidEndpoint, .missingModel, .missingHeaderName, .missingAPIKey])
    }

    func testValidationAuthenticationModes() {
        let base = ProviderConfiguration(name: "Test", baseURL: "https://example.com", path: "responses", model: "model")
        XCTAssertTrue(base.validationIssues(apiKey: "").contains(.missingAPIKey))
        var apiKey = base
        apiKey.authentication = .apiKey
        apiKey.customHeaderName = "X-API-Key"
        XCTAssertTrue(apiKey.validationIssues(apiKey: "secret").isEmpty)
        var none = base
        none.authentication = .none
        XCTAssertTrue(none.validationIssues(apiKey: "").isEmpty)
    }
}
