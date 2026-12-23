# Rxcircuit development plan

**Status:** 2026-12-21. **P0** complete except the GitHub push. **P1, P2, P3-1, P3-3, P4 and P6-1 done**; P3-2 (raster), P5 (engine) and P6-2 (`xcircuit::` commands) in progress. Parity with the C reference (`rxcircuit reference` + `refcheck.py compare`): 229/356 files byte-identical unmasked; with colors masked every round trip, info file, SVG page and netlist matches except 4 files that depend on the old reference's scrambled colors; the 51 API probe files wait for P6-2.

**Reference regeneration needed:** the C fixes found while porting (batch-mode colors, arc `angle2`; CHANGELOG) change the C output. Run `reference/rebuild_all.sh` and promote the result to `reference/expected/`; then remove the color masks in `crates/rxc-format/tests/parity.rs`, `crates/rxc-render/tests/svg_reference.rs` and `KNOWN_COLOR_DIFFS`.

Each task has an id, a deliverable and an acceptance check. Do tasks in order unless a task
says otherwise. When a task lands, tick it here and add a line to the revision history.

## Decisions (made)

| # | Decision | Date |
|---|---|---|
| D1 | **Option A**: a pure Rust app with no Tk. The UI is native (egui, as RustFig does); every user action is an engine command, reachable from the UI, CLI, JSON control channel and MCP | 2026-12-21 |
| D2 | **License MIT** (changed 2026-12-22 from GPL-3.0-or-later): the user holds the copyright and has the XCircuit copyright holders' permission to release the port under MIT. Ported code still carries a "Ported from xcircuit `<file>`" comment for attribution. The C XCircuit in `../src` keeps its own licence | 2026-12-22 |
| D3 | **Tcl script compatibility through `rxc-tcl`**: a pure-Rust Tcl interpreter (core language, no Tk) with the `xcircuit::` commands bound to engine commands, so existing scripts and `.xcircuitrc` files keep working. See [tcl-compat.md](tcl-compat.md) | 2026-12-21 |
| D4 | **Reference ("oracle")**: C XCircuit 3.10.46 from this repository's `src/` + `build_win32/`, built with Cairo on Linux amd64 and run in batch mode (`xcircdnull`). Rxcircuit output is compared after `refcheck.py` normalization | 2026-12-21 |
| D5 | **File format**: Rxcircuit reads every file XCircuit reads and writes files that the C XCircuit loads unchanged. Additions must fit inside the existing format (comments or parameters), never break it | 2026-12-21 |
| D6 | **Every change is undoable**, including Tcl element creation, move and copy (XCircuit records no undo step for those). Each top-level `xcircuit::` command that changes the document is one undo step; `undo series start|end` groups several into one; showing another page is not recorded. A deliberate difference from the C program (one API probe, `undo after_make`, listed as intentional in `api_probes.rs`) | 2026-12-21 |
| D7 | **Deliberate fixes of C editing behavior** (v0.1.1): Text Split cuts at the cursor (C moves the preceding character too); Library Delete stays undoable (C flushes the undo stack); Library Duplicate gives every copy a library instance in its own library (C: only the last, in the User Library); parameterizing a selection skips element types the parameter does not apply to, gives path style/linewidth the real default (C: 0), and Parameterize Point refuses a second parameter on the same point | 2026-12-22 |
| D8 | **Alt+m moves the selection** (user decision): XCircuit has no key for Move (only hold-and-drag with Button 1); Rxcircuit adds the free key Alt+m, shown as ⌥M in the macOS menu (off while typing so Option+m still types µ). `m`/`M` keep XCircuit's meaning (Select Save; Library Move on library pages) | 2026-12-22 |

## Decisions that are the user's (ask before acting)

- UI toolkit, if not egui.
- Dropping any XCircuit feature (Python scripting `python.c`, the embedded ngspice
  `ngspice.c`, the ASG/spiceparser import, ghostscript backgrounds `render.c`).
- Anything that changes the saved file format.
- Publishing: repository, release, package names.

## Source map: C file → Rxcircuit crate

77.6k lines of C in `src/`, plus 15.7k lines of Tcl in `build_win32/`.

