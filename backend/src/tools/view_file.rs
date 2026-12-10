//! view_file — put an image or a PDF in front of the model: an attachment of the
//! thread by its id, or a file by its path.
//!
//! An attachment is read only when its threadId matches the invocation's, as with
//! `hydrate_attachment`. A path resolves against the thread's workspace and is read
//! through `files_for`, so the tool reads the file the shell sees, in the places the
//! file tools may use (`reject_path`). A path is accepted by its content: only an
//! image or a PDF header passes.

use std::collections::HashSet;
use std::sync::Arc;

use base64::Engine;
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::provider::{ToolResultContentPart, ToolResultOutput};
use crate::ai::{
    FilePart, ModelMessage, TextPart, Tool, ToolSet, UserContent, UserContentPart,
    UserModelMessage, execute_fn, to_model_output_fn, tool, zod_schema,
};
use crate::constants::MAX_FILE_SIZE_BYTES;
use crate::lib::execution_environments::get_execution_environment::files_for;
use crate::lib::execution_environments::workspace::resolve_workspace;
use crate::lib::telemetry::track_event;
use crate::services::attachment_service::{
    ATTACHMENT_SERVICE, is_bedrock_image_type, sniff_magic_bytes,
};
use crate::tools::attachments::expired_error;
use crate::tools::shell::file_access::reject_path;
use crate::tools::shell::workspace::{basename, resolve_path};

pub const VIEW_FILE_TOOL_NAME: &str = "view_file";

/// The tool's description, with the limits of the model that reads its result.
pub fn view_file_description(max_image_base64_bytes: Option<i64>) -> String {
    format!(
        "Look at an image or read a PDF: images and PDFs only. Give either attachmentId, for a file attached to a message, or path, for a file on disk. Images (PNG, JPEG, GIF, WebP) are returned inline for visual inspection; a PDF is attached to the conversation as a document you can read directly. An image can be at most {} MB and a PDF {} MB. Shrink a larger image with a shell command and view the smaller copy by path. Read text, code and data files with the shell tools, and put an attachment of another type on disk with hydrate_attachment.",
        megabytes(image_ceiling(max_image_base64_bytes)),
        megabytes(MAX_FILE_SIZE_BYTES)
    )
}

