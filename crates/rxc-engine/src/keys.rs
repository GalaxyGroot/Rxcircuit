// SPDX-License-Identifier: MIT
//! Key bindings.
//!
//! Ported from xcircuit src/keybindings.c (function_names, string_to_func,
//! string_to_key, key_to_string, function_binding_to_string, key_binding_to_string,
//! isbound, add_vbinding, remove_binding, default_keybindings).

/// Function names, in the order of the C `XCF_*` enumeration.
pub const FUNCTION_NAMES: [&str; 112] = [
    "Page",
    "Anchor",
    "Superscript",
    "Subscript",
    "Normalscript",
    "Nextfont",
    "Boldfont",
    "Italicfont",
    "Normalfont",
    "Underline",
    "Overline",
    "ISO Encoding",
    "Halfspace",
    "Quarterspace",
    "Special",
    "Tab Stop",
    "Tab Forward",
    "Tab Backward",
    "Text Return",
    "Text Delete",
    "Text Right",
    "Text Left",
    "Text Up",
    "Text Down",
    "Text Split",
    "Text Home",
    "Text End",
    "Linebreak",
    "Parameter",
    "Parameterize Point",
    "Change Style",
    "Delete Point",
    "Insert Point",
    "Append Point",
    "Next Point",
    "Attach",
    "Next Library",
    "Library Directory",
    "Library Move",
    "Library Copy",
    "Library Edit",
    "Library Delete",
    "Library Duplicate",
    "Library Hide",
    "Library Virtual Copy",
    "Page Directory",
    "Library Pop",
    "Virtual Copy",
    "Help",
    "Redraw",
    "View",
    "Zoom In",
    "Zoom Out",
    "Pan",
    "Double Snap",
    "Halve Snap",
    "Write",
    "Rotate",
    "Flip X",
    "Flip Y",
    "Snap",
    "Snap To",
    "Pop",
    "Push",
    "Delete",
    "Select",
    "Box",
    "Arc",
    "Text",
    "Exchange",
    "Copy",
    "Move",
    "Join",
    "Unjoin",
    "Spline",
    "Edit",
    "Undo",
    "Redo",
    "Select Save",
    "Unselect",
    "Dashed",
    "Dotted",
    "Solid",
    "Prompt",
    "Dot",
    "Wire",
    "Cancel",
    "Nothing",
    "Exit",
    "Netlist",
    "Swap",
    "Pin Label",
    "Pin Global",
    "Info Label",
    "Graphic",
    "Select Box",
    "Connectivity",
    "Continue Element",
    "Finish Element",
    "Continue Copy",
    "Finish Copy",
    "Finish",
    "Cancel Last",
    "Sim",
    "SPICE",
    "PCB",
    "SPICE Flat",
    "Rescale",
    "Reorder",
    "Color",
    "Margin Stop",
    "Text Delete Param",
];

// X modifier masks, shifted into the upper half of a key state.
const SHIFT: i32 = 1 << 16;
const CAPSLOCK: i32 = 2 << 16;
const CTRL: i32 = 4 << 16;
const ALT: i32 = 8 << 16;
const HOLD: i32 = 64 << 16;
const BUTTON1: i32 = 256 << 16;
const BUTTON2: i32 = 512 << 16;
const BUTTON3: i32 = 1024 << 16;
/// `XK_BackSpace`.
const XK_BACKSPACE: i32 = 0xff08;

/// The mouse bindings of `default_keybindings` for a 3-button mouse.
const THREE_BUTTON: &[(i32, &str)] = &[
    (BUTTON2, "Text Return"),
    (SHIFT | BUTTON1, "Text Return"),
    (BUTTON2, "Select"),
    (SHIFT | BUTTON1, "Select"),
    (HOLD | BUTTON2, "Select Box"),
    (SHIFT | HOLD | BUTTON1, "Select Box"),
    (BUTTON2, "Finish Element"),
    (SHIFT | BUTTON1, "Finish Element"),
    (BUTTON2, "Finish Copy"),
    (SHIFT | BUTTON1, "Finish Copy"),
    (BUTTON3, "Cancel Last"),
    (BUTTON3, "Cancel"),
];

