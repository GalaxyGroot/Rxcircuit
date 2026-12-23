// SPDX-License-Identifier: MIT
//! Batch conversions: `convert`, `svg`, `png`, `netlist` (no window, no engine).

use crate::startup_doc;
use rxc_format::Env;
use rxc_model::Doc;
use rxc_netlist::{Format, Netlister};
use rxc_render::RenderOptions;
use rxc_script::Evaluator;
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

/// A command-line failure: exit code 2 (usage) or 1 (anything else) with a message.
pub enum Fail {
    Usage(String),
    Run(String),
}

impl Fail {
    pub fn exit(self, command: &str) -> ExitCode {
        match self {
            Fail::Usage(m) => {
                eprintln!("rxcircuit: {m}");
                eprintln!("run `rxcircuit help {command}` for usage");
                ExitCode::from(2)
            }
            Fail::Run(m) => {
                eprintln!("rxcircuit: {m}");
                ExitCode::FAILURE
            }
        }
    }
}

/// Largest image side accepted on the command line (the renderer clamps further).
const MAX_SIDE: u32 = 16384;

/// Options shared by the conversions: page (1-based), image size, resolution.
#[derive(Default)]
pub struct Opts {
    pub page: Option<usize>,
    pub size: Option<(u32, u32)>,
    pub dpi: Option<f64>,
    pub full: bool,
}

/// Split `args` into positional arguments and `--page N`, `--size WxH`, `--dpi D`,
/// `--full` options (also `--page=N` forms).
pub fn parse_opts(args: &[String]) -> Result<(Vec<String>, Opts), Fail> {
    let mut pos = Vec::new();
    let mut o = Opts::default();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        let (key, inline) = match a.split_once('=') {
            Some((k, v)) if a.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, Fail> {
            if let Some(v) = &inline {
                return Ok(v.clone());
            }
            i += 1;
            args.get(i)
                .cloned()
                .ok_or_else(|| Fail::Usage(format!("{name} needs a value")))
        };
        match key.as_str() {
            "--page" | "-p" => {
                let v = value("--page")?;
                o.page = Some(parse_page(&v)?);
            }
            "--size" | "-s" => {
                let v = value("--size")?;
                o.size = Some(parse_size(&v)?);
            }
            "--dpi" | "-d" => {
                let v = value("--dpi")?;
                match v.parse::<f64>() {
                    Ok(d) if d.is_finite() && d > 0.0 && d <= 9600.0 => o.dpi = Some(d),
                    _ => return Err(Fail::Usage(format!("bad --dpi \"{v}\" (0 < dpi <= 9600)"))),
                }
            }
            "--full" => o.full = true,
            k if k.starts_with("--") => return Err(Fail::Usage(format!("unknown option {k}"))),
            _ => pos.push(a.clone()),
        }
        i += 1;
    }
    Ok((pos, o))
}

/// A 1-based page number.
pub fn parse_page(s: &str) -> Result<usize, Fail> {
    match s.parse::<usize>() {
        Ok(p) if p >= 1 => Ok(p),
        _ => Err(Fail::Usage(format!(
            "bad page \"{s}\" (pages are numbered from 1)"
        ))),
    }
}

/// `WxH` in pixels.
fn parse_size(s: &str) -> Result<(u32, u32), Fail> {
    let bad = || {
        Fail::Usage(format!(
            "bad --size \"{s}\" (expected WIDTHxHEIGHT, e.g. 800x600)"
        ))
    };
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let w: u32 = w.trim().parse().map_err(|_| bad())?;
    let h: u32 = h.trim().parse().map_err(|_| bad())?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(bad());
    }
    Ok((w, h))
}

/// Load a drawing into a started-up document.
pub fn load(env: &Env, path: &str) -> Result<(Doc, Evaluator), Fail> {
    let mut doc = startup_doc(env);
    let mut ev = Evaluator::new();
    rxc_format::loadfile(&mut doc, env, &mut ev, path)
        .map_err(|e| Fail::Run(format!("{path}: {e}")))?;
    Ok((doc, ev))
}

