// SPDX-License-Identifier: MIT
//! The menu bar and the toolbar, as XCircuit's Tk wrapper builds them (`wrapper.tcl`:
//! `createtoolbar`, the menu definitions; the entries are those of the function catalog
//! `xc_mcp/xcircuit_functions.json`, embedded in `rxc-mcp`).
//!
//! A menu entry runs its Tcl script through the shared interpreter (so it is an engine
//! command, undoable), except the entries that press a toolbar button or need the window
//! itself; those map to [`Action`]s the window carries out.

use crate::core::UiCmd;
use rxc_engine::tools::Tool;

/// One toolbar button (`XCOps(tools)` order; the icon is `pixmaps/<name>.png`).
#[derive(Clone, Copy, Debug)]
pub struct ToolButton {
    pub name: &'static str,
    pub tip: &'static str,
}

const fn tb(name: &'static str, tip: &'static str) -> ToolButton {
    ToolButton { name, tip }
}

/// The toolbar of `createtoolbar` (button `b<name>`), with its tooltips.
pub const TOOLBAR: [ToolButton; 31] = [
    tb("pn", "pan window"),
    tb("w", "draw wire"),
    tb("b", "draw box"),
    tb("a", "draw arc"),
    tb("s", "draw spline"),
    tb("t", "enter text"),
    tb("mv", "move element"),
    tb("cp", "copy element"),
    tb("e", "edit element"),
    tb("d2", "delete element"),
    tb("cw", "rotate 15 degrees clockwise"),
    tb("ccw", "rotate 15 degrees counterclockwise"),
    tb("fx", "flip horizontal"),
    tb("fy", "flip vertical"),
    tb("r", "rescale"),
    tb("pu2", "push (edit object)"),
    tb("po2", "pop (return from object edit)"),
    tb("mk", "make an object from selection"),
    tb("pz", "join elements into polygon or path"),
    tb("uj", "separate path into elements"),
    tb("co", "set color"),
    tb("bd", "set border and line properties"),
    tb("fi", "set fill properties"),
    tb("pm", "parameterize properties"),
    tb("pa", "parameter selection"),
    tb("li", "go to next library"),
    tb("yp", "go to library directory"),
    tb("pl", "go to page directory"),
    tb("z4", "zoom in"),
    tb("z5", "zoom out"),
    tb("i", "pop up help window"),
];

/// What a menu entry does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Evaluate Tcl in the shared interpreter.
    Tcl(String),
    /// Press toolbar button `b<name>`.
    Toolbar(&'static str),
    /// Rotate by this many degrees (negative: counterclockwise) with the rotate button:
    /// the selection now, otherwise the left button rotates.
    Rotate(i16),
    /// Set the text button's label type and press it.
    Label(Tool),
    /// A window action.
    Ui(UiCmd),
    /// Not available, with the reason.
    Unsupported(&'static str),
}

/// A menu entry: path ("File > Import > Import text"), action, and default keys.
#[derive(Clone, Debug)]
pub struct MenuEntry {
    pub path: String,
    pub action: Action,
    pub keys: Vec<String>,
    /// From the catalog (false: added by Rxcircuit).
    pub catalog: bool,
}

/// Entries added to XCircuit's command menus: the check buttons the catalog does not
/// list, and the key-help window.
const EXTRAS: &[(&str, &str)] = &[
    (
        "Options > Grid > Grid On/Off",
        "if {[xcircuit::config grid]} {xcircuit::config grid off} else {xcircuit::config grid on}",
    ),
    (
        "Options > Grid > Axes On/Off",
        "if {[xcircuit::config axis]} {xcircuit::config axis off} else {xcircuit::config axis on}",
    ),
    (
        "Options > Snap-to > Snap On/Off",
        "if {[xcircuit::config snap]} {xcircuit::config snap off} else {xcircuit::config snap on}",
    ),
    (
        "Options > Grid > Double Snap",
        "xcircuit::config snap spacing [expr {2 * [xcircuit::config snap space]}]",
    ),
    (
        "Options > Grid > Halve Snap",
        "xcircuit::config snap spacing [expr {[xcircuit::config snap space] / 2.0}]",
    ),
];

/// The function in `labeltype` of a menu script (`set XCWinOps(...,labeltype) "Pin Label"`).
fn label_tool(tcl: &str) -> Option<Tool> {
    let i = tcl.find("labeltype)")?;
    let rest = tcl.get(i + "labeltype)".len()..)?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(match rest.get(..end)? {
        "Text" => Tool::Text,
        "Pin Label" => Tool::PinLabel,
        "Pin Global" => Tool::GlobalPin,
        "Info Label" => Tool::InfoLabel,
        _ => return None,
    })
}

/// `set XCWinOps(...,rotateamount) N; ...toolbar.bcw invoke`
fn rotate_amount(tcl: &str) -> Option<i16> {
    let i = tcl.find("rotateamount)")?;
    let rest = tcl.get(i + "rotateamount)".len()..)?.trim_start();
    let n: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: i16 = n.parse().ok()?;
    if tcl.contains("toolbar.bccw") {
        Some(-n)
    } else if tcl.contains("toolbar.bcw") {
        Some(n)
    } else {
        None
    }
}

/// The toolbar button a script presses (`${window}.mainframe.toolbar.b<name> invoke`;
/// two catalog entries name the button without the `b`).
fn toolbar_button(tcl: &str) -> Option<&'static str> {
    let i = tcl.find(".mainframe.toolbar.")?;
    let rest = tcl.get(i + ".mainframe.toolbar.".len()..)?;
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    let find = |n: &str| TOOLBAR.iter().find(|t| t.name == n).map(|t| t.name);
    name.strip_prefix('b')
        .and_then(find)
        .or_else(|| find(&name))
}

