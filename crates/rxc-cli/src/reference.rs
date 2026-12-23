// SPDX-License-Identifier: MIT
//! `rxcircuit reference <corpus> <out>`: produce the same output tree as
//! reference/tools/gen_reference.tcl does with the C XCircuit (for refcheck.py compare).

use crate::{default_env, startup_doc};
use rxc_format::Env;
use rxc_model::params::NoEval;
use rxc_model::*;
use rxc_script::Evaluator;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Tcl list element quoting for simple values (braces when needed).
fn tcl_elem(s: &str) -> String {
    if s.is_empty() {
        return "{}".into();
    }
    if s.chars()
        .any(|c| c.is_whitespace() || "{}[]$\";\\".contains(c))
    {
        format!("{{{s}}}")
    } else {
        s.to_string()
    }
}

/// Tcl's string form of a double (shortest round trip, always with a decimal point).
fn tcl_double(v: f64) -> String {
    let t = format!("{v:?}");
    if t.contains('e') && !t.contains('.') {
        t.replacen('e', ".0e", 1)
    } else {
        t
    }
}

/// Paths as the Docker reference run recorded them.
pub struct PathMap {
    pub pairs: Vec<(String, String)>,
}

impl PathMap {
    /// `apply` on bytes (SVG output need not be UTF-8).
    fn apply_bytes(&self, s: &[u8]) -> Vec<u8> {
        let mut t = s.to_vec();
        for (a, b) in &self.pairs {
            let (a, b) = (a.as_bytes(), b.as_bytes());
            if a.is_empty() {
                continue;
            }
            let mut out = Vec::with_capacity(t.len());
            let mut i = 0;
            while i < t.len() {
                if t[i..].starts_with(a) {
                    out.extend_from_slice(b);
                    i += a.len();
                } else {
                    out.push(t[i]);
                    i += 1;
                }
            }
            t = out;
        }
        t
    }

    fn apply(&self, s: &str) -> String {
        let mut t = s.to_string();
        for (a, b) in &self.pairs {
            if !a.is_empty() {
                t = t.replace(a.as_str(), b.as_str());
            }
        }
        t
    }
}

/// The page facts gen_reference.tcl writes to info.txt for a drawing.
pub fn info_text(doc: &Doc) -> String {
    let mut s = String::new();
    let pg = doc.pages.get(doc.page).cloned().unwrap_or_default();
    let obj = pg.object().and_then(|o| doc.obj(o));
    let _ = writeln!(
        s,
        "page_filename: {}",
        pg.filename.clone().unwrap_or_default()
    );
    let _ = writeln!(
        s,
        "page_label: {}",
        obj.map(|o| o.name.clone()).unwrap_or_default()
    );
    if let Some(o) = obj {
        let b = o.bbox;
        let _ = writeln!(
            s,
            "page_bbox: {{{} {}}} {{{} {}}}",
            b.lowerleft.x,
            b.lowerleft.y,
            b.lowerleft.x as i32 + b.width as i32,
            b.lowerleft.y as i32 + b.height as i32
        );
    }
    let cm = pg.coordstyle == CM;
    let cfact: f32 = if cm { 28.346_457 } else { 72.0 };
    let xs = pg.pagesize.x as f32 / cfact;
    let ys = pg.pagesize.y as f32 / cfact;
    let _ = writeln!(
        s,
        "page_size: {} x {} {}",
        tcl_double(xs as f64),
        tcl_double(ys as f64),
        if cm { "cm" } else { "in" }
    );
    let _ = writeln!(s, "page_scale: {}", tcl_double(pg.outscale as f64));
    let _ = writeln!(s, "page_orientation: {}", pg.orient);
    let _ = writeln!(
        s,
        "page_encapsulation: {}",
        if pg.pmode & 1 != 0 { "full" } else { "eps" }
    );
    let mut ev = NoEval;
    let links = rxc_format::writer::pagetotals_total(doc, doc.page, &mut ev)
        .iter()
        .filter(|&&c| c > 0)
        .count();
    let _ = writeln!(s, "page_links: {links}");
    let list: Vec<String> = doc
        .pages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.pageinst.is_some())
        .map(|(i, _)| (i + 1).to_string())
        .collect();
    let _ = writeln!(s, "page_list: {}", list.join(" "));
    s
}