/// The pages in use (0-based).
pub fn used_pages(doc: &Doc) -> Vec<usize> {
    (0..doc.pages.len())
        .filter(|&i| doc.pages.get(i).is_some_and(|p| p.pageinst.is_some()))
        .collect()
}

/// The 0-based page for a 1-based request (default: the page the file loaded into).
pub fn select_page(doc: &Doc, page: Option<usize>) -> Result<usize, Fail> {
    let used = used_pages(doc);
    match page {
        None => Ok(doc.page),
        Some(p) if used.contains(&(p - 1)) => Ok(p - 1),
        Some(p) => {
            let list: Vec<String> = used.iter().map(|i| (i + 1).to_string()).collect();
            Err(Fail::Run(format!(
                "no page {p} (pages: {})",
                list.join(" ")
            )))
        }
    }
}

fn write_out(path: &str, data: &[u8]) -> Result<(), Fail> {
    if path == "-" {
        let mut so = std::io::stdout().lock();
        return so
            .write_all(data)
            .and_then(|()| so.flush())
            .map_err(|e| Fail::Run(format!("stdout: {e}")));
    }
    std::fs::write(path, data).map_err(|e| Fail::Run(format!("{path}: {e}")))
}

/// The output kinds `convert` knows, by file extension.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Ps,
    Svg,
    Png,
    Pdf,
}

pub fn kind_of(path: &str) -> Option<Kind> {
    let ext = Path::new(path)
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "ps" | "eps" => Some(Kind::Ps),
        "svg" => Some(Kind::Svg),
        "png" => Some(Kind::Png),
        "pdf" => Some(Kind::Pdf),
        _ => None,
    }
}

/// Write `out` from a loaded document.
pub fn export(
    env: &Env,
    doc: &mut Doc,
    ev: &mut Evaluator,
    kind: Kind,
    out: &str,
    o: &Opts,
) -> Result<(), Fail> {
    match kind {
        Kind::Ps => {
            if let Some(p) = o.page {
                doc.page = select_page(doc, Some(p))?;
            }
            let b = rxc_format::writer::savefile_bytes(doc, env, ev).map_err(Fail::Run)?;
            write_out(out, &b)
        }
        Kind::Svg => {
            let pg = select_page(doc, o.page)?;
            let b = rxc_render::svg::svg_export_opt(doc, ev, pg, o.full);
            write_out(out, &b)
        }
        Kind::Png => {
            let pg = select_page(doc, o.page)?;
            let ro = RenderOptions {
                dpi: o.dpi.unwrap_or(RenderOptions::default().dpi),
                size: o.size,
            };
            let img = rxc_render::render_page_rgba(doc, ev, pg, &ro);
            write_out(out, &rxc_render::encode_png(&img))
        }
        Kind::Pdf => {
            let b = match o.page {
                Some(p) => {
                    let pg = select_page(doc, Some(p))?;
                    rxc_render::pdf_export(doc, ev, &[pg])
                }
                None => rxc_render::pdf_export_all(doc, ev),
            };
            write_out(out, &b)
        }
    }
}

/// `convert <in> <out> [options]`, `svg <in> <out> [page]`, `png <in> <out> [options]`.
pub fn convert(env: &Env, args: &[String], forced: Option<Kind>) -> Result<(), Fail> {
    let (pos, mut o) = parse_opts(args)?;
    let (input, out, page) = match pos.as_slice() {
        [i, out] => (i, out, None),
        [i, out, p] if forced.is_some() => (i, out, Some(p)),
        _ => return Err(Fail::Usage("expected <input> <output>".into())),
    };
    if let Some(p) = page {
        o.page = Some(parse_page(p)?);
    }
    let kind = match forced {
        Some(k) => k,
        None => kind_of(out).ok_or_else(|| {
            Fail::Usage(format!(
                "can't tell the output format of \"{out}\" (use .ps, .eps, .svg, .png or .pdf)"
            ))
        })?,
    };
    let (mut doc, mut ev) = load(env, input)?;
    export(env, &mut doc, &mut ev, kind, out, &o)
}