| Crate (layer) | Ported from | C lines |
|---|---|---:|
| `rxc-geom` (L0) | geometry parts of `functions.c`, `elements.c` (transforms, bboxes, splines, arcs, hit testing) | ~3k |
| `rxc-model` (L1) | `xcircuit.h` types; objects, instances, parameters (`parameter.c`), pages, libraries (`libraries.c`), colors, styles | ~6k |
| `rxc-text` (L1) | `text.c`, `fontfile.c`, `utf8encodings.c`; vector fonts in `build_win32/fonts` | ~3.6k |
| `rxc-format` (L2) | `files.c` (PostScript read/write), `formats.c`, `flate.c`; `.lps` libraries | ~8k |
| `rxc-render` (L3) | `cairo.c`, `graphic.c`, drawing parts of `functions.c`; `svg.c` | ~4k |
| `rxc-netlist` (L3) | `netlist.c`, `schema.c` (SPICE, sim, pcb, flattened, hierarchical) | ~7.8k |
| `rxc-engine` (L4) | `events.c` (editing tools), `elements.c`, `selection.c`, `undo.c`, `menucalls.c`, `keybindings.c`, `rcfile.c` | ~17k |
| `rxc-tcl` (L5) | none (new): pure-Rust Tcl interpreter | — |
| `rxc-script` (L5) | `tclxcircuit.c` (10.4k lines): the `xcircuit::` command syntax mapped onto engine commands | ~10k |
| `rxc-mcp` (L5) | `xc_mcp/` (Python) and `build_win32/remote.tcl`, now native | — |
| `rxc-ui` (L6) | `wrapper.tcl`, `library.tcl`, `symbol.tcl`, `files.tcl`, `text.tcl`, `keyhelp.tcl`, `xchelp.tcl`, `mousehint.tcl` (Tk GUI) | (Tcl) |
| `rxc-cli` (L7), `rxcircuit` (L8) | `xcircuit.c` startup; batch use | — |
| not ported | `xtgui.c`, `xtfuncs.c` (Xt GUI), `xcwin32.c`, `w32x11.c`, `tkSimple.c`, `xcwrap.c` (Tk glue), `filelist.c` (Tk file widget) | ~9k |
| user decision | `python.c`, `ngspice.c`, `render.c` (ghostscript), `asg/`, `spiceparser/` | ~3.5k+ |

## Phases

### P0: reference and corpus (in progress)

| Id | Task | Acceptance | State |
|---|---|---|---|
| P0-1 | Corpus: `src/examples/*.ps` (16) + all `.lps` libraries (24) in `reference/corpus`, with `MANIFEST.tsv` (sha256) | `refcheck.py verify` passes | ✅ 2026-12-21 |
| P0-2 | Reference tools: `gen_reference.tcl` (batch XCircuit: load, round-trip save, SVG, 5 netlists, page/library facts), `run_all.sh`, `refcheck.py` (manifest, verify, normalize, compare) | refcheck tested on synthetic trees; generator fails cleanly without XCircuit | ✅ 2026-12-21 (not yet run against a real XCircuit) |
| P0-3 | Reference build: `reference/build_reference.sh` (Docker) or the `rxc-reference` GitHub workflow | every corpus file exits 0, or its failure is explained in `reference/README.md` › Known reference failures | ✅ 2026-12-21 after 4 runs: 40/40 files complete; 16 drawings with round trip, SVG and netlists (4 pictures: no netlist, correct); 22/24 libraries with round trip (`swlib` is a drawing, `digitaltcl` merges into `digital`). Found and fixed: C option-table bug, build timestamp/pkg-config issues, a batch-mode segfault avoided. All in reference/README.md |
| P0-4 | Commit the reference outputs to `reference/expected/` | the CI compare step passes against them (proves the run is reproducible) | ◐ 2026-12-21: reproducible: a second Docker run matches 194/194 compared files (after masking `clock format` dates from `xcclock.ps` and adding `.lps` to the comparison); left: push to GitHub and the CI compare |
| P0-5 | Corpus coverage: add small drawings for what the examples miss: hierarchical schematic + symbol with pins, parameters (numeric, string, expression), multi-page with links, bus notation, every element type, fonts/encodings (Latin-1, Cyrillic), dependencies between libraries. Build them with `xcircuit::` commands in batch so they are reproducible (`reference/tools/make_cases.tcl`) | each feature above appears in at least one corpus file and in a netlist where relevant | ✅ 2026-12-21: 8 cases (elements, text, params, globals, hier, bus, multipage, pagesetup) built through the Tcl API with 0 errors and in the corpus (48 files); reference regenerated (305 compared files). Netlists verified: globals, parameter values, two-level hierarchy (`inv` called twice), multi-page global nets; every page netlisted and exported. Found and fixed in C: handle arguments (`instance`, `label`), unquoted string parameter crash (`files.c`, `svg.c`), `is_symbol` written without `::` (`files.c`). Follow-up (not blocking): a bus case with devices |
| P0-6 | Tcl API probes: in batch, call each of the 50 `xcircuit::` commands with typical arguments and record result + error text (`reference/expected/api/`) | probe file for every command; this is the test oracle for `rxc-script` | ✅ 2026-12-21: 226 probes for 51 commands in `expected/api/` (155 ok, 67 expected errors, 4 skipped, 0 crashes) after 3 runs. Found and fixed in C: `bindkey`/`cursor`/`standardaction` crashes without a window, `label <h> scale` read past its arguments. Behaviors recorded: `page <n> goto` order, `parameter get -forward`, element-first `copy/move/delete/rotate`, read-only `eventmode` |
| P0-7 | Render references: PNG of each page (via SVG → PNG or a Cairo PNG hook) for visual comparison | images for all example drawings | ✅ 2026-12-21: 66 PNGs for the 33 pages of the 24 drawings (Ghostscript on `roundtrip.ps`, librsvg on the SVGs), 0 failures, after 2 runs. Comparing the two renderings found two `svg.c` bugs, fixed: invalid `&#0;` plus a table overrun, and labels with mid-label font changes missing (nested `<text>`, 8 pages) |