/// What the menu entry `path` with script `tcl` does here.
pub fn action_for(path: &str, tcl: &str) -> Action {
    match path {
        // a toggle (XCircuit's entry only disables the toolbar)
        TOOLBAR_ALIAS | TOOLBAR_OLD_ENTRY | TOOLBAR_ENTRY => {
            return Action::Ui(UiCmd::ToggleToolbar)
        }
        // a second editor window: another Rxcircuit process
        "File > New Window" => return Action::Ui(UiCmd::NewWindow),
        // the MCP server is `rxcircuit mcp` (stdio): show how to connect Claude Code
        "File > Rxcircuit MCP Server" | "File > XCircuit MCP" => return Action::Ui(UiCmd::McpInfo),
        "Window > Page Directory" => return Action::Ui(UiCmd::PageDirectory),
        "Window > Library Directory" => return Action::Ui(UiCmd::LibraryDirectory),
        // only object instances have a name: with anything else selected the window
        // opens with the field empty, instead of an error
        "Edit > Change Technology" => {
            return Action::Tcl(
                "xcircuit::prompttargettech \
                 [expr {[catch {element selected object} o] ? {} : $o}]"
                    .into(),
            )
        }
        _ => {}
    }
    if let Some(t) = label_tool(tcl) {
        return Action::Label(t);
    }
    if let Some(n) = rotate_amount(tcl) {
        return Action::Rotate(n);
    }
    if let Some(b) = toolbar_button(tcl) {
        return Action::Toolbar(b);
    }
    Action::Tcl(tcl.replace("${window}", ".xcircuit"))
}

/// The check-button entries (their state is shown in the menus).
pub const CHECK_ENTRIES: [&str; 13] = [
    "Options > Grid > Grid On/Off",
    GRID_LINE,
    GRID_DOT,
    "Options > Grid > Units > Decimal Inches",
    "Options > Grid > Units > Fractional Inches",
    "Options > Grid > Units > Centimeters",
    "Options > Grid > Units > Internal Units",
    "Options > Grid > Axes On/Off",
    "Options > Snap-to > Snap On/Off",
    TOOLBAR_RIGHT,
    TOOLBAR_LEFT,
    TOOLBAR_ENTRY,
    "Options > Two-Button Mouse",
];

/// Font encodings by number (`translateencoding`, the `label encoding` names).
pub const ENCODINGS: [&str; 9] = [
    "Standard",
    "special",
    "ISOLatin1",
    "ISOLatin2",
    "ISOLatin3",
    "ISOLatin4",
    "ISOLatin5",
    "ISOLatin6",
    "ISO8859-5",
];

/// Font styles by number (`translatestyle`): label, `label style` value.
pub const STYLES: [(&str, &str); 4] = [
    ("Normal", "normal"),
    ("Bold", "bold"),
    ("Italic", "italic"),
    ("BoldItalic", "bolditalic"),
];

