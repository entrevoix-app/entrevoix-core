use super::{AppPreferences, CleanupPrompt, CleanupPromptMode, CleanupTransformationSelection};

const DEFAULT_PROMPT_NAME: &str = "Standard";
const DEFAULT_PROMPT_ICON: &str = "wand.and.stars";

/// Schema migrations that need coordinated changes across preference fields. Decoding
/// stays tolerant; this runs after decoding and before the application uses the values.
pub struct PreferencesMigrator;

impl PreferencesMigrator {
    pub fn migrate(input: &AppPreferences, localized_default_prompt: &str) -> AppPreferences {
        let localized_default = || {
            CleanupPrompt::with_id(
                AppPreferences::DEFAULT_CLEANUP_PROMPT_ID,
                DEFAULT_PROMPT_NAME,
                DEFAULT_PROMPT_ICON,
                localized_default_prompt,
            )
        };
        let mut preferences = input.clone();
        let source_schema_version = input.schema_version;

        if source_schema_version < AppPreferences::CURRENT_SCHEMA_VERSION {
            preferences.schema_version = AppPreferences::CURRENT_SCHEMA_VERSION;
        }

        if source_schema_version < 6 {
            let was_localized = input.cleanup_prompt_mode != CleanupPromptMode::Custom;
            let migrated = if was_localized {
                localized_default()
            } else {
                let mut migrated = input.cleanup_prompts.first().cloned().unwrap_or_else(|| {
                    CleanupPrompt::new(
                        "Existing Prompt",
                        "text.badge.checkmark",
                        &input.cleanup_prompt,
                    )
                });
                "Existing Prompt".clone_into(&mut migrated.name);
                migrated
            };
            preferences.active_cleanup_selection =
                Some(CleanupTransformationSelection::Prompt(migrated.id));
            preferences.cleanup_prompts = vec![migrated];
        }

        if source_schema_version < 12 {
            if preferences.cleanup_prompt_mode == CleanupPromptMode::LocalizedDefault
                && let [existing_default] = preferences.cleanup_prompts.as_slice()
                && existing_default.name == DEFAULT_PROMPT_NAME
                && existing_default.system_image_name == DEFAULT_PROMPT_ICON
            {
                let existing_id = existing_default.id;
                preferences.cleanup_prompts = vec![localized_default()];
                if preferences.active_cleanup_selection
                    == Some(CleanupTransformationSelection::Prompt(existing_id))
                {
                    preferences.active_cleanup_selection =
                        Some(CleanupTransformationSelection::Prompt(
                            AppPreferences::DEFAULT_CLEANUP_PROMPT_ID,
                        ));
                }
            }
            if preferences.active_cleanup_selection.is_none()
                && let Some(first_prompt) = preferences.cleanup_prompts.first()
            {
                preferences.active_cleanup_selection =
                    Some(CleanupTransformationSelection::Prompt(first_prompt.id));
            }
        }

        preferences.normalize_cleanup_selection();

        if source_schema_version == AppPreferences::CURRENT_SCHEMA_VERSION
            && !input.has_completed_onboarding
            && input.cleanup_prompt_mode == CleanupPromptMode::LocalizedDefault
            && let [only_prompt] = preferences.cleanup_prompts.as_slice()
            && only_prompt.instructions == AppPreferences::DEFAULT_CLEANUP_PROMPT
        {
            preferences.cleanup_prompts = vec![localized_default()];
            preferences.active_cleanup_selection = Some(CleanupTransformationSelection::Prompt(
                AppPreferences::DEFAULT_CLEANUP_PROMPT_ID,
            ));
        }

        preferences
    }
}
