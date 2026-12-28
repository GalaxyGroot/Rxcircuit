// SPDX-License-Identifier: MIT
//! MCP clients (Claude Code and others) in this window: the server the user starts in
//! File > Rxcircuit MCP Server ([`Panel`]), and their tool calls, which run here between
//! frames on the drawing the user sees ([`run`]).

use crate::core::Core;
use crate::dialogs::Outcome;
use eframe::egui;
use rxc_mcp::json::Json;
use rxc_mcp::remote::{Call, Window};
use rxc_mcp::session::Session;
use rxc_mcp::tcp::TcpServer;
use rxc_mcp::tools::{self, Content, ToolResult, Tools};
use rxc_script::Script;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// Pictures of the window are made smaller (by a whole factor) to stay below this width.
const PICTURE_WIDTH: usize = 2400;

/// Where the connection files are.
pub fn info_dir() -> Option<PathBuf> {
    crate::keyfile::config_dir().map(|d| d.join("mcp"))
}

/// The server and what its window shows.
#[derive(Default)]
pub struct Panel {
    server: Option<(TcpServer, Receiver<Call>)>,
    /// The port to use; empty: the system chooses.
    port: String,
    error: String,
}

impl Panel {
    /// Start the server on `port` (0: the system chooses). `wake` makes the window draw a
    /// frame.
    pub fn start(
        &mut self,
        port: u16,
        dir: Option<PathBuf>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), String> {
        self.server = None;
        let dir = dir.ok_or("no home folder for the connection file")?;
        let (window, calls) = Window::new(wake);
        self.server = Some((TcpServer::start(window, &dir, port)?, calls));
        Ok(())
    }

    /// Stop the server: its client is disconnected and the connection file deleted.
    pub fn stop(&mut self) {
        self.server = None;
    }

    /// The port it listens on, if it runs.
    pub fn port(&self) -> Option<u16> {
        self.server.as_ref().map(|s| s.0.port)
    }

    fn next(&self) -> Option<Call> {
        self.server.as_ref()?.1.try_recv().ok()
    }
}

/// Run the clients' waiting calls. A picture is taken when the frame is drawn.
pub fn run(ctx: &egui::Context, core: &mut Core) {
    while let Some(call) = core.mcp.next() {
        if !call.take() {
            continue;
        }
        if call.name == tools::WINDOW_IMAGE {
            // reading back a window without a size would end the program (egui_glow)
            let minimized = ctx.input(|i| {
                let v = i.viewport();
                v.minimized == Some(true)
                    || v.inner_rect
                        .is_some_and(|r| r.width() < 1.0 || r.height() < 1.0)
            });
            if minimized {
                call.answer(Err(
                    "the Rxcircuit window is minimized: use render to see the drawing".into(),
                ));
                continue;
            }
            ctx.request_screenshot(move |img| call.answer(picture(&img)));
            ctx.request_repaint();
            // what comes next must not show in the picture
            break;
        }
        let r = core.tool_call(&call.name, &call.args);
        call.answer(r);
        ctx.request_repaint();
    }
}

fn picture(img: &egui::ColorImage) -> ToolResult {
    let [w, h] = img.resolution();
    let f = w.div_ceil(PICTURE_WIDTH).max(1);
    let (ow, oh) = ((w / f).max(1), (h / f).max(1));
    let mut out = rxc_render::Image::new(ow as u32, oh as u32, [255, 255, 255, 255]);
    let px = img.pixels();
    for (i, d) in out.data.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % ow, i / ow);
        let mut sum = [0usize; 3];
        for k in 0..f * f {
            if let Some(p) = px.get((y * f + k / f) * w + x * f + k % f) {
                for (s, v) in sum.iter_mut().zip(p.to_srgba_unmultiplied()) {
                    *s += usize::from(v);
                }
            }
        }
        for (d, s) in d.iter_mut().zip(sum) {
            *d = (s / (f * f)) as u8;
        }
    }
    Ok(vec![
        Content::Text(format!("the Rxcircuit window, {ow}x{oh} pixels")),
        Content::Image {
            data: rxc_mcp::base64::encode(&rxc_render::encode_png(&out)),
            mime: "image/png",
        },
    ])
}

