// SPDX-License-Identifier: MIT
//! P2-3: mutation fuzzing of the reader and writer. Every corpus file is mutated with a
//! deterministic generator (byte flips, truncation, token insertion and deletion, line
//! duplication, number replacement) and loaded and saved again; the test fails on any
//! panic. RXC_FUZZ_ITERS sets mutations per file (default 40), RXC_FUZZ_SECS a time budget.

use rxc_format::{reader, writer, Env};
use rxc_model::params::NoEval;
use rxc_model::Doc;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() as usize) % n
        }
    }
}

const TOKENS: &[&[u8]] = &[
    b" polygon\n",
    b" label\n",
    b" pinlabel\n",
    b" xcarc\n",
    b" ellipse\n",
    b" spline\n",
    b" beginpath\n",
    b" endpath\n",
    b" polyc\n",
    b" curveto\n",
    b" arc\n",
    b" arcn\n",
    b" begingate\n",
    b" endgate\n",
    b"} def\n",
    b"/::x {\n",
    b"{\n",
    b" scb\n",
    b" sce\n",
    b" mark ",
    b" ctmk ",
    b"<<",
    b">>",
    b"(",
    b")",
    b"{",
    b"}",
    b"[",
    b"]",
    b"\\",
    b"@v1 ",
    b"%%Page: 1 1\n",
    b"showpage\n",
    b" -32768 ",
    b" 32767 ",
    b" 99999999999 ",
    b" nan ",
    b" inf ",
    b" 1e40 ",
    b" -0.0 ",
    b" addtox ",
    b" addtoy ",
    b" libinst\n",
    b"% bbox\n",
    b" graphic\n",
    b"%imagedata 4 4\n",
    b" beginparm\n",
    b" 300 beginparm\n",
    b"/sv ",
    b"/nn ",
    b"{/Helvetica cf} ",
    b"{/Nosuchfont 2.0 cf} ",
    b"{ss} ",
    b"{Ss} ",
    b"{CR} ",
    b"{1 2 Kn} ",
    b"{100 MR} ",
    b"% hidden\n",
    b"% is_schematic\n",
    b"% x is_symbol\n",
    b"% trivial\n",
    b" 0.5 0.5 0.5 scb\n",
];

fn mutate(rng: &mut Lcg, data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    let n = 1 + rng.below(6);
    for _ in 0..n {
        let len = d.len();
        match rng.below(8) {
            0 if len > 0 => {
                let i = rng.below(len);
                d[i] = rng.next() as u8;
            }
            1 => d.truncate(rng.below(len + 1)),
            2 => {
                let i = rng.below(len + 1);
                let t = TOKENS[rng.below(TOKENS.len())];
                d.splice(i..i, t.iter().copied());
            }
            3 if len > 0 => {
                let a = rng.below(len);
                let b = (a + rng.below(200)).min(len);
                d.drain(a..b);
            }
            4 if len > 0 => {
                // duplicate a chunk
                let a = rng.below(len);
                let b = (a + rng.below(400)).min(len);
                let chunk: Vec<u8> = d[a..b].to_vec();
                let i = rng.below(d.len() + 1);
                d.splice(i..i, chunk);
            }
            5 if len > 0 => {
                // replace a digit run with an extreme number
                let i = rng.below(len);
                if let Some(off) = d[i..].iter().position(|c| c.is_ascii_digit()) {
                    let s = i + off;
                    let mut e = s;
                    while e < d.len() && d[e].is_ascii_digit() {
                        e += 1;
                    }
                    let rep: &[u8] =
                        [b"0".as_slice(), b"65535", b"-65536", b"2147483648", b"999"][rng.below(5)];
                    d.splice(s..e, rep.iter().copied());
                }
            }
            6 => {
                // a very long line
                let i = rng.below(len + 1);
                let mut long = vec![b'('; 1 + rng.below(3000)];
                long.push(b'\n');
                d.splice(i..i, long);
            }
            _ => {
                let i = rng.below(len + 1);
                d.splice(i..i, std::iter::repeat_n(b'\n', 1 + rng.below(3)));
            }
        }
    }
    d
}

fn env() -> Env {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Env {
        lib_dirs: vec![here.join("../../runtime/lib")],
    }
}

