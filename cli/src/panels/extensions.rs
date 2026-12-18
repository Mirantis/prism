//! The extensions panel: list the installed extensions, enable and disable them,
//! uninstall one after a confirm step, and install one from a path or an https URL.

use super::{
    Column, ListPanel, Load, PanelAction, PanelMsg, error_text, load_error_view, loading_view,
    spawn_request,
};
use crate::api::ExtensionSummary;
use crate::event::Ctx;
use crate::extension_source::read_extension;
use crate::term::input::KeyEvent;
use crate::term::style::{Color, Style};
use crate::term::text::Span;
use crate::ui::layout::{BorderKind, El, col, row, styled, text};
use crate::ui::spinner::spinner;
use crate::ui::text_input::TextInput;

const COLUMNS: [Column; 4] = [
    Column {
        header: "ID",
        width: Some(24),
    },
    Column {
        header: "VERSION",
        width: Some(12),
    },
    Column {
        header: "STATUS",
        width: Some(16),
    },
    Column {
        header: "PROVIDES",
        width: None,
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Install,
    ConfirmUninstall,
}

pub enum Msg {
    Loaded(Result<Vec<ExtensionSummary>, String>),
    /// An install, enable, disable or uninstall finished.
    Changed(Result<(), String>),
}

pub struct ExtensionsPanel {
    mode: Mode,
    load: Load,
    error: Option<String>,
    extensions: Vec<ExtensionSummary>,
    selected: usize,
    source: TextInput,
    working: bool,
}

fn status_style(e: &ExtensionSummary) -> Style {
    match e.status.as_str() {
        "loaded" => Style::new().fg(Color::Green),
        "failed" => Style::new().fg(Color::Red),
        _ => Style::new().dim(),
    }
}

impl ExtensionsPanel {
    pub fn open(ctx: &Ctx) -> ExtensionsPanel {
        let mut panel = ExtensionsPanel {
            mode: Mode::List,
            load: Load::Loading,
            error: None,
            extensions: Vec::new(),
            selected: 0,
            source: TextInput::default(),
            working: false,
        };
        panel.reload(ctx);
        panel
    }

    pub fn busy(&self) -> bool {
        self.load == Load::Loading || self.working
    }

    fn reload(&mut self, ctx: &Ctx) {
        self.load = Load::Loading;
        let api = ctx.api.clone();
        spawn_request(
            ctx,
            async move { api.list_extensions().await.map_err(|e| error_text(&e)) },
            |result| PanelMsg::Extensions(Msg::Loaded(result)),
        );
    }

    pub fn on_msg(&mut self, msg: Msg, ctx: &Ctx) {
        match msg {
            Msg::Loaded(Ok(list)) => {
                self.selected = self.selected.min(list.len().saturating_sub(1));
                self.extensions = list;
                self.load = Load::Ready;
            }
            Msg::Loaded(Err(message)) => {
                self.error = Some(message);
                self.load = Load::Error;
            }
            Msg::Changed(result) => {
                self.working = false;
                // A failed install keeps the form, so the path can be corrected.
                // Any other failed change loads the list again under its error,
                // so a refused enable shows the access the extension declares now.
                if let Err(message) = result {
                    self.error = Some(message);
                    if self.mode == Mode::Install {
                        return;
                    }
                }
                self.mode = Mode::List;
                self.reload(ctx);
            }
        }
    }

    /// Run a change in the background; the list loads again once it succeeds.
    fn change(
        &mut self,
        ctx: &Ctx,
        request: impl Future<Output = Result<(), String>> + Send + 'static,
    ) {
        self.working = true;
        self.error = None;
        spawn_request(ctx, request, |result| {
            PanelMsg::Extensions(Msg::Changed(result))
        });
    }

    fn toggle(&mut self, ctx: &Ctx) {
        let Some(e) = self.extensions.get(self.selected).cloned() else {
            return;
        };
        let api = ctx.api.clone();
        self.change(ctx, async move {
            let result = if e.enabled {
                api.disable_extension(&e.id).await
            } else {
                api.enable_extension(&e.id, &e.access).await
            };
            result.map(|_| ()).map_err(|err| error_text(&err))
        });
    }

    fn uninstall(&mut self, ctx: &Ctx) {
        let Some(e) = self.extensions.get(self.selected).cloned() else {
            self.mode = Mode::List;
            return;
        };
        let api = ctx.api.clone();
        self.change(ctx, async move {
            api.uninstall_extension(&e.id)
                .await
                .map_err(|err| error_text(&err))
        });
    }

    fn install(&mut self, ctx: &Ctx) {
        let source = self.source.value.trim().to_string();
        if source.is_empty() {
            return;
        }
        let api = ctx.api.clone();
        self.change(ctx, async move {
            let wasm = read_extension(&source).await?;
            api.install_extension(wasm)
                .await
                .map(|_| ())
                .map_err(|err| error_text(&err))
        });
    }

    pub fn handle_key(&mut self, ev: &KeyEvent, ctx: &Ctx) -> PanelAction {
        let k = &ev.key;
        if self.load == Load::Error {
            if ev.input == "r" {
                self.error = None;
                self.reload(ctx);
            } else if k.escape {
                return PanelAction::Close;
            }
            return PanelAction::None;
        }
        if self.busy() {
            return PanelAction::None;
        }
        match self.mode {
            Mode::List => {
                if k.escape {
                    return PanelAction::Close;
                }
                if k.up {
                    self.selected = self.selected.saturating_sub(1);
                } else if k.down {
                    self.selected =
                        (self.selected + 1).min(self.extensions.len().saturating_sub(1));
                } else if ev.input == " " {
                    self.toggle(ctx);
                } else if ev.input == "i" {
                    self.source = TextInput::default();
                    self.error = None;
                    self.mode = Mode::Install;
                } else if ev.input == "u" && !self.extensions.is_empty() {
                    self.mode = Mode::ConfirmUninstall;
                }
            }
            Mode::Install => {
                if k.escape {
                    self.mode = Mode::List;
                } else if k.ret {
                    self.install(ctx);
                } else {
                    self.source.handle(ev, true, None);
                }
            }
            Mode::ConfirmUninstall => {
                if ev.input == "y" {
                    self.uninstall(ctx);
                } else if ev.input == "n" || k.escape {
                    self.mode = Mode::List;
                }
            }
        }
        PanelAction::None
    }

    pub fn view(&self, frame: usize) -> El {
        if self.load == Load::Loading {
            return loading_view("Loading extensions…", Style::new().dim(), frame);
        }
        if self.load == Load::Error {
            return load_error_view(self.error.as_deref(), "Failed to load extensions");
        }
        match self.mode {
            Mode::Install => self.install_view(frame),
            Mode::ConfirmUninstall => self.confirm_view(frame),
            Mode::List => self.list_view(frame),
        }
    }

    fn working_row(&self, label: &str, frame: usize) -> El {
        row(vec![
            spinner(frame),
            styled(format!(" {label}"), Style::new().dim()),
        ])
        .el()
    }

    fn install_view(&self, frame: usize) -> El {
        let footer = if self.working {
            self.working_row("installing…", frame)
        } else {
            styled("enter install · esc cancel", Style::new().dim())
        };
        let error = self
            .error
            .as_ref()
            .map(|e| styled(e.clone(), Style::new().fg(Color::Red)))
            .unwrap_or_else(|| col(vec![]).el());
        col(vec![
            styled("Install extension", Style::new().bold().fg(Color::Cyan)),
            row(vec![
                row(vec![styled(
                    "Path or URL",
                    Style::new().fg(Color::Cyan).bold(),
                )])
                .width(14)
                .el(),
                self.source.view(!self.working, true).el(),
            ])
            .margin_top(1)
            .el(),
            styled(
                "A .wasm extension file, or an https URL to download it from.",
                Style::new().dim(),
            ),
            error,
            row(vec![footer]).margin_top(1).el(),
        ])
        .border(BorderKind::Round, Color::Cyan)
        .pad_x(1)
        .el()
    }

    fn confirm_view(&self, frame: usize) -> El {
        let id = self
            .extensions
            .get(self.selected)
            .map(|e| e.id.clone())
            .unwrap_or_default();
        let mut children = vec![text(vec![
            Span::plain("Uninstall "),
            Span::new(format!("\"{id}\""), Style::new().bold()),
            Span::plain("? Its stored data is removed too. (y/n)"),
        ])];
        if self.working {
            children.push(self.working_row("uninstalling…", frame));
        }
        col(children)
            .border(BorderKind::Round, Color::Red)
            .pad_x(1)
            .el()
    }

    fn list_view(&self, frame: usize) -> El {
        let rows = self
            .extensions
            .iter()
            .map(|e| {
                vec![
                    (e.id.clone(), Style::default()),
                    (e.version.clone(), Style::default()),
                    (e.status_label(), status_style(e)),
                    (e.provides(), Style::default()),
                ]
            })
            .collect();
        // An action's error first, else why the selected extension failed to load.
        let reason = self.error.clone().or_else(|| {
            let e = self.extensions.get(self.selected)?;
            e.error.as_ref().map(|error| format!("{}: {error}", e.id))
        });
        let list = ListPanel {
            title: "Extensions",
            columns: &COLUMNS,
            rows,
            selected: self.selected,
            empty: "No extensions installed. Press i to install one.",
            error: reason.as_deref(),
            hint: "↑↓ select · space enable/disable · i install · u uninstall · esc close",
        }
        .view();
        let mut children = vec![list];
        if let Some(e) = self.extensions.get(self.selected) {
            children.push(details(e));
        }
        if self.working {
            children.push(self.working_row("working…", frame));
        }
        col(children).el()
    }
}

/// The selected extension's details, under the list.
fn details(e: &ExtensionSummary) -> El {
    let dim = Style::new().dim();
    let mut title = vec![Span::new(e.name.clone(), Style::new().bold())];
    if let Some(description) = e.description.as_ref().filter(|d| !d.is_empty()) {
        title.push(Span::new(format!(" — {description}"), dim));
    }
    let mut origin = vec![e.author.clone(), e.license.clone()];
    origin.extend(e.source.clone());
    let mut lines = vec![text(title), styled(origin.join(" · "), dim)];
    lines.extend(e.access_lines().into_iter().map(|l| styled(l, dim)));
    col(lines).pad_x(1).el()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::layout::frame;

    #[test]
    fn lists_each_extension_with_the_selected_ones_details() {
        let hello = ExtensionSummary {
            id: "hello-command".into(),
            name: "Hello command".into(),
            version: "0.1.0".into(),
            description: Some("Says hello.".into()),
            author: "Example Author".into(),
            license: "Apache-2.0".into(),
            source: None,
            hosts: vec!["api.example.com".into()],
            env: vec![("EXAMPLE_API_KEY".into(), false)],
            access: "a1b2".into(),
            enabled: true,
            development: false,
            status: "loaded".into(),
            error: None,
            commands: vec!["hello".into(), "hello-agent".into()],
            llm_providers: Vec::new(),
            embedding_providers: Vec::new(),
            realtime_providers: Vec::new(),
            tools: vec!["lookup".into()],
            triggers: Vec::new(),
            model: true,
            tool_policy: false,
            result_filter: false,
            worker: false,
            hooks: Vec::new(),
            prompt: None,
        };
        let panel = ExtensionsPanel {
            mode: Mode::List,
            load: Load::Ready,
            error: None,
            extensions: vec![hello],
            selected: 0,
            source: TextInput::default(),
            working: false,
        };
        let screen: Vec<String> = frame(&panel.view(0), 100)
            .iter()
            .map(|l| l.text())
            .collect();
        let screen = screen.join("\n");
        assert!(
            screen.contains("▸ hello-command") && screen.contains("/hello, /hello-agent"),
            "{screen}"
        );
        assert!(screen.contains("Hello command — Says hello."), "{screen}");
        assert!(
            screen.contains(
                " hosts: api.example.com\n env: EXAMPLE_API_KEY (not set)\n tools: lookup\n model: yes"
            ),
            "{screen}"
        );
    }
}