### P1: workspace and model

| Id | Task | Acceptance | State |
|---|---|---|---|
| P1-1 | Cargo workspace with the layered crates above; `xtask ci` (fmt, clippy `-D warnings`, tests, layering check, license check); CI on Linux, Windows, macOS | CI green on all three | ✅ 2026-12-21 locally (macOS): `cargo xtask ci` passes; std-only crates except `pdf-writer` (P3-4) once crates.io was allowed; the 3-OS CI waits for the GitHub push |
| P1-2 | `rxc-geom`: points, transforms (rotation, flip, scale as XCircuit stores them), bboxes, Bezier splines, arcs, hit testing | unit tests with values computed by the C functions | ✅ 2026-12-21: C float/double promotion and short truncation reproduced; verified end to end (all 24 page bounding boxes and the round trips match) |
| P1-3 | `rxc-model`: element types (polygon, arc, spline, path, label, instance, graphic), objects, parameters, pages, libraries, colors | round-trip of in-memory model; property tests | ✅ 2026-12-21: arena of objects (`ObjId`), parameters (substitution, expression evaluation through an `ExprEval` hook), color table; tested through the file round trip |

### P2: file format

| Id | Task | Acceptance | State |
|---|---|---|---|
| P2-1 | Reader for XCircuit PostScript (`.ps`, `.eps`) and `.lps`: the token stream `files.c` writes and reads, not general PostScript | every corpus file loads; the object/page facts match `info.txt` | ✅ 2026-12-21: all 48 load; `info.txt` identical for 46/48 (the 2 others: old-reference colors). Includes the C startup (fonts, 7 libraries), aliases, technologies, symbol/schematic links |
| P2-2 | Writer | `roundtrip.ps` byte-identical (normalized) for every corpus file | ✅ 2026-12-21: all 24 drawings and 22 libraries byte-identical (normalized) **including colors**, against the reference regenerated with the batch-color fix. `cargo test -p rxc-format --test parity` |
| P2-3 | Fuzz tests for the reader (no panics, size limits) | fuzzing for a set time finds no crash | ✅ 2026-12-22: 16 seeds clean: seeds 1–8 ~7,200–9,600 mutated files each, seeds 9–16 24,000 each (≈250,000 inputs). Found and fixed: 3 integer overflows; save hangs (exponential walks in `findsubschems`, `count_graphics`: memoized); saturating page counters; stack overflow from cyclic expression parameters (`a = @b`, `b = @a`, also a C bug: nesting limit shared by all evaluation paths, regression test) |

### P3: rendering, text and export

| Id | Task | Acceptance | State |
|---|---|---|---|
| P3-1 | `rxc-text`: XCircuit vector fonts and encodings, text layout (super/subscript, overline, font changes, parameters inside labels) | label bboxes match the C values | ✅ 2026-12-21: `ULength` metrics and all bounding boxes match (the reference build measures text with the vector glyphs: Cairo finds no matching PostScript font); margin-stop line breaking ported (`rxc_text::margin`, unit-tested: no corpus file uses `MR`; text after a margin stop that comes from a parameter is not re-broken) |
| P3-2 | `rxc-render`: scene from a page; raster with tiny-skia or vello | visual diff against P0-7 under a threshold | ✅ 2026-12-21: own std-only rasterizer (anti-aliased scanline fill, stroker with caps/joins/dashes, PNG encode/decode, streaming zlib), ported from `cairo.c`/`text.c` drawing; all 33 pages pass the visual comparison (ink-map score, threshold 0.45; max 0.349, median 0.101), with negative checks (shifted, blank, mirrored copies fail). `cargo test --release -p rxc-render --test raster_reference`. Stipples drawn as alpha like Cairo |
| P3-3 | SVG export | `page.svg` identical (normalized) or visually equal | ✅ 2026-12-21: 33/33 pages match including colors, 32 byte-identical; the other differs only where C `svg_blendcolor` prints uninitialized memory as a color (`#7fffb010977f`, case_elements), accepted as a counted C-bug exception. 8 C bugs listed in `crates/rxc-render` notes |
| P3-4 | PostScript/EPS/PDF output | as above | ◐ 2026-12-21: PostScript and EPS are XCircuit's own file format, written by `rxc-format` (identical to C). The C program has no PDF writer and never calls ps2pdf (users convert the saved `.ps` themselves; PDF appears only as an import through ImageMagick in `wrapper.tcl`). ✅ 2026-12-21 native PDF export added (a new feature, the user's decision): `rxc_render::pdf_export` / `rxcircuit pdf`, written with `pdf-writer` 0.16 (first third-party crate; licence allowlist in `xtask licences`). Drawn by the same `UDrawObject` port as the raster renderer (shared `Surface` trait): stroke widths/caps/joins/dashes, fills, stipple opacity, clip masks, embedded images, vector-font text as paths (not selectable); Flate-compressed, no dates (reproducible). `tests/pdf_reference.rs`: 33 pages structurally checked, 32 rasterized with macOS `sips` (case_pagesetup is too large): all within 0.45 of the reference images and within 0.011 of the raster renderer |