impl Core {
    /// Run a client's tool call on this window's drawing. What it prints also goes to the
    /// console.
    pub fn tool_call(&mut self, name: &str, args: &Json) -> ToolResult {
        if name == "run_menu" {
            let path = tools::menu_for_window(args)?;
            self.heard = Some(String::new());
            let r = self.run_menu(&path);
            let printed = self.heard.take().unwrap_or_default();
            let printed = printed.trim();
            let all = |s: String| match printed {
                "" => s,
                p => format!("{s}\n--- XCircuit output ---\n{p}"),
            };
            return match r {
                Ok(_) => Ok(vec![Content::Text(all(format!("invoked {path}")))]),
                Err(e) => Err(all(format!("{path}: {e}"))),
            };
        }
        let mut args = args.clone();
        if name == "open_file" {
            let replace = args.get("replace").and_then(Json::as_bool) == Some(true);
            let page = self.current_page();
            if !replace && self.page_changes(page) > 0 {
                return Err(format!(
                    "page {} has unsaved changes, and the file would replace it. Save it first \
                     (save_file), go to an empty page (eval_tcl: page make), or pass \
                     replace=true to lose the changes.",
                    page + 1
                ));
            }
            if let Json::Obj(o) = &mut args {
                o.retain(|(k, _)| k != "replace");
            }
        }
        // the tools work on the window's own script; an empty one stands in meanwhile
        let empty = Script {
            interp: rxc_tcl::Interp::new(),
            engine: self.script.engine.clone(),
            tags: self.script.tags.clone(),
            sim: self.script.sim.clone(),
        };
        let (session, lent) = Session::lend(std::mem::replace(&mut self.script, empty));
        let mut t = Tools::new(session);
        let r = t
            .call(name, &args)
            .unwrap_or_else(|| Err(format!("unknown tool '{name}'")));
        let (script, printed) = t.session.give_back(lent);
        self.script = script;
        self.catch_output();
        if !printed.is_empty() {
            self.console.output(&printed);
            if let Some(l) = printed.lines().rfind(|l| !l.trim().is_empty()) {
                self.status = l.trim().to_string();
            }
        }
        // a function that would quit does not, for a client
        if let Ok(mut e) = self.script.engine.try_borrow_mut() {
            e.ui_requests.retain(|q| q.function != "Exit");
        }
        self.settle();
        if name == "open_file" && r.is_ok() {
            self.fit();
        }
        r
    }
}

/// A command to copy.
fn command(ui: &mut egui::Ui, what: &str, line: &str) {
    ui.label(what);
    ui.horizontal(|ui| {
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(line.to_string());
        }
        ui.add(egui::Label::new(egui::RichText::new(line).monospace()).wrap());
    });
    ui.add_space(4.0);
}

/// The contents of the MCP Server window.
pub(crate) fn show(ui: &mut egui::Ui, core: &mut Core) -> Outcome {
    let p = &mut core.mcp;
    let mut start = false;
    let state = p
        .server
        .as_ref()
        .map(|(s, _)| (s.port, s.connected(), s.info.display().to_string()));
    match &state {
        Some((port, connected, info)) => {
            ui.horizontal(|ui| {
                let green = if ui.visuals().dark_mode {
                    egui::Color32::from_rgb(110, 210, 110)
                } else {
                    egui::Color32::from_rgb(0, 125, 0)
                };
                ui.colored_label(green, "Running");
                ui.label(format!("on 127.0.0.1, port {port}"));
                if ui.button("Stop").clicked() {
                    p.stop();
                }
            });
            ui.label(if *connected {
                "A client is connected."
            } else {
                "No client is connected."
            });
            // the state changes without any input here
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
            ui.label(format!(
                "Connection file (port and token, for you only): {info}"
            ));
        }
        None => {
            ui.horizontal(|ui| {
                ui.label("Stopped");
                ui.add_space(8.0);
                ui.label("Port:");
                let r = ui.add(
                    egui::TextEdit::singleline(&mut p.port)
                        .hint_text("automatic")
                        .desired_width(70.0),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                start = ui.button("Start").clicked() || enter;
            });
        }
    }
    if start {
        let port = p.port.trim();
        let port = if port.is_empty() {
            Ok(0)
        } else {
            port.parse::<u16>()
                .map_err(|_| "the port must be a number from 1 to 65535, or empty".to_string())
        };
        let ctx = ui.ctx().clone();
        let wake = move || ctx.request_repaint_of(egui::ViewportId::ROOT);
        p.error = port
            .and_then(|n| p.start(n, info_dir(), wake))
            .err()
            .unwrap_or_default();
    }
    if !p.error.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &p.error);
    }
    ui.separator();
    ui.label(
        "While it runs, an MCP client on this computer (such as Claude Code) can work on the \
         drawing in this window and see it. Every change can be undone. A client needs the \
         token in the connection file.",
    );
    ui.add_space(6.0);
    let exe = rxc_mcp::command::program()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "rxcircuit".into());
    command(
        ui,
        "Connect Claude Code to this window (start the server first):",
        &format!("claude mcp add rxcircuit-window --scope user -- \"{exe}\" mcp --attach"),
    );
    command(
        ui,
        "Or let it work on a drawing of its own, without a window:",
        &format!("claude mcp add rxcircuit --scope user -- \"{exe}\" mcp"),
    );
    let mut o = Outcome::Keep;
    if ui.button("Close").clicked() {
        o = Outcome::Close;
    }
    o
}

/// Start the server when the window opens (`--mcp-serve`).
pub(crate) fn serve(core: &mut Core, ctx: &egui::Context, port: u16) {
    let ctx = ctx.clone();
    let wake = move || ctx.request_repaint_of(egui::ViewportId::ROOT);
    match core.mcp.start(port, info_dir(), wake) {
        Ok(()) => {
            core.status = format!("MCP server on port {}", core.mcp.port().unwrap_or(0));
        }
        Err(e) => {
            core.status = format!("MCP server: {e}");
            core.mcp.error = e;
            core.ui_cmd(crate::core::UiCmd::McpInfo);
        }
    }
}

/// `rxcircuit mcp --attach [server]`: a client's stdio to an open window's server.
pub fn attach(server: Option<&str>) -> Result<(), String> {
    let dir = info_dir().ok_or("no home folder")?;
    rxc_mcp::tcp::attach(&dir, server, std::io::stdin(), std::io::stdout())
}
