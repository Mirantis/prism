//! The files on their way to the next message: each upload holds its place under the
//! message's file limit, and a message submitted meanwhile waits until they all end.

use std::future::Future;
use std::path::{Path, PathBuf};

use super::App;
use crate::attachments::format_file_size;
use crate::commands::files::limit_reached;
use crate::event::{AppEvent, Ctx};
use crate::protocol::AttachmentMeta;

#[derive(Default)]
pub(super) struct Uploads {
    pub(super) running: usize,
    /// Moves on with `/detach`, so an upload started before it is not staged.
    batch: u64,
    /// The draft Enter submitted while files uploaded. An edit or a new file takes the
    /// submit back.
    held_draft: Option<String>,
    /// A file was added, removed or failed while the extension commands were read for a submitted
    /// `/name …` draft, so the draft is not sent with other files than it was submitted with.
    pub(super) changed: bool,
}

impl App {
    /// Upload a file and stage it for the next message.
    pub(super) fn stage_file(&mut self, path: PathBuf) {
        let ctx = self.ctx.clone();
        self.start_upload(async move { upload(&ctx, &path).await });
    }

    /// Stage the clipboard's image as `image-<n>.png`. A failure is one line, and
    /// the draft stays as it is.
    pub(super) fn paste_clipboard_image(&mut self) {
        let ctx = self.ctx.clone();
        let n = self.staged.len() + self.uploads.running + 1;
        self.start_upload(async move {
            let dir = std::env::temp_dir().join(format!("prism-paste-{}", uuid::Uuid::new_v4()));
            let path = dir.join(format!("image-{n}.png"));
            let read = match private_dir(&dir) {
                Ok(()) => crate::clipboard::read_image(&path).await,
                Err(e) => Err(format!("Could not save the clipboard image: {e}")),
            };
            let result = match read {
                Ok(()) => upload(&ctx, &path).await,
                Err(line) => Err(line),
            };
            let _ = std::fs::remove_dir_all(&dir);
            result
        });
    }

    fn start_upload(
        &mut self,
        job: impl Future<Output = Result<AttachmentMeta, String>> + Send + 'static,
    ) {
        if let Some(line) = limit_reached(self.staged.len() + self.uploads.running) {
            self.append_system(&line);
            return;
        }
        self.take_back_send();
        self.uploads.changed = true;
        self.uploads.running += 1;
        let batch = self.uploads.batch;
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let result = job.await;
            ctx.send(AppEvent::Uploaded { batch, result });
        });
    }

    pub(super) fn on_uploaded(&mut self, batch: u64, result: Result<AttachmentMeta, String>) {
        if batch != self.uploads.batch {
            if let Ok(att) = result {
                let ctx = self.ctx.clone();
                tokio::spawn(async move { ctx.api.delete_attachment(&att.id).await });
            }
            return;
        }
        self.uploads.running -= 1;
        self.uploads.changed |= result.is_err();
        match result {
            Ok(att) => {
                self.append_system(&format!(
                    "Staged 📎 {} ({}) — sends with your next message. {} file(s) staged.",
                    att.filename,
                    format_file_size(att.size_bytes),
                    self.staged.len() + 1
                ));
                self.staged.push(att);
            }
            Err(line) if self.send_waits() => {
                self.take_back_send();
                self.append_system(&format!("{line} Your message was not sent."));
            }
            Err(line) => self.append_system(&line),
        }
        if self.uploads.running > 0 {
            return;
        }
        let waits = self.send_waits();
        if let Some(draft) = self.uploads.held_draft.take()
            && waits
        {
            self.send_draft(draft);
        }
    }

    /// Keep the submit of `draft` until the uploads end. The draft stays in the composer.
    pub(super) fn hold_send(&mut self, draft: String) {
        self.uploads.held_draft = Some(draft);
    }

    pub(super) fn take_back_send(&mut self) {
        self.uploads.held_draft = None;
    }

    /// A submitted draft waits for the uploads, unedited.
    pub(super) fn send_waits(&self) -> bool {
        self.uploads.held_draft.as_deref() == Some(self.composer.value.trim())
    }

    /// Take every file off the next message: the staged ones, and how many were uploading.
    pub(super) fn take_files(&mut self) -> (Vec<AttachmentMeta>, usize) {
        self.uploads.batch += 1;
        self.take_back_send();
        self.uploads.changed = true;
        let running = std::mem::take(&mut self.uploads.running);
        (std::mem::take(&mut self.staged), running)
    }
}

