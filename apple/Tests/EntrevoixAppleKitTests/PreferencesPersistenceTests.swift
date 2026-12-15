import Foundation
import Testing
import EntrevoixAppleKit
import EntrevoixKit

@Suite
struct PreferencesPersistenceTests {
    @Test(arguments: ["current", "missing", "null", "legacy"])
    func compatiblePreferencesPreserveBytes(schema: String) throws {
        try withStore { store, defaults, recoveryURL in
            let original = AppPreferences(
                trimLeadingAndTrailingSilence: false,
                reduceLongInternalPauses: false,
                outputMode: .clipboard
            )
            var json = try #require(JSONSerialization.jsonObject(
                with: JSONEncoder().encode(original)
            ) as? [String: Any])
            switch schema {
            case "missing": json.removeValue(forKey: "schemaVersion")
            case "null": json["schemaVersion"] = NSNull()
            case "legacy": json["schemaVersion"] = 8
            default: break
            }
            let data = try JSONSerialization.data(withJSONObject: json)
            defaults.set(data, forKey: "entrevoix.preferences")

            guard case .loaded(let loaded) = store.load() else {
                Issue.record("Expected compatible preferences")
                return
            }
            var expected = original
            if schema != "current" { expected.schemaVersion = 8 }
            #expect(loaded == expected)
            #expect(defaults.data(forKey: "entrevoix.preferences") == data)
            #expect(FileManager.default.fileExists(atPath: recoveryURL.path) == false)
            #expect(store.didLoadFreshPreferences == false)
        }
    }

    @Test(arguments: ["not-json", "invalid-header"] + InvalidPreferenceRemainder.allCases.map(\.rawValue))
    func corruptCurrentPreferencesRecover(variant: String) throws {
        try withStore { store, defaults, recoveryURL in
            let data: Data
            if variant == "not-json" {
                data = Data("not-json".utf8)
            } else {
                let encoded: Data
                if let remainder = InvalidPreferenceRemainder(rawValue: variant) {
                    encoded = try futurePreferencesData(variant: remainder)
                } else {
                    encoded = try JSONEncoder().encode(AppPreferences(
                        trimLeadingAndTrailingSilence: false,
                        reduceLongInternalPauses: false,
                        outputMode: .clipboard
                    ))
                }
                var json = try #require(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
                json["schemaVersion"] = variant == "invalid-header"
                    ? "invalid" : AppPreferences.currentSchemaVersion as Any
                data = try JSONSerialization.data(withJSONObject: json)
            }
            defaults.set(data, forKey: "entrevoix.preferences")

            guard case .recovered(let recovered) = store.load() else {
                Issue.record("Expected preferences recovery")
                return
            }
            #expect(recovered == AppPreferences())
            #expect(try Data(contentsOf: recoveryURL) == data)
            let replacement = try #require(defaults.data(forKey: "entrevoix.preferences"))
            #expect(try JSONDecoder().decode(AppPreferences.self, from: replacement) == AppPreferences())
            #expect(store.didLoadFreshPreferences == false)
        }
    }

    @Test func freshLoadSaveAndReset() throws {
        try withStore { store, defaults, recoveryURL in
            guard case .loaded(let initial) = store.load() else {
                Issue.record("Expected default preferences")
                return
            }
            #expect(initial == AppPreferences())
            #expect(store.didLoadFreshPreferences)
            #expect(defaults.data(forKey: "entrevoix.preferences") == nil)
            #expect(FileManager.default.fileExists(atPath: recoveryURL.path) == false)

            store.save(AppPreferences(schemaVersion: 1, outputMode: .clipboard))
            guard case .loaded(let loaded) = store.load() else {
                Issue.record("Expected saved preferences")
                return
            }
            #expect(loaded.schemaVersion == AppPreferences.currentSchemaVersion)
            #expect(loaded.outputMode == .clipboard)
            #expect(store.didLoadFreshPreferences == false)
            #expect(FileManager.default.fileExists(atPath: recoveryURL.path) == false)
            store.reset()
            #expect(defaults.data(forKey: "entrevoix.preferences") == nil)
        }
    }

    @Test(arguments: InvalidPreferenceRemainder.allCases, [false, true])
    fileprivate func futurePreferencesWithInvalidRemainderPreserveBytesAndRecovery(
        variant: InvalidPreferenceRemainder, hasRecovery: Bool
    ) throws {
        try withStore { store, defaults, recoveryURL in
            let originalData = try futurePreferencesData(variant: variant)
            #expect(throws: DecodingError.self) {
                try JSONDecoder().decode(AppPreferences.self, from: originalData)
            }
            defaults.set(originalData, forKey: "entrevoix.preferences")
            let sentinel = Data("sentinel".utf8)
            if hasRecovery {
                try FileManager.default.createDirectory(
                    at: recoveryURL.deletingLastPathComponent(), withIntermediateDirectories: true
                )
                try sentinel.write(to: recoveryURL)
            }

            let result = store.load()

            if case .incompatible(let schemaVersion) = result {
                #expect(schemaVersion == AppPreferences.currentSchemaVersion + 1)
            } else {
                Issue.record("Expected incompatible future schema")
            }
            #expect(defaults.data(forKey: "entrevoix.preferences") == originalData)
            #expect(store.didLoadFreshPreferences == false)
            if hasRecovery {
                #expect(try Data(contentsOf: recoveryURL) == sentinel)
            } else {
                #expect(FileManager.default.fileExists(atPath: recoveryURL.path) == false)
            }
        }
    }
}

private enum InvalidPreferenceRemainder: String, CaseIterable, Sendable {
    case triggerMode, outputMode, providerKind, cleanupEnabled, all
}

private func futurePreferencesData(variant: InvalidPreferenceRemainder) throws -> Data {
    let preferences = AppPreferences(
        schemaVersion: AppPreferences.currentSchemaVersion + 1,
        providerCatalog: [.remote(.compatible())]
    )
    let encoded = try JSONEncoder().encode(preferences)
    var json = try #require(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
    if variant == .triggerMode || variant == .all { json["triggerMode"] = "future" }
    if variant == .outputMode || variant == .all { json["outputMode"] = "future" }
    if variant == .cleanupEnabled || variant == .all { json["cleanupEnabled"] = "changed-type" }
    if variant == .providerKind || variant == .all {
        var catalog = try #require(json["providerCatalog"] as? [[String: Any]])
        var remote = try #require(catalog[0]["remote"] as? [String: Any])
        var profile = try #require(remote["_0"] as? [String: Any])
        profile["kind"] = "future"
        remote["_0"] = profile
        catalog[0]["remote"] = remote
        json["providerCatalog"] = catalog
    }
    return try JSONSerialization.data(withJSONObject: json, options: [.sortedKeys])
}

private func withStore(
    _ body: (UserDefaultsPreferencesStore, UserDefaults, URL) throws -> Void
) throws {
    let suite = "EntrevoixAdapterPersistenceTests.\(UUID().uuidString)"
    let defaults = try #require(UserDefaults(suiteName: suite))
    let directory = FileManager.default.temporaryDirectory
        .appendingPathComponent("EntrevoixAdapterPersistenceTests.\(UUID().uuidString)", isDirectory: true)
    let recoveryURL = directory.appendingPathComponent("preferences-recovery.json")
    defer {
        defaults.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: directory)
    }
    try body(UserDefaultsPreferencesStore(defaults: defaults, recoveryURL: recoveryURL), defaults, recoveryURL)
}