fn corpus() -> Vec<PathBuf> {
    let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for g in ["examples", "cases", "libraries"] {
        if let Ok(rd) = std::fs::read_dir(here.join("../../reference/corpus").join(g)) {
            for e in rd.flatten() {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn fuzz_reader_writer() {
    let env = env();
    let mut base = Doc::new();
    rxc_format::fonts::startup(&mut base, &env);
    let iters: usize = std::env::var("RXC_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let budget = Duration::from_secs(
        std::env::var("RXC_FUZZ_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(600),
    );
    let start = Instant::now();
    // Watchdog: an input that takes more than RXC_FUZZ_HANG seconds is a hang; save it.
    let hang = Duration::from_secs(
        std::env::var("RXC_FUZZ_HANG")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30),
    );
    let current: std::sync::Arc<std::sync::Mutex<(Instant, String)>> =
        std::sync::Arc::new(std::sync::Mutex::new((Instant::now(), String::new())));
    {
        let cur = current.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            if let Ok(g) = cur.lock() {
                if !g.1.is_empty() && g.0.elapsed() > hang {
                    eprintln!(
                        "HANG: input {} took more than {:?} (saved to {})",
                        g.1,
                        hang,
                        std::env::temp_dir().join("rxc-fuzz-current").display()
                    );
                    std::process::exit(3);
                }
            }
        });
    }
    let seed: u64 = std::env::var("RXC_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x5eed_1234_abcd);
    let mut rng = Lcg(seed);
    let mut runs = 0;
    for path in corpus() {
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        for k in 0..iters {
            if start.elapsed() > budget {
                break;
            }
            let m = mutate(&mut rng, &data);
            let name = format!("{}#{k}", path.display());
            let _ = std::fs::write(std::env::temp_dir().join("rxc-fuzz-current"), &m);
            if let Ok(mut g) = current.lock() {
                *g = (Instant::now(), name.clone());
            }
            let mut doc = base.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut ev = NoEval;
                if path.extension().is_some_and(|x| x == "lps") {
                    let tmp =
                        std::env::temp_dir().join(format!("rxc-fuzz-{}.lps", std::process::id()));
                    let _ = std::fs::write(&tmp, &m);
                    let ul = reader::LIBRARY + doc.userlib() as i32;
                    reader::library_load_command(
                        &mut doc,
                        &env,
                        &mut ev,
                        &tmp.to_string_lossy(),
                        ul,
                    );
                    let _ = writer::savetechnology_bytes(&mut doc, &mut ev, None);
                    let _ = std::fs::remove_file(&tmp);
                } else {
                    let _ = reader::loadfile_bytes(&mut doc, &env, &mut ev, "fuzz.ps", m.clone());
                    let _ = writer::savefile_bytes(&mut doc, &env, &mut ev);
                }
            }));
            if r.is_err() {
                let dump = std::env::temp_dir().join("rxc-fuzz-crash.ps");
                let _ = std::fs::write(&dump, &m);
                panic!(
                    "panic on mutated input {name} (saved to {})",
                    dump.display()
                );
            }
            runs += 1;
        }
    }
    eprintln!(
        "fuzz: {runs} mutated inputs in {:?}, no panics",
        start.elapsed()
    );
    assert!(runs > 0);
}

/// Re-run one saved input: RXC_FUZZ_FILE=<path> cargo test --test fuzz one_file -- --nocapture
#[test]
fn one_file() {
    let Ok(p) = std::env::var("RXC_FUZZ_FILE") else {
        return;
    };
    let data = std::fs::read(&p).expect("read");
    let env = env();
    let mut doc = Doc::new();
    rxc_format::fonts::startup(&mut doc, &env);
    let mut ev = NoEval;
    let t = Instant::now();
    let r = reader::loadfile_bytes(&mut doc, &env, &mut ev, "fuzz.ps", data);
    eprintln!("load: {:?} in {:?}", r.err(), t.elapsed());
    let t = Instant::now();
    let w = writer::savefile_bytes(&mut doc, &env, &mut ev);
    eprintln!(
        "save: {} bytes in {:?}",
        w.map(|b| b.len()).unwrap_or(0),
        t.elapsed()
    );
}
