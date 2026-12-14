use serde::{Deserialize, Serialize};

/// A stable input-device reference kept in preferences. Identity is the UID only.
#[derive(Clone, Debug, Eq, Serialize, Deserialize)]
pub struct AudioInputDeviceReference {
    /// The platform device UID, which survives device-ID changes across launches.
    pub uid: String,
    /// The last name the system reported, used to label a disconnected selection.
    pub name: String,
}

impl AudioInputDeviceReference {
    pub fn new(uid: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            uid: uid.into(),
            name: name.into(),
        }
    }

    pub fn id(&self) -> &str {
        &self.uid
    }
}

impl PartialEq for AudioInputDeviceReference {
    fn eq(&self, other: &Self) -> bool {
        self.uid == other.uid
    }
}

impl std::hash::Hash for AudioInputDeviceReference {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.uid.hash(state);
    }
}

/// The audio input behavior used for the next recording.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "AudioInputSelectionWire", into = "AudioInputSelectionWire")]
pub enum AudioInputSelection {
    /// Follow the system default input device.
    #[default]
    SystemDefault,
    /// Always try this particular input device before considering the default.
    Device(AudioInputDeviceReference),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum AudioInputSelectionWire {
    SystemDefault {},
    Device {
        #[serde(rename = "_0")]
        device: AudioInputDeviceReference,
    },
}

impl From<AudioInputSelectionWire> for AudioInputSelection {
    fn from(wire: AudioInputSelectionWire) -> Self {
        match wire {
            AudioInputSelectionWire::SystemDefault {} => Self::SystemDefault,
            AudioInputSelectionWire::Device { device } => Self::Device(device),
        }
    }
}

impl From<AudioInputSelection> for AudioInputSelectionWire {
    fn from(selection: AudioInputSelection) -> Self {
        match selection {
            AudioInputSelection::SystemDefault => Self::SystemDefault {},
            AudioInputSelection::Device(device) => Self::Device { device },
        }
    }
}

/// The current input-device view used by the presentation layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioInputDeviceSnapshot {
    pub devices: Vec<AudioInputDeviceReference>,
    pub default_device_uid: Option<String>,
}

/// The effective input behavior after an audio recorder starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioInputStartResult {
    RequestedInput,
    FellBackToSystemDefault,
}

/// The container used when uploading a completed dictation to a remote speech-to-text
/// provider. Recording and silence trimming stay uncompressed WAV regardless.
///
/// FLAC is no longer offered: a stored `"flac"` decodes as WAV and re-encodes as `"wav"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioUploadFormat {
    #[default]
    #[serde(rename = "wav", alias = "flac")]
    Wav,
    #[serde(rename = "m4aAAC")]
    M4aAac,
}

impl AudioUploadFormat {
    pub const ALL: [Self; 2] = [Self::Wav, Self::M4aAac];
}

impl From<AudioUploadFormat> for entrevoix_protocol::AudioUploadFormat {
    fn from(format: AudioUploadFormat) -> Self {
        match format {
            AudioUploadFormat::Wav => Self::Wav,
            AudioUploadFormat::M4aAac => Self::M4a,
        }
    }
}
