//! Reading an image from the system clipboard, for a paste into the composer.
//!
//! A terminal pastes text only, so the image comes from the platform's own
//! clipboard program: `osascript` on macOS, `wl-paste` or `xclip` on Linux, and
//! PowerShell on Windows. Each writes the image as a PNG file.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

/// The environment variable that gives the macOS and Windows scripts the file to
/// write, so no path is part of a script.
const DEST_VAR: &str = "PRISM_PASTE_PATH";

const NO_IMAGE: &str = "The clipboard holds no image.";

/// How long a clipboard program may take. An X11 clipboard owner that does not
/// answer keeps `xclip` waiting.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(target_os = "macos")]
const MACOS_SCRIPT: &str = r#"set f to open for access (POSIX file (system attribute "PRISM_PASTE_PATH")) with write permission
try
  write (the clipboard as «class PNGf») to f
on error m
  close access f
  error m
end try
close access f"#;

#[cfg(windows)]
const WINDOWS_SCRIPT: &str = "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; $i = [System.Windows.Forms.Clipboard]::GetImage(); if ($i -eq $null) { exit 1 }; $i.Save($env:PRISM_PASTE_PATH, [System.Drawing.Imaging.ImageFormat]::Png)";

/// A program that reads the clipboard, and whether it writes the image to stdout.
struct Reader {
    program: &'static str,
    args: Vec<&'static str>,
    to_stdout: bool,
}

/// The readers to try in turn: the next one runs only when a program is not installed.
#[cfg(target_os = "macos")]
fn readers(_wayland: bool, _x11: bool) -> Vec<Reader> {
    vec![Reader {
        program: "osascript",
        args: vec!["-e", MACOS_SCRIPT],
        to_stdout: false,
    }]
}

#[cfg(windows)]
fn readers(_wayland: bool, _x11: bool) -> Vec<Reader> {
    vec![Reader {
        program: "powershell",
        args: vec!["-NoProfile", "-NonInteractive", "-Command", WINDOWS_SCRIPT],
        to_stdout: false,
    }]
}

#[cfg(all(unix, not(target_os = "macos")))]
fn readers(wayland: bool, x11: bool) -> Vec<Reader> {
    let wl_paste = Reader {
        program: "wl-paste",
        args: vec!["--no-newline", "--type", "image/png"],
        to_stdout: true,
    };
    let xclip = Reader {
        program: "xclip",
        args: vec!["-selection", "clipboard", "-t", "image/png", "-o"],
        to_stdout: true,
    };
    let wl_paste = wayland.then_some(wl_paste);
    wl_paste.into_iter().chain(x11.then_some(xclip)).collect()
}

/// The clipboard's image as PNG bytes. The error is one line for the conversation.
pub async fn read_image() -> Result<Vec<u8>, String> {
    through_private_file(|path| async move { write_image(&path).await }).await
}

