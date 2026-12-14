use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InterfaceLanguage {
    #[default]
    Automatic,
    English,
    French,
}

impl InterfaceLanguage {
    pub const ALL: [Self; 3] = [Self::Automatic, Self::English, Self::French];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanupPromptMode {
    LocalizedDefault,
    Custom,
    LegacyDefaultPendingChoice,
}

macro_rules! transcription_languages {
    ($($case:ident = $code:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum TranscriptionLanguage {
            #[default]
            #[serde(rename = "automatic")]
            Automatic,
            $(#[serde(rename = $code)] $case,)+
        }

        impl TranscriptionLanguage {
            pub const ALL: &[Self] = &[Self::Automatic, $(Self::$case),+];

            /// The stored raw value: `"automatic"` or an ISO 639-1 code.
            pub fn raw_value(self) -> &'static str {
                match self {
                    Self::Automatic => "automatic",
                    $(Self::$case => $code,)+
                }
            }
        }
    };
}

transcription_languages! {
    Arabic = "ar",
    Chinese = "zh",
    Dutch = "nl",
    English = "en",
    French = "fr",
    German = "de",
    Hindi = "hi",
    Indonesian = "id",
    Italian = "it",
    Japanese = "ja",
    Korean = "ko",
    Polish = "pl",
    Portuguese = "pt",
    Russian = "ru",
    Spanish = "es",
    Turkish = "tr",
    Ukrainian = "uk",
    Vietnamese = "vi",
}

impl TranscriptionLanguage {
    pub fn api_code(self) -> Option<&'static str> {
        (self != Self::Automatic).then(|| self.raw_value())
    }

    pub fn selectable_cases() -> impl Iterator<Item = Self> {
        Self::ALL
            .iter()
            .copied()
            .filter(|language| *language != Self::Automatic)
    }

    /// Accepts region-qualified or legacy codes (`de-DE`, `fr_FR`); unknown codes become automatic.
    pub fn from_legacy_code(legacy_code: &str) -> Self {
        let normalized = legacy_code.trim().to_lowercase().replace('_', "-");
        let base_code = normalized
            .split('-')
            .find(|part| !part.is_empty())
            .unwrap_or(&normalized);
        Self::ALL
            .iter()
            .copied()
            .find(|language| language.raw_value() == base_code)
            .unwrap_or(Self::Automatic)
    }
}
