//! `share_text { name, content | output_id, media_type? }`: give the person a **text file** the
//! agent wrote, or a long result it kept, as a download.
//!
//! A folder agent has no workspace to write a file in, so the file's bytes are the model's own
//! words (`content`) or an output the run kept (`output_id`, read back with `read_output`).
//! The file is shared like every file of an agent ([`Artifact::file`]) while it fits the inline
//! limit, and **by reference** (`uploads/v1`, [`FileUploads`]) when it is over the threshold: the
//! bytes go straight to the bucket and the run holds only the upload's id, never the bytes. With
//! no upload target (no message activated `uploads/v1`, or no grant) a file over the threshold is
//! refused with a sentence the model reads, never put inline.
//!
//! Offered only when a folder's `tools:` names it (it is not one of the lean default tools).

use adam_llm_agent::{
    Artifact, StepStyle, Tool, ToolAccess, ToolCtx, ToolError, ToolOutput, parse_args,
};
use adam_mcp::{DynFileUploads, send_by_reference};
use adam_model::ToolSpec;
use adam_runtime::{MAX_ARTIFACT_FILE_BYTES, safe_file_name};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

/// The name of the tool that shares a text file.
pub const SHARE_TEXT: &str = "share_text";

/// The media types a text file may be shared as: text a person reads or a program parses, nothing
/// a screen would run.
const MEDIA_TYPES: [&str; 4] = [
    "text/plain",
    "text/markdown",
    "text/csv",
    "application/json",
];

/// The most a file sent by reference may be, as the inline threshold's own ceiling (256 MiB).
const MAX_UPLOADED_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    name: String,
    content: Option<String>,
    output_id: Option<String>,
    media_type: Option<String>,
}

/// `share_text`. Made by [`Ui::share_text`](crate::Ui::share_text).
#[derive(Clone)]
pub struct ShareText {
    uploads: DynFileUploads,
}

impl std::fmt::Debug for ShareText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareText").finish_non_exhaustive()
    }
}

impl ShareText {
    pub(crate) fn new(uploads: DynFileUploads) -> Self {
        Self { uploads }
    }
}

/// The media type a file is shared as: the one asked for, else the one its extension says.
fn media_type_of(asked: Option<&str>, filename: &str) -> Result<&'static str, String> {
    let asked = match asked {
        Some(asked) => asked.trim().to_ascii_lowercase(),
        None => match filename
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
        {
            Some(e) if e == "md" => "text/markdown".to_owned(),
            Some(e) if e == "csv" => "text/csv".to_owned(),
            Some(e) if e == "json" => "application/json".to_owned(),
            _ => "text/plain".to_owned(),
        },
    };
    MEDIA_TYPES
        .iter()
        .find(|known| **known == asked)
        .copied()
        .ok_or_else(|| {
            format!(
                "`media_type` must be one of {}: this tool shares text only",
                MEDIA_TYPES.join(", ")
            )
        })
}

#[async_trait]
impl Tool for ShareText {
    /// Reads what the run kept and sends a copy: it changes nothing the turn's other calls read.
    fn access(&self, _args: &Value) -> ToolAccess {
        ToolAccess::Independent
    }

    /// The step of a call is called "Share a file".
    fn step_style(&self) -> StepStyle {
        StepStyle::default().with_label("Share a file")
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SHARE_TEXT.to_owned(),
            description: "Give the person a text file to keep: a report, an export, a CSV, a long \
                result. Pass its `content`, or the `output_id` of a long result you were told is \
                kept, and a file `name` (`report.md`). A file over the size the conversation sends \
                inline goes to the file store, and the person still gets it as a download. Do not \
                paste its text in your reply too; say in a sentence what it is."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string", "description": "The file's name, with its extension"},
                    "content": {"type": "string", "description": "The file's text"},
                    "output_id": {"type": "string", "description": "A kept output (`o-` and 16 hex digits) to share instead of `content`"},
                    "media_type": {"type": "string", "enum": MEDIA_TYPES, "description": "By default from the name's extension, else text/plain"}
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let args: Args = match parse_args(SHARE_TEXT, args) {
            Ok(args) => args,
            Err(refusal) => return Ok(refusal),
        };
        let Some(filename) = safe_file_name(&args.name) else {
            return Ok(ToolOutput::error(
                "`name` must be a file name (letters, digits, `.`, `_` and `-`)",
            ));
        };
        let media_type = match media_type_of(args.media_type.as_deref(), &filename) {
            Ok(media_type) => media_type,
            Err(why) => return Ok(ToolOutput::error(why)),
        };
        let text = match (args.content, args.output_id) {
            (Some(content), None) => content,
            (None, Some(id)) => match ctx.kept_text(&id) {
                Some(kept) => kept.to_owned(),
                None => {
                    return Ok(ToolOutput::error(format!(
                        "no kept output `{id}` here: share its text with `content`, or read it \
                         with read_output first"
                    )));
                }
            },
            _ => {
                return Ok(ToolOutput::error(
                    "give exactly one of `content` and `output_id`",
                ));
            }
        };
        if text.is_empty() {
            return Ok(ToolOutput::error("the file would be empty"));
        }
        // What the process hides is scrubbed out before the file is hashed, sent or kept.
        let bytes = ctx.scrub(&text).into_bytes();
        let len = bytes.len() as u64;
        let inline_max = self.uploads.threshold().min(MAX_ARTIFACT_FILE_BYTES as u64);
        let artifact = if len <= inline_max {
            match Artifact::file(filename.clone(), media_type, filename, bytes) {
                Ok(artifact) => artifact,
                Err(e) => return Ok(ToolOutput::error(e.to_string())),
            }
        } else {
            // Over the threshold: by reference, or not at all.
            let max = match self.uploads.available(ctx.context_map()) {
                Ok(max) => max.map_or(MAX_UPLOADED_BYTES, |m| m.min(MAX_UPLOADED_BYTES)),
                Err(why) => {
                    return Ok(ToolOutput::error(format!(
                        "`{filename}` is {len} bytes: too large to share inline (over {inline_max} \
                         bytes) and uploads are not available ({why}). Make it smaller or tell the \
                         person it is too big to share"
                    )));
                }
            };
            if len > max {
                return Ok(ToolOutput::error(format!(
                    "`{filename}` is {len} bytes, over the {max} bytes an upload may be here: make \
                     it smaller or tell the person it is too big to share"
                )));
            }
            match send_by_reference(
                self.uploads.as_ref(),
                ctx,
                filename.clone(),
                media_type.to_owned(),
                filename,
                bytes,
            )
            .await
            {
                Ok(artifact) => artifact,
                Err(refused) => return Ok(ToolOutput::error(refused)),
            }
        };
        let line = match &artifact.file {
            Some(_) => artifact.shared_line(),
            None => artifact.by_reference_line(),
        };
        Ok(ToolOutput::text(line).with_artifact(artifact))
    }
}
