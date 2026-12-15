import Foundation
import EntrevoixKit

public final class UserDefaultsPreferencesStore: PreferencesStoring {
    private let defaults: UserDefaults
    private let key = "entrevoix.preferences"
    private let recoveryURL: URL
    private let fileManager: FileManager
    private let encoder = JSONEncoder()
    public private(set) var didLoadFreshPreferences = false
    /// Set by `load()`: secrets to copy for a repaired schema-8 payload, new id to legacy id.
    public private(set) var secretMigrationCopies: [UUID: UUID] = [:]

    public init(
        defaults: UserDefaults = .standard,
        recoveryURL: URL? = nil,
        fileManager: FileManager = .default
    ) {
        self.defaults = defaults
        self.fileManager = fileManager
        let applicationSupportURL = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fileManager.temporaryDirectory
        self.recoveryURL = recoveryURL ?? applicationSupportURL
            .appendingPathComponent("Entrevoix", isDirectory: true)
            .appendingPathComponent("preferences-recovery.json")
    }

    public func load() -> PreferencesLoadResult {
        let data = defaults.data(forKey: key)
        let stored = StoredPreferences(decoding: data)
        didLoadFreshPreferences = stored.fresh
        secretMigrationCopies = stored.secretMigrationCopies
        if case .recovered(let recovered) = stored.result, let data {
            saveRecoveryCopy(data)
            save(recovered)
        }
        return stored.result
    }

    public func save(_ preferences: AppPreferences) {
        var value = preferences
        value.schemaVersion = AppPreferences.currentSchemaVersion
        guard let data = try? encoder.encode(value) else { return }
        defaults.set(data, forKey: key)
    }

    public func reset() {
        defaults.removeObject(forKey: key)
    }

    private func saveRecoveryCopy(_ data: Data) {
        do {
            try fileManager.createDirectory(
                at: recoveryURL.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try data.write(to: recoveryURL, options: .atomic)
        } catch {
            // Recovery is best effort; the invalid value is still replaced with defaults.
        }
    }
}
