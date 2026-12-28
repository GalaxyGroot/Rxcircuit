// SPDX-License-Identifier: MIT
//! The tools of an open window: each call goes from the connection's thread to the window,
//! which runs it between frames on the drawing the user sees ([`Call`]), and the reply
//! comes back. `run_command` runs on the connection's thread, so the window stays usable.

use crate::json::Json;
use crate::tools::{self, Args, ToolDef, ToolResult};
use crate::Backend;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long the window may take to start on a call.
const START: Duration = Duration::from_secs(20);
/// How long a picture of the window may take.
const PICTURE: Duration = Duration::from_secs(15);

const WAITING: u8 = 0;
const TAKEN: u8 = 1;
const GIVEN_UP: u8 = 2;

/// A tool call for the window.
pub struct Call {
    pub name: String,
    pub args: Json,
    state: Arc<AtomicU8>,
    reply: Sender<ToolResult>,
}

impl Call {
    /// Take the call to run it; `false` if the client no longer waits for it.
    pub fn take(&self) -> bool {
        self.state
            .compare_exchange(WAITING, TAKEN, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn answer(self, r: ToolResult) {
        let _ = self.reply.send(r);
    }
}

/// The connection's end of a window: sends calls and wakes the window up.
#[derive(Clone)]
pub struct Window {
    calls: Sender<Call>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Window {
    /// A window that `wake` wakes up, and the calls it has to answer.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> (Window, Receiver<Call>) {
        let (calls, rx) = mpsc::channel();
        let wake = Arc::new(wake);
        (Window { calls, wake }, rx)
    }
}

/// The tools of one client of a window.
pub struct Remote {
    window: Window,
    defs: Vec<ToolDef>,
    gone: Arc<AtomicBool>,
}

impl Remote {
    /// `gone` is set when the server stops or the client disconnects.
    pub fn new(window: Window, gone: Arc<AtomicBool>) -> Remote {
        Remote {
            window,
            defs: tools::window_defs(),
            gone,
        }
    }

    fn ask(&self, name: &str, args: &Json) -> ToolResult {
        let (reply, answer) = mpsc::channel();
        let state = Arc::new(AtomicU8::new(WAITING));
        let call = Call {
            name: name.to_string(),
            args: args.clone(),
            state: state.clone(),
            reply,
        };
        const CLOSED: &str = "the Rxcircuit window was closed";
        self.window.calls.send(call).map_err(|_| CLOSED)?;
        (self.window.wake)();
        let start = Instant::now();
        loop {
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => return r,
                Err(RecvTimeoutError::Disconnected) => return Err(CLOSED.into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.gone.load(Ordering::Relaxed) {
                let _ =
                    state.compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst);
                return Err("the MCP server was stopped".into());
            }
            if start.elapsed() > START
                && state
                    .compare_exchange(WAITING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                return Err(
                    "the Rxcircuit window did not answer: it may be minimized, busy, or \
                            waiting for the user in a file dialog"
                        .into(),
                );
            }
            if name == tools::WINDOW_IMAGE && start.elapsed() > PICTURE {
                return Err(
                    "no picture from the window system: the window may be minimized. Use render \
                     to see the drawing"
                        .into(),
                );
            }
        }
    }
}

impl Backend for Remote {
    fn instructions(&self) -> &'static str {
        "Drives the Rxcircuit window the user has open (a Rust reimplementation of the \
XCircuit schematic editor): every change shows in that window at once and can be undone with \
undo. The user may be working in it too, so look (xcircuit_status, render, window_image) \
before you replace or save something. To find how to do something, use search_functions (a \
catalog of all commands, key functions and menu entries), then describe_function; run them \
with eval_tcl, run_function or run_menu. run_command runs an rxcircuit command line (convert, \
netlist, ...) on files, apart from the window."
    }

    fn defs(&self) -> &[ToolDef] {
        &self.defs
    }

    fn call(&mut self, name: &str, args: &Json) -> Option<ToolResult> {
        let def = self.defs.iter().find(|d| d.name == name)?;
        let a = match Args::check(def, args) {
            Ok(a) => a,
            Err(e) => return Some(Err(e)),
        };
        Some(if name == tools::RUN_COMMAND {
            tools::run_command(&a, &|| self.gone.load(Ordering::Relaxed))
        } else {
            self.ask(name, args)
        })
    }
}
