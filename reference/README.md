# Reference: what the C XCircuit produces

The parity oracle for Rxcircuit (plan P0). Every Rxcircuit layer is checked against these
outputs.

| Path | What |
|---|---|
| `corpus/examples/` | the 16 drawings from `src/examples` |
| `corpus/cases/` | the 8 coverage drawings made by `tools/make_cases.tcl` (P0-5) |
| `corpus/libraries/` | the 24 `.lps` libraries (`build_win32/*.lps`, `src/examples/analoglib1.lps`) |
| `corpus/MANIFEST.tsv` | size + sha256 of each corpus file (`refcheck.py verify`) |
| `tools/gen_reference.tcl` | runs inside the C XCircuit in batch mode, for one file |
| `tools/run_all.sh` | runs it for every corpus file, one process each, with a time limit |
| `tools/refcheck.py` | `manifest`, `verify`, `normalize`, `compare` |
| `docker/Dockerfile` | Ubuntu 24.04 build of `../../src` with `scripts/build_linux.sh ref cairo` |
| `build_reference.sh` | Docker build + run → `expected/` (or another folder) |
| `rebuild_all.sh` | rebuild the cases, accept them, regenerate the reference (one command) |
| `diag_hier.sh`, `diag_links.sh`, `tools/diag_*.tcl` | diagnostics used to find the symbol-link bug (netlist order; page/symbol links after loading) |
| `expected/` | the reference outputs (created by P0-3, committed in P0-4) |
| `tools/probes.tcl`, `tools/run_probe.tcl`, `tools/run_probes.sh` | P0-6: Tcl API probes, results in `expected/api/<command>.tsv` |
| `tools/render_refs.sh` | P0-7: reference images (`ps-<n>.png`, `page*.png`) |
| `tools/docker_run.sh` | what the container runs: corpus, probes, images |
| `tools/make_cases.tcl`, `make_cases.sh` | P0-5: build the coverage drawings (`corpus/cases/`) with `xcircuit::` commands in the C XCircuit |

## Per corpus file

`expected/<group>/<file>/` contains:

| File | Content |
|---|---|
| `steps.tsv` | each step: `start`, `page_load` or `library_load`, `save_roundtrip`, `svg`, `netlist_spice`, `netlist_spiceflat`, `netlist_sim`, `netlist_simflat`, `netlist_pcb`, with `ok` or `error` and the message |
| `info.txt` | page facts (filename, label, bbox, size, scale, orientation, encapsulation, links, page list) or library facts (object list, directory) |
| `roundtrip.ps` / `roundtrip.lps` | the drawing saved again under its own name, so all its pages are written (`page save`), copied here / the library saved again (`technology save`) |
| `page.svg`, `page@<n>.svg` | SVG export of page 1 and of each further page |
| (libraries) `info.txt` | object list, library directory, technologies, the technology of the file and its objects |
| `page.svg` | SVG export |
| `<schematic>.spice` / `.spiceflat` / `.sim` / `.simflat` / `.pcb` | netlists of every page, each named after its schematic (steps for pages after the first end in `@<page>`) |
| `log.txt`, `exit.txt` | XCircuit's messages and exit code: environment-dependent, shown but not compared |

A step that fails in the C XCircuit is a reference result too. Rxcircuit must fail the same
way, or do better with the change recorded in `docs/plan.md`.

## How to generate

```sh
./build_reference.sh                 # Docker (local); writes expected/
```

Or run the GitHub workflow **rxc-reference** (Actions → rxc-reference → Run workflow),
download the `xcircuit-reference` artifact and unpack it into `expected/`. When
`expected/RUN.txt` exists, the workflow also compares a fresh run against it. That proves
the reference is reproducible.

## Reference images (P0-7)

XCircuit has no image export, so the images come from its own output files:

| Image | From | Use |
|---|---|---|
| `ps-<n>.png` | `roundtrip.ps` rendered by Ghostscript, one per page (EPS cropped to its bounding box) | the native rendering: the file carries XCircuit's own drawing procedures |
| `page.png`, `page@<n>.png` | `page*.svg` rendered by librsvg | checks of the SVG export |

