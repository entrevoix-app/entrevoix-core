use serde::{Deserialize, Serialize};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;

use super::json::{upper_uuid, upper_uuids};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanupApiFormat {
    #[default]
    Responses,
    ChatCompletions,
    AnthropicMessages,
}

impl CleanupApiFormat {
    pub const ALL: [Self; 3] = [
        Self::Responses,
        Self::ChatCompletions,
        Self::AnthropicMessages,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanupFailurePolicy {
    #[default]
    UseRawTranscript,
    Stop,
}

impl CleanupFailurePolicy {
    pub const ALL: [Self; 2] = [Self::UseRawTranscript, Self::Stop];
}

// Field order is alphabetical so the prompt export's pretty output has sorted keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupPrompt {
    #[serde(serialize_with = "upper_uuid")]
    pub id: Uuid,
    pub instructions: String,
    pub name: String,
    pub system_image_name: String,
}

impl CleanupPrompt {
    pub const ALLOWED_SYSTEM_IMAGE_NAMES: [&str; 10] = [
        "wand.and.stars",
        "sparkles",
        "text.badge.checkmark",
        "doc.text",
        "envelope",
        "message",
        "briefcase",
        "graduationcap",
        "terminal",
        "quote.bubble",
    ];

    /// A prompt with a fresh identifier.
    pub fn new(
        name: impl Into<String>,
        system_image_name: impl Into<String>,
        instructions: impl Into<String>,
    ) -> Self {
        Self::with_id(Uuid::new_v4(), name, system_image_name, instructions)
    }

    pub fn with_id(
        id: Uuid,
        name: impl Into<String>,
        system_image_name: impl Into<String>,
        instructions: impl Into<String>,
    ) -> Self {
        Self {
            id,
            instructions: instructions.into(),
            name: name.into(),
            system_image_name: system_image_name.into(),
        }
    }
}

/// A reusable, ordered transformation made of references to saved cleanup prompts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupWorkflow {
    #[serde(serialize_with = "upper_uuid")]
    pub id: Uuid,
    pub name: String,
    #[serde(rename = "promptIDs", serialize_with = "upper_uuids")]
    pub prompt_ids: Vec<Uuid>,
}

impl CleanupWorkflow {
    pub fn new(name: impl Into<String>, prompt_ids: Vec<Uuid>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            prompt_ids,
        }
    }

    pub fn is_valid(&self) -> bool {
        !self.prompt_ids.is_empty()
    }
}

/// The single cleanup transformation selected for a future dictation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "SelectionWire", into = "SelectionWire")]
pub enum CleanupTransformationSelection {
    Prompt(Uuid),
    Workflow(Uuid),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum SelectionWire {
    Prompt {
        #[serde(rename = "_0", serialize_with = "upper_uuid")]
        id: Uuid,
    },
    Workflow {
        #[serde(rename = "_0", serialize_with = "upper_uuid")]
        id: Uuid,
    },
}

impl From<SelectionWire> for CleanupTransformationSelection {
    fn from(wire: SelectionWire) -> Self {
        match wire {
            SelectionWire::Prompt { id } => Self::Prompt(id),
            SelectionWire::Workflow { id } => Self::Workflow(id),
        }
    }
}

impl From<CleanupTransformationSelection> for SelectionWire {
    fn from(selection: CleanupTransformationSelection) -> Self {
        match selection {
            CleanupTransformationSelection::Prompt(id) => Self::Prompt { id },
            CleanupTransformationSelection::Workflow(id) => Self::Workflow { id },
        }
    }
}

/// The synchronizable prompt and workflow library, excluding device-local selection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupLibrary {
    pub prompts: Vec<CleanupPrompt>,
    pub workflows: Vec<CleanupWorkflow>,
}

/// A granular change to a cleanup library suitable for cross-device synchronization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanupLibraryMutation {
    SavePrompt(CleanupPrompt),
    DeletePrompt(Uuid),
    SaveWorkflow(CleanupWorkflow),
    DeleteWorkflow(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CleanupPromptImportError {
    #[error("The prompt file could not be read.")]
    UnreadableFile,
    #[error("The prompt file is invalid.")]
    InvalidFile,
    #[error("The prompt file format is not supported.")]
    UnsupportedFormat,
    #[error("The prompt file version is not supported.")]
    UnsupportedVersion,
}

/// A portable, versioned representation of a cleanup prompt library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupPromptExport {
    pub format: String,
    pub prompts: Vec<CleanupPrompt>,
    pub version: i64,
}

impl CleanupPromptExport {
    pub const FORMAT_IDENTIFIER: &str = "entrevoix.cleanup-prompts";
    pub const CURRENT_VERSION: i64 = 1;

    pub fn new(prompts: Vec<CleanupPrompt>) -> Self {
        Self {
            format: Self::FORMAT_IDENTIFIER.to_owned(),
            prompts,
            version: Self::CURRENT_VERSION,
        }
    }

    /// Pretty-printed with sorted keys, byte-compatible with Foundation's output.
    pub fn encoded_json(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut serializer =
            serde_json::Serializer::with_formatter(&mut out, FoundationPrettyFormatter::default());
        self.serialize(&mut serializer)
            .expect("prompt export always serializes");
        out
    }

    pub fn decoded_json(data: &[u8]) -> Result<Self, CleanupPromptImportError> {
        let exported: Self =
            serde_json::from_slice(data).map_err(|_| CleanupPromptImportError::InvalidFile)?;
        if exported.format != Self::FORMAT_IDENTIFIER {
            return Err(CleanupPromptImportError::UnsupportedFormat);
        }
        if exported.version != Self::CURRENT_VERSION {
            return Err(CleanupPromptImportError::UnsupportedVersion);
        }
        Ok(exported)
    }
}