/// The mouse bindings of `default_keybindings` for a 2-button mouse (`pressmode == 1`).
const TWO_BUTTON: &[(i32, &str)] = &[
    (BUTTON3, "Text Return"),
    (BUTTON3, "Select"),
    (HOLD | BUTTON3, "Select Box"),
    (BUTTON3, "Finish Element"),
    (BUTTON3, "Finish Copy"),
    (XK_BACKSPACE, "Cancel Last"),
    (XK_BACKSPACE, "Cancel"),
];
const BUTTON4: i32 = 2048 << 16;
const BUTTON5: i32 = 4096 << 16;

/// X keysym names used by XCircuit (`XStringToKeysym` / `XKeysymToString`).
const KEYSYMS: &[(&str, i32)] = &[
    ("space", 0x20),
    ("exclam", 0x21),
    ("quotedbl", 0x22),
    ("numbersign", 0x23),
    ("dollar", 0x24),
    ("percent", 0x25),
    ("ampersand", 0x26),
    ("apostrophe", 0x27),
    ("parenleft", 0x28),
    ("parenright", 0x29),
    ("asterisk", 0x2a),
    ("plus", 0x2b),
    ("comma", 0x2c),
    ("minus", 0x2d),
    ("period", 0x2e),
    ("slash", 0x2f),
    ("colon", 0x3a),
    ("semicolon", 0x3b),
    ("less", 0x3c),
    ("equal", 0x3d),
    ("greater", 0x3e),
    ("question", 0x3f),
    ("at", 0x40),
    ("bracketleft", 0x5b),
    ("backslash", 0x5c),
    ("bracketright", 0x5d),
    ("asciicircum", 0x5e),
    ("underscore", 0x5f),
    ("grave", 0x60),
    ("braceleft", 0x7b),
    ("bar", 0x7c),
    ("braceright", 0x7d),
    ("asciitilde", 0x7e),
    ("ISO_Left_Tab", 0xfe20),
    ("BackSpace", 0xff08),
    ("Tab", 0xff09),
    ("Return", 0xff0d),
    ("Escape", 0xff1b),
    ("Home", 0xff50),
    ("Left", 0xff51),
    ("Up", 0xff52),
    ("Right", 0xff53),
    ("Down", 0xff54),
    ("Prior", 0xff55),
    ("Next", 0xff56),
    ("End", 0xff57),
    ("Begin", 0xff58),
    ("Insert", 0xff63),
    ("Undo", 0xff65),
    ("Redo", 0xff66),
    ("Num_Lock", 0xff7f),
    ("KP_Enter", 0xff8d),
    ("KP_Home", 0xff95),
    ("KP_Left", 0xff96),
    ("KP_Up", 0xff97),
    ("KP_Right", 0xff98),
    ("KP_Down", 0xff99),
    ("KP_Prior", 0xff9a),
    ("KP_Next", 0xff9b),
    ("KP_End", 0xff9c),
    ("KP_Begin", 0xff9d),
    ("KP_Add", 0xffab),
    ("KP_Subtract", 0xffad),
    ("Delete", 0xffff),
];

fn keysym_from_name(s: &str) -> Option<i32> {
    if let Some(&(_, v)) = KEYSYMS.iter().find(|(n, _)| *n == s) {
        return Some(v);
    }
    if let Some(d) = s.strip_prefix("KP_") {
        if let Ok(n) = d.parse::<i32>() {
            if (0..=9).contains(&n) {
                return Some(0xffb0 + n);
            }
        }
    }
    if let Some(d) = s.strip_prefix('F') {
        if let Ok(n) = d.parse::<i32>() {
            if (1..=35).contains(&n) {
                return Some(0xffbd + n);
            }
        }
    }
    let b = s.as_bytes();
    if b.len() == 1 && b[0].is_ascii_graphic() {
        return Some(b[0] as i32);
    }
    None
}

