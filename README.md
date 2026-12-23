# Rxcircuit

XCircuit rebuilt in Rust: the same drawings, libraries, netlists and Tcl scripts, running
natively on macOS, Windows and Linux with no X server, Tk or XQuartz. It follows the method
RustFig used for xfig (see `../extraTools/TOOLS_REVIEW.md`):
- port layer by layer;
- check every layer against the C program's output;
- make every action a command.

**Status:** P0–P7 are done: the reference, file format, rendering (PNG, SVG, PDF),
netlists, the engine with its editing tools, Tcl scripting (all `xcircuit::` commands,
XCircuit's own scripts), the MCP server and the CLI; 359/361 reference outputs identical to
the C XCircuit. Next: the GUI (P8) and packages (P9). See [docs/plan.md](docs/plan.md).

```sh
export PATH=/opt/homebrew/opt/rustup/bin:$PATH     # if rustup is from Homebrew
cargo xtask ci                                       # fmt, clippy, tests, layering, licences
cargo run -p rxc-cli -- info  <file.ps>             # load a drawing, print page facts
cargo run -p rxc-cli -- save  <in.ps> <out.ps>      # load and save (XCircuit file format)
cargo run -p rxc-cli -- pdf   <in.ps> <out.pdf> [page ...]   # PDF export (all pages by default)
cargo run -p rxc-cli -- convert <in.ps> <out.{ps,eps,svg,png,pdf}> [--page N] [--size WxH] [--dpi D]
cargo run -p rxc-cli -- svg   <in.ps> <out.svg> [page]         # SVG of a page (as xcircuit::svg)
cargo run -p rxc-cli -- png   <in.ps> <out.png> [--page N] [--size WxH] [--dpi D]
cargo run -p rxc-cli -- netlist <in.ps> spice|flatspice|sim|flatsim|pcb [out|-]   # or `all` [dir]
cargo run -p rxc-cli -- run   <script.tcl> [args ...]   # Tcl in batch with the xcircuit:: commands
cargo run -p rxc-cli -- eval  'xcircuit::library directory list'   # evaluate Tcl, print the result
cargo run -p rxc-cli -- gui [file.ps] [--eval tcl] [--screenshot out.png]   # the window (P8);
                                                         # also `rxcircuit <file.ps>`
cargo run -p rxc-cli -- help                             # all commands; exit 0 ok, 1 failure, 2 usage
cargo run -p rxc-cli -- reference reference/corpus /tmp/rxc-out   # same outputs as gen_reference.tcl
                                                                   # and run_scripts.sh (scripts/)
python3 -I reference/tools/refcheck.py compare reference/expected /tmp/rxc-out
```

| Path | What |
|---|---|
| `docs/plan.md` | decisions, source map (C file → crate), phases P0–P9 with acceptance checks |
| `docs/tcl-compat.md` | how existing Tcl scripts keep working (`rxc-tcl`, a Tcl interpreter in Rust) |
| `reference/` | the parity oracle: corpus of XCircuit files, tools that run the C XCircuit in batch mode, the expected outputs |
| `runtime/lib/` | XCircuit's runtime files Rxcircuit loads (fonts, `.lps` libraries, Tcl scripts, toolbar pixmaps), copied from XCircuit's `build_win32/` so this repository builds on its own |
| `packaging/` | `package.sh` builds the package for the current OS into `dist/` (macOS `.app` + zip, Windows zip, Linux tar.gz); `macos/build_app.sh` |
| `.github/workflows/` | `ci.yml`: `cargo xtask ci` on Linux, Windows and macOS for every push and pull request; `release.yml`: on a `v*` tag, packages for macOS (arm64, x86_64), Windows and Linux attached to a GitHub Release |
| `CLAUDE.md` | rules for AI agents working here |
| `LICENSE` | MIT (released with the XCircuit copyright holders' permission; see docs/plan.md D2) |

Third-party crates: `pdf-writer` (PDF export in `rxc-render`) and `eframe`/`egui` (the
window, `rxc-ui` only), with their dependencies; the engine, formats, Tcl and renderer are std
only. `cargo xtask licences` checks every registry crate in `Cargo.lock` (all platforms): it
reads the `license` field of the crate's `Cargo.toml` in the cargo registry (`$CARGO_HOME`,
default `~/.cargo`; runs `cargo fetch` if a source is missing) and accepts only permissive
SPDX expressions compatible with distributing Rxcircuit under MIT (MIT, MIT-0, Apache-2.0,
Apache-2.0 WITH LLVM-exception, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0,
Unicode-DFS-2016, BSL-1.0, Unlicense, CC0-1.0; `OR` passes if any branch passes, `AND` needs
all, `/` is read as `OR`). Anything else (MPL, LGPL, GPL, no licence field) fails with the crate
and its licence unless it is listed in the check's reviewed `EXCEPTIONS` with a reason. The one
exception today is `epaint_default_fonts`: egui's bundled fonts, under the SIL Open Font
Licence 1.1 and the Ubuntu Font Licence (allowed with software under any licence; ship their
licence text with binaries).

## Aims

- **It is XCircuit.** Same file format (`.ps`, `.lps`), same netlists, same key bindings and
  menus. Files go back and forth between Rxcircuit and the C XCircuit unchanged.
- **Scripts keep working.** Automation scripts and `.xcircuitrc` run in `rxc-tcl` with the
  `xcircuit::` commands. Tk GUI scripts become native UI.
- **Native everywhere**, plus a headless CLI and MCP for automation.
- **Never crash on a file.** All input is untrusted; no panics in shipped code.

## Reference (P0)

```sh
Rxcircuit/reference/build_reference.sh          # Docker: build C XCircuit, write reference/expected/
# or run the GitHub workflow "rxc-reference" and unpack its artifact into reference/expected/
python3 -I Rxcircuit/reference/tools/refcheck.py compare reference/expected <candidate-dir>
```

## Releases and the C reference

- Tag a version to publish packages: `git tag v0.1.1 && git push origin v0.1.1` (the Release
  workflow builds them; `v0.*` tags are marked pre-release).
- `reference/expected/` is committed, so CI compares against it without the C program.
  Regenerating it (`reference/regen_and_check.sh`, Docker) needs the XCircuit C source
  (`src/`, `build_win32/`) checked out next to this repository, as in the original
  `xcircuit-main` tree.