/// serde_json's pretty formatter, but with Foundation's `" : "` key separator and `\/`
/// slash escaping (`JSONEncoder` without `.withoutEscapingSlashes`).
#[derive(Default)]
struct FoundationPrettyFormatter(serde_json::ser::PrettyFormatter<'static>);

impl serde_json::ser::Formatter for FoundationPrettyFormatter {
    fn begin_array<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.begin_array(w)
    }
    fn end_array<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_array(w)
    }
    fn begin_array_value<W: ?Sized + std::io::Write>(
        &mut self,
        w: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.0.begin_array_value(w, first)
    }
    fn end_array_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_array_value(w)
    }
    fn begin_object<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.begin_object(w)
    }
    fn end_object<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_object(w)
    }
    fn begin_object_key<W: ?Sized + std::io::Write>(
        &mut self,
        w: &mut W,
        first: bool,
    ) -> std::io::Result<()> {
        self.0.begin_object_key(w, first)
    }
    fn begin_object_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        w.write_all(b" : ")
    }
    fn end_object_value<W: ?Sized + std::io::Write>(&mut self, w: &mut W) -> std::io::Result<()> {
        self.0.end_object_value(w)
    }
    fn write_string_fragment<W: ?Sized + std::io::Write>(
        &mut self,
        w: &mut W,
        fragment: &str,
    ) -> std::io::Result<()> {
        for (index, part) in fragment.split('/').enumerate() {
            if index > 0 {
                w.write_all(b"\\/")?;
            }
            w.write_all(part.as_bytes())?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CleanupPromptValidationError {
    #[error("The prompt name is empty.")]
    EmptyName,
    #[error("Another prompt already uses this name.")]
    DuplicateName,
    #[error("The prompt instructions are empty.")]
    EmptyInstructions,
    #[error("The prompt icon is not supported.")]
    InvalidIcon,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupPromptImportResult {
    pub imported_prompts: Vec<CleanupPrompt>,
    pub skipped_count: usize,
}

pub struct CleanupPromptLibrary;

impl CleanupPromptLibrary {
    pub fn validated_saving(
        prompt: &CleanupPrompt,
        prompts: &[CleanupPrompt],
    ) -> Result<CleanupPrompt, CleanupPromptValidationError> {
        let name = prompt.name.trim();
        if name.is_empty() {
            return Err(CleanupPromptValidationError::EmptyName);
        }
        if prompt.instructions.trim().is_empty() {
            return Err(CleanupPromptValidationError::EmptyInstructions);
        }
        if !CleanupPrompt::ALLOWED_SYSTEM_IMAGE_NAMES.contains(&prompt.system_image_name.as_str()) {
            return Err(CleanupPromptValidationError::InvalidIcon);
        }
        let target = normalized_name(name);
        if prompts
            .iter()
            .any(|other| other.id != prompt.id && normalized_name(&other.name) == target)
        {
            return Err(CleanupPromptValidationError::DuplicateName);
        }
        Ok(CleanupPrompt {
            name: name.to_owned(),
            ..prompt.clone()
        })
    }

    /// Merges valid prompts; an imported prompt whose id is taken gets a fresh id.
    pub fn importing(
        imported_prompts: &[CleanupPrompt],
        existing_prompts: &[CleanupPrompt],
    ) -> CleanupPromptImportResult {
        let mut accepted = existing_prompts.to_vec();
        let mut imported = Vec::new();
        let mut skipped_count = 0;
        for source in imported_prompts {
            let candidate = if accepted.iter().any(|prompt| prompt.id == source.id) {
                CleanupPrompt {
                    id: Uuid::new_v4(),
                    ..source.clone()
                }
            } else {
                source.clone()
            };
            match Self::validated_saving(&candidate, &accepted) {
                Ok(prompt) => {
                    accepted.push(prompt.clone());
                    imported.push(prompt);
                }
                Err(_) => skipped_count += 1,
            }
        }
        CleanupPromptImportResult {
            imported_prompts: imported,
            skipped_count,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CleanupWorkflowValidationError {
    #[error("The workflow name is empty.")]
    EmptyName,
    #[error("Another workflow already uses this name.")]
    DuplicateName,
    #[error("The workflow has no steps.")]
    EmptyWorkflow,
    #[error("The workflow references a missing prompt.")]
    MissingPrompt,
}

pub struct CleanupWorkflowLibrary;

impl CleanupWorkflowLibrary {
    pub fn validated_saving(
        workflow: &CleanupWorkflow,
        workflows: &[CleanupWorkflow],
        prompts: &[CleanupPrompt],
    ) -> Result<CleanupWorkflow, CleanupWorkflowValidationError> {
        // Swift `PromptLibraryStore.saveWorkflow` checks references before anything else.
        if !workflow
            .prompt_ids
            .iter()
            .all(|id| prompts.iter().any(|prompt| prompt.id == *id))
        {
            return Err(CleanupWorkflowValidationError::MissingPrompt);
        }
        let name = workflow.name.trim();
        if name.is_empty() {
            return Err(CleanupWorkflowValidationError::EmptyName);
        }
        if workflow.prompt_ids.is_empty() {
            return Err(CleanupWorkflowValidationError::EmptyWorkflow);
        }
        let target = normalized_name(name);
        if workflows
            .iter()
            .any(|other| other.id != workflow.id && normalized_name(&other.name) == target)
        {
            return Err(CleanupWorkflowValidationError::DuplicateName);
        }
        Ok(CleanupWorkflow {
            name: name.to_owned(),
            ..workflow.clone()
        })
    }
}

/// Whitespace-, case- and diacritic-insensitive form of a library name.
fn normalized_name(value: &str) -> String {
    value
        .nfd()
        .filter(|c| !c.is_whitespace() && !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}