fn keysym_name(ks: i32) -> Option<String> {
    if let Some(&(n, _)) = KEYSYMS.iter().find(|(_, v)| *v == ks) {
        return Some(n.to_string());
    }
    if (0xffb0..=0xffb9).contains(&ks) {
        return Some(format!("KP_{}", ks - 0xffb0));
    }
    if (0xffbe..=0xffe0).contains(&ks) {
        return Some(format!("F{}", ks - 0xffbd));
    }
    if (0x21..0x7f).contains(&ks) {
        return Some((ks as u8 as char).to_string());
    }
    None
}

/// `string_to_func`: the function number of a name; with `value`, a name followed by a
/// number ("Page 3") also matches and sets the value.
pub fn string_to_func(s: &str, value: Option<&mut i16>) -> i32 {
    if let Some(i) = FUNCTION_NAMES.iter().position(|n| *n == s) {
        return i as i32;
    }
    if let Some(v) = value {
        for (i, n) in FUNCTION_NAMES.iter().enumerate() {
            if let Some(rest) = s.strip_prefix(n) {
                if let Ok(x) = rest.trim().parse::<i16>() {
                    *v = x;
                }
                return i as i32;
            }
        }
    }
    -1
}

/// `func_to_string`
pub fn func_to_string(f: i32) -> Option<&'static str> {
    usize::try_from(f)
        .ok()
        .and_then(|i| FUNCTION_NAMES.get(i))
        .copied()
}

/// `string_to_key`: key state from a name like "r", "Control_x", "^c", "F12",
/// "Button1". Returns -1 for an empty name, 0 if not a key.
pub fn string_to_key(keystring: &str) -> i32 {
    let mut ks = 0i32;
    let mut k = keystring;
    loop {
        if k.is_empty() {
            return -1;
        }
        if let Some(r) = k.strip_prefix("XK_") {
            k = r;
        } else if let Some(r) = k.strip_prefix("Shift_") {
            ks |= SHIFT;
            k = r;
        } else if let Some(r) = k.strip_prefix("Capslock_") {
            ks |= CAPSLOCK;
            k = r;
        } else if let Some(r) = k.strip_prefix("Control_") {
            ks |= CTRL;
            k = r;
        } else if let Some(r) = k.strip_prefix("Alt_") {
            ks |= ALT;
            k = r;
        } else if let Some(r) = k.strip_prefix("Meta_") {
            ks |= ALT;
            k = r;
        } else if let Some(r) = k.strip_prefix("Hold_") {
            ks |= HOLD;
            k = r;
        } else if let Some(r) = k.strip_prefix('^') {
            let c = r.bytes().next().unwrap_or(0).to_ascii_lowercase();
            ks |= CTRL | c as i32;
            break;
        } else if k.len() == 1 {
            let c = k.as_bytes()[0];
            if c < 32 {
                ks |= CTRL | (b'A' as i32 + c as i32 - 1);
            } else {
                ks |= c as i32;
            }
            break;
        } else {
            if let Some(r) = k.strip_prefix("Button") {
                // the modifiers before the button stay (C dropped them: "Shift_Button1"
                // was plain Button1, so mouse bindings with modifiers, as the defaults
                // have, could not be made or removed with bindkey)
                ks |= match r.bytes().next() {
                    Some(b'1') => BUTTON1,
                    Some(b'2') => BUTTON2,
                    Some(b'3') => BUTTON3,
                    Some(b'4') => BUTTON4,
                    Some(b'5') => BUTTON5,
                    _ => 0,
                };
            } else {
                ks |= keysym_from_name(k).unwrap_or(0);
            }
            break;
        }
    }
    ks
}