/// Facts for a library file (gen_reference.tcl, ".lps" branch) and the technology to save.
fn library_info(doc: &Doc, input: &Path) -> (String, Option<Option<String>>) {
    let mut s = String::new();
    let ul = doc.userlib();
    let objs: Vec<String> = doc
        .libs
        .get(ul)
        .map(|l| l.objects.iter().map(|&o| tcl_elem(doc.name(o))).collect())
        .unwrap_or_default();
    let _ = writeln!(s, "library_list: {}", objs.join(" "));
    let dirs: Vec<String> = doc.libs.iter().map(|l| tcl_elem(&l.name)).collect();
    let _ = writeln!(s, "library_directory: {}", dirs.join(" "));
    let techs: Vec<String> = doc
        .technologies
        .iter()
        .map(|t| tcl_elem(&t.technology))
        .collect();
    let _ = writeln!(s, "technology_list: {}", techs.join(" "));
    let mut files = Vec::new();
    for t in &doc.technologies {
        files.push(tcl_elem(&t.technology));
        files.push(tcl_elem(
            t.filename.as_deref().unwrap_or("(no associated file)"),
        ));
    }
    let _ = writeln!(s, "technology_files: {}", files.join(" "));
    let stem = |p: &str| -> String {
        let q = Path::new(p);
        q.with_extension("").to_string_lossy().to_string()
    };
    let input_s = input.to_string_lossy().to_string();
    let mut tech: Option<String> = None;
    let mut mtch = "none";
    for t in &doc.technologies {
        if let Some(f) = &t.filename {
            let norm = std::fs::canonicalize(f)
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or(f.clone());
            if stem(&norm) == stem(&input_s) {
                tech = Some(t.technology.clone());
                mtch = "exact";
            }
        }
    }
    if mtch == "none" {
        let tail = |p: &str| {
            Path::new(p)
                .file_stem()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        for t in &doc.technologies {
            if let Some(f) = &t.filename {
                if tail(f) == tail(&input_s) {
                    tech = Some(t.technology.clone());
                    mtch = "basename";
                }
            }
        }
    }
    if mtch == "none"
        && doc.technologies.iter().any(|t| t.technology.is_empty())
        && !objs.is_empty()
    {
        tech = Some(String::new());
        mtch = "user";
    }
    let _ = writeln!(s, "technology_name: {}", tech.clone().unwrap_or_default());
    let _ = writeln!(s, "technology_match: {mtch}");
    if mtch != "none" {
        let t = tech.clone().unwrap_or_default();
        let tq = if t.is_empty() { None } else { Some(t.as_str()) };
        let names: Vec<String> = doc
            .libs
            .iter()
            .flat_map(|l| l.objects.iter())
            .filter(|&&o| rxc_format::writer::compare_technology(doc.name(o), tq))
            .map(|&o| {
                let n = doc.name(o);
                tcl_elem(n.find("::").map(|p| &n[p + 2..]).unwrap_or(n))
            })
            .collect();
        let _ = writeln!(s, "technology_objects: {}", names.join(" "));
        return (s, Some(tech));
    }
    (s, None)
}

fn write(path: &Path, data: &[u8]) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(path, data);
}

fn one_library(env: &Env, input: &Path, outdir: &Path, pm: &PathMap) {
    let _ = std::fs::create_dir_all(outdir.join(".input"));
    let copy = outdir
        .join(".input")
        .join(input.file_name().unwrap_or_default());
    let _ = std::fs::copy(input, &copy);
    let copy = std::fs::canonicalize(&copy).unwrap_or(copy);
    let mut steps = String::from("start\tok\t3.10\n");
    let mut doc = startup_doc(env);
    let mut ev = Evaluator::new();
    let ul = rxc_format::reader::LIBRARY + doc.userlib() as i32;
    if rxc_format::reader::library_load_command(&mut doc, env, &mut ev, &copy.to_string_lossy(), ul)
    {
        steps.push_str("library_load\tok\t\n");
        let (info, tech) = library_info(&doc, &copy);
        write(&outdir.join("info.txt"), pm.apply(&info).as_bytes());
        match tech {
            Some(t) => {
                let b = rxc_format::writer::savetechnology_bytes(&mut doc, &mut ev, t.as_deref());
                write(&outdir.join("roundtrip.lps"), &b);
                steps.push_str("save_roundtrip\tok\t\n");
            }
            None => {
                steps.push_str("save_roundtrip\terror\tno technology recorded for the input file\n")
            }
        }
    } else {
        steps.push_str("library_load\terror\tError loading library.\n");
    }
    let log: String = doc.log.iter().map(|l| format!("{l}\n")).collect();
    write(&outdir.join("log.txt"), log.as_bytes());
    write(&outdir.join("steps.tsv"), steps.as_bytes());
}