/// The bytes `write` puts in a file that only this user can open. The file is gone
/// before the bytes are used, so a quit during the upload leaves no image behind.
async fn through_private_file<F>(write: impl FnOnce(PathBuf) -> F) -> Result<Vec<u8>, String>
where
    F: Future<Output = Result<(), String>>,
{
    let failed = |e| format!("Could not save the clipboard image: {e}");
    let dir = std::env::temp_dir().join(format!("prism-paste-{}", uuid::Uuid::new_v4()));
    private_dir(&dir).map_err(failed)?;
    let path = dir.join("image.png");
    let written = write(path.clone()).await;
    let bytes = written.and_then(|()| std::fs::read(&path).map_err(failed));
    let _ = std::fs::remove_dir_all(&dir);
    bytes
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Write the clipboard's image to `dest` as a PNG file.
async fn write_image(dest: &Path) -> Result<(), String> {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    let readers = readers(set("WAYLAND_DISPLAY"), set("DISPLAY"));
    let Some(first) = readers.first() else {
        return Err("Could not read the clipboard: this session has no display.".into());
    };
    for reader in &readers {
        if let Ok(result) = run(reader, dest, READ_TIMEOUT).await {
            return result;
        }
    }
    // The first program is the one this desktop reads its clipboard with.
    Err(format!(
        "Could not read the clipboard: {} is not installed.",
        first.program
    ))
}

struct Missing;

/// Run one reader for at most `timeout`. `Err(Missing)` when its program is not installed.
async fn run(
    reader: &Reader,
    dest: &Path,
    timeout: Duration,
) -> Result<Result<(), String>, Missing> {
    let mut command = Command::new(reader.program);
    command
        .args(&reader.args)
        .env(DEST_VAR, dest)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if !reader.to_stdout {
        command.stdout(Stdio::null());
    }
    let output = match tokio::time::timeout(timeout, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(Missing),
        Ok(Err(e)) => {
            return Ok(Err(format!(
                "Could not read the clipboard: {}: {e}",
                reader.program
            )));
        }
        Err(_) => {
            return Ok(Err(format!(
                "Could not read the clipboard: {} did not answer.",
                reader.program
            )));
        }
    };
    if !output.status.success() {
        return Ok(Err(NO_IMAGE.into()));
    }
    if reader.to_stdout {
        if output.stdout.is_empty() {
            return Ok(Err(NO_IMAGE.into()));
        }
        if let Err(e) = std::fs::write(dest, &output.stdout) {
            return Ok(Err(format!("Could not save the clipboard image: {e}")));
        }
    }
    let written = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    Ok(if written == 0 {
        Err(NO_IMAGE.into())
    } else {
        Ok(())
    })
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn each_display_server_has_its_own_reader() {
        let programs = |wayland, x11| -> Vec<_> {
            let readers = readers(wayland, x11);
            readers.iter().map(|r| r.program).collect()
        };
        assert_eq!(programs(true, true), ["wl-paste", "xclip"]);
        assert_eq!(programs(true, false), ["wl-paste"]);
        assert_eq!(programs(false, true), ["xclip"]);
        assert!(programs(false, false).is_empty());
    }

    fn sh(script: &'static str) -> Reader {
        Reader {
            program: "sh",
            args: vec!["-c", script],
            to_stdout: true,
        }
    }

    #[tokio::test]
    async fn writes_what_the_reader_prints_and_reports_no_image_on_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("image-1.png");
        assert!(matches!(
            run(&sh("printf PNG"), &dest, READ_TIMEOUT).await,
            Ok(Ok(()))
        ));
        assert_eq!(std::fs::read(&dest).unwrap(), b"PNG");
        let failed = dir.path().join("failed.png");
        assert!(
            matches!(run(&sh("exit 1"), &failed, READ_TIMEOUT).await, Ok(Err(e)) if e == NO_IMAGE)
        );
        let empty = dir.path().join("empty.png");
        assert!(
            matches!(run(&sh("true"), &empty, READ_TIMEOUT).await, Ok(Err(e)) if e == NO_IMAGE)
        );
        let missing = Reader {
            program: "prism-no-such-clipboard-program",
            args: Vec::new(),
            to_stdout: true,
        };
        assert!(matches!(
            run(&missing, &dest, READ_TIMEOUT).await,
            Err(Missing)
        ));
    }

    #[tokio::test]
    async fn the_private_file_is_gone_when_its_bytes_are_read() {
        use std::os::unix::fs::PermissionsExt;
        for result in [Ok(()), Err("failed".to_string())] {
            let mut dir = PathBuf::new();
            let bytes = through_private_file(|path| {
                dir = path.parent().unwrap().to_path_buf();
                let mode = dir.metadata().unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o700);
                std::fs::write(&path, "PNG").unwrap();
                std::future::ready(result.clone())
            })
            .await;
            assert_eq!(bytes, result.map(|()| b"PNG".to_vec()));
            assert!(!dir.exists());
        }
    }

    #[tokio::test]
    async fn a_reader_that_does_not_answer_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("image-1.png");
        let result = run(&sh("sleep 60"), &dest, Duration::from_millis(200)).await;
        assert!(
            matches!(result, Ok(Err(e)) if e == "Could not read the clipboard: sh did not answer.")
        );
    }
}