/// `key_to_string`
pub fn key_to_string(keywstate: i32) -> String {
    let ks = keywstate & 0xffff;
    let kmod = keywstate >> 16;
    let mut s = String::new();
    if kmod & 8 != 0 {
        s.push_str("Alt_");
    }
    if kmod & 64 != 0 {
        s.push_str("Hold_");
    }
    if kmod & 4 != 0 {
        s.push_str("Control_");
    }
    if kmod & 2 != 0 {
        s.push_str("Capslock_");
    }
    if kmod & 1 != 0 {
        s.push_str("Shift_");
    }
    match if ks != 0 { keysym_name(ks) } else { None } {
        Some(n) => s.push_str(&n),
        None => {
            if kmod & 256 != 0 {
                s.push_str("Button1");
            } else if kmod & 512 != 0 {
                s.push_str("Button2");
            } else if kmod & 1024 != 0 {
                s.push_str("Button3");
            } else if kmod & 2048 != 0 {
                s.push_str("Button4");
            } else if kmod & 4096 != 0 {
                s.push_str("Button5");
            } else {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                let h = |v: i32| HEX[(v & 0xf) as usize] as char;
                s = format!(
                    "0x{}{}{}{}{}",
                    h(kmod),
                    h(keywstate >> 12),
                    h(keywstate >> 8),
                    h(keywstate >> 4),
                    h(keywstate)
                );
            }
        }
    }
    s
}

/// One key binding (`keybinding`); `window` None = all windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub window: Option<String>,
    pub keywstate: i32,
    pub function: i32,
    pub value: i16,
}

/// The binding list; index 0 is the list head (the most recent binding).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyBindings {
    pub list: Vec<Binding>,
    /// The 2-button mouse set was installed last ([`KeyBindings::set_mouse_buttons`]):
    /// part of what counts as the defaults ([`KeyBindings::defaults_for`]).
    pub two_button: bool,
}

/// A binding for all windows as (key state, function, value), for comparing lists.
pub type BindingKey = (i32, i32, i16);

/// The bindings for all windows of `k` that are not in `base` (`added`) and those of
/// `base` that are not in `k` (`removed`), counting repeated bindings (most recent
/// first, as in the lists).
pub fn binding_diff(base: &KeyBindings, k: &KeyBindings) -> (Vec<BindingKey>, Vec<BindingKey>) {
    let keyed = |l: &KeyBindings| -> Vec<BindingKey> {
        l.list
            .iter()
            .filter(|b| b.window.is_none())
            .map(|b| (b.keywstate, b.function, b.value))
            .collect()
    };
    let mut rest = keyed(base);
    let mut added = Vec::new();
    for b in keyed(k) {
        match rest.iter().position(|x| *x == b) {
            Some(p) => {
                rest.remove(p);
            }
            None => added.push(b),
        }
    }
    (added, rest)
}

impl KeyBindings {
    /// `isbound`
    pub fn is_bound(
        &self,
        window: Option<&str>,
        keywstate: i32,
        function: i32,
        value: i16,
    ) -> bool {
        self.list.iter().any(|b| {
            b.keywstate == keywstate
                && b.function == function
                && (window.is_none() || b.window.as_deref() == window || b.window.is_none())
                && (value == -1 || value == b.value || b.value == -1)
        })
    }

    /// `add_vbinding`: returns 1 if already bound, 0 if added.
    pub fn add(&mut self, window: Option<&str>, keywstate: i32, function: i32, value: i16) -> i32 {
        if self.is_bound(window, keywstate, function, value) {
            return 1;
        }
        self.list.insert(
            0,
            Binding {
                window: window.map(str::to_string),
                keywstate,
                function,
                value,
            },
        );
        0
    }

    /// `remove_binding`: 0 if removed, -1 if not found.
    pub fn remove(&mut self, window: Option<&str>, keywstate: i32, function: i32) -> i32 {
        let pos = self.list.iter().position(|b| {
            (window.is_none() || window == b.window.as_deref())
                && b.function == function
                && b.keywstate == keywstate
        });
        match pos {
            Some(p) => {
                self.list.remove(p);
                0
            }
            None => -1,
        }
    }

