import Foundation
internal import EntrevoixFFI

public enum CleanupPromptImportError: Error, Equatable, Sendable {
    case unreadableFile
    case invalidFile
    case unsupportedFormat
    case unsupportedVersion
}

/// A portable, versioned representation of a cleanup prompt library.
public struct CleanupPromptExport: Codable, Equatable, Sendable {
    public static let formatIdentifier = "entrevoix.cleanup-prompts"
    public static let currentVersion = 1

    public let format: String
    public let version: Int
    public let prompts: [CleanupPrompt]

    public init(prompts: [CleanupPrompt]) {
        format = Self.formatIdentifier
        version = Self.currentVersion
        self.prompts = prompts
    }

    /// The export file bytes, pretty-printed with sorted keys.
    public func encodedJSON() throws -> Data {
        Data(try cleanupPromptsExport(promptsJson: FFIJSON.encode(prompts)).utf8)
    }

    /// The core validates the file; Swift only decodes the values it accepted.
    public static func decodedJSON(_ data: Data) throws(CleanupPromptImportError) -> Self {
        guard let json = String(data: data, encoding: .utf8) else { throw .invalidFile }
        do {
            // Importing into an empty library runs the core's format and version checks.
            _ = try cleanupPromptsImport(exportJson: json, existingPromptsJson: "[]")
        } catch let error as CleanupPromptImportFailure {
            switch error {
            case .UnreadableFile: throw .unreadableFile
            case .InvalidFile: throw .invalidFile
            case .UnsupportedFormat: throw .unsupportedFormat
            case .UnsupportedVersion: throw .unsupportedVersion
            }
        } catch {
            throw .invalidFile
        }
        do {
            return try JSONDecoder().decode(Self.self, from: data)
        } catch {
            throw .invalidFile
        }
    }
}
