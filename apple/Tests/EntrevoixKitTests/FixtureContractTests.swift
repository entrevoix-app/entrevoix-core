import EntrevoixFFI
import Foundation
import Synchronization
import XCTest
@testable import EntrevoixKit

/// The facade's Codable values against the Swift-written golden fixtures
/// (crates/entrevoix-core/tests/fixtures): decode then encode must give the same JSON value as
/// the fixture, or as the core's `preferencesEncode` where the core rewrites the stored value.
/// Values, not bytes: Foundation's key order is random per process.
final class FixtureContractTests: XCTestCase {
    private static let fixtures = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent()
        .appendingPathComponent("crates/entrevoix-core/tests/fixtures")

    /// Fixtures checked elsewhere, with the reason.
    private static let elsewhere: [(prefix: String, reason: String)] = [
        ("legacy_schema", "load and migration path: PreferencesFixtureTests"),
        ("store_", "store load decisions (recovered, incompatible): crates/entrevoix-core/tests/fixtures.rs"),
        ("cloud_sync_journal", "no facade type: the journal is the Rust CloudSyncJournal over FFI"),
    ]

    private func data(_ name: String) throws -> Data {
        try Data(contentsOf: Self.fixtures.appendingPathComponent(name))
    }

    private func value(_ data: Data) throws -> NSObject {
        try JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed) as! NSObject
    }

    private func assertRoundTrip<T: Codable>(_ type: T.Type, _ name: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let fixture = try data(name)
        let encoded = try JSONEncoder().encode(JSONDecoder().decode(type, from: fixture))
        XCTAssertEqual(try value(encoded), try value(fixture), name, file: file, line: line)
    }

    func testEveryFixtureHasAContract() throws {
        let names = try FileManager.default.contentsOfDirectory(atPath: Self.fixtures.path)
            .filter { $0.hasSuffix(".json") }
        let covered = ["preferences_", "upload_format_", "provider_catalog_entries", "provider_configurations",
                       "cleanup_", "keychain_secrets", "codex_credentials", "dictionary_term",
                       "legacy_stt_capability"]
        let unmapped = names.filter { name in
            !(covered + Self.elsewhere.map(\.prefix)).contains { name.hasPrefix($0) }
        }
        XCTAssertEqual(unmapped, [], "fixtures without a contract")
    }

    func testStoredPreferencesReencodeLikeTheCore() throws {
        let names = try FileManager.default.contentsOfDirectory(atPath: Self.fixtures.path)
            .filter { ($0.hasPrefix("preferences_") || $0.hasPrefix("upload_format_")) && !$0.contains(".expected") }
        XCTAssertEqual(names.count, 12)
        for name in names {
            let fixture = try data(name)
            guard case .loaded(let preferences) = StoredPreferences(decoding: fixture).result else {
                XCTFail("\(name): expected loaded preferences")
                continue
            }
            let encoded = try value(JSONEncoder().encode(preferences))
            let core = try value(Data(preferencesEncode(preferencesJson: String(decoding: fixture, as: UTF8.self)).utf8))
            XCTAssertEqual(encoded, core, name)
            // D0 option B: only a stored "flac" upload format is rewritten (as "wav").
            if name != "upload_format_flac.json" {
                XCTAssertEqual(encoded, try value(fixture), name)
            }
        }
    }

    func testCurrentSchemaPreferencesDecodeDirectly() throws {
        try assertRoundTrip(AppPreferences.self, "preferences_full.json")
        try assertRoundTrip(AppPreferences.self, "preferences_default.json")
    }

    func testCatalogAndCleanupPayloads() throws {
        try assertRoundTrip([ProviderCatalogEntry].self, "provider_catalog_entries.json")
        try assertRoundTrip([ProviderConfiguration].self, "provider_configurations.json")
        try assertRoundTrip(CleanupPrompt.self, "cleanup_prompt.json")
        try assertRoundTrip(CleanupWorkflow.self, "cleanup_workflow.json")
        try assertRoundTrip(CleanupLibrary.self, "cleanup_library.json")
        try assertRoundTrip(CleanupPromptExport.self, "cleanup_prompt_export.json")
        try assertRoundTrip(String.self, "dictionary_term.json")
    }

    func testLegacySTTCapabilityDefaultsToWAV() throws {
        let decoded = try JSONDecoder().decode(STTCapability.self, from: data("legacy_stt_capability.json"))
        XCTAssertEqual(try value(JSONEncoder().encode(decoded)), try value(data("legacy_stt_capability.decoded.json")))
    }

    func testUnsupportedPromptExportsAreRejected() throws {
        for (name, expected) in [
            ("cleanup_prompt_export_unsupported_format.json", CleanupPromptImportError.unsupportedFormat),
            ("cleanup_prompt_export_unsupported_version.json", .unsupportedVersion),
        ] {
            let fixture = try data(name)
            XCTAssertThrowsError(try CleanupPromptExport.decodedJSON(fixture), name) {
                XCTAssertEqual($0 as? CleanupPromptImportError, expected, name)
            }
        }
    }

    func testKeychainSecretsPassThroughTheSecretBridge() throws {
        let fixture = try data("keychain_secrets.json")
        let secrets = try JSONDecoder().decode([String: String].self, from: fixture)
        let store = MemorySecretStore()
        try store.save(secrets: secrets)
        let read = try store.read(ids: secrets.keys.map { $0.lowercased() })
        XCTAssertEqual(try value(JSONEncoder().encode(read)), try value(fixture))
    }

    func testSwiftWrittenCodexCredentialsConnectTheCoreAccount() async throws {
        for name in ["codex_credentials.json", "codex_credentials_minimal.json"] {
            let stored = String(decoding: try data(name), as: UTF8.self)
            let store = CodexSecretSlot([codexCredentialsSecretId(): stored])
            let account = CodexAccount(store: store, browser: UnusedBrowser())
            let connected = try await account.isConnected()
            XCTAssertTrue(connected, name)
            XCTAssertEqual(store.secrets, [codexCredentialsSecretId(): stored], "\(name): read rewrote the item")
        }
    }
}

private final class CodexSecretSlot: EntrevoixFFI.SecretStore {
    private let storage: Mutex<[String: String]>
    init(_ secrets: [String: String]) { storage = Mutex(secrets) }
    var secrets: [String: String] { storage.withLock { $0 } }
    func read(ids: [String]) throws -> [String: String] {
        storage.withLock { $0.filter { ids.contains($0.key) } }
    }
    func save(secrets: [String: String]) throws { storage.withLock { $0 = secrets } }
}

private final class UnusedBrowser: CodexAuthorizationBrowser {
    func authorize(authorizationUrl: String, expectedState: String) async throws -> String {
        XCTFail("isConnected must not open a login")
        throw CancellationError()
    }
}