fn one_drawing(env: &Env, input: &Path, outdir: &Path, pm: &PathMap) {
    let _ = std::fs::create_dir_all(outdir.join(".input"));
    let copy = outdir
        .join(".input")
        .join(input.file_name().unwrap_or_default());
    let _ = std::fs::copy(input, &copy);
    let copy = std::fs::canonicalize(&copy).unwrap_or(copy);
    let mut steps = String::from("start\tok\t3.10\n");
    let mut doc = startup_doc(env);
    let mut ev = Evaluator::new();
    match rxc_format::loadfile(&mut doc, env, &mut ev, &copy.to_string_lossy()) {
        Ok(()) => {
            steps.push_str("page_load\tok\t1\n");
            write(
                &outdir.join("info.txt"),
                pm.apply(&info_text(&doc)).as_bytes(),
            );
            match rxc_format::writer::savefile_bytes(&mut doc, env, &mut ev) {
                Ok(b) => {
                    write(&outdir.join("roundtrip.ps"), &b);
                    steps.push_str("save_roundtrip\tok\t\n");
                }
                Err(e) => steps.push_str(&format!("save_roundtrip\terror\t{e}\n")),
            }
            // SVG and netlists of every page (one netlister per document, as in C)
            let mut netlister = rxc_netlist::Netlister::new();
            let pages: Vec<usize> = doc
                .pages
                .iter()
                .enumerate()
                .filter(|(_, p)| p.pageinst.is_some())
                .map(|(i, _)| i)
                .collect();
            for (k, &pg) in pages.iter().enumerate() {
                let sfx = if k == 0 {
                    String::new()
                } else {
                    format!("@{}", pg + 1)
                };
                if k > 0 {
                    doc.page = pg;
                    steps.push_str(&format!("goto{sfx}\tok\t1\n"));
                }
                let cur = doc.page;
                let svg = rxc_render::svg_export(&mut doc, &mut ev, cur);
                // the SVG comment names the input file: map it as the C run's paths
                write(
                    &outdir.join(format!("page{sfx}.svg")),
                    &pm.apply_bytes(&svg),
                );
                steps.push_str(&format!("svg{sfx}\tok\t\n"));
                for fmt in rxc_netlist::Format::ALL {
                    let step = format!("netlist_{}{sfx}", fmt.extension());
                    match netlister.write(&mut doc, &mut ev, cur, fmt) {
                        Ok((name, bytes)) => {
                            write(&outdir.join(&name), &bytes);
                            steps.push_str(&format!("{step}\tok\t\n"));
                        }
                        Err(e) => steps.push_str(&format!("{step}\terror\t{e}\n")),
                    }
                }
            }
        }
        Err(e) => steps.push_str(&format!("page_load\terror\t{e}\n")),
    }
    let log: String = doc.log.iter().map(|l| format!("{l}\n")).collect();
    write(&outdir.join("log.txt"), log.as_bytes());
    write(&outdir.join("steps.tsv"), steps.as_bytes());
}

/// Run over every corpus file (examples, cases); writes <out>/<group>/<file>/...
pub fn run(env: &Env, corpus: &str, out: &str) -> ExitCode {
    let _ = default_env;
    let corpus = PathBuf::from(corpus);
    let out = PathBuf::from(out);
    let mut n = 0;
    let _ = std::fs::create_dir_all(&out);
    let outabs = std::fs::canonicalize(&out).unwrap_or(out.clone());
    let mut pairs: Vec<(String, String)> = Vec::new();
    pairs.push((outabs.to_string_lossy().to_string(), "/out".into()));
    for d in &env.lib_dirs {
        if let Ok(c) = std::fs::canonicalize(d) {
            pairs.push((format!("{}/", c.to_string_lossy()), "/opt/xcircuit/".into()));
        }
        pairs.push((format!("{}/", d.to_string_lossy()), "/opt/xcircuit/".into()));
    }
    let pm = PathMap { pairs };
    if let Ok(rd) = std::fs::read_dir(corpus.join("libraries")) {
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "lps"))
            .collect();
        files.sort();
        for f in files {
            let name = f
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default();
            one_library(env, &f, &outabs.join("libraries").join(&name), &pm);
            n += 1;
        }
    }
    for group in ["examples", "cases"] {
        let Ok(rd) = std::fs::read_dir(corpus.join(group)) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "ps"))
            .collect();
        files.sort();
        for f in files {
            let name = f
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default();
            one_drawing(env, &f, &outabs.join(group).join(&name), &pm);
            n += 1;
        }
    }
    eprintln!("{n} files");
    n = run_scripts(env, &corpus, &outabs, &pm);
    eprintln!("{n} script cases");
    n = run_api_probes(env, &corpus, &outabs);
    eprintln!("{n} API probe commands");
    ExitCode::SUCCESS
}