    /// `function_binding_to_string`: all keys bound to `function`.
    pub fn function_keys(&self, window: Option<&str>, function: i32) -> String {
        let v: Vec<String> = self
            .list
            .iter()
            .filter(|b| {
                b.function == function && (b.window.is_none() || b.window.as_deref() == window)
            })
            .map(|b| key_to_string(b.keywstate))
            .collect();
        if v.is_empty() {
            "<unbound>".into()
        } else {
            v.join(", ")
        }
    }

    /// `key_binding_to_string`: all functions bound to a key. Bindings to an unknown
    /// function (number -1) are skipped.
    pub fn key_functions(&self, window: Option<&str>, keywstate: i32) -> String {
        let v: Vec<&str> = self
            .list
            .iter()
            .filter(|b| {
                b.keywstate == keywstate && (b.window.is_none() || b.window.as_deref() == window)
            })
            .filter_map(|b| func_to_string(b.function))
            .collect();
        if v.is_empty() {
            "<unbound>".into()
        } else {
            v.join(", ")
        }
    }

    /// The first function bound to a key (`boundfunction`, ignoring the event mode).
    pub fn bound_function(&self, keywstate: i32) -> Option<(i32, i16)> {
        self.list
            .iter()
            .rev()
            .find(|b| b.keywstate == keywstate && b.function >= 0)
            .map(|b| (b.function, b.value))
    }

    /// Switch the mouse-button bindings of `default_keybindings` between the 3-button set
    /// (the default) and the 2-button set (`xcircuit -2`, for a mouse or trackpad without a
    /// middle button: the right button selects, box-selects when held and finishes
    /// elements and copies; BackSpace cancels).
    // Ported from xcircuit src/keybindings.c (default_keybindings, `pressmode`)
    pub fn set_mouse_buttons(&mut self, two_button: bool) {
        self.two_button = two_button;
        let (old, new) = if two_button {
            (THREE_BUTTON, TWO_BUTTON)
        } else {
            (TWO_BUTTON, THREE_BUTTON)
        };
        for &(ks, func) in old {
            let _ = self.remove(None, ks, string_to_func(func, None));
        }
        for &(ks, func) in new {
            let _ = self.add(None, ks, string_to_func(func, None), -1);
        }
    }

    /// The defaults with the mouse-button set last chosen: what a list is compared
    /// with to find the user's changes.
    pub fn defaults_for(two_button: bool) -> KeyBindings {
        let mut k = KeyBindings::defaults();
        if two_button {
            k.set_mouse_buttons(true);
        }
        k
    }

    /// A fingerprint of the list: changes whenever a binding is added, removed or
    /// replaced (menus rebuild their shortcut texts then).
    pub fn signature(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(self.list.len() as u64);
        for b in &self.list {
            mix(b.keywstate as u32 as u64);
            mix(b.function as u32 as u64);
            mix(b.value as u16 as u64);
            mix(b.window.as_ref().map_or(0, |w| w.len() as u64 + 1));
        }
        h
    }

    /// Whether the 2-button mouse bindings are installed.
    pub fn two_button_mouse(&self) -> bool {
        let sel = string_to_func("Select", None);
        self.list
            .iter()
            .any(|b| b.window.is_none() && b.keywstate == BUTTON3 && b.function == sel)
    }