/// The netlist format for a command-line name (`netlist write` mode names and the
/// reference file extensions).
pub fn netlist_format(s: &str) -> Option<Format> {
    match s.to_ascii_lowercase().as_str() {
        "spice" => Some(Format::Spice),
        "flatspice" | "spiceflat" => Some(Format::SpiceFlat),
        "sim" => Some(Format::Sim),
        "flatsim" | "simflat" => Some(Format::SimFlat),
        "pcb" => Some(Format::Pcb),
        _ => None,
    }
}

/// `netlist <in.ps> <format> [out] [--page N]`: out `-` is stdout; the default is
/// `<schematic>.<ext>` in the current directory, as `netlist write` names it.
///
/// Format `all` writes the five formats in the order the reference run does (spice,
/// flatspice, sim, flatsim, pcb) with one netlister, as one XCircuit session would,
/// into directory `out` (default: the current directory). Device numbering carries over
/// from one format to the next in XCircuit, so these files can differ from a single
/// format written alone.
pub fn netlist(env: &Env, args: &[String]) -> Result<(), Fail> {
    let (pos, o) = parse_opts(args)?;
    let (input, fmt, out) = match pos.as_slice() {
        [i, f] => (i, f, None),
        [i, f, out] => (i, f, Some(out)),
        _ => return Err(Fail::Usage("expected <input> <format> [output]".into())),
    };
    let formats: Vec<Format> = if fmt.eq_ignore_ascii_case("all") {
        Format::ALL.to_vec()
    } else {
        vec![netlist_format(fmt).ok_or_else(|| {
            Fail::Usage(format!(
                "unknown netlist format \"{fmt}\" (spice, flatspice, sim, flatsim, pcb, all)"
            ))
        })?]
    };
    let (mut doc, mut ev) = load(env, input)?;
    let pg = select_page(&doc, o.page)?;
    let mut netlister = Netlister::new();
    if formats.len() == 1 {
        let fmt = formats.first().copied().unwrap_or(Format::Spice);
        let (name, bytes) = netlister
            .write(&mut doc, &mut ev, pg, fmt)
            .map_err(Fail::Run)?;
        return write_out(out.map(String::as_str).unwrap_or(&name), &bytes);
    }
    let dir = Path::new(out.map(String::as_str).unwrap_or("."));
    std::fs::create_dir_all(dir).map_err(|e| Fail::Run(format!("{}: {e}", dir.display())))?;
    let mut errors = Vec::new();
    for fmt in formats {
        match netlister.write(&mut doc, &mut ev, pg, fmt) {
            Ok((name, bytes)) => write_out(&dir.join(name).to_string_lossy(), &bytes)?,
            Err(e) => errors.push(format!("{}: {e}", fmt.mode())),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Fail::Run(errors.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn options() {
        let (p, o) = parse_opts(&s(&[
            "a",
            "--page",
            "2",
            "b",
            "--size=10x20",
            "--dpi",
            "72",
        ]))
        .ok()
        .unwrap_or_default();
        assert_eq!(p, s(&["a", "b"]));
        assert_eq!(o.page, Some(2));
        assert_eq!(o.size, Some((10, 20)));
        assert_eq!(o.dpi, Some(72.0));
        for bad in [
            &["--page", "0"][..],
            &["--page"],
            &["--size", "0x5"],
            &["--size", "9x"],
            &["--dpi", "NaN"],
            &["--dpi", "-1"],
            &["--bogus"],
        ] {
            assert!(parse_opts(&s(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn kinds_and_formats() {
        assert_eq!(kind_of("x.EPS"), Some(Kind::Ps));
        assert_eq!(kind_of("x.svg"), Some(Kind::Svg));
        assert_eq!(kind_of("x"), None);
        assert_eq!(netlist_format("flatspice"), Some(Format::SpiceFlat));
        assert_eq!(netlist_format("simflat"), Some(Format::SimFlat));
        assert_eq!(netlist_format("verilog"), None);
    }
}