/// The Text menu's font radio groups (`wrapper.tcl`: `fontmenu` built by
/// `allfontbuttons`/`newfontbutton`, `stylemenu`, `encodingmenu` with
/// `newencodingbutton`) and the default font's family, style and encoding they mark.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontMenus {
    /// Font families (`label family -all`, unique, in load order).
    pub families: Vec<String>,
    /// Encodings with a button: Standard, ISOLatin1, then others used.
    pub encodings: Vec<String>,
    pub family: String,
    /// Style number (0 normal .. 3 bold italic).
    pub style: usize,
    pub encoding: String,
}

impl FontMenus {
    /// The menus for a font list and the default font (`areawin->psfont`).
    pub fn new(fonts: &[rxc_model::Font], psfont: usize) -> FontMenus {
        let mut families: Vec<String> = Vec::new();
        for f in fonts {
            if !families.contains(&f.family) {
                families.push(f.family.clone());
            }
        }
        let enc = |fl: u32| {
            ENCODINGS
                .get(((fl & 0xf80) >> 7) as usize)
                .copied()
                .unwrap_or("")
                .to_string()
        };
        let cur = fonts.get(psfont);
        let encoding = cur.map(|f| enc(u32::from(f.flags))).unwrap_or_default();
        let mut encodings = vec!["Standard".to_string(), "ISOLatin1".to_string()];
        if !encoding.is_empty() && !encodings.contains(&encoding) {
            encodings.push(encoding.clone());
        }
        FontMenus {
            families,
            encodings,
            family: cur.map(|f| f.family.clone()).unwrap_or_default(),
            style: cur.map(|f| (f.flags & 3) as usize).unwrap_or(0),
            encoding,
        }
    }

    /// Whether two font menus have the same entries (only the marks differ).
    pub fn same_entries(&self, o: &FontMenus) -> bool {
        self.families == o.families && self.encodings == o.encodings
    }

    /// The radio state of a font menu entry (`None`: not one of them).
    pub fn check(&self, path: &str) -> Option<bool> {
        if let Some(f) = path.strip_prefix("Text > Font > ") {
            return self
                .families
                .iter()
                .any(|x| x == f)
                .then(|| f == self.family);
        }
        if let Some(st) = path.strip_prefix("Text > Style > ") {
            let k = STYLES.iter().position(|(l, _)| *l == st)?;
            return Some(k == self.style);
        }
        if let Some(e) = path.strip_prefix("Text > Encoding > ") {
            return self
                .encodings
                .iter()
                .any(|x| x == e)
                .then(|| e == self.encoding);
        }
        None
    }

    /// Their menu entries: font families after "Add New Font", then Style and Encoding.
    pub fn entries(&self) -> (Vec<MenuEntry>, Vec<MenuEntry>) {
        let tcl = |t: String| MenuEntry {
            path: String::new(),
            action: Action::Tcl(t),
            keys: Vec::new(),
            catalog: false,
        };
        let entry = |path: String, t: String| MenuEntry { path, ..tcl(t) };
        let fonts = self
            .families
            .iter()
            .map(|f| {
                entry(
                    format!("Text > Font > {f}"),
                    format!(
                        "xcircuit::label family {}",
                        rxc_tcl::format_list(std::slice::from_ref(f))
                    ),
                )
            })
            .collect();
        let mut rest: Vec<MenuEntry> = STYLES
            .iter()
            .map(|(l, v)| {
                entry(
                    format!("Text > Style > {l}"),
                    format!("xcircuit::label style {v}"),
                )
            })
            .collect();
        for (l, v) in [
            ("Subscript", "subscript"),
            ("Superscript", "superscript"),
            ("Normalscript", "normalscript"),
            ("Underline", "underline"),
            ("Overline", "overline"),
            ("No Line", "noline"),
        ] {
            rest.push(entry(
                format!("Text > Style > {l}"),
                format!("xcircuit::label insert {v}"),
            ));
        }
        for e in &self.encodings {
            rest.push(entry(
                format!("Text > Encoding > {e}"),
                format!(
                    "xcircuit::label encoding {}",
                    rxc_tcl::format_list(std::slice::from_ref(e))
                ),
            ));
        }
        (fonts, rest)
    }
}

/// Whether a menu entry is a check or radio button (its state shows in the menus).
pub fn is_check(path: &str) -> bool {
    if TEXT_MARKS.iter().any(|(p, _)| *p == path) {
        return true;
    }
    CHECK_ENTRIES.contains(&path)
        || (path.starts_with("Text > Font > ") && path != "Text > Font > Add New Font")
        || STYLES
            .iter()
            .any(|(l, _)| path.strip_prefix("Text > Style > ") == Some(*l))
        || path.starts_with("Text > Encoding > ")
}

