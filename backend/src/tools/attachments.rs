//! hydrate_attachment — write a stored attachment to the workspace so the agent
//! can inspect it with shell tools (file, hexdump, pdftotext, etc.).
//!
//! Security: strict RBAC via threadId — an attachment is only accessible if its
//! threadId matches the closed-over threadId of the invocation. This prevents
//! cross-thread data leakage even when the model hallucinates attachment ids.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ai::{Tool, ToolSet, execute_fn, tool, zod_schema};
use crate::lib::execution_environments::get_execution_environment::files_for;
use crate::lib::execution_environments::workspace::{path_resolve, resolve_workspace};
use crate::lib::media_store::sanitize_filename;
use crate::lib::telemetry::track_event;
use crate::services::attachment_service::{
    ATTACHMENT_SERVICE, attachment_retention, classify_media_type,
};

pub const HYDRATE_ATTACHMENT_DESCRIPTION: &str = "Make a message attachment available on the workspace filesystem. Attachment bytes are not on disk until you call this: the filename in the attachment stub is not a path, so shell tools (`cat`, `grep`, `jq`, `unzip`, `python`) will fail with 'no such file' until the file is hydrated. Returns the absolute path to the hydrated file — use that path in shell commands. Use it for text, code, archives and data files, and for any file you want to inspect with `file`, `pdftotext`, `exiftool` or `hexdump`.";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentIdInput {
    /// The id of the attachment (from the message metadata).
    pub attachment_id: String,
}