/// The P0-6 API probes, as reference/tools/run_probe.tcl writes them with the C XCircuit:
/// `<out>/api/<cmd>.tsv`, one fresh session per command with
/// `<corpus>/cases/case_hier.ps` copied into a work directory and loaded. Returns the
/// number of commands run.
fn run_api_probes(env: &Env, corpus: &Path, outabs: &Path) -> usize {
    let probes = corpus.join("../tools/probes.tcl");
    let fixture_src = corpus.join("cases/case_hier.ps");
    if !probes.is_file() || !fixture_src.is_file() {
        eprintln!("probes.tcl or case_hier.ps not found: API probes skipped");
        return 0;
    }
    // absolute: the probes run in a work directory
    let probes = std::fs::canonicalize(&probes).unwrap_or(probes);
    let fixture_src = std::fs::canonicalize(&fixture_src).unwrap_or(fixture_src);
    // the probe file defines the dict `probes` (command -> probe list)
    let mut it = rxc_tcl::Interp::new();
    let cmds = it
        .eval(&format!(
            "source {{{}}}; dict keys $probes",
            probes.to_string_lossy()
        ))
        .ok()
        .and_then(|l| rxc_tcl::parse_list(&l).ok())
        .unwrap_or_default();
    let work = outabs.join(".probework");
    let api = outabs.join("api");
    let _ = std::fs::create_dir_all(&work);
    let _ = std::fs::create_dir_all(&api);
    let work = std::fs::canonicalize(&work).unwrap_or(work);
    let fixture = work.join("fixture.ps");
    let cwd = std::env::current_dir().ok();
    let _ = std::env::set_current_dir(&work);
    let mut n = 0;
    for cmd in cmds {
        let _ = std::fs::copy(&fixture_src, &fixture);
        let args = (
            env.clone(),
            cmd.clone(),
            work.to_string_lossy().to_string(),
            fixture.to_string_lossy().to_string(),
            probes.to_string_lossy().to_string(),
        );
        // the interpreter needs a large native stack (as in the api_probes test)
        let lines = std::thread::Builder::new()
            .stack_size(512 << 20)
            .spawn(move || {
                let (env, cmd, work, fixture, probes) = args;
                rxc_script::probes::run_command(env, &cmd, &work, &fixture, &probes)
            })
            .ok()
            .and_then(|h| h.join().ok())
            .unwrap_or_else(|| Err("probe thread failed".into()))
            .unwrap_or_else(|e| vec![format!("-\tstart\terror\t{e}")]);
        let mut text = lines.join("\n");
        text.push('\n');
        write(&api.join(format!("{cmd}.tsv")), text.as_bytes());
        n += 1;
    }
    if let Some(c) = cwd {
        let _ = std::env::set_current_dir(c);
    }
    let _ = std::fs::remove_dir_all(&work);
    n
}

/// The cases of reference/tools/gen_scripts.tcl (run_scripts.sh).
pub const SCRIPT_CASES: [&str; 4] = ["sinusoid", "keybindings", "xcircuitrc_music", "pcbout"];

/// The P6-3 script outputs, as run_scripts.sh writes them with the C XCircuit:
/// `<out>/scripts/<case>/` with steps.tsv (paths as the Docker run recorded them), the
/// files the case writes, log.txt and exit.txt. gen_scripts.tcl is found next to the
/// corpus (`<corpus>/../tools`); returns the number of cases run.
fn run_scripts(env: &Env, corpus: &Path, outabs: &Path, pm: &PathMap) -> usize {
    let script = corpus.join("../tools/gen_scripts.tcl");
    let Some(lib) = env
        .lib_dirs
        .iter()
        .find(|d| d.join("xcircuit.tcl").is_file())
    else {
        eprintln!("no xcircuit.tcl in the library directories: script cases skipped");
        return 0;
    };
    if !script.is_file() {
        eprintln!("{}: not found, script cases skipped", script.display());
        return 0;
    }
    let lib = std::fs::canonicalize(lib).unwrap_or(lib.clone());
    let cwd = std::env::current_dir().ok();
    let mut n = 0;
    for case in SCRIPT_CASES {
        let dest = outabs.join("scripts").join(case);
        let _ = std::fs::remove_dir_all(&dest);
        let _ = std::fs::create_dir_all(&dest);
        let args = vec![
            lib.to_string_lossy().to_string(),
            case.to_string(),
            dest.to_string_lossy().to_string(),
        ];
        let job = crate::script::Job::File(script.to_string_lossy().to_string(), args);
        let (code, log) = crate::script::run_status(env.clone(), job, true)
            .unwrap_or((-1, "the script thread failed\n".into()));
        // gen_scripts.tcl changes directory
        if let Some(c) = &cwd {
            let _ = std::env::set_current_dir(c);
        }
        if let Ok(steps) = std::fs::read_to_string(dest.join("steps.tsv")) {
            write(&dest.join("steps.tsv"), pm.apply(&steps).as_bytes());
        }
        write(&dest.join("log.txt"), log.as_bytes());
        write(&dest.join("exit.txt"), format!("{code}\n").as_bytes());
        n += 1;
    }
    n
}
