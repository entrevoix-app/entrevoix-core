import Foundation
internal import EntrevoixFFI

public enum PreferencesLoadResult: Equatable, Sendable {
    case loaded(AppPreferences)
    case recovered(AppPreferences)
    case incompatible(schemaVersion: Int)
}

public protocol PreferencesStoring: AnyObject {
    func load() -> PreferencesLoadResult
    func save(_ preferences: AppPreferences)
    func reset()
}

/// The Rust core's decision for stored preferences bytes, before migration.
public struct StoredPreferences: Equatable, Sendable {
    public let result: PreferencesLoadResult
    /// Nothing was stored.
    public let fresh: Bool
    /// Schema-8 collision repair: new profile id to the legacy id whose secret it copies.
    public let secretMigrationCopies: [UUID: UUID]

    public init(decoding stored: Data?) {
        switch preferencesLoad(stored: stored) {
        case .loaded(let json, let fresh, let copies):
            // A core value Swift cannot decode is reported incompatible, so nothing is overwritten.
            result = FFIJSON.decode(json).map { .loaded($0) }
                ?? .incompatible(schemaVersion: AppPreferences.currentSchemaVersion)
            self.fresh = fresh
            secretMigrationCopies = Dictionary(uniqueKeysWithValues: copies.compactMap { new, old in
                UUID(uuidString: new).flatMap { new in UUID(uuidString: old).map { (new, $0) } }
            })
        case .recovered(let json):
            result = .recovered(FFIJSON.decode(json) ?? AppPreferences())
            fresh = false
            secretMigrationCopies = [:]
        case .incompatible(let schemaVersion):
            result = .incompatible(schemaVersion: Int(schemaVersion))
            fresh = false
            secretMigrationCopies = [:]
        }
    }
}
