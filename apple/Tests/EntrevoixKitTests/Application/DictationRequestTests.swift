import Foundation
import Testing
@testable import EntrevoixKit

@Suite("Dictation request")
struct DictationRequestTests {
    @Test func cleanupPlanBuildsOneRequestPerStepWithThePlanSettings() {
        let first = CleanupStep(promptID: UUID(), promptName: "Punctuation", prompt: "Fix punctuation.")
        let second = CleanupStep(promptID: UUID(), promptName: "Tone", prompt: "Make it formal.")
        let plan = CleanupPlan(
            configuration: .openAIResponses,
            apiKey: "key",
            format: .chatCompletions,
            failurePolicy: .stop,
            target: .anthropic,
            language: "fr",
            kind: .workflow(id: UUID(), name: "Email"),
            steps: [first, second]
        )

        let requests = plan.steps.map(plan.request(for:))

        #expect(requests.map(\.prompt) == ["Fix punctuation.", "Make it formal."])
        for request in requests {
            #expect(request.configuration == .openAIResponses)
            #expect(request.apiKey == "key")
            #expect(request.format == .chatCompletions)
            #expect(request.failurePolicy == .stop)
            #expect(request.language == "fr")
            guard case .anthropic = request.target else {
                Issue.record("Expected the plan target, got \(request.target)")
                continue
            }
        }
    }

    @Test func dictationRequestKeepsItsParts() {
        let transcription = TranscriptionRequest(
            configuration: .openAITranscription,
            apiKey: "key",
            prompt: "Entrevoix",
            language: "en",
            target: .apple(localeIdentifier: "en_US", dictionaryTerms: ["Entrevoix"])
        )
        let plan = CleanupPlan(
            configuration: .openAIResponses, apiKey: "", format: .responses,
            failurePolicy: .useRawTranscript, kind: .prompt, steps: []
        )

        let request = DictationRequest(transcription: transcription, cleanup: plan, outputMode: .clipboard)

        #expect(request.transcription.prompt == "Entrevoix")
        #expect(request.transcription.language == "en")
        guard case .apple(let locale, let terms) = request.transcription.target else {
            Issue.record("Expected an Apple transcription target")
            return
        }
        #expect(locale == "en_US")
        #expect(terms == ["Entrevoix"])
        #expect(request.cleanup?.kind == .prompt)
        #expect(request.cleanup?.language == nil)
        #expect(request.outputMode == .clipboard)
    }
}