### P4: netlists

| Id | Task | Acceptance | State |
|---|---|---|---|
| P4-1 | Connectivity: wires, pins, junctions, buses, global nets, hierarchy (`netlist.c`, `schema.c`) | net lists match the C netlists | ✅ 2026-12-21: `rxc-netlist` (5k lines); a stateful `Netlister` per document reproduces C's temporary pins and device numbering across commands |
| P4-2 | Writers: spice, flatspice, sim, flatsim, pcb | all netlists in `expected/` identical (normalized) | ✅ 2026-12-21: 165/165 netlist steps identical (130 files + 35 "No netlist." errors), `cargo test -p rxc-netlist`. 13 C bugs found (uninitialized values, off-by-one malloc, NULL dereference), listed in the revision note |

### P5: engine

| Id | Task | Acceptance | State |
|---|---|---|---|
| P5-1 | Command registry (id, label, menu path, default keys, parameters, `mutates`, run); atomic undo/redo | every command has a test | ✅ 2026-12-21: `rxc-engine` registry with 32 commands, one test runs each; `atomic()` restores on failure; undo/redo by whole-document snapshot (first version; storing differences is a later memory optimization); every change undoable with `undo series` grouping (D6) |
| P5-2 | Editing tools from `events.c`: wire, box, arc, spline, text, instance placement, move, copy, rotate/flip, join/unjoin, edit, select by box | scripted tool tests | ✅ 2026-12-22: `rxc-engine::tools`: wire, box, arc, spline, text/pin/info labels, edit, move, copy, place, click/area select (point subsets, label character ranges, justified padding), rescale, pan, rotate/flip, join/unjoin, delete, snap, attach and pin-attach, Parameterize Point, font changes and Special characters in text mode, Text Split, Text Delete Param, Exchange, Virtual Copy, Swap, pin renaming across symbol/schematic, catalog pick/move/duplicate/delete/hide/virtual copy; text cursor through parameter text. Each operation one undo step, cancel changes nothing (D6); deliberate fixes D7. 73 engine tests. Not ported: catalog rename (CATTEXT), page-directory operations; instance edit mode is an empty stub in C |
| P5-3 | Libraries and pages: load, make object, push/pop into objects, symbol ↔ schematic | tests from the C behavior | ✅ 2026-12-21: load/save/SVG/netlist, page change, push/pop, symbol↔schematic, make object, libraries, technologies; tested by the probes |
| P5-4 | Key bindings: XCircuit's defaults (`keybindings.c`, `keybindings_default.tcl`) and user bindings | binding table equal to the C list | ✅ 2026-12-21: the C default table, key-name parsing, binding queries; `bindkey` probes match |

### P6: scripting (D3)