/// XCircuit's File > Tcl Console, shown as File > Terminal > Tcl Console; the old path
/// still names it (`run_menu`, scripts, the catalog).
pub const TCL_CONSOLE_ALIAS: &str = "File > Tcl Console";
/// Where the Tcl console entry is in the menus.
pub const TCL_CONSOLE_ENTRY: &str = "File > Terminal > Tcl Console";
/// The shell terminal window's entry.
pub const SHELL_ENTRY: &str = "File > Terminal > Shell";

/// XCircuit's Options > Help!, shown in the About menu; the old paths still work.
pub const HELP_ENTRY: &str = "About > Help";

/// The submenu of XCircuit's "Netlist > Auto-number Components" and "Un-number
/// Components", with Rxcircuit's own entries; the old paths still work.
const NUMBERS: &str = "Netlist > Component Numbers";
const NUMBER_ALIASES: [&str; 2] = [
    "Netlist > Auto-number Components",
    "Netlist > Un-number Components",
];

/// The menu path an entry is shown at (an old path of a moved entry maps to the new).
pub fn canonical_path(path: &str) -> String {
    if path == TCL_CONSOLE_ALIAS {
        TCL_CONSOLE_ENTRY.to_string()
    } else if ["Options > Help!", "Options > Help"].contains(&path) {
        HELP_ENTRY.to_string()
    } else if let (true, Some(label)) = (
        NUMBER_ALIASES.contains(&path),
        path.strip_prefix("Netlist > "),
    ) {
        format!("{NUMBERS} > {label}")
    } else if [TOOLBAR_ALIAS, TOOLBAR_OLD_ENTRY, "Options > Show Toolbar"].contains(&path) {
        TOOLBAR_ENTRY.to_string()
    } else if let Some(rest) = path.strip_prefix(UNITS_ALIAS) {
        format!("{UNITS_ENTRY}{rest}")
    } else {
        path.to_string()
    }
}

/// XCircuit's Options > Grid > "Grid type/display" submenu sets the units (`config
/// coordstyle`); shown as "Units", the old paths still work.
pub const UNITS_ALIAS: &str = "Options > Grid > Grid type/display";
pub const UNITS_ENTRY: &str = "Options > Grid > Units";
/// The grid's look (an Rxcircuit option).
pub const GRID_LINE: &str = "Options > Grid > Grid Type > Line";
pub const GRID_DOT: &str = "Options > Grid > Grid Type > Dot";

/// XCircuit's Options > Disable Toolbar, shown as the Options > Toolbar submenu; the old
/// paths still show and hide (scripts, MCP `run_menu`).
pub const TOOLBAR_ALIAS: &str = "Options > Disable Toolbar";
pub const TOOLBAR_OLD_ENTRY: &str = "Options > Show/Hide Toolbar";
pub const TOOLBAR_ENTRY: &str = "Options > Toolbar > Hidden";
pub const TOOLBAR_RIGHT: &str = "Options > Toolbar > Right Side";
pub const TOOLBAR_LEFT: &str = "Options > Toolbar > Left Side";

/// All menu entries without font families: see [`entries_with`].
pub fn entries() -> Vec<MenuEntry> {
    entries_with(&FontMenus::default())
}

