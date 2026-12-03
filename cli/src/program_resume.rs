//! Program resume reports for the terminal, OSC 7577
//! (https://www.superlogical.com/rex/docs/build/program-resume). A terminal that
//! supports the protocol sets `OSC7577_TOKEN` for the first process of a pane, and
//! after it restarts it can run the command a program reported, in the reported
//! directory.

use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::term::terminal;

/// The variable that holds the terminal's token.
pub const RESUME_TOKEN_VAR: &str = "OSC7577_TOKEN";

/// The longest report the specification has every terminal accept, OSC prefix and ST included.
const MAX_REPORT_BYTES: usize = 2048;

/// The most `argv` elements the specification has every terminal accept.
const MAX_ARGV: usize = 64;

/// A command to resume this program with, or the removal of its record.
pub enum ResumeRecord<'a> {
    Command { argv: &'a [String], cwd: &'a str },
    Clear,
}

/// What `prism` needs to report a resume command to this terminal.
#[derive(Clone, Debug)]
pub struct ResumeReporting {
    pub token: String,
    /// The command that starts this `prism` again, before its own arguments.
    pub command: Vec<String>,
    pub cwd: String,
}

/// A control character, which a terminal refuses in decoded text.
fn has_control(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{0}'..='\u{1f}').contains(&c) || ('\u{7f}'..='\u{9f}').contains(&c))
}

/// The report for `record`, signed with the terminal's token and terminated with ST.
/// A command that a terminal cannot accept becomes a clear, so that an earlier
/// command does not resume in its place.
pub fn program_resume_sequence(record: &ResumeRecord, token: &str) -> String {
    let pid = std::process::id();
    let time = chrono::Utc::now().timestamp();
    let report = match record {
        ResumeRecord::Command { argv, cwd } => command_sequence(argv, cwd, token, pid, time),
        ResumeRecord::Clear => None,
    };
    report.unwrap_or_else(|| signed_sequence(&format!("pid={pid}:time={time}:clear=1"), token))
}

fn command_sequence(
    argv: &[String],
    cwd: &str,
    token: &str,
    pid: u32,
    time: i64,
) -> Option<String> {
    if argv.is_empty() || argv.len() > MAX_ARGV {
        return None;
    }
    if argv.iter().any(|a| has_control(a)) || has_control(cwd) {
        return None;
    }
    let encoded: Vec<String> = argv.iter().map(|a| STANDARD.encode(a)).collect();
    let body = format!(
        "pid={pid}:time={time}:argv={}:cwd={}",
        encoded.join(","),
        STANDARD.encode(cwd)
    );
    let sequence = signed_sequence(&body, token);
    (sequence.len() <= MAX_REPORT_BYTES).then_some(sequence)
}

/// The body with its `mac`: SHA-256 of the body, `:` and the token. The token itself is never written.
fn signed_sequence(body: &str, token: &str) -> String {
    let digest = aws_lc_rs::digest::digest(
        &aws_lc_rs::digest::SHA256,
        format!("{body}:{token}").as_bytes(),
    );
    let mac: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    format!("\x1b]7577;{body}:mac={mac}\x1b\\")
}

/// The terminal's token, removed from this process's environment so that no process
/// `prism` starts inherits it. `None` when the terminal set none.
///
/// Runs first in `main`, before any thread starts, which is what makes changing the
/// environment sound.
pub fn take_resume_token() -> Option<String> {
    let token = std::env::var(RESUME_TOKEN_VAR).ok();
    // SAFETY: no other thread exists yet to read the environment.
    unsafe { std::env::remove_var(RESUME_TOKEN_VAR) };
    token.filter(|t| !t.is_empty())
}

/// The command that starts this `prism` again: the binary's absolute path.
pub fn own_command() -> Vec<String> {
    std::env::current_exe()
        .map(|p| vec![p.display().to_string()])
        .unwrap_or_default()
}

/// Write `record` to the terminal, when stdout is one.
pub fn report(record: &ResumeRecord, token: &str) {
    if terminal::stdout_is_tty() {
        terminal::write(&program_resume_sequence(record, token));
    }
}

/// The token whose record an interrupt clears, while the launch waits for the runtime.
static CLEAR_ON_INTERRUPT: Mutex<Option<String>> = Mutex::new(None);

/// Make an interrupt clear the record of `token`, or stop it with `None`.
pub fn clear_on_interrupt(token: Option<String>) {
    *CLEAR_ON_INTERRUPT.lock().unwrap() = token;
}

/// An interrupt arrived: clear the record when the launch asked for it.
pub fn on_interrupt() {
    if let Some(token) = CLEAR_ON_INTERRUPT.lock().unwrap().as_deref() {
        report(&ResumeRecord::Clear, token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(sequence: &str) -> (String, String) {
        let body = sequence
            .strip_prefix("\x1b]7577;")
            .and_then(|s| s.strip_suffix("\x1b\\"))
            .unwrap();
        let (signed, mac) = body.split_once(":mac=").unwrap();
        (signed.to_string(), mac.to_string())
    }

    #[test]
    fn signs_a_command_with_the_token() {
        let argv = vec![
            "/usr/local/bin/prism".to_string(),
            "--resume".into(),
            "t1".into(),
        ];
        let sequence = program_resume_sequence(
            &ResumeRecord::Command {
                argv: &argv,
                cwd: "/work",
            },
            "tok",
        );
        let (signed, mac) = pairs(&sequence);
        let expected = aws_lc_rs::digest::digest(
            &aws_lc_rs::digest::SHA256,
            format!("{signed}:tok").as_bytes(),
        );
        let expected: String = expected
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(mac, expected);
        assert!(signed.contains(&format!(
            "argv={},{},{}",
            STANDARD.encode(&argv[0]),
            STANDARD.encode("--resume"),
            STANDARD.encode("t1")
        )));
        assert!(signed.ends_with(&format!(":cwd={}", STANDARD.encode("/work"))));
        assert!(!sequence.contains("tok:"));
    }

    #[test]
    fn clears_instead_of_a_command_a_terminal_cannot_take() {
        let argv = vec!["prism\u{7}".to_string()];
        let sequence = program_resume_sequence(
            &ResumeRecord::Command {
                argv: &argv,
                cwd: "/work",
            },
            "tok",
        );
        assert!(pairs(&sequence).0.ends_with(":clear=1"));
        let long = vec!["x".repeat(MAX_REPORT_BYTES)];
        let sequence = program_resume_sequence(
            &ResumeRecord::Command {
                argv: &long,
                cwd: "/work",
            },
            "tok",
        );
        assert!(pairs(&sequence).0.ends_with(":clear=1"));
    }
}