| Id | Task | Acceptance | State |
|---|---|---|---|
| P6-1 | `rxc-tcl` core: parser, substitution, `expr`, control flow, procs, namespaces, `upvar`/`uplevel`, lists, dicts, strings, `regexp`, `format`/`scan`, `catch`/`try`/`error`, `info`, arrays, `source`, files (native only) | the selected tests from Tcl's own suite pass (list in tcl-compat.md) | ✅ 2026-12-21: 13.7k lines, std only, own regexp engine; 773 snippets with expected output from real tclsh pass (3 known deviations), `probes.tcl`, `make_cases.tcl` and the non-GUI scripts run with stub commands; fuzzed. Not implemented: `binary`, `zlib`, child interps, coroutines (crates/rxc-tcl/README.md) |
| P6-2 | `rxc-script`: `xcircuit::` commands with the C argument syntax, mapped to engine commands | the P0-6 probes give the same results | ✅ 2026-12-22: all 51 commands, **226/226 probes** (one intentional: D6); net highlighting into `Engine::highlights` (no-argument, name and position forms; drawn by the GUI), `action` falls through to engine functions, `parameter make` on the selection |
| P6-3 | Run the non-GUI XCircuit scripts (`matgen.tcl`, `pcbout.tcl`, `synopsys.tcl`, `sinusoid.tcl`, `keybindings_default.tcl`, `.xcircuitrc` examples) | the same output as under the C XCircuit | ✅ 2026-12-21: `rxcircuit run`/`reference` run `gen_scripts.tcl` (sources XCircuit's own `xcircuit.tcl`); all 4 cases (sinusoid, keybindings, `.xcircuitrc` music, pcbout) **identical to the C reference** (`cargo test -p rxc-cli --test scripts`); the 3 failing steps fail in C too (`xschema` missing in the Tcl build, Tk menu in batch, PCB not installed). matgen.tcl imports EPS; synopsys.tcl builds library objects |

### P7: automation

| Id | Task | Acceptance | State |
|---|---|---|---|
| P7-1 | `rxc-mcp`: today's 14 XCircuit MCP tools, plus `render` (PNG to the model, as RustFig does) and `eval_tcl` through `rxc-tcl` | the `xc_mcp` tests adapted pass | ✅ 2026-12-21: `rxc-mcp` (`rxcircuit mcp`): the 14 xc_mcp tools with the same names plus `render` (PNG image) and `export_pdf`; in-process session (no socket), std-only JSON-RPC 2.0 with a fuzz-tested parser; eval_tcl guards (no exit/stdin, step limit, captured puts); 26 tests ported/adapted from xc_mcp |
| P7-2 | CLI: convert, netlist, svg, run script (batch use without a window) | CLI tests | ✅ 2026-12-21: `convert` (.ps/.eps/.svg/.png/.pdf), `svg`, `png`, `pdf`, `netlist` (5 formats, `all` in one session), `run <script.tcl>`, `eval`, `mcp`, `help`; CLI tests run the binary on every example (80+ outputs identical to the reference). `rxcircuit reference` now also writes the script and API outputs: **359/361 reference files identical** (the 2: D6 undo probe, C uninitialized SVG color) |

### P8: UI

| Id | Task | Acceptance | State |
|---|---|---|---|
| P8-1 | Main window in XCircuit's layout: menus, toolbar, info bar, canvas, scrollbars | screenshot review | ✅ 2026-12-22: `rxc-ui` (eframe/egui 0.38), `rxcircuit gui [file]`: menu bar from the catalog, the 31 `createtoolbar` buttons with XCircuit's pixmaps, info bar (grid/snap, coordinates, mode, messages), scrollbars, canvas drawn by the raster renderer (new `render_instance_view`) with grid/axes/tool-preview overlays, input → P5-2 tools; every action through the engine/Tcl (undo works). Screenshots in `docs/screenshots/` |
| P8-2 | Dialogs from the Tk scripts: file, library, symbol, text, parameters, help, key help | each menu entry in `xc_mcp/xcircuit_functions.json` reachable | ◐ 2026-12-22: 111 catalog menu entries: 109 reachable (each executed in a test), 2 unsupported with reason (New Window, XCircuit MCP: separate processes). File dialog and the 33 `prompt…` procedures, parameters, key help, help, page/library directories, library manager. Simpler than Tk: parameters dialog, Load File options; missing: catalog-mode picking on library pages, popup state, unsaved-changes prompt on quit, text cursor in labels |
| P8-3 | Console: an `rxc-tcl` console (replaces tkcon) | runs scripts interactively | ✅ 2026-12-22: Tcl console on the shared interpreter: history, multi-line (`info complete`), results/errors, captured `puts` and engine messages; changes undoable |

### P9: packaging

| Id | Task | Acceptance | State |
|---|---|---|---|
| P9-1 | macOS `.app`/`.dmg`, Windows `.zip`/installer, Linux `.deb`/`.tar.gz`/AppImage, with the app icon | installs and opens a corpus file on each OS | ◐ 2026-12-22: macOS: `packaging/macos/build_app.sh` → `dist/Rxcircuit.app` (launcher opens the GUI, XCircuit library in `Contents/Resources/lib`, icon, Info.plist v0.1.1, ad-hoc signed) and `dist/Rxcircuit-0.1.1-macos-arm64.zip`. Not yet: `.dmg`, Developer ID signing/notarization, universal (x86_64) build, Windows, Linux |

## Revision history

| Date | Note |
|---|---|
| 2026-12-21 | Plan created; D1–D5; P0-1, P0-2 done. |
| 2026-12-21 | P0-3 run 1: build fixed (autotools timestamps, pkg-config); drawings complete; library segfault found and avoided; findings in reference/README.md. |
| 2026-12-21 | P0-3 run 2: C bug found and fixed in `src/tclxcircuit.c` (non-static Tcl option tables). |
| 2026-12-21 | P0-3 run 3: 40/40 files complete; library round-trip matching extended. |
| 2026-12-21 | P0-3 done (run 4): 22/24 library round trips; the two exceptions explained. |
| 2026-12-21 | P0-4: second run identical (194/194); refcheck masks `clock format` dates and compares `.lps`. |
| 2026-12-21 | P0-5: `make_cases.tcl` with 8 coverage cases. |
| 2026-12-21 | P0-5 runs 1-2: script fixes; C fix for handle arguments (`instance scale/object`, `label font/family/encoding/style`). |
| 2026-12-21 | P0-5: cases accepted; gen_reference netlists every page. |
| 2026-12-21 | P0-5: C crash fixed (unquoted string parameters, `files.c`, `svg.c`). |
| 2026-12-21 | P0-5: C fix: `is_symbol` written with the `::` qualifier (`files.c`); loader change tried and reverted (broke `logic8.ps`). |
| 2026-12-21 | P0-5 done: reference regenerated with the cases (48 files, 305 compared outputs). |
| 2026-12-21 | P0-6: Tcl API probes and runner; run 1 found 3 batch-mode crashes and an out-of-bounds argument read, fixed in `tclxcircuit.c`. |
| 2026-12-21 | P0-6 done: probes in the reference (3 runs). |
| 2026-12-21 | P0-7: reference images; C fix in `svg.c` (invalid `&#0;`, table overrun). |
| 2026-12-21 | P0-7 done: reference images; C fix in `svg.c` (nested `<text>`). P0 complete apart from the push. |
| 2026-12-21 | P1 done: workspace (11 crates + xtask, std only: crates.io is blocked on this machine), `cargo xtask ci`; rxc-geom, rxc-model. |
| 2026-12-21 | P2 done: reader, writer, fuzz test; 44/46 round trips identical (colors masked). C fixes: batch-mode colors (`xcircuit.c`), arc `angle2` parameter (`parameter.c`). |
| 2026-12-21 | P3-3 SVG export (33/33 pages), P6-1 rxc-tcl done; expression parameters evaluated by rxc-tcl. P4 and P5/P6-2 started. |
| 2026-12-21 | P3-1 done (margin stops). P4 done: 165/165 netlist steps. C bugs found by the netlist port (not fixed yet): `mergenets` uninitialized `merged`; `parseinfo` `%X` default overwrites a character / writes `sout[-1]`; `searchconnect` never tests the last wire point; `search_on_siblings` ignores the sibling transform; `new_tmp_pin` malloc one byte short; `devindex` decimal/base-36 mismatch from the 10th device; `makelocalpins`, `updatenets` uninitialized values; `%i` on top-level labels dereferences NULL; `writepcb` reads `sout[-1]`; `netmerge` reads a bus pointer as a net id; `writehierarchy` leak. Script reference generator added (`reference/tools/gen_scripts.tcl`, run by docker_run.sh). |
| 2026-12-21 | P3-2 done (own rasterizer, 33/33 pages within threshold). P3-4 done: PDF export with `pdf-writer` (user decision, crates.io allowed), same drawing code as the raster renderer through a `Surface` trait; `rxcircuit pdf`. P2-3 long fuzz campaign paused (user decision). |
| 2026-12-21 | P5 (rxc-engine, 4.6k lines) and P6-2 (rxc-script, 6k lines): 220/226 API probes. C bugs found by the port (not fixed): `symbol/schematic goto` test `objv[0]` (no-op when called as `xcircuit::symbol`); `parameter allowed` reads past its table; `page <bad option>` returns TCL_OK; `color get` compares indices with pixels; `fill filled` alone fails and `fill unfilled` sets the bits; `border` returns "square-end" (length 10); `polygon/spline … points N` read the wrong argument with a handle; `flip` with one element uses an uninitialized position; `arc make` truncates swapped angles through an int; `bindkey` with an unknown function stores -1; `tech_set_changes` NULL dereference; `deselect <handle>` deselects all; `polygon/arc/path … border/fill` swallow errors; typos "oneinstance", "matchthe". Rust bugs found: `library_load_command` accepts a missing file; netlister needs `valid` reset between writers. |
| 2026-12-21 | Integration: `cargo xtask ci` green on the whole workspace (12 crates). Fixed: `library_load_command` reported success for a missing file (now as C `loadfile`: only if the file exists); `images::count_graphics` hung on a corrupt self-instantiating object (exponential walk, found by the default fuzz seed): memoized, output unchanged since only zero counts matter. |
| 2026-12-21 | D6 (user decision): every change undoable, unlike C; `Engine::begin_command`/`end_command` around each Tcl command, `undo series` grouping, page navigation not recorded. |
| 2026-12-21 | Reference regenerated by the user with the batch-color fix; color masks removed from all tests. Fixed: Black/White missing from the startup color table (`post_initialize`), exec error paths not normalized, SVG paths not mapped in `rxcircuit reference`. P5-2, P6-2 (226/226), P6-3 (identical), P7-1, P7-2 done; `rxcircuit reference` vs `expected/`: 359/361 identical. C bugs found (not fixed): netlist — `getnexthier` length off by 2 (only first hierarchy level kept), `netlist get` stack order reversed, `netlist position` NULL dereference; `page import` falls through/reads past `objv`; `page save <name>` with no filename `strcmp(NULL)`; `new_graphic` leaks the file, overflows `id[5]`/`id[11]`; `importfromlibrary` compares Depend names literally; `tclhierarchy` evaluates parameters in the caller's context; `xctcl_action` ignores `compatible_function`; events — `panbutton` restores `.x` from `savell.y`, Page function accepts 0 (`newpage(-1)`), `snapelement` arc radius snap ineffective, `selectarea` dead RETURN reset, zero-length spline edit removes the wrong part, Escape/Cancel keep elements without undo, `trackelement` NULL `curpt`, `compatible_function` Wprintf without argument, empty new label records a bogus undo, `dcompare` inconsistent comparator, text-edit cancel relies on `undo_action`. |
| 2026-12-22 | D2 changed to MIT (user decision: copyright and permission held by the user). SPDX headers, workspace licence, LICENSE, xtask licence check, README and CLAUDE.md updated. |
| 2026-12-22 | P8-1 and P8-3 done, P8-2 mostly (109/111 menu entries). Licence check now reads each crate's licence (permissive SPDX only, one reviewed exception: egui's bundled fonts, OFL/Ubuntu font licence) — 295/295 crates pass. |
| 2026-12-22 | v0.1.1 (beta): version set, `rxcircuit --version`. P2-3 fuzz campaign finished (16 seeds, ≈250k inputs); seed 11 found a stack overflow on cyclic expression parameters, fixed. |
| 2026-12-22 | Engine/Tcl gaps closed (attach, catalog operations, Special, Text Split, Exchange, Swap, Virtual Copy, pin renaming, highlights); D7 recorded. C bugs found (not fixed): `connectivity` use-after-free of the bus subnet name, hierarchical pick clears its path on a later miss, sub-object highlight never erased; `placeselects` uninitialized rotation; `findwirex` divides by zero on zero-length segments; `makenumericalp` duplicate-point check never fires; `findbestfont` compares shifted encoding bits; multi-line label padding overwritten (`ULength`) and selection hit test uses the widest line so far. |
| 2026-12-22 | GUI: toolbar packed (1 px gaps), `--screenshot` quits without the unsaved prompt and times out; dialogs confirmed native windows (`RXC_UI_DEBUG=1` traces). Libraries found next to the executable (bundle `Resources/lib`). First macOS app bundle (P9-1 partial). |
| 2026-12-22 | GUI fixes from the first macOS trial: empty pages were fitted at maximum zoom (nothing could be drawn) — `View::fit` now ports `centerview` (DEFAULTGRIDSPACE margin, never closer than MINAUTOSCALE 0.75) with a fresh bbox; library pages were one tall column (batch `composelib`) — `Engine::window_size` makes `composelib` lay out rows to the window (batch keeps C's column, probes unchanged). |
| 2026-12-22 | GUI: Library Manager shows a preview of the hovered/selected object (drawn as on a library page) with Place / double-click; XCircuit's 2-button mouse bindings (`xcircuit -2`: right button selects, box-selects, finishes; BackSpace cancels) via `KeyBindings::set_mouse_buttons`, on by default on macOS, toggle Options > Two-Button Mouse; toolbar panel sized to its columns. |
| 2026-12-22 | GUI: library directory and library manager merged into one Libraries window (libraries with counts / objects / preview; Show library page; Place); tooltips on toolbar buttons. |
| 2026-12-22 | Standalone repository (user decision): XCircuit runtime copied to `runtime/lib` (all paths updated, `cargo xtask ci` green), icons in `packaging/`, `.gitattributes` keeps reference and runtime files byte-exact; GitHub Actions `ci.yml` (3 OSes) and `release.yml` (tag → macOS arm64/x86_64, Windows, Linux packages via `packaging/package.sh`). Not yet run on GitHub. |
| 2026-12-22 | macOS native menu bar (`muda` 0.22, no unsafe): built from the same menu tree, check items synced, only Ctrl combos become Cmd accelerators (not ones text fields or Hide/Quit use), Quit through the unsaved-changes prompt; egui bar kept on Windows/Linux/headless. Backslash opens the special-character chooser while typing; Text > Font/Style/Encoding menus built from the loaded fonts (as `allfontbuttons`); `label style/encoding/family` now change the font (were no-ops); chooser hides `nullchar` placeholders. |
| 2026-12-22 | GUI (macOS): dialog windows get their size/position only when they open (feeding it back every frame left a black unpainted area after resize/maximize); automatic window tabbing turned off (`NSWindow::setAllowsAutomaticWindowTabbing(false)`, safe objc2-app-kit call) so dialogs are not merged into the main window as tabs. |
| 2026-12-22 | GUI: File > New Window opens another Rxcircuit process; File > XCircuit MCP shows how to register `rxcircuit mcp` with Claude Code (menu coverage 111/111); macOS menu labels write XCircuit's text shortcuts with macOS symbols (⌘Q, ⇧⌘Z, ⌥⌘L, %, ↩). |
| 2026-12-22 | macOS menu bar: one shortcut format (user decision): every shortcut in the native shortcut column, none in the labels; Cmd combos as before, otherwise XCircuit's single-key binding as a plain native shortcut, switched off while typing (text mode or a focused text field) so letters go to the text. 88 of 135 items show a shortcut. |
| 2026-12-22 | GUI: dialog windows fit their content when first opened (only shrinking below the default size; a window the user resized keeps its size); macOS menu shortcut column also shows XCircuit's symbol and named keys (`\\`, ⇧5 for %, ↩, ⌫, arrows) via `base_key`. |
| 2026-12-22 | macOS menu shortcuts follow XCircuit's default key bindings first (keybindings.c: v Full View, Z/z zoom, p pan; letter keys before Home/arrows/F-keys), the Tk menus' Ctrl keys only for entries without a binding; dialog windows fit down to 200×60. |
| 2026-12-22 | Key bindings: file-first (user decision): `keybindings.tcl` in the user config dir (macOS Application Support/Rxcircuit, Linux ~/.config/rxcircuit, Windows %APPDATA%\\Rxcircuit) holds the user's `bindkey` lines (only differences from the defaults; removal via `bindkey <key> <function> forget`), loaded after the defaults; errors reported per line, never fatal. Options > Key Bindings is an editor on it (chips per function, Add key… capture with conflict check per event mode, Reset/Reset all, Reload, Open file); edits rewrite a marked block and keep the user's own lines. On macOS Cmd counts as Control for key events. Bug fixed in C and Rust: `string_to_key` replaced modifiers by the button mask (Shift_Button1/Hold_Button1 meant Button1) — C fix logged in CHANGELOG.md, needs a reference rebuild to confirm. |
| 2026-12-22 | File > Terminal submenu: Tcl Console (terminal-style prompt on the app's interpreter: readline editing, prefix history and Ctrl+R, persistent history, Tab completion of commands/options/variables/files) and Shell (real terminal emulator on `alacritty_terminal` 0.26, Apache-2.0, drawn with egui; user's shell with `rxcircuit` first on PATH); `File > Tcl Console` kept as an alias. Windows/Linux not compile-checked yet (first GitHub CI run). |
| 2026-12-22 | Page directory as XCircuit's (`composepagelib`): a grid of all page slots in red boxes, thumbnails and names for used pages, current page marked; click goes to the page (empty slot: new page). |
| 2026-12-22 | Page directory (user preference): a 3 x 3 grid — page slots 1-8 (thumbnails and names, empty boxes for free slots; more slots shown when more pages are used) and a ninth "+ New page" box (first free slot, else `page make`). Libraries window: object names without the library prefix (full name on hover), button "Place". |
| 2026-12-22 | GUI: Options > Grid > Line Grid / Dot Grid (window display, Rxcircuit option); Options > Show Toolbar toggles the toolbar (XCircuit's `Disable Toolbar` kept as an alias); Libraries lists use egui's thin scroll bar and columns sized to their names. |
| 2026-12-22 | GUI: Options > Grid > Grid Type > Line / Dot (dots on the finer of grid and snap spacing); XCircuit's "Grid type/display" (units, `config coordstyle`) shown as Options > Grid > Units with the current unit checked (old paths aliased). |
| 2026-12-22 | Libraries window: a button row (Show library page, Load library… — a .lps as a new library via `library make` + `library N load`, Load into… — XCircuit's promptloadlibrary, New library) instead of the hint text; object list scroll bar at the column edge, preview right next to it. |
