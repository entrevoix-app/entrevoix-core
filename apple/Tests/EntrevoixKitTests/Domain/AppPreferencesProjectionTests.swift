import Foundation
import Testing
@testable import EntrevoixKit

@Suite("App preferences projections")
struct AppPreferencesProjectionTests {
    private func preferences() -> (AppPreferences, UUID) {
        let id = UUID()
        let profile = RemoteProviderProfile(
            id: id, kind: .openAICompatible, name: "Local", baseURL: "http://127.0.0.1:8001",
            stt: STTCapability(path: "audio/transcriptions", model: "whisper"),
            ttt: TTTCapability(path: "chat/completions", model: "llama", format: .chatCompletions)
        )
        let preferences = AppPreferences(
            providerCatalog: [.remote(profile)],
            selectedSTTProviderID: .remote(id),
            selectedTTTProviderID: .remote(id)
        )
        return (preferences, id)
    }

    @Test func settingTheSTTProjectionUpdatesTheSelectedProfile() {
        var (preferences, id) = preferences()
        preferences.stt = ProviderConfiguration(
            name: "Renamed", baseURL: "http://localhost:9000", path: "speech", model: "whisper-large",
            authentication: .apiKey, customHeaderName: "X-Key", timeout: 30
        )

        let profile = preferences.remoteProfile(for: .remote(id))
        #expect(profile?.name == "Renamed")
        #expect(profile?.baseURL == "http://localhost:9000")
        #expect(profile?.authentication == .apiKey)
        #expect(profile?.customHeaderName == "X-Key")
        #expect(profile?.timeout == 30)
        #expect(profile?.stt?.path == "speech")
        #expect(profile?.stt?.model == "whisper-large")
        #expect(profile?.ttt?.model == "llama")
    }

    @Test func settingTheCleanupProjectionKeepsTheFormat() {
        var (preferences, id) = preferences()
        preferences.cleanupProvider = ProviderConfiguration(
            name: "Local", baseURL: "http://127.0.0.1:8001", path: "responses", model: "qwen"
        )

        let ttt = preferences.remoteProfile(for: .remote(id))?.ttt
        #expect(ttt?.path == "responses")
        #expect(ttt?.model == "qwen")
        #expect(ttt?.format == .chatCompletions)
        #expect(preferences.cleanupFormat == .chatCompletions)

        preferences.cleanupFormat = .responses
        #expect(preferences.remoteProfile(for: .remote(id))?.ttt?.format == .responses)
    }

    @Test func projectionSettersIgnoreNonRemoteSelections() {
        var preferences = AppPreferences(selectedSTTProviderID: .apple, selectedTTTProviderID: .apple)
        preferences.stt = .openAIResponses
        preferences.cleanupProvider = .openAIResponses
        preferences.cleanupFormat = .anthropicMessages
        #expect(preferences.providerCatalog.allSatisfy { $0.remoteProfile == nil })
        #expect(preferences.cleanupFormat == .responses)
    }

    @Test func workflowSelectionProjectionAndValidity() {
        var preferences = AppPreferences()
        let workflowID = UUID()
        preferences.activeCleanupSelection = .workflow(workflowID)
        #expect(preferences.activeCleanupWorkflowID == workflowID)
        #expect(preferences.activeCleanupPromptID == nil)

        preferences.activeCleanupPromptID = AppPreferences.defaultCleanupPromptID
        #expect(preferences.activeCleanupWorkflowID == nil)
        #expect(preferences.isValidCleanupSelection(.prompt(AppPreferences.defaultCleanupPromptID)))
        #expect(!preferences.isValidCleanupSelection(.workflow(workflowID)))
    }
}
