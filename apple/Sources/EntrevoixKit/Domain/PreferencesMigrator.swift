import Foundation
internal import EntrevoixFFI

/// Applies schema migrations that require coordinated changes across preference fields.
/// The rules live in the Rust core.
public enum PreferencesMigrator {
    public static func migrate(
        _ input: AppPreferences,
        localizedDefaultPrompt: String
    ) -> AppPreferences {
        FFIJSON.transform(input) {
            try preferencesMigrate(preferencesJson: $0, localizedDefaultPrompt: localizedDefaultPrompt)
        }
    }
}