/// All menu entries: the catalog's, in its order, with the Text menu's font groups,
/// then the additions.
pub fn entries_with(fonts: &FontMenus) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    let (families, styles) = fonts.entries();
    let mut families = Some(families);
    let mut styles = Some(styles);
    if let Ok(cat) = rxc_mcp::catalog::Catalog::embedded() {
        for e in cat.kind("menus") {
            let tcl = e.field("tcl").unwrap_or("");
            // the Style and Encoding menus follow the Font menu (`wrapper.tcl`)
            if !e.name.starts_with("Text > Font > ") && families.is_none() {
                out.extend(styles.take().unwrap_or_default());
            }
            // the two sides of the toolbar go before "Hidden"
            if e.name == TOOLBAR_ALIAS {
                for (path, left) in [(TOOLBAR_RIGHT, false), (TOOLBAR_LEFT, true)] {
                    out.push(MenuEntry {
                        path: path.into(),
                        action: Action::Ui(UiCmd::ToolbarSide(left)),
                        keys: Vec::new(),
                        catalog: false,
                    });
                }
            }
            out.push(MenuEntry {
                path: canonical_path(&e.name),
                action: action_for(&e.name, tcl),
                keys: e.list("keys").iter().map(|s| s.to_string()).collect(),
                catalog: true,
            });
            if e.name == NUMBER_ALIASES[0] {
                for (label, cmd) in [
                    ("Renumber Components...", UiCmd::Renumber),
                    ("Check Component Numbers", UiCmd::InConsole("checknumbers")),
                ] {
                    out.push(MenuEntry {
                        path: format!("{NUMBERS} > {label}"),
                        action: Action::Ui(cmd),
                        keys: Vec::new(),
                        catalog: false,
                    });
                }
            }
            // the shell terminal goes with the Tcl console
            if e.name == TCL_CONSOLE_ALIAS {
                out.push(MenuEntry {
                    path: SHELL_ENTRY.into(),
                    action: Action::Ui(UiCmd::Terminal),
                    keys: vec!["Ctrl+t".into()],
                    catalog: false,
                });
            }
            // an Rxcircuit addition: the window's way to the PDF writer
            if e.name == "File > Export > Export SVG" {
                out.push(MenuEntry {
                    path: "File > Export > Export PDF".into(),
                    action: Action::Tcl("xcircuit::promptexportpdf".into()),
                    keys: Vec::new(),
                    catalog: false,
                });
            }
            if e.name == "Text > Font > Add New Font" {
                out.extend(families.take().unwrap_or_default());
            }
        }
    }
    out.extend(families.take().unwrap_or_default());
    out.extend(styles.take().unwrap_or_default());
    for (p, t) in EXTRAS {
        out.push(MenuEntry {
            path: p.to_string(),
            action: Action::Tcl(t.to_string()),
            keys: Vec::new(),
            catalog: false,
        });
    }
    out.push(MenuEntry {
        path: "Netlist > Unhighlight Connectivity".into(),
        action: Action::Tcl("xcircuit::netlist unhighlight".into()),
        keys: Vec::new(),
        catalog: false,
    });
    // the units (XCircuit's Tk radio entries of "Grid type/display", not in the catalog)
    for (label, style) in [
        ("Decimal Inches", "decimal inches"),
        ("Fractional Inches", "fractional inches"),
        ("Centimeters", "centimeters"),
        ("Internal Units", "internal units"),
    ] {
        out.push(MenuEntry {
            path: format!("{UNITS_ENTRY} > {label}"),
            action: Action::Tcl(format!("xcircuit::config coordstyle {{{style}}}")),
            keys: Vec::new(),
            catalog: false,
        });
    }
    // the grid's look: lines (default) or dots, one of the two checked
    out.push(MenuEntry {
        path: GRID_LINE.into(),
        action: Action::Ui(UiCmd::GridStyle(false)),
        keys: Vec::new(),
        catalog: false,
    });
    out.push(MenuEntry {
        path: GRID_DOT.into(),
        action: Action::Ui(UiCmd::GridStyle(true)),
        keys: Vec::new(),
        catalog: false,
    });
    // for Mac trackpads and mice without a middle button: offered on macOS only
    if cfg!(target_os = "macos") {
        out.push(MenuEntry {
            path: "Options > Two-Button Mouse".into(),
            action: Action::Ui(UiCmd::TwoButtonMouse),
            keys: Vec::new(),
            catalog: false,
        });
    }
    out.push(MenuEntry {
        path: "Options > Undo Steps...".into(),
        action: Action::Ui(UiCmd::Prompt("promptundolimit".into(), Vec::new())),
        keys: Vec::new(),
        catalog: false,
    });
    out.push(MenuEntry {
        path: "Options > Key Bindings...".into(),
        action: Action::Ui(UiCmd::KeyHelp),
        keys: Vec::new(),
        catalog: false,
    });
    let own = [
        ("File > Load PDK Symbols...", UiCmd::LoadPdk),
        ("Simulate > Run Drawing", UiCmd::InConsole("simulate")),
        (
            "Simulate > Run Test Circuit...",
            UiCmd::Prompt("promptsimulate".into(), Vec::new()),
        ),
        ("Simulate > Stop", UiCmd::StopSimulation),
        ("Simulate > Open Waveforms", UiCmd::InConsole("waves")),
        ("Simulate > Simulator Settings...", UiCmd::SimulatorSettings),
        ("About > About Rxcircuit", UiCmd::About),
        ("About > Command Catalog...", UiCmd::Catalog),
    ];
    let tutorials = TUTORIALS.map(|(name, file)| {
        let path = format!("About > Tutorials > {name}");
        (path, UiCmd::Tutorial(file))
    });
    for (path, cmd) in own
        .map(|(p, c)| (p.to_string(), c))
        .into_iter()
        .chain(tutorials)
    {
        out.push(MenuEntry {
            path,
            action: Action::Ui(cmd),
            keys: Vec::new(),
            catalog: false,
        });
    }
    out
}

