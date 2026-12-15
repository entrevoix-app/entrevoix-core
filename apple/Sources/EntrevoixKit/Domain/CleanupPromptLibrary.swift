import Foundation
internal import EntrevoixFFI

public enum CleanupPromptValidationError: Error, Equatable, Sendable {
    case emptyName
    case duplicateName
    case emptyInstructions
    case invalidIcon
}

public struct CleanupPromptImportResult: Equatable, Sendable {
    public let importedPrompts: [CleanupPrompt]
    public let skippedCount: Int

    public init(importedPrompts: [CleanupPrompt], skippedCount: Int) {
        self.importedPrompts = importedPrompts
        self.skippedCount = skippedCount
    }
}

public enum CleanupPromptLibrary {
    public static func validatedSaving(
        _ prompt: CleanupPrompt,
        into prompts: [CleanupPrompt]
    ) -> Result<CleanupPrompt, CleanupPromptValidationError> {
        do {
            let json = try cleanupPromptValidatedSaving(promptJson: FFIJSON.encode(prompt), promptsJson: FFIJSON.encode(prompts))
            return FFIJSON.decode(json).map(Result.success) ?? .failure(.emptyName)
        } catch {
            switch error as? EntrevoixFFI.CleanupPromptValidationFailure {
            case .DuplicateName: return .failure(.duplicateName)
            case .EmptyInstructions: return .failure(.emptyInstructions)
            case .InvalidIcon: return .failure(.invalidIcon)
            // Swift-encoded values always decode; an unreadable prompt is refused as unnamed.
            case .EmptyName, .InvalidJson, nil: return .failure(.emptyName)
            }
        }
    }

    public static func importing(
        _ importedPrompts: [CleanupPrompt],
        into existingPrompts: [CleanupPrompt]
    ) -> CleanupPromptImportResult {
        guard let result = try? cleanupPromptsImport(
            exportJson: FFIJSON.encode(CleanupPromptExport(prompts: importedPrompts)),
            existingPromptsJson: FFIJSON.encode(existingPrompts)
        ), let imported: [CleanupPrompt] = FFIJSON.decode(result.importedPromptsJson) else {
            return CleanupPromptImportResult(importedPrompts: [], skippedCount: importedPrompts.count)
        }
        return CleanupPromptImportResult(importedPrompts: imported, skippedCount: Int(result.skippedCount))
    }
}
