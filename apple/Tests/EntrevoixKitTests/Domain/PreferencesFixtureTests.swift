import Foundation
import XCTest
@testable import EntrevoixKit

/// Swift-written golden fixtures (crates/entrevoix-core/tests/fixtures) through the facade.
/// Compared as JSON values: Foundation's key order is random per process.
final class PreferencesFixtureTests: XCTestCase {
    private static let fixtures = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("crates/entrevoix-core/tests/fixtures")

    private func data(_ name: String) throws -> Data {
        try Data(contentsOf: Self.fixtures.appendingPathComponent(name))
    }

    private func json(_ name: String) throws -> Any {
        try JSONSerialization.jsonObject(with: data(name))
    }

    /// The app's load path: load, migrate, then save stamps the current schema.
    private func savedJSON(_ preferences: AppPreferences) throws -> Any {
        var migrated = PreferencesMigrator.migrate(preferences, localizedDefaultPrompt: AppPreferences.defaultCleanupPrompt)
        migrated.schemaVersion = AppPreferences.currentSchemaVersion
        return try JSONSerialization.jsonObject(with: JSONEncoder().encode(migrated))
    }

    func testLegacySchemasLoadAndMigrateLikeTheSwiftCore() throws {
        let bases = try FileManager.default.contentsOfDirectory(atPath: Self.fixtures.path)
            .filter { $0.hasPrefix("legacy_schema") && !$0.contains(".decoded") && !$0.contains(".expected") }
            .map { String($0.dropLast(".json".count)) }
        XCTAssertEqual(bases.count, 14)
        for base in bases {
            let input = try data("\(base).json")
            let stored = StoredPreferences(decoding: input)
            guard case .loaded(let loaded) = stored.result else {
                XCTFail("\(base): expected loaded preferences")
                continue
            }
            var matcher = MintedIDMatcher(inputs: uuidStrings(in: try json("\(base).json")))
            matcher.assert(
                try JSONSerialization.jsonObject(with: JSONEncoder().encode(loaded)),
                matches: try json("\(base).decoded.json"),
                at: base
            )
            matcher.assert(try savedJSON(loaded), matches: try json("\(base).expected.json"), at: base)
            XCTAssertEqual(stored.secretMigrationCopies.isEmpty, base != "legacy_schema8_collision", base)
        }
    }

    // D0 option B: a stored "flac" upload format is loaded and saved as "wav".
    func testStoredFlacUploadFormatIsSavedAsWAV() throws {
        guard case .loaded(let loaded) = StoredPreferences(decoding: try data("upload_format_flac.json")).result else {
            return XCTFail("Expected loaded preferences")
        }
        XCTAssertEqual(loaded.providerCatalog.first?.remoteProfile?.stt?.uploadFormat, .wav)
        XCTAssertEqual(try savedJSON(loaded) as? NSDictionary, try json("upload_format_flac.expected.json") as? NSDictionary)
    }

    func testPromptExportIsByteEqualToTheSwiftFixture() throws {
        let fixture = try data("cleanup_prompt_export.json")
        let prompts = try JSONDecoder().decode(CleanupPromptExport.self, from: fixture).prompts
        XCTAssertEqual(try CleanupPromptExport(prompts: prompts).encodedJSON(), fixture)
    }
}

private func uuidStrings(in value: Any) -> Set<String> {
    switch value {
    case let text as String: UUID(uuidString: text) == nil ? [] : [text.uppercased()]
    case let array as [Any]: array.reduce(into: []) { $0.formUnion(uuidStrings(in: $1)) }
    case let object as [String: Any]: object.values.reduce(into: []) { $0.formUnion(uuidStrings(in: $1)) }
    default: []
    }
}

/// Port of `assert_matches` in crates/entrevoix-core/tests/fixtures.rs: an expected
/// `FFFFFFFF-FFFF-FFFF-FFFF-0000000000NN` stands for an id minted while decoding. It must be a
/// fresh uppercase UUID that is not an input id, and the same N binds to the same id everywhere.
private struct MintedIDMatcher {
    let inputs: Set<String>
    var bindings: [String: String] = [:]