/// The key-binding function a menu entry does the same as (its keys are shown in the
/// menu, from `bindkey`).
pub fn engine_function(path: &str) -> Option<&'static str> {
    Some(match path {
        "File > Format Page Output" => "Write",
        "File > Tcl Console" | "File > Terminal > Tcl Console" => "Prompt",
        "Edit > Undo" => "Undo",
        "Edit > Redo" => "Redo",
        "Edit > Delete" => "Delete",
        "Edit > Copy" => "Copy",
        "Edit > Move" => "Move",
        "Edit > Edit" => "Edit",
        "Edit > Push Selected" => "Push",
        "Edit > Pop Hierarchy" => "Pop",
        "Edit > Make Arc" => "Arc",
        "Edit > Make Box" => "Box",
        "Edit > Make Spline" => "Spline",
        "Edit > Make Wire" => "Wire",
        "Edit > Join" => "Join",
        "Edit > Unjoin" => "Unjoin",
        "Edit > Raise/Lower" => "Exchange",
        "Edit > Rotate/Flip > Flip Horizontal" => "Flip X",
        "Edit > Rotate/Flip > Flip Vertical" => "Flip Y",
        "Edit > Rotate/Flip > Rescale" => "Rescale",
        "Text > Make Text" => "Text",
        "Text > Insert > Character" => "Special",
        HELP_ENTRY => "Help",
        "Options > Snap-to > Snap On/Off" => "Snap To",
        "Options > Grid > Double Snap" => "Double Snap",
        "Options > Grid > Halve Snap" => "Halve Snap",
        "Window > Zoom In" => "Zoom In",
        "Window > Zoom Out" => "Zoom Out",
        "Window > Pan" => "Pan",
        "Window > Full View" => "View",
        "Window > Refresh" => "Redraw",
        "Window > Library Directory" => "Library Directory",
        "Window > Next Library" => "Next Library",
        "Window > Page Directory" => "Page Directory",
        "Netlist > Make Pin" => "Pin Label",
        "Netlist > Make Info Pin" => "Info Label",
        "Netlist > Make Global Pin" => "Pin Global",
        "Netlist > Highlight Connectivity" => "Connectivity",
        "Netlist > Write SPICE netlist" => "SPICE",
        "Netlist > Write flattened SPICE" => "SPICE Flat",
        "Netlist > Write sim" => "Sim",
        "Netlist > Write pcb" => "PCB",
        _ => return None,
    })
}

/// A key with modifiers, as menu accelerators name them ("Ctrl+Alt+l", "Ctrl+W",
/// "Shift+F4"): letters lower case with Shift for capitals, punctuation by character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

impl Combo {
    /// Parse an accelerator of the catalog (`keybindings_default.tcl` "Menu:" keys).
    pub fn parse(s: &str) -> Option<Combo> {
        let parts: Vec<&str> = s.split('+').collect();
        let (last, mods) = parts.split_last()?;
        let mut c = Combo {
            ctrl: false,
            alt: false,
            shift: false,
            key: String::new(),
        };
        for m in mods {
            match *m {
                "Ctrl" | "Control" => c.ctrl = true,
                "Alt" => c.alt = true,
                "Shift" => c.shift = true,
                _ => return None,
            }
        }
        let k = match *last {
            "equal" => "=".to_string(),
            "minus" => "-".to_string(),
            "period" => ".".to_string(),
            "comma" => ",".to_string(),
            "plus" => "+".to_string(),
            "slash" => "/".to_string(),
            k if k.chars().count() == 1 => {
                let ch = k.chars().next()?;
                if ch.is_ascii_uppercase() {
                    c.shift = true;
                }
                ch.to_ascii_lowercase().to_string()
            }
            "" => return None,
            k => k.to_string(),
        };
        c.key = k;
        Some(c)
    }
}