    /// `default_keybindings` (3-button mouse).
    pub fn defaults() -> KeyBindings {
        let mut k = KeyBindings::default();
        let f = |n: &str| string_to_func(n, None);
        let key = |n: &str| keysym_from_name(n).unwrap_or(0);
        let mut v = |ks: i32, func: &str, val: i16| {
            k.add(None, ks, f(func), val);
        };
        for (i, d) in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
            .iter()
            .enumerate()
        {
            v(key(d), "Page", i as i16 + 1);
        }
        for i in 0..9 {
            v(SHIFT | (0xffb1 + i), "Anchor", i as i16);
        }
        for (i, n) in [
            "KP_End", "KP_Down", "KP_Next", "KP_Left", "KP_Begin", "KP_Right", "KP_Home", "KP_Up",
            "KP_Prior",
        ]
        .iter()
        .enumerate()
        {
            v(key(n), "Anchor", i as i16);
        }
        let plain: &[(i32, &str)] = &[
            (key("Delete"), "Text Delete"),
            (ALT | key("Delete"), "Text Delete Param"),
            (key("Return"), "Text Return"),
            (BUTTON1, "Text Return"),
            (key("BackSpace"), "Text Delete"),
            (key("Left"), "Text Left"),
            (key("Right"), "Text Right"),
            (key("Up"), "Text Up"),
            (key("Down"), "Text Down"),
            (ALT | b'x' as i32, "Text Split"),
            (key("Home"), "Text Home"),
            (key("End"), "Text End"),
            (key("Tab"), "Tab Forward"),
            (SHIFT | key("Tab"), "Tab Backward"),
            (SHIFT | key("ISO_Left_Tab"), "Tab Backward"),
            (ALT | key("Tab"), "Tab Stop"),
            (key("KP_Add"), "Superscript"),
            (key("KP_Subtract"), "Subscript"),
            (key("KP_Enter"), "Normalscript"),
        ];
        for &(ks, func) in plain {
            v(ks, func, -1);
        }
        v(ALT | b'f' as i32, "Nextfont", 1000);
        let rest: &[(i32, &str, i16)] = &[
            (ALT | b'b' as i32, "Boldfont", -1),
            (ALT | b'i' as i32, "Italicfont", -1),
            (ALT | b'n' as i32, "Normalfont", -1),
            (ALT | b'u' as i32, "Underline", -1),
            (ALT | b'o' as i32, "Overline", -1),
            (ALT | b'e' as i32, "ISO Encoding", -1),
            (ALT | key("Return"), "Linebreak", -1),
            (ALT | b'h' as i32, "Halfspace", -1),
            (ALT | b'q' as i32, "Quarterspace", -1),
            (key("backslash"), "Special", -1),
            (ALT | b'c' as i32, "Special", -1),
            (b'p' as i32, "Parameterize Point", -1),
            (b'd' as i32, "Delete Point", -1),
            (key("Delete"), "Delete Point", -1),
            (b'i' as i32, "Insert Point", -1),
            (key("Insert"), "Insert Point", -1),
            (b'e' as i32, "Next Point", -1),
            (BUTTON1, "Next Point", -1),
            (b'A' as i32, "Attach", -1),
            (b'V' as i32, "Virtual Copy", -1),
            (b'l' as i32, "Next Library", -1),
            (b'L' as i32, "Library Directory", -1),
            (b'c' as i32, "Library Copy", -1),
            (b'E' as i32, "Library Edit", -1),
            (b'e' as i32, "Library Edit", -1),
            (b'D' as i32, "Library Delete", -1),
            (b'C' as i32, "Library Duplicate", -1),
            (b'H' as i32, "Library Hide", -1),
            (b'V' as i32, "Library Virtual Copy", -1),
            (b'M' as i32, "Library Move", -1),
            (b'm' as i32, "Library Move", -1),
            (b'P' as i32, "Page Directory", -1),
            (key("less"), "Library Pop", -1),
            (HOLD | BUTTON1, "Library Pop", -1),
            (b'h' as i32, "Help", -1),
            (key("question"), "Help", -1),
            (key("space"), "Redraw", -1),
            (key("Redo"), "Redraw", -1),
            (key("Undo"), "Redraw", -1),
            (key("Home"), "View", -1),
            (b'v' as i32, "View", -1),
            (b'Z' as i32, "Zoom In", -1),
            (b'z' as i32, "Zoom Out", -1),
            (b'p' as i32, "Pan", 0),
            (key("plus"), "Double Snap", -1),
            (key("minus"), "Halve Snap", -1),
            (key("Left"), "Pan", 1),
            (key("Right"), "Pan", 2),
            (key("Up"), "Pan", 3),
            (key("Down"), "Pan", 4),
            (b'W' as i32, "Write", -1),
            (b'O' as i32, "Rotate", -5),
            (b'o' as i32, "Rotate", 5),
            (b'R' as i32, "Rotate", -15),
            (b'r' as i32, "Rotate", 15),
            (b'f' as i32, "Flip X", -1),
            (b'F' as i32, "Flip Y", -1),
            (b'S' as i32, "Snap", -1),
            (key("less"), "Pop", -1),
            (key("greater"), "Push", -1),
            (key("Delete"), "Delete", -1),
            (b'd' as i32, "Delete", -1),
            (0xffbd + 19, "Select", -1),
            (b'b' as i32, "Box", -1),
            (b'a' as i32, "Arc", -1),
            (b't' as i32, "Text", -1),
            (b'X' as i32, "Exchange", -1),
            (b'c' as i32, "Copy", -1),
            (b'j' as i32, "Join", -1),
            (b'J' as i32, "Unjoin", -1),
            (b's' as i32, "Spline", -1),
            (b'e' as i32, "Edit", -1),
            (b'u' as i32, "Undo", -1),
            (b'U' as i32, "Redo", -1),
            (b'M' as i32, "Select Save", -1),
            (b'm' as i32, "Select Save", -1),
            (b'x' as i32, "Unselect", -1),
            (key("bar"), "Dashed", -1),
            (key("colon"), "Dotted", -1),
            (key("underscore"), "Solid", -1),
            (key("percent"), "Prompt", -1),
            (key("period"), "Dot", -1),
            (b'w' as i32, "Wire", -1),
            (CTRL | ALT | b'q' as i32, "Exit", -1),
            (HOLD | BUTTON1, "Move", -1),
            // Rxcircuit addition (D8): XCircuit has no key for Move; Alt+m is free
            (ALT | b'm' as i32, "Move", -1),
            (BUTTON1, "Continue Element", -1),
            (BUTTON1, "Continue Copy", -1),
            (BUTTON1, "Finish", -1),
            (key("Escape"), "Cancel", -1),
            (ALT | b'r' as i32, "Rescale", -1),
            (ALT | b's' as i32, "Snap To", -1),
            (ALT | b'q' as i32, "Netlist", -1),
            (key("slash"), "Swap", -1),
            (b'T' as i32, "Pin Label", -1),
            (b'G' as i32, "Pin Global", -1),
            (b'I' as i32, "Info Label", -1),
            (ALT | b'w' as i32, "Connectivity", -1),
            (key("Num_Lock"), "Nothing", -1),
            (BUTTON2, "Text Return", -1),
            (SHIFT | BUTTON1, "Text Return", -1),
            (BUTTON2, "Select", -1),
            (SHIFT | BUTTON1, "Select", -1),
            (HOLD | BUTTON2, "Select Box", -1),
            (SHIFT | HOLD | BUTTON1, "Select Box", -1),
            (BUTTON2, "Finish Element", -1),
            (SHIFT | BUTTON1, "Finish Element", -1),
            (BUTTON2, "Finish Copy", -1),
            (SHIFT | BUTTON1, "Finish Copy", -1),
            (BUTTON3, "Cancel Last", -1),
            (BUTTON3, "Cancel", -1),
        ];
        for &(ks, func, val) in rest {
            v(ks, func, val);
        }
        k
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_m_moves() {
        // Rxcircuit addition (D8): XCircuit has no key for Move
        let k = KeyBindings::defaults();
        assert_eq!(
            k.bound_function(ALT | b'm' as i32).map(|(f, _)| f),
            Some(string_to_func("Move", None))
        );
    }

    #[test]
    fn two_button_mouse_bindings() {
        let mut k = KeyBindings::defaults();
        let has = |k: &KeyBindings, ks: i32, f: &str| {
            k.list
                .iter()
                .any(|b| b.keywstate == ks && b.function == string_to_func(f, None))
        };
        assert!(!k.two_button_mouse());
        assert!(has(&k, BUTTON2, "Select") && has(&k, BUTTON3, "Cancel"));
        k.set_mouse_buttons(true);
        assert!(k.two_button_mouse());
        assert!(has(&k, BUTTON3, "Select") && has(&k, HOLD | BUTTON3, "Select Box"));
        assert!(has(&k, BUTTON3, "Finish Element") && has(&k, XK_BACKSPACE, "Cancel"));
        assert!(!has(&k, BUTTON2, "Select") && !has(&k, BUTTON3, "Cancel"));
        k.set_mouse_buttons(false);
        assert!(!k.two_button_mouse());
        assert!(has(&k, BUTTON2, "Select") && has(&k, BUTTON3, "Cancel"));
        assert!(!has(&k, BUTTON3, "Select"));
    }

    #[test]
    fn names_and_keys() {
        assert_eq!(FUNCTION_NAMES.len(), 112);
        assert_eq!(string_to_func("Rotate", None), 57);
        let mut v = 0;
        assert_eq!(string_to_func("Page 3", Some(&mut v)), 0);
        assert_eq!(v, 3);
        assert_eq!(string_to_key("r"), b'r' as i32);
        assert_eq!(key_to_string(string_to_key("Control_x")), "Control_x");
        assert_eq!(key_to_string(string_to_key("F12")), "F12");
        assert_eq!(key_to_string(string_to_key("Button1")), "Button1");
        assert_eq!(key_to_string(string_to_key("KP_End")), "KP_End");
        assert_eq!(string_to_key(""), -1);
    }

    #[test]
    fn defaults_match_c() {
        let k = KeyBindings::defaults();
        assert_eq!(k.key_functions(None, b'r' as i32), "Rotate");
        assert_eq!(
            k.function_keys(None, string_to_func("Rotate", None)),
            "r, R, o, O"
        );
        assert_eq!(k.function_keys(None, string_to_func("Undo", None)), "u");
    }

    #[test]
    fn modifiers_stay_with_buttons() {
        assert_eq!(string_to_key("Shift_Button1"), SHIFT | BUTTON1);
        assert_eq!(string_to_key("Hold_Shift_Button1"), SHIFT | HOLD | BUTTON1);
        assert_eq!(string_to_key("Button3"), BUTTON3);
        // every default binding's key name reads back as the same key
        for b in KeyBindings::defaults().list {
            let n = key_to_string(b.keywstate);
            assert_eq!(string_to_key(&n), b.keywstate, "{n}");
        }
    }

    #[test]
    fn diff_and_signature() {
        let d = KeyBindings::defaults();
        let mut k = d.clone();
        assert_eq!(binding_diff(&d, &k), (vec![], vec![]));
        let s0 = k.signature();
        let f12 = string_to_key("F12");
        let zin = string_to_func("Zoom In", None);
        let undo = string_to_func("Undo", None);
        k.add(None, f12, zin, -1);
        assert_eq!(k.remove(None, b'u' as i32, undo), 0);
        assert_ne!(k.signature(), s0);
        assert_eq!(
            binding_diff(&d, &k),
            (vec![(f12, zin, -1)], vec![(b'u' as i32, undo, -1)])
        );
        let mut two = KeyBindings::defaults();
        two.set_mouse_buttons(true);
        assert_eq!(
            binding_diff(&KeyBindings::defaults_for(true), &two),
            (vec![], vec![])
        );
    }

    #[test]
    fn add_remove() {
        let mut k = KeyBindings::defaults();
        let f12 = string_to_key("F12");
        assert_eq!(k.add(None, f12, string_to_func("Zoom In", None), -1), 0);
        assert_eq!(k.key_functions(None, f12), "Zoom In");
        assert_eq!(k.add(None, f12, string_to_func("Zoom In", None), -1), 1);
        assert_eq!(k.remove(None, f12, string_to_func("Zoom In", None)), 0);
        assert_eq!(k.key_functions(None, f12), "<unbound>");
    }
}
