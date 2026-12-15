import Foundation
internal import EntrevoixFFI

/// A reusable, ordered transformation made of references to saved cleanup prompts.
public struct CleanupWorkflow: Codable, Equatable, Identifiable, Sendable {
    public let id: UUID
    public var name: String
    public var promptIDs: [UUID]

    public init(id: UUID = UUID(), name: String, promptIDs: [UUID]) {
        self.id = id
        self.name = name
        self.promptIDs = promptIDs
    }

    public var isValid: Bool { !promptIDs.isEmpty }
}

public enum CleanupWorkflowValidationError: Error, Equatable, Sendable {
    case emptyName
    case duplicateName
    case emptyWorkflow
    case missingPrompt
}

public enum CleanupWorkflowLibrary {
    /// `prompts` is the prompt library every step must reference.
    public static func validatedSaving(
        _ workflow: CleanupWorkflow,
        into workflows: [CleanupWorkflow],
        prompts: [CleanupPrompt]
    ) -> Result<CleanupWorkflow, CleanupWorkflowValidationError> {
        do {
            let json = try cleanupWorkflowValidatedSaving(
                workflowJson: FFIJSON.encode(workflow),
                workflowsJson: FFIJSON.encode(workflows),
                promptsJson: FFIJSON.encode(prompts)
            )
            return FFIJSON.decode(json).map(Result.success) ?? .failure(.emptyName)
        } catch {
            switch error as? EntrevoixFFI.CleanupWorkflowValidationFailure {
            case .DuplicateName: return .failure(.duplicateName)
            case .EmptyWorkflow: return .failure(.emptyWorkflow)
            case .MissingPrompt: return .failure(.missingPrompt)
            // Swift-encoded values always decode; an unreadable workflow is refused as unnamed.
            case .EmptyName, .InvalidJson, nil: return .failure(.emptyName)
            }
        }
    }
}

/// The single cleanup transformation selected for a future dictation.
public enum CleanupTransformationSelection: Codable, Equatable, Hashable, Sendable {
    case prompt(UUID)
    case workflow(UUID)
}
