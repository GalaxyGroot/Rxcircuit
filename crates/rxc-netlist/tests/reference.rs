// SPDX-License-Identifier: MIT
//! Netlists of every corpus drawing against the C XCircuit reference outputs
//! (`reference/expected/{examples,cases}/<file>.ps/`), in the order gen_reference.tcl
//! produces them: for each page, spice, spiceflat, sim, simflat, pcb, on one document
//! and one netlister (the C program keeps its netlist between commands).

use rxc_format::Env;
use rxc_model::params::NoEval;
use rxc_model::Doc;
use rxc_netlist::{Format, Netlister};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The refcheck.py masks that apply to netlists: the program name and version.
fn normalize(data: &[u8]) -> Vec<u8> {
    let s = String::from_utf8_lossy(data).replace("\r\n", "\n");
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(k) = rest.find("XCircuit v") {
        let (a, b) = rest.split_at(k);
        out.push_str(a);
        let after = &b["XCircuit v".len()..];
        if !after.starts_with(|c: char| c.is_ascii_digit()) {
            out.push_str("XCircuit v");
            rest = after;
            continue;
        }
        let end = after
            .find(|c: char| c.is_whitespace() || c == '"' || c == '<')
            .unwrap_or(after.len());
        let mut tail = &after[end..];
        if let Some(t) = tail.strip_prefix(" rev ") {
            let e = t
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                .unwrap_or(t.len());
            if e > 0 {
                tail = &t[e..];
            }
        }
        out.push_str("<PROGRAM>");
        rest = tail;
    }
    out.push_str(rest);
    out.into_bytes()
}

struct Step {
    fmt: Format,
    page: Option<usize>,
    ok: bool,
    msg: String,
}

fn parse_steps(dir: &Path) -> Vec<Step> {
    let text = std::fs::read_to_string(dir.join("steps.tsv")).unwrap_or_default();
    let mut v = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let Some(name) = f.first().and_then(|n| n.strip_prefix("netlist_")) else {
            continue;
        };
        let (ext, page) = match name.split_once('@') {
            Some((e, p)) => (e, p.parse::<usize>().ok()),
            None => (name, None),
        };
        let Some(fmt) = Format::ALL.iter().copied().find(|x| x.extension() == ext) else {
            continue;
        };
        v.push(Step {
            fmt,
            page,
            ok: f.get(1) == Some(&"ok"),
            msg: f.get(2).unwrap_or(&"").to_string(),
        });
    }
    v
}

#[test]
fn corpus_netlists() {
    let env = Env {
        lib_dirs: vec![root().join("runtime/lib")],
    };
    let mut pass: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut failures = Vec::new();
    for set in ["examples", "cases"] {
        let cdir = root().join("reference/corpus").join(set);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&cdir)
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        files.sort();
        for f in files {
            if f.extension().and_then(|e| e.to_str()) != Some("ps") {
                continue;
            }
            let fname = f
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if let Ok(only) = std::env::var("RXC_ONLY") {
                if !fname.contains(&only) {
                    continue;
                }
            }
            let edir = root().join("reference/expected").join(set).join(&fname);
            let steps = parse_steps(&edir);
            if steps.is_empty() {
                continue;
            }
            let mut doc = Doc::new();
            rxc_format::fonts::startup(&mut doc, &env);
            let mut ev = NoEval;
            if let Err(e) = rxc_format::loadfile(&mut doc, &env, &mut ev, &f.to_string_lossy()) {
                failures.push(format!("{fname}: load failed: {e}"));
                continue;
            }
            let first_page = doc.page;
            let mut nl = Netlister::new();
            // Results per output file name; a later write of the same name replaces it.
            let mut written: BTreeMap<String, (Vec<u8>, Format, String)> = BTreeMap::new();
            for st in &steps {
                let pg = st.page.map(|p| p.saturating_sub(1)).unwrap_or(first_page);
                let label = format!(
                    "{fname} {}{}",
                    st.fmt.extension(),
                    st.page.map(|p| format!("@{p}")).unwrap_or_default()
                );
                let e = pass.entry(st.fmt.extension()).or_default();
                let r = nl.write(&mut doc, &mut ev, pg, st.fmt);
                match (r, st.ok) {
                    (Ok((name, bytes)), true) => {
                        written.insert(name, (bytes, st.fmt, label));
                    }
                    (Err(m), false) if m == st.msg => {
                        e.0 += 1;
                        e.1 += 1;
                    }
                    (Ok((name, _)), false) => {
                        e.1 += 1;
                        failures.push(format!(
                            "{label}: expected error '{}', wrote {name}",
                            st.msg
                        ));
                    }
                    (Err(m), _) => {
                        e.1 += 1;
                        failures.push(format!("{label}: error '{m}', expected '{}'", st.msg));
                    }
                }
            }
            for (name, (bytes, fmt, label)) in written {
                let e = pass.entry(fmt.extension()).or_default();
                e.1 += 1;
                let exp = std::fs::read(edir.join(&name));
                match exp {
                    Ok(x) if normalize(&x) == normalize(&bytes) => e.0 += 1,
                    Ok(x) => {
                        failures.push(format!(
                            "{label} ({name}) differs:\n--- expected\n{}\n--- got\n{}",
                            String::from_utf8_lossy(&normalize(&x)),
                            String::from_utf8_lossy(&normalize(&bytes))
                        ));
                        if std::env::var("RXC_DUMP").is_ok() {
                            let _ = std::fs::write(
                                std::env::temp_dir().join(format!("rxc_{fname}_{name}")),
                                &bytes,
                            );
                        }
                    }
                    Err(_) => failures.push(format!("{label}: no expected file {name}")),
                }
            }
        }
    }
    for (k, (p, t)) in &pass {
        println!("{k:10} {p}/{t}");
    }
    for f in &failures {
        println!("FAIL {f}");
    }
    assert!(failures.is_empty(), "{} netlist mismatches", failures.len());
}
