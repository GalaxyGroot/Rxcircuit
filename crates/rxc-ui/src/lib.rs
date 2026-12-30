// SPDX-License-Identifier: MIT
//! rxc-ui (L6): the native window of Rxcircuit (decision D1: egui, as RustFig does).
//!
//! XCircuit's Tk window rebuilt with egui: the menu bar, toolbar, drawing area with
//! scrollbars and info bar of `wrapper.tcl` ([`app`]), the Tcl console that replaces
//! tkcon ([`console`]) and the wrapper's dialogs ([`dialogs`]). The window holds no
//! drawing logic: every action is an engine command, a tool event (`rxc-engine::tools`)
//! or Tcl through the shared `rxc-script` interpreter ([`core`]), so everything is
//! undoable and scriptable; the drawing is the `rxc-render` raster renderer.

pub mod about;
pub mod app;
#[cfg(not(target_arch = "wasm32"))]
mod browse;
pub mod console;
pub mod core;
pub mod dialogs;
mod help_cmd;
mod icon;
pub mod keyedit;
pub mod keyfile;
pub mod keys;
#[cfg(not(target_arch = "wasm32"))]
mod logo;
pub mod mcp;
pub mod menus;
pub mod native_menu;
mod numbers;
pub mod rcfile;
#[cfg(not(target_arch = "wasm32"))]
mod register;
pub mod simulate;
pub mod state;
pub mod terminal;
pub mod view;
pub mod window;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_console;
#[cfg(test)]
mod tests_keys;
#[cfg(test)]
mod tests_mcp;
#[cfg(test)]
mod tests_menu;
#[cfg(test)]
mod tests_p8;
#[cfg(test)]
mod tests_rc;
#[cfg(test)]
mod tests_sim;

pub use app::{App, Shot};
pub use core::Core;

use rxc_engine::Env;
use std::path::PathBuf;

/// Window options.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Drawing to open.
    pub file: Option<String>,
    /// Save a screenshot of the window here after a few frames, then quit.
    pub screenshot: Option<PathBuf>,
    /// Window size in points.
    pub size: Option<(f32, f32)>,
    /// Tcl run in the window's interpreter after startup (as typed in the console).
    pub eval: Vec<String>,
    /// Start the MCP server on this port (0: the system chooses).
    pub mcp_serve: Option<u16>,
}

/// Open the window and run until it is closed.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(env: Env, opts: Options) -> Result<(), String> {
    let mut core = Core::new(env, None);
    core.console.logo();
    if opts.screenshot.is_none() {
        logo::print();
    }
    // the user's startup file and key bindings, after the defaults (a screenshot run
    // creates no file)
    core.keyfile = keyfile::default_path();
    core.rcfile = rcfile::default_path();
    core.start_up(opts.screenshot.is_none(), opts.file.as_deref());
    for t in &opts.eval {
        core.console.input = t.clone();
        console::submit(&mut core);
    }
    core.console.attach_history(console::default_history_path());
    // not for screenshots, nor for development builds (they would take the registration over)
    if opts.screenshot.is_none() && !cfg!(debug_assertions) {
        if let Some(message) = register::refresh() {
            core.status = message;
        }
    }
    let shot = opts.screenshot.clone().map(|path| Shot { path, frame: 8 });
    let app = App::new(core, shot);
    let result = app.shot_result.clone();
    let (w, h) = opts.size.unwrap_or((1100.0, 760.0));
    let title = match &opts.file {
        Some(f) => format!("Rxcircuit: {f}"),
        None => "Rxcircuit".to_string(),
    };
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([w, h])
        .with_title(title);
    if let Some(i) = icon::app_icon() {
        viewport = viewport.with_icon(i);
    }
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // the menus go to the macOS menu bar, except for screenshots (they show the window's
    // own menu bar) or with RXC_NATIVE_MENU=0
    let native_menu =
        opts.screenshot.is_none() && std::env::var("RXC_NATIVE_MENU").map_or(true, |v| v != "0");
    let mut app = app;
    no_window_tabs();
    eframe::run_native(
        "Rxcircuit",
        native,
        Box::new(move |cc| {
            if native_menu {
                app.init_native_menu(&cc.egui_ctx);
            }
            if let Some(port) = opts.mcp_serve {
                mcp::serve(&mut app.core, &cc.egui_ctx, port);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("cannot open the window: {e}"))?;
    if opts.screenshot.is_some() {
        let r = result.lock().ok().and_then(|mut s| s.take());
        return r
            .unwrap_or_else(|| Err("the window closed before the screenshot was taken".into()));
    }
    Ok(())
}

/// Dialogs and the console are separate windows: stop macOS from merging them into the
/// main window as tabs (it does when the main window is full screen, or with "Prefer tabs
/// when opening documents" set in System Settings).
#[cfg(target_os = "macos")]
fn no_window_tabs() {
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);
    }
}

#[cfg(not(target_os = "macos"))]
fn no_window_tabs() {}

/// The command-line program that is running (the window is `rxcircuit gui`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn cli_program() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    exe.to_str().map(str::to_string)
}