100 dpi, white background. `RENDER.txt` lists the tool versions and pages per file. Images are
compared with a tolerance in plan P3 (renderer versions and `xcclock`'s clock change pixels),
so `refcheck.py` doesn't compare them byte for byte.

## Tcl API probes (P0-6)

`expected/api/<command>.tsv` records how each `xcircuit::` command answers: 226 short
probes for the 51 commands (getters, setters, wrong arguments, unknown names), run on the
`case_hier.ps` fixture. Columns: index, probe id, `ok` / `error` / `crash` / `skip`, result
or error text. This is the oracle for Rxcircuit's `rxc-script` (plan P6-2): the same probe
must give the same answer.

- Every probe starts on page 1 with nothing selected, and makes what it needs.
- Element handles (memory addresses) are written as `<h1>`, `<h2>`, … per result.
- A crash is recorded for that probe; the runner restarts XCircuit and continues.
- `quit`, `quitnocheck` (exit), `start` and `simple` (window set-up) are listed as `skip`.

## Coverage cases (P0-5)

The 16 examples don't cover everything, so `tools/make_cases.tcl` draws 8 small files
through the Tcl API:

| Case | Covers |
|---|---|
| `elements` | every element type (polygon, box, arc, ellipse, partial arc, spline, path), border and fill styles, colors, line width, rotated/flipped/scaled instances |
| `text` | sub/superscript, over/underline, font changes, Symbol font, Latin-1 text, scale, multi-line, spacing, anchoring, justification |
| `params` | parameterized parts (`analoglib3::Resistor`) with default and per-instance values, in a netlist (the resistors' tops are joined, not chained, and one pin floats: the netlist shows exactly that) |
| `globals` | global nets (`vdd`, `gnd`, `VREF`), local net label, info labels (`spice:`/`sim:` directives) |
| `hier` | inverter schematic, matching symbol (`symbol make`), two instances on a top page, pins |
| `bus` | bus notation `data[0:3]`, single bit `data[2]` on labels (no devices yet, so the netlist is empty; a bus case with devices is a follow-up) |
| `multipage` | three pages in one file, nets shared by global name |
| `pagesetup` | landscape, scale, A4 size, full-page encapsulation |

```sh
./make_cases.sh             # Docker: writes cases_out/case_*.ps and case_*.steps.tsv
./make_cases.sh --accept    # after review: copy into corpus/cases/, rewrite the manifest
./build_reference.sh        # regenerate expected/ including the cases
```

Generated once and then kept: corpus files never change, so later runs compare against the
same inputs.

## Normalization

`refcheck.py` masks only what legitimately changes between runs:
- `%%CreationDate`;
- the program name and version (`XCircuit v3.10 rev 46`, `Rxcircuit v…` → `<PROGRAM>`);
- dates in Tcl's default `clock format` style (`Mon Dec 21 23:10:02 UTC 2026`), which come
  from expression parameters such as the clock label in `xcclock.ps`;
- the directory part of `%%Title`;
- the run directory.

Everything else must match byte for byte.

## Reproducibility

Two Docker runs on 2026-12-21 matched on all 194 compared files (`refcheck.py compare`).
Not compared: `log.txt`, `exit.txt`, `RUN.txt`, `C_VERSION`.

## Known reference failures

First run 2026-12-21: C XCircuit 3.10.46, Tcl 8.6.14, Ubuntu 24.04 amd64, `xcircdnull`.

| What | Files | Meaning for Rxcircuit |
|---|---|---|
| Netlist steps fail with `No netlist.` (log: `No netlist elements in object …`) | `border.ps`, `envelope.ps`, `USAflag.ps`, `xcclock.ps` | Correct: these are pictures, not circuits. Rxcircuit must report the same, not write empty netlists |
| `library directory` with no `list` **segfaults** (exit 139). It calls `startcatalog()`, which switches page and redraws with no window | all 24 libraries, first run | A C bug in batch mode. The generator now uses `library directory list` and flushes `info.txt` after each fact. Rxcircuit must never crash here |
| `technology list` fails with "wrong # args" after `library list` (run 2). Cause: option tables in `tclxcircuit.c` were local arrays, and `Tcl_GetIndexFromObj` cached a stale index in the shared word `list` | all libraries, run 2 | **Fixed in the C source** (tables made `static`, see `../../CHANGELOG.md`). The reference is built from the fixed source. Rxcircuit's `rxc-tcl` must not cache option lookups by table address |
| Loading a library XCircuit already loaded at start-up adds nothing (`library_list` empty) | `generic`, `analog`, `avlsi`, `digital`, `digitaltcl`, `analoglib3`, `analogAsicedu` | Reference behavior: no duplicates, no replace without `-replace`. The round trip saves the start-up copy (byte-identical corpus file, `technology_match: basename`) |
| `swlib.lps` gives `Error in library.` and loads nothing | `swlib.lps` | Correct: the file is a drawing (EPS page saved by XCircuit 3.4), not a library. Rxcircuit must refuse it the same way |
| `digitaltcl.lps` has no round trip | `digitaltcl.lps` | Its header says `Library name is: digital`, so its objects merge into technology `digital` (file `digital.lps`); XCircuit keeps no separate file to save. Reference behavior |
| `(user)` libraries load into the unnamed user technology | `wwucktLib.lps` | Round trip through technology `""` (`technology_match: user`) |
| Color names (`red`, `blue`) are unknown in batch mode: `query_named_color` needs the X display | `make_cases.tcl` | Batch limitation of the C XCircuit; the cases add colors as `#rrggbb` (`color add`). Rxcircuit should accept names everywhere |
| `instance <h> scale`, `instance <h> object`, `label <h> font/family/encoding/style` ignored or misread the value when given a handle | coverage cases, run 1 | **Fixed in the C source** (read `objv[nidx + 1]`) |
| `Courier-Oblique` is a "Bad font name" | `make_cases.tcl` | XCircuit's font files call it `Courier-Italic` (`fonts/courier.xfe`), while Helvetica uses `-Oblique`. Rxcircuit's font table must use XCircuit's names |
| `page save <other file>` writes only the current page ("saved (1 page)") | multi-page files, run of 2026-12-21 | Reference behavior. The round trip now saves under the file's own name, which writes every page sharing it |
| `page goto <n>` doesn't change page; the syntax is `page <n> goto` | generator bug, fixed | Rxcircuit's `xcircuit::page` must parse the page number before the subcommand, as C does |
| SVG export of page 2 of `diffamp_test3.ps` **segfaulted** (exit 139) | `diffamp_test3.ps`, run of 2026-12-21 | Its string parameters are written unquoted (`/width 21`); the loader kept a NULL text segment that `svg.c` dereferenced. **Fixed in the C source**: the unquoted token becomes the literal value. Labels in the files with "parameter value … cannot be parsed" now show that value instead of nothing |
| `symbol make` stacks the copied pins in a column at the origin (`{0 32}`, `{0 80}`), not at their schematic positions | `case_hier.ps`, first version (top netlist empty: nothing touched the pins) | Reference behavior Rxcircuit must copy. The case now moves the pins to the lead ends, as a user would |
| `case_hier.ps` top netlist empty; log "Unattached pin … in symbol analogAsicedu::inv" | `case_hier.ps` | The writer put `% inv is_symbol` (bare) while instances say `::inv`; the loader's loose match linked page `inv` to `analogAsicedu::inv`. **Fixed in the C writer** (`% ::inv is_symbol`); the loader is unchanged because old files rely on the loose match (`logic8.ps`: its top page uses `digital::nand`). Rxcircuit must load both forms the same way |
| `bindkey` (all forms), `cursor arrow`, `standardaction 9 down` **segfaulted** in batch mode | Tcl API probes, run 1 | NULL window passed to Tk/X calls. **Fixed in the C source** |
| `label <h> scale` returned "expected floating-point number but got \"@£UUUU\"" | Tcl API probes, run 1 | Read past the argument list (getter test ignored the handle). **Fixed in the C source** |
| `parameter <h> get value` → "Must have a valid key or parameter type" | Tcl API probes | Not a bug: with an instance selected, `get <key>` asks for the page parameter linked to it; the instance's own value is `get <key> -forward`. Rxcircuit must keep both meanings |
| `copy {dx dy}`, `move {dx dy}`, `delete`, `rotate 90` with a selection → argument errors | Tcl API probes | Reference behavior: these take an element first (`selected` or a handle): `copy selected {dx dy}` |
| `eventmode <mode>`, `tag` (no args) fail with an empty error message | Tcl API probes | Reference behavior: `eventmode` is read-only ("diagnostic only"); its mode names are what it reports, not settable options. Rxcircuit should give the same result codes (a message would be an improvement) |
| `case_text.ps` SVG could not be opened (`&#0;`, "invalid xmlChar value 0") | reference images, run of 2026-12-21 | `svg.c` wrote `&#0;` for unmapped Standard-encoding bytes, and read past its table for bytes 253-255. **Fixed in the C source** (skipped) |
| Non-ASCII text given to `label make` is stored as raw UTF-8 bytes (`é` → two Standard-encoding glyphs) | `case_text.ps` | Reference behavior of the Tcl API: no conversion to the font encoding. Rxcircuit: decide in P6 whether `rxc-script` converts (a deliberate, recorded difference) |
| SVG labels that change font/size/kerning mid-label are missing in the SVG image (present in the PostScript image) | 8 SVG pages (`case_text`, `case_params`, `FlareLED`, `buses`, `xcclock`, `diffamp_test*` page 2) | `svg.c` nested `<text>` in `<text>` (invalid SVG). **Fixed in the C source** (nested changes are `<tspan>`) |
| Load-time messages `Error: parameter v1 does not exist in object analoglib3::pMOS!`, `parameter value 21 cannot be parsed!` (and similar) | `analog1`, `analog2`, `diffamp_test*`, `fourttest`, `buses`, … | Old example files against the current libraries; the drawing still loads. Rxcircuit must give the same messages (P2) |
| `roundtrip.ps` is 15–60 % larger than the input | all drawings | XCircuit writes its full prolog and the library objects the page uses. P2 must match `roundtrip.ps`, not the original file |
