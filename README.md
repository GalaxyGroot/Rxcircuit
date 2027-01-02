# Rxcircuit

[XCircuit](http://opencircuitdesign.com/xcircuit/), the schematic capture and circuit drawing
program, rebuilt in Rust. It runs natively on macOS, Windows and Linux, with no X server,
Tcl/Tk or XQuartz.

![Rxcircuit main window](docs/screenshots/main-window.png)

## Features

- **Compatible files:** reads and writes XCircuit drawings (`.ps`) and libraries (`.lps`).
- **Netlists:** SPICE, flat SPICE, sim, flat sim and PCB.
- **Simulation:** the Simulate menu, the console and the command line run ngspice through
  [rSVsim](https://github.com/GalaxyGroot/rSVsim) and open the waveforms.
- **Tutorials:** About > Tutorials draws an inverter, NAND, NOR, transmission gate, multiplexer
  and 5-transistor amplifier, ready to simulate.
- **Export:** PostScript, EPS, SVG, PNG and PDF.
- **Tcl scripting:** the `xcircuit::` commands, run by a built-in Tcl interpreter.
- **Familiar interface:** XCircuit's menus, toolbar and key bindings, plus a Tcl console and
  a shell window.
- **Automation:** a command-line tool and an [MCP server](crates/rxc-mcp/README.md) for
  Claude Code and other MCP clients, which can also work in the window you have open.

Rxcircuit is in early development (0.1.x). Its output is tested against reference files
produced by the original C program.

## Quick start

You need [Rust](https://rustup.rs) 1.85 or newer. On Linux, also install the
[GUI build packages](.github/workflows/ci.yml).

```sh
git clone https://github.com/GalaxyGroot/Rxcircuit.git
cd Rxcircuit

cargo run --release -- gui reference/corpus/examples/analog1.ps   # open the window
cargo run --release -- convert drawing.ps drawing.pdf             # export
cargo run --release -- netlist drawing.ps spice                   # write a netlist
cargo run --release -- number drawing.ps --check                  # find parts still at M?
cargo run --release -- simulate drawing.ps --vision               # simulate, show waveforms
cargo run --release -- run script.tcl                             # run a Tcl script
cargo run --release -- help                                       # all commands
```

In the Windows download, double-click `rxcircuit-gui.exe` to open the window;
`rxcircuit.exe` is the command-line tool.

On Windows a path can be typed in the console as Windows writes it, or with `/`; put a path with
spaces in quotes: `page load "D:\my cells\inv.ps"`. In a script file, use `/` or braces:
`{D:\cells\inv.ps}`.

To build a package for your system (written to `dist/`), run `packaging/package.sh`.

### Simulating

Set the path of the `rsvsim` program in Simulate > Simulator Settings, or as a line of
`.rxcircuitrc` in your home folder (without it, the variable `RSVSIM` and then `PATH` are used):

```
simulator D:\tools\rsvsim\rsvsim.exe
```

Sources, models and the analysis are info labels in the drawing. `spice1:`, `spice2:`, ... go
before the devices in the netlist, `spice-1:`, `spice-2:`, ... after them. Or keep them in a test
circuit that has the line `.include <drawing>.spc`.

| Console command | |
|---|---|
| `simulate` | simulate the drawing |
| `simulate my_test.cir` | simulate a test circuit that includes the drawing |
| `waves v(in) v(out)` | open the waveforms |
| `simplot v(out) -o out.svg` | plot to a file |
| `simlog` | what the last run printed |

`history` lists the commands you typed. `history save log.txt` writes the whole console to a file,
`history save -commands run.tcl` only the commands, to run again with `source run.tcl`. An existing
file is replaced only with `-force`.

Undo keeps the last 10 changes. Options > Undo Steps sets another number, 1 to 30; it is the line
`undo limit 10` of `.rxcircuitrc`.

Netlist > Component Numbers numbers the parts that still show `M?`, renumbers all of them from
top to bottom (`renumber`) and finds missing or repeated numbers (`checknumbers`).

### sky130 symbols and layout

File > Load PDK Symbols loads the schematic symbols that come with the
[sky130 PDK](https://github.com/GalaxyGroot/open-pdks): transistors, resistors, capacitors and
gates. They write sky130's device names into the SPICE netlist, which rMagic turns into a layout
(Tools > Schematic to Layout). The console command is `loadpdk D:/pdks`; without a folder it uses
the variable `PDK_ROOT`. As a line of `.rxcircuitrc` it runs at every start.

## Development

```sh
cargo xtask ci    # formatting, lint, tests, layering and licence checks
```

| Path | Contents |
|---|---|
| `crates/` | the program, split into layers from geometry up to the CLI and window |
| `runtime/` | XCircuit's fonts, symbol libraries and Tcl scripts |
| `reference/` | [test drawings and expected output](reference/README.md) from the C XCircuit |
| `docs/` | [Tcl compatibility](docs/tcl-compat.md) |
| `packaging/` | build scripts for release packages |

## Credits and license

XCircuit was created by R. Timothy Edwards. Rxcircuit is released under the
[MIT License](LICENSE). Bundled libraries and fonts keep their own notices.