pub fn view_file_input_schema() -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "attachmentId": {
                "type": "string",
                "description": "The id of an image or PDF attachment (from the message metadata)."
            },
            "path": {
                "type": "string",
                "description": "The path of an image or PDF file. Relative paths resolve from the workspace root."
            }
        },
        "additionalProperties": false
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewFileInput {
    #[serde(default)]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewCategory {
    Image,
    Pdf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewFileSuccess {
    /// Always true.
    pub success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<String>,
    /// The resolved path of a file named by path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub filename: String,
    pub media_type: String,
    pub size_bytes: i64,
    pub category: ViewCategory,
    /// What actually happened, for the model. Bytes stay out of the tool's
    /// result — it is rendered into the persisted tool-call record (see
    /// `lib::tool_output_limiter`), so a base64 payload here would write
    /// megabytes into the message row. Images ride `to_model_output` (which
    /// loads bytes at prompt-conversion time); PDFs ride a registered
    /// user-message injection.
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewFileFailure {
    /// Always false.
    pub success: bool,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ViewFileResult {
    Success(ViewFileSuccess),
    Failure(ViewFileFailure),
}

/// Queues a message for injection into the running invocation at the next step
/// boundary.
pub type RegisterInjection = Arc<dyn Fn(ModelMessage) + Send + Sync>;

#[derive(Clone, Default)]
pub struct ViewFileContext {
    /// Queues a message for injection into the running invocation at the next
    /// step boundary (`invoke`'s prepare step). PDFs need this: on Bedrock's
    /// Converse surface a document block is only legal in a *user* message —
    /// the converter rejects `file-data` inside a tool result — so the tool
    /// result stays text and the document follows as a user message.
    pub register_injection: Option<RegisterInjection>,
    /// Documents already injected in this invocation. An injection is re-spliced
    /// into every later step, so viewing the same PDF twice must not attach a
    /// second multi-MB copy.
    pub injected_document_ids: Option<Arc<Mutex<HashSet<String>>>>,
    /// The image limit of the model that reads the result
    /// (`LlmProvider::max_image_base64_bytes`).
    pub max_image_base64_bytes: Option<i64>,
    /// The thread's workspace, which a relative path resolves from.
    pub workspace: String,
}

/// The largest image the model takes, in raw bytes. A vendor counts its limit in
/// base64 bytes, four for every three raw bytes, and no image is larger than the
/// upload cap.
fn image_ceiling(max_image_base64_bytes: Option<i64>) -> i64 {
    max_image_base64_bytes.map_or(MAX_FILE_SIZE_BYTES, |limit| {
        (limit / 4 * 3).min(MAX_FILE_SIZE_BYTES)
    })
}

fn megabytes(bytes: i64) -> String {
    format!("{:.2}", bytes as f64 / 1_000_000.0)
}

/// The file a call names.
enum Source {
    Attachment(String),
    /// Resolved against the workspace.
    Path(String),
}

impl Source {
    /// The id a PDF is claimed under, so each document is injected once per invocation.
    fn key(&self) -> &str {
        match self {
            Source::Attachment(id) | Source::Path(id) => id,
        }
    }

    fn props(&self, agent_id: &str) -> Vec<(&'static str, String)> {
        let mut props = vec![("agent.id", agent_id.to_string())];
        match self {
            Source::Attachment(id) => {
                props.push(("file.source", "attachment".to_string()));
                props.push(("attachment.id", id.clone()));
            }
            Source::Path(_) => props.push(("file.source", "path".to_string())),
        }
        props
    }

    /// Where the model reads a file this tool does not show.
    fn shell_hint(&self) -> &'static str {
        match self {
            Source::Attachment(_) => {
                "Use hydrate_attachment to write it to disk and inspect it with shell tools"
            }
            Source::Path(_) => "Inspect it with shell tools",
        }
    }

    /// How the model gets an image small enough to view.
    fn shrink_hint(&self) -> &'static str {
        match self {
            Source::Attachment(_) => {
                "Write it to disk with hydrate_attachment, shrink it with a shell command, and view the smaller copy by path"
            }
            Source::Path(_) => "Shrink it with a shell command and view the smaller copy by path",
        }
    }

    /// How the model's note names the file it attached.
    fn label(&self) -> String {
        match self {
            Source::Attachment(id) => format!("id={id}"),
            Source::Path(path) => path.clone(),
        }
    }
}

/// The file a call resolved to, with its bytes. An image's bytes are loaded again in
/// `to_model_output`; this read makes expired content a clear tool error.
struct Found {
    filename: String,
    media_type: String,
    size_bytes: i64,
    bytes: Vec<u8>,
}

fn props(pairs: Vec<(&str, String)>) -> Option<IndexMap<String, String>> {
    Some(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// `file view failed`, and the refusal the model reads.
fn view_failed(user_id: &str, agent_id: &str, source: &Source, error: &str) -> ViewFileResult {
    track_event(
        "file view failed",
        Some(user_id),
        props(source.props(agent_id)),
    );
    ViewFileResult::Failure(ViewFileFailure {
        success: false,
        error: error.to_string(),
    })
}

/// `file viewed` for a view that went to the model.
fn track_viewed(user_id: &str, agent_id: &str, source: &Source, found: &Found, category: &str) {
    let mut pairs = source.props(agent_id);
    pairs.extend([
        ("file.category", category.to_string()),
        ("file.media_type", found.media_type.clone()),
        ("file.size_bytes", found.size_bytes.to_string()),
    ]);
    track_event("file viewed", Some(user_id), props(pairs));
}

/// The attachment of this thread, or the refusal the model reads.
async fn find_attachment(
    id: &str,
    thread_id: Option<&str>,
) -> anyhow::Result<Result<Found, String>> {
    let not_found = || Err("Attachment not found.".to_string());
    let Some(thread_id) = thread_id else {
        return Ok(not_found());
    };
    let row = ATTACHMENT_SERVICE.get_by_id(id).await?;
    let Some(row) = row.filter(|r| r.thread_id.as_deref() == Some(thread_id)) else {
        return Ok(not_found());
    };
    let Some(bytes) = ATTACHMENT_SERVICE.load_bytes(&row).await? else {
        return Ok(Err(expired_error(&row.filename)));
    };
    Ok(Ok(Found {
        filename: row.filename,
        media_type: row.media_type,
        size_bytes: row.size_bytes,
        bytes,
    }))
}

/// The file at `full_path`, typed by its content, or the refusal the model reads.
async fn find_file(full_path: &str, workspace: &str) -> Result<Found, String> {
    if let Some(error) = reject_path(full_path, workspace) {
        return Err(error);
    }
    let files = files_for(full_path);
    let stat = files
        .stat(full_path)
        .await
        .map_err(|err| format!("Cannot read {full_path}: {err}"))?;
    if stat.is_directory {
        return Err(format!("{full_path} is a directory."));
    }
    let size_bytes = stat.size as i64;
    if size_bytes > MAX_FILE_SIZE_BYTES {
        return Err(format!(
            "File exceeds the {} MB size limit for inline viewing. Shrink an image with a shell command and view the smaller copy by path, or inspect the file with shell tools.",
            megabytes(MAX_FILE_SIZE_BYTES)
        ));
    }
    let bytes = files
        .read_bytes(full_path)
        .await
        .map_err(|err| format!("Cannot read {full_path}: {err}"))?;
    let media_type = sniff_magic_bytes(&bytes).unwrap_or("application/octet-stream");
    Ok(Found {
        filename: basename(full_path).to_string(),
        media_type: media_type.to_string(),
        size_bytes: bytes.len() as i64,
        bytes,
    })
}

/// View an image inline, or attach a PDF to the turn as a document. A step's tool
/// calls run concurrently, so a PDF is claimed and injected with no await between
/// the two: two parallel calls for one document inject one copy. Emits `file viewed`
/// or `file view failed`.
pub async fn run_view_file(
    input: ViewFileInput,
    user_id: &str,
    agent_id: &str,
    thread_id: Option<&str>,
    ctx: ViewFileContext,
) -> anyhow::Result<ViewFileResult> {
    let source = match (input.attachment_id, input.path) {
        (Some(id), None) => Source::Attachment(id),
        (None, Some(path)) => Source::Path(resolve_path(&ctx.workspace, &path)),
        _ => {
            return Ok(ViewFileResult::Failure(ViewFileFailure {
                success: false,
                error: "Give exactly one of attachmentId and path.".to_string(),
            }));
        }
    };
    let found = match &source {
        Source::Attachment(id) => find_attachment(id, thread_id).await?,
        Source::Path(full_path) => find_file(full_path, &ctx.workspace).await,
    };
    let found = match found {
        Ok(found) => found,
        Err(error) => return Ok(view_failed(user_id, agent_id, &source, &error)),
    };

    let is_pdf = found.media_type == "application/pdf" && ctx.register_injection.is_some();
    if !is_bedrock_image_type(&found.media_type) && !is_pdf {
        let error = format!(
            "This file type cannot be viewed inline. {}.",
            source.shell_hint()
        );
        return Ok(view_failed(user_id, agent_id, &source, &error));
    }

    // PDFs: the upload cap is the proven bound for user-message file parts.
    let ceiling = if is_pdf {
        MAX_FILE_SIZE_BYTES
    } else {
        image_ceiling(ctx.max_image_base64_bytes)
    };
    if found.size_bytes > ceiling {
        let error = if is_pdf {
            format!(
                "Document exceeds the {} MB size limit for inline viewing. {} (e.g. pdftotext).",
                megabytes(ceiling),
                source.shell_hint()
            )
        } else {
            format!(
                "Image exceeds the {} MB size limit for inline viewing. {}.",
                megabytes(ceiling),
                source.shrink_hint()
            )
        };
        return Ok(view_failed(user_id, agent_id, &source, &error));
    }

    let success = |found: &Found, category: ViewCategory, note: String| {
        ViewFileResult::Success(ViewFileSuccess {
            success: true,
            attachment_id: match &source {
                Source::Attachment(id) => Some(id.clone()),
                Source::Path(_) => None,
            },
            path: match &source {
                Source::Path(path) => Some(path.clone()),
                Source::Attachment(_) => None,
            },
            filename: found.filename.clone(),
            media_type: found.media_type.clone(),
            size_bytes: found.size_bytes,
            category,
            note,
        })
    };

    if !is_pdf {
        track_viewed(user_id, agent_id, &source, &found, "image");
        // Turn-scoped for the same reason as the PDF note below.
        let note = format!(
            "Image \"{}\" is attached to this tool result for this turn. In a later turn, call view_file again if you need it back.",
            found.filename
        );
        return Ok(success(&found, ViewCategory::Image, note));
    }

    // Idempotent per invocation — the injected document is re-spliced into every
    // subsequent step, so it is still in view.
    if let Some(ids) = &ctx.injected_document_ids {
        let claimed = ids.lock().insert(source.key().to_string());
        if !claimed {
            let note = format!(
                "\"{}\" is already attached to this turn from an earlier view_file call — its content is still visible above.",
                found.filename
            );
            return Ok(success(&found, ViewCategory::Pdf, note));
        }
    }
    track_viewed(user_id, agent_id, &source, &found, "pdf");
    // Turn-scoped on purpose: this note is persisted into the tool-call record and
    // replayed verbatim in later turns' history — where no document follows.
    // Overclaiming here would invite confabulated answers later.
    let note = format!(
        "Attached \"{}\" as a document for this turn — its full content follows this tool result. In a later turn, call view_file again if you need it back.",
        found.filename
    );
    let result = success(&found, ViewCategory::Pdf, note);
    let register = ctx
        .register_injection
        .as_ref()
        .expect("a PDF is viewed only with a registrar");
    let citations = json!({ "bedrock": { "citations": { "enabled": true } } });
    register(ModelMessage::User(UserModelMessage {
        content: UserContent::Parts(vec![
            UserContentPart::File(FilePart {
                data: found.bytes.into(),
                filename: Some(found.filename.clone()),
                media_type: "application/pdf".to_string(),
                // Bedrock Converse text-extracts a document unless citations are
                // enabled; enabling them gives Claude the full visual pages. Other
                // providers ignore the bedrock namespace.
                provider_options: citations.as_object().cloned(),
            }),
            UserContentPart::Text(TextPart::new(format!(
                "[Document \"{}\" ({}) attached for analysis via view_file]",
                found.filename,
                source.label()
            ))),
        ]),
        provider_options: None,
    }));
    Ok(result)
}

/// The tool's result as the model sees it. Images ride the tool result as
/// multimodal content, their bytes loaded here — at prompt-conversion time — so
/// the (persisted, UI-visible) execute result stays metadata-sized. PDFs already
/// went out as a user-message injection, so their result is the plain note.
async fn view_model_output(output: Value) -> anyhow::Result<ToolResultOutput> {
    let shown = match serde_json::from_value::<ViewFileResult>(output.clone()) {
        Ok(ViewFileResult::Failure(failure)) => return Ok(ToolResultOutput::text(failure.error)),
        Ok(ViewFileResult::Success(shown)) if shown.category == ViewCategory::Image => shown,
        Ok(ViewFileResult::Success(shown)) => return Ok(ToolResultOutput::text(shown.note)),
        // An extension's result filter rewrites the result's text, and can leave plain
        // text or a result of no known shape.
        Err(_) => {
            let text = output
                .as_str()
                .map_or_else(|| output.to_string(), str::to_string);
            return Ok(ToolResultOutput::text(text));
        }
    };
    let bytes = match (&shown.attachment_id, &shown.path) {
        (Some(id), _) => match ATTACHMENT_SERVICE.get_by_id(id).await? {
            Some(row) => ATTACHMENT_SERVICE.load_bytes(&row).await?,
            None => None,
        },
        (None, Some(path)) => files_for(path).read_bytes(path).await.ok(),
        (None, None) => None,
    };
    let Some(bytes) = bytes else {
        // Gone between the tool call and this conversion — rare, benign.
        return Ok(ToolResultOutput::text(format!(
            "The content of \"{}\" is no longer available.",
            shown.filename
        )));
    };
    Ok(ToolResultOutput::Content {
        value: vec![
            ToolResultContentPart::Text {
                text: format!("[Viewing {}]", shown.filename),
                provider_options: None,
            },
            ToolResultContentPart::ImageData {
                data: base64::engine::general_purpose::STANDARD.encode(bytes),
                media_type: shown.media_type,
                provider_options: None,
            },
        ],
    })
}

/// `view_file`. Its model output holds an image as content (`[Viewing <name>]` and
/// the image data), loaded at prompt-conversion time; a failure or a PDF is its text.
/// `workspace_root` is the thread's root the shell tools resolve, so a relative path
/// names the same file for both.
pub fn get_view_file_tools(
    user_id: &str,
    agent_id: &str,
    thread_id: Option<&str>,
    workspace_root: Option<&str>,
    register_injection: Option<RegisterInjection>,
    max_image_base64_bytes: Option<i64>,
) -> ToolSet {
    let (user, agent) = (user_id.to_string(), agent_id.to_string());
    let thread = thread_id.map(str::to_string);
    let ctx = ViewFileContext {
        register_injection,
        injected_document_ids: Some(Arc::new(Mutex::new(HashSet::new()))),
        max_image_base64_bytes,
        workspace: resolve_workspace(workspace_root),
    };
    let mut tools = ToolSet::new();
    tools.insert(
        VIEW_FILE_TOOL_NAME.to_string(),
        tool(Tool {
            description: Some(view_file_description(max_image_base64_bytes)),
            input_schema: zod_schema(view_file_input_schema()),
            execute: Some(execute_fn(move |input, _| {
                let (user, agent, thread, ctx) =
                    (user.clone(), agent.clone(), thread.clone(), ctx.clone());
                async move {
                    let input: ViewFileInput = serde_json::from_value(input)?;
                    let result =
                        run_view_file(input, &user, &agent, thread.as_deref(), ctx).await?;
                    Ok(serde_json::to_value(result)?)
                }
            })),
            to_model_output: Some(to_model_output_fn(|options| {
                view_model_output(options.output)
            })),
            ..Default::default()
        }),
    );
    tools
}

#[cfg(test)]
#[path = "view_file_tests.rs"]
mod tests;
