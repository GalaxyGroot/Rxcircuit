// SPDX-License-Identifier: MIT
//! The `run_command` tool: any `rxcircuit` command line, as its own process (so a long
//! command does not stop the window), with its output returned.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Time a command may take, in seconds: when none is given, and at most.
pub const TIMEOUT: (i64, i64) = (120, 3600);
/// Most bytes of each output stream that are kept.
const MAX_STREAM: usize = 1 << 20;
/// How long to wait for the last output of a command that has ended.
const DRAIN: Duration = Duration::from_secs(2);

/// The command-line program: `rxcircuit` beside the running program, else the running
/// program itself.
pub fn program() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let cli = me.with_file_name(format!("rxcircuit{}", std::env::consts::EXE_SUFFIX));
    Some(if cli.is_file() { cli } else { me })
}

/// Read a stream to its end on a thread; keeps the first [`MAX_STREAM`] bytes.
fn reader(mut from: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut left = MAX_STREAM;
        let mut buf = [0u8; 8192];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 {
                break;
            }
            let keep = n.min(left);
            left -= keep;
            if keep > 0
                && tx
                    .send(buf.get(..keep).unwrap_or_default().to_vec())
                    .is_err()
            {
                break;
            }
        }
    });
    rx
}

/// Everything read until the stream ends or `until` passes.
fn drain(rx: &mpsc::Receiver<Vec<u8>>, until: Instant) -> String {
    let mut all = Vec::new();
    while let Ok(b) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        all.extend_from_slice(&b);
    }
    let cut = all.len() >= MAX_STREAM;
    let mut s = String::from_utf8_lossy(&all).into_owned();
    if cut {
        s.push_str("\n[output truncated]");
    }
    s
}

/// End a command and what it started.
fn kill(child: &mut Child) {
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &child.id().to_string()]);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        // the command leads its own process group
        let mut c = Command::new("kill");
        c.args(["-KILL", "--", &format!("-{}", child.id())]);
        c
    };
    hide(&mut c);
    let _ = c
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

/// No console window flashes up on Windows.
fn hide(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = c;
}

/// Whether `args` open a window that stays: `gui ...`, or a file alone.
fn opens_window(args: &[String], dir: Option<&Path>) -> bool {
    match args.first().map(String::as_str) {
        Some("gui") => !args
            .iter()
            .any(|a| matches!(a.as_str(), "--screenshot" | "--help" | "-h")),
        Some(f) if args.len() == 1 => dir
            .map_or_else(|| PathBuf::from(f), |d| d.join(f))
            .is_file(),
        _ => false,
    }
}

/// Run `program args` in `dir`. The reply is the output, an error if the command failed.
/// `cancelled` is asked while it runs (the client or the server is gone).
pub fn run(
    program: &Path,
    args: &[String],
    dir: Option<&Path>,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    if args.first().map(String::as_str) == Some("mcp")
        && !args.iter().any(|a| a == "--help" || a == "-h")
    {
        return Err("mcp is this server: a client starts it, it cannot run as a command".into());
    }
    if let Some(d) = dir {
        if !d.is_dir() {
            return Err(format!("no such folder: {}", d.display()));
        }
    }
    let line = format!("rxcircuit {}", args.join(" "));
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null());
    if let Some(d) = dir {
        c.current_dir(d);
    }
    hide(&mut c);
    let failed = |e: std::io::Error| format!("cannot run {}: {e}", program.display());
    if opens_window(args, dir) {
        let mut child = c
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failed)?;
        let pid = child.id();
        std::thread::spawn(move || child.wait());
        return Ok(format!("opened an Rxcircuit window (process {pid})"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let out = child.stdout.take().map(reader);
    let err = child.stderr.take().map(reader);
    let end = Instant::now() + timeout;
    let mut stopped = None;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {}
            Err(e) => {
                stopped = Some(format!("cannot wait for it: {e}"));
                kill(&mut child);
                break None;
            }
        }
        if Instant::now() >= end {
            stopped = Some(format!("stopped after {} s (timeout)", timeout.as_secs()));
        } else if cancelled() {
            stopped = Some("stopped: the client disconnected".into());
        }
        if stopped.is_some() {
            kill(&mut child);
            break None;
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let until = Instant::now() + DRAIN;
    let mut text = out.map(|r| drain(&r, until)).unwrap_or_default();
    let errors = err.map(|r| drain(&r, until)).unwrap_or_default();
    if !errors.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&errors);
    }
    let text = text.trim_end();
    match (stopped, status) {
        (None, Some(s)) if s.success() => Ok(if text.is_empty() {
            format!("{line}: done")
        } else {
            text.to_string()
        }),
        (why, s) => {
            let why = why.unwrap_or_else(|| match s.and_then(|s| s.code()) {
                Some(c) => format!("exit status {c}"),
                None => "ended by a signal".into(),
            });
            Err(format!("{line}: {why}\n{text}").trim_end().to_string())
        }
    }
}