/// An engine key binding (`bindkey` name, as `Control_Shift_z`) as menus show it.
pub fn pretty_key(k: &str) -> String {
    symbol_key(k)
        .replace("Control_", "Ctrl+")
        .replace("Shift_", "Shift+")
        .replace("Alt_", "Alt+")
        .replace("Hold_", "Hold+")
        .replace("Capslock_", "Caps+")
}

/// A key name with its punctuation name shown as the character (`question` is `?`, also
/// after modifiers). For display only: `bindkey` keeps the names.
pub fn symbol_key(k: &str) -> String {
    let at = k.rfind(['_', '+']).map_or(0, |i| i + 1);
    let (mods, name) = k.split_at(at);
    let symbol = u8::try_from(rxc_engine::keys::string_to_key(name))
        .ok()
        .filter(|c| c.is_ascii_punctuation());
    match symbol {
        Some(c) if name.len() > 1 => format!("{mods}{}", char::from(c)),
        _ => k.to_string(),
    }
}

/// The script and line entries of Text > Style, as (path, value of the text cursor's
/// `script` or `line_style`); the first three are scripts.
pub const TEXT_MARKS: [(&str, u8); 6] = [
    ("Text > Style > Subscript", 1),
    ("Text > Style > Superscript", 2),
    ("Text > Style > Normalscript", 0),
    ("Text > Style > Underline", 1),
    ("Text > Style > Overline", 2),
    ("Text > Style > No Line", 0),
];

/// Menu entries (and submenus) with a dividing line above them, as XCircuit's menus
/// have (`wrapper.tcl`).
pub const DIVIDED: [&str; 27] = [
    "File > Read XCircuit File",
    "File > Load Dependencies",
    "File > Library Manager",
    "File > Clear Page",
    "File > Rxcircuit MCP Server",
    "File > Quit",
    "Edit > Delete",
    "Edit > Change Technology",
    "Edit > Make User Object",
    "Edit > Rotate/Flip > Rotate CW 90",
    "Edit > Rotate/Flip > Rotate CCW 90",
    "Text > Modify Text...",
    "Text > Make Text",
    "Text > Style > Subscript",
    "Text > Style > Underline",
    "Options > Grid",
    "Options > Undo Steps...",
    "Options > Grid > Grid On/Off",
    "Options > Grid > Double Snap",
    "Options > Grid > Grid Type",
    "Options > Elements > Parameters",
    "Window > Library Directory",
    "Window > Page Directory",
    "Netlist > Write SPICE netlist",
    "Netlist > Component Numbers > Un-number Components",
    "Simulate > Open Waveforms",
    "Simulate > Simulator Settings...",
];

/// The state of a `TEXT_MARKS` entry for the text cursor's (script, line style).
pub fn text_mark(path: &str, now: (u8, u8)) -> Option<bool> {
    let i = TEXT_MARKS.iter().position(|(p, _)| *p == path)?;
    let now = if i < 3 { now.0 } else { now.1 };
    TEXT_MARKS.get(i).map(|(_, v)| *v == now)
}

/// Whether a dividing line goes above `path`, which follows `previous` in its menu.
pub fn starts_group(previous: &str, path: &str) -> bool {
    // the font families follow "Add New Font"
    DIVIDED.contains(&path) || previous == "Text > Font > Add New Font"
}

/// Entries the catalog lists out of XCircuit's menu order: (menu, entry, the entry it
/// follows; "" puts it last).
const MOVED: [(&str, &str, &str); 8] = [
    ("File", "Import", "Load Dependencies"),
    ("File", "Export", "Import"),
    ("File", "Load PDK Symbols...", "Library Manager"),
    ("Text", "Modify Text...", ""),
    ("Text", "Make Text", ""),
    ("About", "Help", "About Rxcircuit"),
    ("Netlist", "Convert Label To...", "Make Global Pin"),
    (
        "Netlist",
        "Unhighlight Connectivity",
        "Highlight Connectivity",
    ),
];

fn reorder(roots: &mut [Node]) {
    for (menu, label, after) in MOVED {
        let Some(root) = roots.iter_mut().find(|n| n.label == menu) else {
            continue;
        };
        let Some(from) = root.children.iter().position(|c| c.label == label) else {
            continue;
        };
        let node = root.children.remove(from);
        let to = root
            .children
            .iter()
            .position(|c| c.label == after)
            .map_or(root.children.len(), |i| i + 1);
        root.children.insert(to, node);
    }
}