pub fn hydrate_attachment_input_schema() -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "attachmentId": {
                "type": "string",
                "description": "The id of the attachment to hydrate (from the message metadata)."
            }
        },
        "required": ["attachmentId"],
        "additionalProperties": false
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HydrateAttachmentSuccess {
    /// Always true.
    pub success: bool,
    pub path: String,
    pub filename: String,
    pub media_type: String,
    pub size_bytes: i64,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HydrateAttachmentFailure {
    /// Always false.
    pub success: bool,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HydrateAttachmentResult {
    Success(HydrateAttachmentSuccess),
    Failure(HydrateAttachmentFailure),
}

/// Telemetry props, in the order given.
fn props(pairs: &[(&str, String)]) -> Option<IndexMap<String, String>> {
    Some(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    )
}

/// `attachment hydrate failed`, and the refusal the model reads.
fn hydrate_failed(
    user_id: &str,
    agent_id: &str,
    attachment_id: &str,
    error: String,
) -> HydrateAttachmentResult {
    track_event(
        "attachment hydrate failed",
        Some(user_id),
        props(&[
            ("agent.id", agent_id.to_string()),
            ("attachment.id", attachment_id.to_string()),
        ]),
    );
    HydrateAttachmentResult::Failure(HydrateAttachmentFailure {
        success: false,
        error,
    })
}

/// The error for an attachment whose content the retention sweep removed.
pub(crate) fn expired_error(filename: &str) -> String {
    format!(
        "The content of \"{filename}\" has expired (attachments are kept for {}). Ask the user to share the file again if you need it.",
        attachment_retention()
    )
}

/// Write the attachment to `<workspace>/.attachments/<thread>/<attachment>/<name>`.
/// An attachment of another thread, an unknown one and one with no thread are
/// all `Attachment not found.`; expired content says how long attachments are
/// kept. Emits `attachment hydrated` or `attachment hydrate failed`.
pub async fn run_hydrate_attachment(
    input: AttachmentIdInput,
    user_id: &str,
    agent_id: &str,
    thread_id: Option<&str>,
    workspace_root: Option<&str>,
) -> anyhow::Result<HydrateAttachmentResult> {
    let attachment_id = input.attachment_id;
    let not_found = || "Attachment not found.".to_string();

    let Some(thread_id) = thread_id else {
        return Ok(hydrate_failed(
            user_id,
            agent_id,
            &attachment_id,
            not_found(),
        ));
    };

    let row = ATTACHMENT_SERVICE.get_by_id(&attachment_id).await?;
    let Some(row) = row.filter(|r| r.thread_id.as_deref() == Some(thread_id)) else {
        return Ok(hydrate_failed(
            user_id,
            agent_id,
            &attachment_id,
            not_found(),
        ));
    };

    let Some(bytes) = ATTACHMENT_SERVICE.load_bytes(&row).await? else {
        return Ok(hydrate_failed(
            user_id,
            agent_id,
            &attachment_id,
            expired_error(&row.filename),
        ));
    };

    let ws = resolve_workspace(workspace_root);
    let scratch_dir = path_resolve(&format!("{ws}/.attachments/{thread_id}/{attachment_id}"));
    files_for(&scratch_dir).mkdir(&scratch_dir).await?;

    let filename = sanitize_filename(&row.filename, &attachment_id);
    let dest_path = path_resolve(&format!("{scratch_dir}/{filename}"));

    // Final guard: resolved path must stay inside scratchDir
    if !dest_path.starts_with(&format!("{scratch_dir}/")) && dest_path != scratch_dir {
        return Ok(hydrate_failed(
            user_id,
            agent_id,
            &attachment_id,
            not_found(),
        ));
    }

    files_for(&dest_path)
        .write_bytes(&dest_path, &bytes)
        .await?;

    let category = classify_media_type(&row.media_type);
    track_event(
        "attachment hydrated",
        Some(user_id),
        props(&[
            ("agent.id", agent_id.to_string()),
            ("attachment.id", attachment_id.clone()),
            ("attachment.category", category.as_str().to_string()),
            ("attachment.size_bytes", row.size_bytes.to_string()),
        ]),
    );

    Ok(HydrateAttachmentResult::Success(HydrateAttachmentSuccess {
        success: true,
        hint: format!(
            "File written to {dest_path}. You can now inspect it with shell tools (e.g. file, cat, hexdump, pdftotext, exiftool)."
        ),
        path: dest_path,
        filename,
        media_type: row.media_type,
        size_bytes: row.size_bytes,
    }))
}

/// Reap stale scratch dirs under `<workspace_root>/.attachments/`.
/// Walks `<threadId>/<attachmentId>/` dirs and removes those whose mtime is
/// older than `older_than_ms`. Does NOT follow symlinks. Empty thread dirs are
/// removed too. Returns how many attachment dirs were removed; a dir that cannot
/// be removed fails the sweep.
pub async fn reap_scratch_dirs(
    workspace_root: Option<&str>,
    older_than_ms: i64,
) -> anyhow::Result<i64> {
    let ws = resolve_workspace(workspace_root);
    let base_dir = path_resolve(&format!("{ws}/.attachments"));

    let Ok(thread_dirs) = files_for(&base_dir).read_dir(&base_dir).await else {
        return Ok(0);
    };

    let cutoff = (crate::support::now_ms() - older_than_ms) as f64;
    let mut reaped = 0;

    for thread_dir in thread_dirs {
        let thread_path = path_resolve(&format!("{base_dir}/{}", thread_dir.name));
        let files = files_for(&thread_path);
        let is_dir = files
            .lstat(&thread_path)
            .await
            .is_ok_and(|stat| stat.is_directory);
        if !is_dir {
            continue;
        }

        let Ok(attachment_dirs) = files.read_dir(&thread_path).await else {
            continue;
        };

        for att_dir in attachment_dirs {
            let att_path = path_resolve(&format!("{thread_path}/{}", att_dir.name));
            let att_files = files_for(&att_path);
            let Ok(att_stat) = att_files.lstat(&att_path).await else {
                continue;
            };
            if !att_stat.is_directory {
                continue;
            }

            if att_stat.mtime_ms < cutoff {
                att_files.remove(&att_path).await?;
                reaped += 1;
            }
        }

        // Clean up empty thread dirs
        let empty = files
            .read_dir(&thread_path)
            .await
            .is_ok_and(|remaining| remaining.is_empty());
        if empty {
            let _ = files.remove_dir(&thread_path).await;
        }
    }

    Ok(reaped)
}

/// `hydrate_attachment`.
pub fn get_attachment_tools(
    user_id: &str,
    agent_id: &str,
    thread_id: Option<&str>,
    workspace_root: Option<&str>,
) -> ToolSet {
    let mut tools = ToolSet::new();

    let (user, agent) = (user_id.to_string(), agent_id.to_string());
    let thread = thread_id.map(str::to_string);
    let root = workspace_root.map(str::to_string);
    tools.insert(
        "hydrate_attachment".to_string(),
        tool(Tool {
            description: Some(HYDRATE_ATTACHMENT_DESCRIPTION.to_string()),
            input_schema: zod_schema(hydrate_attachment_input_schema()),
            execute: Some(execute_fn(move |input, _| {
                let (user, agent, thread, root) =
                    (user.clone(), agent.clone(), thread.clone(), root.clone());
                async move {
                    let input: AttachmentIdInput = serde_json::from_value(input)?;
                    let result = run_hydrate_attachment(
                        input,
                        &user,
                        &agent,
                        thread.as_deref(),
                        root.as_deref(),
                    )
                    .await?;
                    Ok(serde_json::to_value(result)?)
                }
            })),
            ..Default::default()
        }),
    );
    tools
}

#[cfg(test)]
pub(crate) mod tests {
    use diesel::prelude::*;

    use super::*;
    use crate::db::models::NewMessageAttachment;
    use crate::db::schema::message_attachments;

    const THREAD_ID: &str = "thread-001";
    const AGENT_ID: &str = "agent-001";
    const USER_ID: &str = "user-001";

    /// Stores an attachment of the test thread with its bytes in the legacy column,
    /// so `load_bytes` serves them without a media file. Returns its id.
    pub(crate) async fn insert(
        filename: &str,
        media_type: &str,
        data: Option<&[u8]>,
        size_bytes: Option<i64>,
        thread_id: &str,
    ) -> String {
        let size = size_bytes.unwrap_or(data.map_or(1024, |d| d.len() as i64));
        let mut row = NewMessageAttachment::new(filename, media_type, size, "text", "web");
        row.thread_id = Some(thread_id.to_string());
        row.data = data.map(<[u8]>::to_vec);
        let id = row.id.clone();
        crate::db::run(move |conn| {
            diesel::insert_into(message_attachments::table)
                .values(&row)
                .execute(conn)?;
            Ok(())
        })
        .await
        .unwrap();
        id
    }

    fn input(id: &str) -> AttachmentIdInput {
        AttachmentIdInput {
            attachment_id: id.to_string(),
        }
    }

    #[test]
    fn the_definitions_match_the_typescript_runtime() {
        let tools = get_attachment_tools("user-1", "agent-1", Some("thread-1"), None);
        crate::tools::schema_fixture::assert_matches_fixture("attachments", &tools);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn hydrate_returns_not_found_without_a_thread() {
        let _db = crate::db::testing::test_db();
        let workspace = tempfile::tempdir().unwrap();
        let result = run_hydrate_attachment(
            input("att-001"),
            USER_ID,
            AGENT_ID,
            None,
            workspace.path().to_str(),
        )
        .await
        .unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({ "success": false, "error": "Attachment not found." })
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn hydrate_returns_not_found_for_another_threads_attachment() {
        let _db = crate::db::testing::test_db();
        let workspace = tempfile::tempdir().unwrap();
        let id = insert(
            "report.pdf",
            "application/pdf",
            Some(b"x"),
            None,
            "other-thread",
        )
        .await;
        let result = run_hydrate_attachment(
            input(&id),
            USER_ID,
            AGENT_ID,
            Some(THREAD_ID),
            workspace.path().to_str(),
        )
        .await
        .unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({ "success": false, "error": "Attachment not found." })
        );
        let missing = run_hydrate_attachment(
            input("nonexistent"),
            USER_ID,
            AGENT_ID,
            Some(THREAD_ID),
            workspace.path().to_str(),
        )
        .await
        .unwrap();
        assert!(matches!(missing, HydrateAttachmentResult::Failure(_)));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn hydrate_names_the_retention_when_the_content_expired() {
        let _db = crate::db::testing::test_db();
        let workspace = tempfile::tempdir().unwrap();
        let id = insert("report.pdf", "application/pdf", None, None, THREAD_ID).await;
        let result = run_hydrate_attachment(
            input(&id),
            USER_ID,
            AGENT_ID,
            Some(THREAD_ID),
            workspace.path().to_str(),
        )
        .await
        .unwrap();
        let HydrateAttachmentResult::Failure(failure) = result else {
            panic!("expected a failure");
        };
        assert_eq!(
            failure.error,
            format!(
                "The content of \"report.pdf\" has expired (attachments are kept for {}). Ask the user to share the file again if you need it.",
                attachment_retention()
            )
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn hydrate_writes_the_file_to_its_scratch_path() {
        let _db = crate::db::testing::test_db();
        let workspace = tempfile::tempdir().unwrap();
        let root = path_resolve(workspace.path().to_str().unwrap());
        let id = insert(
            "notes.txt",
            "text/plain",
            Some(b"hello world"),
            None,
            THREAD_ID,
        )
        .await;

        let result =
            run_hydrate_attachment(input(&id), USER_ID, AGENT_ID, Some(THREAD_ID), Some(&root))
                .await
                .unwrap();

        let HydrateAttachmentResult::Success(success) = result else {
            panic!("expected a success");
        };
        let expected = format!("{root}/.attachments/{THREAD_ID}/{id}/notes.txt");
        assert_eq!(success.path, expected);
        assert_eq!(success.filename, "notes.txt");
        assert_eq!(success.media_type, "text/plain");
        assert_eq!(success.size_bytes, 11);
        assert_eq!(
            success.hint,
            format!(
                "File written to {expected}. You can now inspect it with shell tools (e.g. file, cat, hexdump, pdftotext, exiftool)."
            )
        );
        assert_eq!(std::fs::read_to_string(&expected).unwrap(), "hello world");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn hydrate_sanitizes_a_filename_that_traverses() {
        let _db = crate::db::testing::test_db();
        let workspace = tempfile::tempdir().unwrap();
        let root = path_resolve(workspace.path().to_str().unwrap());
        for name in ["../../etc/passwd", "foo\\bar\\..\\..\\secret.txt"] {
            let id = insert(name, "text/plain", Some(b"malicious"), None, THREAD_ID).await;
            let result =
                run_hydrate_attachment(input(&id), USER_ID, AGENT_ID, Some(THREAD_ID), Some(&root))
                    .await
                    .unwrap();
            let HydrateAttachmentResult::Success(success) = result else {
                panic!("expected a success");
            };
            assert!(
                success
                    .path
                    .starts_with(&format!("{root}/.attachments/{THREAD_ID}/{id}"))
            );
            assert!(!success.filename.contains(".."));
            assert!(!success.filename.contains('/'));
            assert!(!success.filename.contains('\\'));
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn hydrate_falls_back_to_the_attachment_id_for_an_empty_name() {
        let _db = crate::db::testing::test_db();
        let workspace = tempfile::tempdir().unwrap();
        let id = insert("   ", "text/plain", Some(b"x"), None, THREAD_ID).await;
        let result = run_hydrate_attachment(
            input(&id),
            USER_ID,
            AGENT_ID,
            Some(THREAD_ID),
            workspace.path().to_str(),
        )
        .await
        .unwrap();
        let HydrateAttachmentResult::Success(success) = result else {
            panic!("expected a success");
        };
        assert_eq!(success.filename, id);
    }

    #[tokio::test]
    async fn reaping_without_an_attachments_dir_removes_nothing() {
        let workspace = tempfile::tempdir().unwrap();
        assert_eq!(
            reap_scratch_dirs(workspace.path().to_str(), 1000)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn reaps_only_dirs_older_than_the_threshold() {
        let workspace = tempfile::tempdir().unwrap();
        let base = workspace.path().join(".attachments");
        let old_dir = base.join("thread-1").join("att-old");
        let new_dir = base.join("thread-1").join("att-new");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&new_dir).unwrap();
        std::fs::write(old_dir.join("file.txt"), "old").unwrap();
        std::fs::write(new_dir.join("file.txt"), "new").unwrap();
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 60 * 60);
        std::fs::File::open(&old_dir)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let count = reap_scratch_dirs(workspace.path().to_str(), 24 * 60 * 60 * 1000)
            .await
            .unwrap();

        assert_eq!(count, 1);
        assert!(!old_dir.exists());
        assert!(new_dir.exists());
    }
}
