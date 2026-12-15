import Foundation
internal import EntrevoixFFI

/// Applies schema migrations that require coordinated changes across preference fields.
/// The rules live in the Rust core.
public enum PreferencesMigrator {
    /// When the core cannot migrate `input`, it is returned unchanged and `onFailure` runs, so
    /// the caller can log a fixed message (never the preferences: they hold prompts).
    public static func migrate(
        _ input: AppPreferences,
        localizedDefaultPrompt: String,
        onFailure: () -> Void = {}
    ) -> AppPreferences {
        FFIJSON.transform(input, {
            try preferencesMigrate(preferencesJson: $0, localizedDefaultPrompt: localizedDefaultPrompt)
        }, onFailure: onFailure)
    }
}