/// The menus of the menu bar: XCircuit's, then Rxcircuit's own.
pub const MENUS: [&str; 8] = [
    "File", "Edit", "Text", "Options", "Window", "Netlist", "Simulate", "About",
];

/// The circuits of About > Tutorials: name, script in `runtime/lib/tutorials`.
pub const TUTORIALS: [(&str, &str); 6] = [
    ("Inverter", "inverter"),
    ("NAND Gate", "nand2"),
    ("NOR Gate", "nor2"),
    ("Transmission Gate", "tgate"),
    ("2-to-1 Multiplexer", "mux2"),
    ("5-Transistor Amplifier", "amp5t"),
];

/// A menu tree node.
#[derive(Clone, Debug, Default)]
pub struct Node {
    pub label: String,
    /// Index into the entries for a leaf.
    pub entry: Option<usize>,
    pub children: Vec<Node>,
}

/// The menu bar: top-level menus in XCircuit's order, each a tree of entries.
pub fn tree(entries: &[MenuEntry]) -> Vec<Node> {
    let mut roots: Vec<Node> = MENUS
        .iter()
        .map(|l| Node {
            label: l.to_string(),
            ..Node::default()
        })
        .collect();
    for (i, e) in entries.iter().enumerate() {
        let parts: Vec<&str> = e.path.split(" > ").collect();
        let Some((first, rest)) = parts.split_first() else {
            continue;
        };
        let root = match roots.iter().position(|n| n.label == *first) {
            Some(p) => p,
            None => {
                roots.push(Node {
                    label: first.to_string(),
                    ..Node::default()
                });
                roots.len() - 1
            }
        };
        let Some(mut node) = roots.get_mut(root) else {
            continue;
        };
        for (k, p) in rest.iter().enumerate() {
            let leaf = k + 1 == rest.len();
            let pos = if leaf {
                None
            } else {
                node.children
                    .iter()
                    .position(|c| c.label == *p && c.entry.is_none())
            };
            let pos = match pos {
                Some(p) => p,
                None => {
                    node.children.push(Node {
                        label: p.to_string(),
                        entry: leaf.then_some(i),
                        children: Vec::new(),
                    });
                    node.children.len() - 1
                }
            };
            let Some(n) = node.children.get_mut(pos) else {
                break;
            };
            node = n;
        }
    }
    reorder(&mut roots);
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_patterns() {
        let r = "set XCWinOps($XCOps(focus),rotateamount) 45; $XCOps(focus).mainframe.toolbar.bccw invoke";
        assert_eq!(
            action_for("Edit > Rotate/Flip > Rotate CCW 45", r),
            Action::Rotate(-45)
        );
        let p = "set XCWinOps($XCOps(focus),labeltype) \"Pin Label\"; set XCWinOps($XCOps(focus),labelimage) img_tp; $XCOps(focus).mainframe.toolbar.bt invoke";
        assert_eq!(
            action_for("Netlist > Make Pin", p),
            Action::Label(Tool::PinLabel)
        );
        assert_eq!(
            action_for("Edit > Delete", "${window}.mainframe.toolbar.bd2 invoke"),
            Action::Toolbar("d2")
        );
        assert_eq!(
            action_for("Edit > Undo", "undo"),
            Action::Tcl("undo".into())
        );
        assert_eq!(
            action_for("x", "${window}.mainframe.toolbar.pu2 invoke"),
            Action::Toolbar("pu2")
        );
        assert_eq!(
            action_for("x", "${window}.mainframe.toolbar.bbd invoke"),
            Action::Toolbar("bd")
        );
        assert_eq!(
            action_for("x", "${window}.mainframe.toolbar.r invoke"),
            Action::Toolbar("r")
        );
    }

    #[test]
    fn tree_has_xcircuit_menus() {
        let e = entries();
        assert!(e.len() > 110);
        let t = tree(&e);
        let names: Vec<&str> = t.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(names, MENUS);
        // every entry is a leaf exactly once
        fn leaves(n: &Node, out: &mut Vec<usize>) {
            if let Some(i) = n.entry {
                out.push(i);
            }
            for c in &n.children {
                leaves(c, out);
            }
        }
        let mut l = Vec::new();
        for n in &t {
            leaves(n, &mut l);
        }
        l.sort();
        assert_eq!(l, (0..e.len()).collect::<Vec<_>>());
    }
}