    mutating func assert(_ actual: Any, matches expected: Any, at path: String) {
        switch (actual, expected) {
        case (let actual as String, let expected as String) where expected.hasPrefix("FFFFFFFF-FFFF-FFFF-FFFF-"):
            XCTAssertNotNil(UUID(uuidString: actual), "\(path): \(actual) is not a UUID")
            XCTAssertEqual(actual, actual.uppercased(), "\(path): UUIDs are encoded uppercase")
            XCTAssertFalse(inputs.contains(actual), "\(path): \(actual) reuses an input id")
            if let bound = bindings[expected] {
                XCTAssertEqual(bound, actual, "\(path): \(expected) bound to two ids")
            } else {
                XCTAssertFalse(bindings.values.contains(actual), "\(path): \(actual) bound twice")
                bindings[expected] = actual
            }
        case (let actual as [String: Any], let expected as [String: Any]):
            XCTAssertEqual(Set(actual.keys), Set(expected.keys), "\(path): keys differ")
            for (key, value) in expected {
                if let actualValue = actual[key] { assert(actualValue, matches: value, at: "\(path).\(key)") }
            }
        case (let actual as [Any], let expected as [Any]):
            XCTAssertEqual(actual.count, expected.count, "\(path): lengths differ")
            for (index, pair) in zip(actual, expected).enumerated() {
                assert(pair.0, matches: pair.1, at: "\(path)[\(index)]")
            }
        default:
            XCTAssertTrue((actual as AnyObject).isEqual(expected), "\(path): \(actual) != \(expected)")
        }
    }
}

/// The bridge falls back to the unchanged value on error, so each new rule is checked to act.
final class CoreRuleBridgeTests: XCTestCase {
    func testResetRestoresTheLocalizedDefaultPrompt() {
        var preferences = AppPreferences(cleanupPrompts: [
            CleanupPrompt(name: "Custom", systemImageName: "sparkles", instructions: "Keep wording"),
        ])
        preferences.resetCleanupLibrary(localizedDefaultPrompt: "Nettoie.")
        XCTAssertEqual(preferences.cleanupPrompts.map(\.id), [AppPreferences.defaultCleanupPromptID])
        XCTAssertEqual(preferences.cleanupPrompts.first?.instructions, "Nettoie.")
        XCTAssertEqual(preferences.activeCleanupSelection, .prompt(AppPreferences.defaultCleanupPromptID))
    }

    func testAnEmptyRemoteLibraryClearsTheSelectionAndDisablesCleanup() {
        var preferences = AppPreferences(
            providerCatalog: [.codex(CodexProviderProfile())],
            selectedTTTProviderID: .codex,
            cleanupEnabled: true
        )
        XCTAssertTrue(preferences.cleanupEnabled)
        preferences.applyRemoteCleanupLibrary(CleanupLibrary(prompts: [], workflows: []))
        XCTAssertNil(preferences.activeCleanupSelection)
        XCTAssertFalse(preferences.cleanupEnabled)
    }

    func testInitKeepsAnInvalidCleanupSelectionUntilItIsNormalized() {
        let dangling = CleanupTransformationSelection.workflow(UUID())
        var preferences = AppPreferences(cleanupWorkflows: [], activeCleanupSelection: dangling)
        XCTAssertEqual(preferences.activeCleanupSelection, dangling)
        preferences.normalizeCleanupSelection()
        XCTAssertEqual(preferences.activeCleanupSelection, preferences.cleanupFallbackSelection())
    }

    func testCodexDefaultModelComesFromTheCore() {
        XCTAssertEqual(CodexModel.allCases.first, CodexProviderProfile().model)
        XCTAssertEqual(CodexProviderProfile().model, .gpt56Luna)
    }
}