async fn upload(ctx: &Ctx, path: &Path) -> Result<AttachmentMeta, String> {
    let uploaded = ctx.api.upload_attachment(path).await;
    uploaded.map_err(|e| e.message)
}

/// A directory only this user can open, for a clipboard image on its way to the runtime.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;
    use crate::app::Options;
    use crate::attachments::MAX_ATTACHMENTS_PER_MESSAGE;
    use crate::config::PrismConfig;
    use crate::images::graphics::TerminalGraphics;

    /// A session whose runtime does not answer. A test sends the end of each upload itself.
    fn app() -> App {
        let cfg = PrismConfig {
            http_url: "http://127.0.0.1:1".into(),
            ..PrismConfig::default()
        };
        let opts = Options {
            cfg,
            version: "0".into(),
            graphics: TerminalGraphics::TEXT,
            resume: None,
            thread: None,
            runtime: None,
            resume_reporting: None,
            typed_early: String::new(),
            interactive: false,
        };
        App::new(opts, mpsc::unbounded_channel().0, None)
    }

    fn image(id: &str) -> AttachmentMeta {
        AttachmentMeta::parse(&serde_json::json!({
            "id": id, "filename": format!("{id}.png"), "mediaType": "image/png", "sizeBytes": 1
        }))
        .unwrap()
    }

    fn start(app: &mut App) {
        app.start_upload(std::future::pending());
    }

    fn end(app: &mut App, result: Result<AttachmentMeta, String>) {
        let batch = app.uploads.batch;
        app.handle(AppEvent::Uploaded { batch, result });
    }

    /// The file ids of each message sent.
    fn sent(app: &App) -> Vec<Vec<String>> {
        let users = app
            .entries
            .iter()
            .filter(|e| e.message.role == crate::protocol::Role::User);
        users
            .map(|e| {
                let files = e.message.attachments.iter().flatten();
                files.map(|a| a.id.clone()).collect()
            })
            .collect()
    }

    fn last_line(app: &App) -> &str {
        app.entries.last().map_or("", |e| &e.message.content)
    }

    #[tokio::test]
    async fn a_message_submitted_during_uploads_goes_with_their_files() {
        let mut app = app();
        start(&mut app);
        start(&mut app);
        app.on_text("what is this?");
        app.on_text("\r");
        end(&mut app, Ok(image("one")));
        assert!(sent(&app).is_empty());
        assert_eq!(app.composer.value, "what is this?");
        end(&mut app, Ok(image("two")));
        assert_eq!(sent(&app), [["one", "two"]]);
        assert_eq!(app.composer.value, "");
        assert!(app.staged.is_empty());
    }

    #[tokio::test]
    async fn an_edit_takes_back_a_waiting_submit() {
        let mut app = app();
        start(&mut app);
        app.on_text("what is this?");
        app.on_text("\r");
        app.on_text(" and that?");
        end(&mut app, Ok(image("one")));
        assert!(sent(&app).is_empty());
        assert_eq!(app.staged.len(), 1);
        assert_eq!(app.composer.value, "what is this? and that?");
    }

    #[tokio::test]
    async fn a_new_file_takes_back_a_waiting_submit() {
        let mut app = app();
        start(&mut app);
        app.on_text("what is this?");
        app.on_text("\r");
        assert!(app.send_waits());
        start(&mut app);
        end(&mut app, Ok(image("one")));
        end(&mut app, Ok(image("two")));
        assert!(sent(&app).is_empty());
        assert_eq!(app.staged.len(), 2);
        assert_eq!(app.composer.value, "what is this?");
    }

    #[tokio::test]
    async fn a_submit_taken_back_stays_back_when_the_draft_reads_the_same_again() {
        let mut edited = app();
        start(&mut edited);
        edited.on_text("hi");
        edited.on_text("\r");
        edited.on_text("!");
        edited.on_text("\x7f");
        assert_eq!(edited.composer.value, "hi");
        end(&mut edited, Ok(image("one")));
        assert!(sent(&edited).is_empty());

        // A send of the files alone, then a command: both leave the composer empty.
        let mut command = app();
        start(&mut command);
        command.on_text("\r");
        assert!(command.send_waits());
        command.on_text("/copy ");
        command.on_text("\r");
        assert_eq!(command.composer.value, "");
        end(&mut command, Ok(image("one")));
        assert!(sent(&command).is_empty());
        assert_eq!(command.staged.len(), 1);
    }

    #[tokio::test]
    async fn a_failed_upload_keeps_the_waiting_message_in_the_composer() {
        let mut app = app();
        start(&mut app);
        app.on_text("what is this?");
        app.on_text("\r");
        end(&mut app, Err("The clipboard holds no image.".into()));
        assert!(sent(&app).is_empty());
        assert_eq!(app.composer.value, "what is this?");
        assert_eq!(
            last_line(&app),
            "The clipboard holds no image. Your message was not sent."
        );
    }

    /// The runtime offers no extension command, so a `/name …` draft goes to the chat.
    fn discovered(app: &mut App, draft: &str) {
        app.handle(AppEvent::SlashDiscovered {
            draft: draft.into(),
            commands: Ok(Vec::new()),
        });
    }

    #[tokio::test]
    async fn a_slash_message_is_not_sent_when_its_files_change_before_it_resolves() {
        let draft = "/tmp/build is empty, why?";
        let mut failed = app();
        start(&mut failed);
        failed.on_text(draft);
        failed.on_text("\r");
        end(&mut failed, Err("failed".into()));
        discovered(&mut failed, draft);
        assert!(sent(&failed).is_empty());
        assert_eq!(failed.composer.value, draft);
        assert_eq!(
            last_line(&failed),
            "The files changed, so your message was not sent."
        );

        let mut added = app();
        added.on_text(draft);
        added.on_text("\r");
        start(&mut added);
        discovered(&mut added, draft);
        end(&mut added, Ok(image("one")));
        assert!(sent(&added).is_empty());
        assert_eq!(added.staged.len(), 1);
        assert_eq!(added.composer.value, draft);
    }

    #[tokio::test]
    async fn a_slash_message_goes_with_the_file_that_uploads_before_it_resolves() {
        let draft = "/tmp/build is empty, why?";
        let mut app = app();
        start(&mut app);
        app.on_text(draft);
        app.on_text("\r");
        end(&mut app, Ok(image("one")));
        assert!(sent(&app).is_empty());
        discovered(&mut app, draft);
        assert_eq!(sent(&app), [["one"]]);
    }

    #[tokio::test]
    async fn uploads_in_flight_count_toward_the_file_limit() {
        let mut app = app();
        app.staged = vec![image("staged"); MAX_ATTACHMENTS_PER_MESSAGE - 1];
        start(&mut app);
        start(&mut app);
        assert_eq!(app.uploads.running, 1);
        assert!(last_line(&app).starts_with("Already at the"));
        end(&mut app, Err("failed".into()));
        start(&mut app);
        assert_eq!(app.uploads.running, 1);
    }

    #[tokio::test]
    async fn detach_drops_the_uploads_in_flight() {
        let mut app = app();
        app.staged.push(image("staged"));
        start(&mut app);
        let batch = app.uploads.batch;
        app.on_text("/detach ");
        app.on_text("\r");
        assert!(app.staged.is_empty());
        app.handle(AppEvent::Uploaded {
            batch,
            result: Ok(image("late")),
        });
        assert!(app.staged.is_empty());
        assert_eq!(app.uploads.running, 0);
    }

    #[tokio::test]
    async fn a_dropped_image_is_staged_from_an_empty_draft_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logo.png");
        std::fs::write(&path, "x").unwrap();
        let path = path.display().to_string();
        let (head, tail) = path.split_at(path.len() - 6);

        let mut app = app();
        app.on_text(&format!("\x1b[200~{head}"));
        app.on_text(&format!("{tail}\x1b[201~"));
        assert_eq!(app.uploads.running, 1);
        assert_eq!(app.composer.value, "");

        app.on_text("resize ");
        app.on_text(&format!("\x1b[200~{path}\x1b[201~"));
        assert_eq!(app.uploads.running, 1);
        assert_eq!(app.composer.value, format!("resize {path}"));
    }

    #[tokio::test]
    async fn a_typed_path_and_several_dropped_paths_are_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logo.png");
        std::fs::write(&path, "x").unwrap();
        let path = path.display().to_string();

        let mut typed = app();
        typed.on_text(&path);
        assert_eq!(typed.composer.value, path);

        let mut several = app();
        several.on_text(&format!("\x1b[200~{path}"));
        several.on_text(&format!(" {path}\x1b[201~"));
        assert_eq!(several.composer.value, format!("{path} {path}"));
        assert_eq!(typed.uploads.running + several.uploads.running, 0);
    }

    #[tokio::test]
    async fn an_unfinished_paste_becomes_text() {
        let mut app = app();
        app.on_text("\x1b[200~half");
        assert_eq!(app.composer.value, "");
        assert!(app.input_deadline.is_some());
        app.handle(AppEvent::FlushInput);
        assert_eq!(app.composer.value, "half");
    }
}
