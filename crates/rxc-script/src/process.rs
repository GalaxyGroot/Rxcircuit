// SPDX-License-Identifier: MIT
//! Other programs Rxcircuit starts: no console window on Windows, output read as it
//! comes, and an end that includes what the program started itself.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// How long to wait for the last output of a program that has ended.
const DRAIN: Duration = Duration::from_millis(500);
/// Pieces of output waiting to be taken; a program that prints more waits.
const WAITING: usize = 256;

/// No console window flashes up on Windows.
pub fn hide(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = c;
}

/// Let `c` lead its own process group, so that [`kill`] ends all of it.
pub fn own_group(c: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = c;
}

/// End a program started with [`own_group`], and what it started.
pub fn kill(child: &mut Child) {
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &child.id().to_string()]);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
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

fn read(mut from: impl Read + Send + 'static, tx: SyncSender<Vec<u8>>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        while let Ok(n) = from.read(&mut buf) {
            let Some(b) = buf.get(..n).filter(|b| !b.is_empty()) else {
                break;
            };
            if tx.send(b.to_vec()).is_err() {
                break;
            }
        }
    });
}

/// How a program ended: `Err` says why it failed.
pub type End = Result<(), String>;

/// A running program.
pub struct Running {
    child: Child,
    out: Receiver<Vec<u8>>,
    /// The start of a line whose end has not come yet.
    part: Vec<u8>,
    /// Where a detached program's error messages go.
    log: Option<PathBuf>,
    ended: Option<(Instant, ExitStatus)>,
    started: Instant,
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(p) = self.log.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Running {
    /// Start `program args` in `dir`. A `detached` program opens a window that outlives
    /// it and this program: that window must not hold a pipe to this program, so only
    /// the error messages of a failed start are read, from a file.
    pub fn start(
        program: &Path,
        args: &[String],
        dir: Option<&Path>,
        detached: bool,
    ) -> Result<Running, String> {
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::null());
        if let Some(d) = dir {
            c.current_dir(d);
        }
        hide(&mut c);
        own_group(&mut c);
        let (tx, out) = std::sync::mpsc::sync_channel(WAITING);
        let mut log = None;
        if detached {
            c.stdout(Stdio::null()).stderr(Stdio::null());
            // several windows can be open, each with its own file
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!(
                "rxcircuit-waves-{}-{}.log",
                std::process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            ));
            if let Ok(f) = std::fs::File::create(&p) {
                c.stderr(f);
                log = Some(p);
            }
        } else {
            c.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        let mut child = c
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", program.display()))?;
        if let Some(o) = child.stdout.take() {
            read(o, tx.clone());
        }
        if let Some(e) = child.stderr.take() {
            read(e, tx);
        }
        Ok(Running {
            child,
            out,
            part: Vec::new(),
            log,
            ended: None,
            started: Instant::now(),
        })
    }

    /// How long ago it was started.
    pub fn age(&self) -> Duration {
        self.started.elapsed()
    }

    /// What it printed since the last call (whole lines, waiting up to `wait` for the
    /// first), and how it ended once it has.
    pub fn poll(&mut self, wait: Duration) -> (String, Option<End>) {
        let mut closed = false;
        let mut wait = wait;
        for _ in 0..WAITING {
            match self.out.recv_timeout(wait) {
                Ok(b) => self.part.extend_from_slice(&b),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    closed = true;
                    break;
                }
            }
            wait = Duration::ZERO;
        }
        if self.ended.is_none() {
            match self.child.try_wait() {
                Ok(Some(s)) => self.ended = Some((Instant::now(), s)),
                Ok(None) => {
                    // its output is closed but it still runs: do not spin
                    if closed {
                        std::thread::sleep(wait.min(Duration::from_millis(20)));
                    }
                }
                Err(e) => return (self.rest(), Some(Err(format!("cannot wait for it: {e}")))),
            }
        }
        let end = match self.ended {
            Some((at, s)) if closed || at.elapsed() > DRAIN => Some(match s.code() {
                Some(0) => Ok(()),
                Some(c) => Err(format!("exit status {c}")),
                None => Err("ended by a signal".to_string()),
            }),
            _ => None,
        };
        if end.is_some() {
            let mut text = self.rest();
            if let Some(p) = self.log.take() {
                if matches!(end, Some(Err(_))) {
                    text.push_str(&std::fs::read_to_string(&p).unwrap_or_default());
                }
                let _ = std::fs::remove_file(p);
            }
            return (text, end);
        }
        let whole = self
            .part
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |i| i + 1);
        let line: Vec<u8> = self.part.drain(..whole).collect();
        (text(&line), None)
    }

    fn rest(&mut self) -> String {
        text(&std::mem::take(&mut self.part))
    }

    /// End it and what it started.
    pub fn stop(&mut self) {
        kill(&mut self.child);
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).replace("\r\n", "\n")
}
