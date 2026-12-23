// SPDX-License-Identifier: MIT
//! The macOS menu bar: the same menus as the in-window egui menu bar ([`crate::menus`]),
//! shown at the top of the screen as native applications do.
//!
//! The plan of the native menu (labels, check items, which keys become native
//! accelerators) is pure and built here on every platform, so it is tested without a
//! running `NSApplication`; only [`macos`] calls `muda`. A native item runs its menu
//! entry exactly as a click on the egui entry does (`App::run_entry`), so it goes
//! through the engine and the Tcl interpreter and is undoable.
//!
//! Accelerator policy: only XCircuit's Ctrl combos become native accelerators, with
//! Ctrl shown and typed as Cmd (the window already treats Cmd as Ctrl). Plain keys,
//! Shift-only keys, function keys without Ctrl and Alt-only combos (Option+key types
//! characters on macOS) stay with the window's key handling and are shown in the label.
//! Cmd+A/C/V/X/Z stay with the text fields of the dialogs and the console, Cmd+H and
//! Cmd+Alt+H with Hide and Hide Others, Cmd+Q with the application menu's Quit; Ctrl
//! with Delete, Return, space or a cursor key edits text and stays with the window too.
//! A combo the engine's key bindings (`bindkey`) give to another function also stays
//! with the window, since the engine sees keys before the menus there.

use crate::menus::{Combo, MenuEntry, Node};
use rxc_engine::keys::{func_to_string, string_to_key, Binding};

/// Cmd keys left to text editing and the application menu.
const RESERVED_CMD: [&str; 7] = ["a", "c", "v", "x", "z", "h", "q"];
/// Cmd+Alt keys left to the application menu (Hide Others).
const RESERVED_CMD_ALT: [&str; 1] = ["h"];

/// A native accelerator: Cmd with these modifiers and key (a lower-case letter, a digit
/// or punctuation character, or a function key "F1".."F35").
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NativeAccel {
    /// With Cmd (XCircuit's Ctrl); without it, a single-key binding shown in the menu
    /// (switched off while typing, see `NativeMenu::set_plain_keys`).
    pub cmd: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// A leaf of the native menu.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanItem {
    /// The menu entry it runs.
    pub path: String,
    /// The label, with the keys not given as a native accelerator.
    pub label: String,
    /// A check item (the entry has an on/off state).
    pub check: bool,
    pub accel: Option<NativeAccel>,
}

/// A node of the native menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Item(PlanItem),
    Sub { label: String, children: Vec<Plan> },
}

/// Whether a menu accelerator may be a native (Cmd) accelerator at all.
pub fn eligible(c: &Combo) -> bool {
    if !c.ctrl {
        return false;
    }
    let k = c.key.as_str();
    let single = k.chars().count() == 1 && !k.starts_with(' ');
    let fkey = k
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=35).contains(&n));
    if !(single || fkey) {
        return false;
    }
    let reserved: &[&str] = if c.alt {
        &RESERVED_CMD_ALT
    } else {
        &RESERVED_CMD
    };
    !reserved.contains(&k)
}

/// The engine key state the window sends for a combo (`key_state` in the engine: Shift
/// counts only for keys outside the 8-bit range).
fn engine_state(c: &Combo) -> i32 {
    let mut name = String::new();
    if c.alt {
        name.push_str("Alt_");
    }
    if c.ctrl {
        name.push_str("Control_");
    }
    name.push_str(&c.key);
    let ks = string_to_key(&name);
    if c.shift && ks > 0 && ks & 0xffff > 255 {
        string_to_key(&format!("Shift_{name}"))
    } else {
        ks
    }
}

/// Whether the engine's bindings let a combo go to the menu entry whose key-binding
/// function is `function`: the key is not bound, or bound only to that function.
pub fn engine_allows(c: &Combo, function: Option<&str>, bindings: &[Binding]) -> bool {
    let ks = engine_state(c);
    if ks <= 0 {
        return false;
    }
    bindings
        .iter()
        .filter(|b| b.keywstate == ks && b.function >= 0)
        .all(|b| function.is_some() && func_to_string(b.function) == function)
}

/// A menu label for `muda` (`&` marks a mnemonic there).
fn escape(s: &str) -> String {
    s.replace('&', "&&")
}

/// The native menu for the menu tree. `shortcuts` is the shortcut text per entry (as the
/// egui menu shows it), `is_check` tells check entries, and `function` gives the
/// key-binding function of an entry (`menus::engine_function`).
pub fn plan(
    tree: &[Node],
    entries: &[MenuEntry],
    shortcuts: &[String],
    bindings: &[Binding],
    is_check: &dyn Fn(&str) -> bool,
    function: &dyn Fn(&str) -> Option<&'static str>,
) -> Vec<Plan> {
    let mut used: Vec<NativeAccel> = Vec::new();
    tree.iter()
        .map(|n| {
            plan_node(
                n, entries, shortcuts, bindings, is_check, function, &mut used,
            )
        })
        .collect()
}

fn plan_node(
    n: &Node,
    entries: &[MenuEntry],
    shortcuts: &[String],
    bindings: &[Binding],
    is_check: &dyn Fn(&str) -> bool,
    function: &dyn Fn(&str) -> Option<&'static str>,
    used: &mut Vec<NativeAccel>,
) -> Plan {
    let Some(i) = n.entry else {
        return Plan::Sub {
            label: escape(&n.label),
            children: n
                .children
                .iter()
                .map(|c| plan_node(c, entries, shortcuts, bindings, is_check, function, used))
                .collect(),
        };
    };
    let Some(e) = entries.get(i) else {
        return Plan::Sub {
            label: escape(&n.label),
            children: Vec::new(),
        };
    };
    // XCircuit's own default key bindings first (`keybindings.c`: "v" is Full View,
    // "Z" Zoom In, "p" Pan, ...), then the catalog's menu keys (the Tk menus' Ctrl
    // shortcuts) for entries without a key binding. The first key the menu can show
    // and no earlier item uses becomes the shortcut.
    let mut bound: Vec<String> = shortcuts
        .get(i)
        .map(|s| {
            s.split(", ")
                .filter(|k| !k.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    // the letter keys XCircuit documents ("v") before named ones bound to the same
    // function (Home, arrows, function keys)
    bound.sort_by_key(|k| {
        let key = k.rsplit('+').next().unwrap_or(k);
        key.chars().count() != 1
    });
    let mut accel = None;
    for k in bound.iter().chain(e.keys.iter()) {
        let Some(c) = Combo::parse(k) else {
            continue;
        };
        let a = if c.ctrl {
            if !eligible(&c) || !engine_allows(&c, function(&e.path), bindings) {
                continue;
            }
            NativeAccel {
                cmd: true,
                alt: c.alt,
                shift: c.shift,
                key: c.key.clone(),
            }
        } else if c.alt {
            // Option+key: shown and active like the single keys (off while typing, so
            // Option still types its character into text)
            let Some((base, need_shift)) = base_key(&c.key) else {
                continue;
            };
            NativeAccel {
                cmd: false,
                alt: true,
                shift: c.shift || need_shift,
                key: base,
            }
        } else {
            let Some((base, need_shift)) = base_key(&c.key) else {
                continue;
            };
            NativeAccel {
                cmd: false,
                alt: false,
                shift: c.shift || need_shift,
                key: base,
            }
        };
        if used.contains(&a) {
            continue;
        }
        used.push(a.clone());
        accel = Some(a);
        break;
    }
    // one format: shortcuts only in the menu's shortcut column, never in the label
    let label = n.label.clone();
    Plan::Item(PlanItem {
        path: e.path.clone(),
        label: escape(&label),
        check: is_check(&e.path),
        accel,
    })
}

/// A shortcut as macOS menus write it: modifier symbols (Ctrl is typed as Cmd here, as
/// the window treats Cmd as Ctrl), and key symbols instead of X keysym names
/// ("Ctrl+q" -> "⌘Q", "Ctrl+Z" -> "⇧⌘Z", "percent" -> "%", "Return" -> "↩").
pub fn mac_key_label(k: &str) -> String {
    let mut rest = k;
    let (mut cmd, mut shift, mut alt, mut hold) = (false, false, false, false);
    loop {
        if let Some(r) = rest.strip_prefix("Ctrl+") {
            cmd = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Shift+") {
            shift = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Alt+") {
            alt = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Hold+") {
            hold = true;
            rest = r;
        } else {
            break;
        }
    }
    let sym = match rest {
        "percent" => "%",
        "ampersand" => "&",
        "asterisk" => "*",
        "plus" => "+",
        "minus" => "-",
        "equal" => "=",
        "slash" => "/",
        "backslash" => "\\",
        "period" => ".",
        "comma" => ",",
        "less" => "<",
        "greater" => ">",
        "question" => "?",
        "exclam" => "!",
        "at" => "@",
        "numbersign" => "#",
        "dollar" => "$",
        "asciicircum" => "^",
        "parenleft" => "(",
        "parenright" => ")",
        "bracketleft" => "[",
        "bracketright" => "]",
        "braceleft" => "{",
        "braceright" => "}",
        "bar" => "|",
        "asciitilde" => "~",
        "grave" => "`",
        "apostrophe" => "'",
        "quotedbl" => "\"",
        "colon" => ":",
        "semicolon" => ";",
        "space" => "Space",
        "Return" | "KP_Enter" => "↩",
        "BackSpace" => "⌫",
        "Delete" => "⌦",
        "Escape" => "⎋",
        "Tab" => "⇥",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        "Home" => "↖",
        "End" => "↘",
        "Prior" | "Page_Up" => "⇞",
        "Next" | "Page_Down" => "⇟",
        other => other,
    };
    let mut key = sym.to_string();
    // with a modifier, a capital letter is Shift + the letter, written upper case as
    // macOS menus do; a lone capital stays a capital (XCircuit's "W" is Shift+w)
    if cmd || alt {
        let mut ch = key.chars();
        if let (Some(c), None) = (ch.next(), ch.next()) {
            if c.is_ascii_uppercase() {
                shift = true;
            }
            key = c.to_ascii_uppercase().to_string();
        }
    }
    let mut out = String::new();
    if hold {
        out.push_str("hold ");
    }
    if alt {
        out.push('⌥');
    }
    if shift {
        out.push('⇧');
    }
    if cmd {
        out.push('⌘');
    }
    out.push_str(&key);
    out
}

/// The physical key of an XCircuit key name (`backslash`, `percent`, `Return`, a letter,
/// ...) as a menu key that [`code_name`] knows, and whether Shift is needed to type it
/// (`%` is Shift+5 on the keyboard the menu shows).
pub fn base_key(k: &str) -> Option<(String, bool)> {
    let shifted = |c: &str| Some((c.to_string(), true));
    let plain = |c: &str| Some((c.to_string(), false));
    match k {
        "backslash" | "\\" => plain("\\"),
        "slash" | "/" => plain("/"),
        "period" | "." => plain("."),
        "comma" | "," => plain(","),
        "minus" | "-" => plain("-"),
        "equal" | "=" => plain("="),
        "semicolon" | ";" => plain(";"),
        "apostrophe" | "'" => plain("'"),
        "grave" | "`" => plain("`"),
        "bracketleft" | "[" => plain("["),
        "bracketright" | "]" => plain("]"),
        "exclam" | "!" => shifted("1"),
        "at" | "@" => shifted("2"),
        "numbersign" | "#" => shifted("3"),
        "dollar" | "$" => shifted("4"),
        "percent" | "%" => shifted("5"),
        "asciicircum" | "^" => shifted("6"),
        "ampersand" | "&" => shifted("7"),
        "asterisk" | "*" => shifted("8"),
        "parenleft" | "(" => shifted("9"),
        "parenright" | ")" => shifted("0"),
        "underscore" | "_" => shifted("-"),
        "plus" | "+" => shifted("="),
        "colon" | ":" => shifted(";"),
        "quotedbl" | "\"" => shifted("'"),
        "less" | "<" => shifted(","),
        "greater" | ">" => shifted("."),
        "question" | "?" => shifted("/"),
        "braceleft" | "{" => shifted("["),
        "braceright" | "}" => shifted("]"),
        "bar" | "|" => shifted("\\"),
        "asciitilde" | "~" => shifted("`"),
        "space" => plain("Space"),
        "Return" | "KP_Enter" => plain("Enter"),
        "BackSpace" => plain("Backspace"),
        "Delete" => plain("Delete"),
        "Escape" => plain("Escape"),
        "Tab" => plain("Tab"),
        "Up" => plain("ArrowUp"),
        "Down" => plain("ArrowDown"),
        "Left" => plain("ArrowLeft"),
        "Right" => plain("ArrowRight"),
        "Home" => plain("Home"),
        "End" => plain("End"),
        "Prior" | "Page_Up" => plain("PageUp"),
        "Next" | "Page_Down" => plain("PageDown"),
        "Insert" => plain("Insert"),
        k => code_name(k).map(|_| (k.to_string(), false)),
    }
}

/// The keyboard code name (`muda::accelerator::Code`) of a menu key, if it has one.
pub fn code_name(k: &str) -> Option<String> {
    Some(match k {
        "=" => "Equal".to_string(),
        "-" => "Minus".to_string(),
        "." => "Period".to_string(),
        "," => "Comma".to_string(),
        "/" => "Slash".to_string(),
        ";" => "Semicolon".to_string(),
        "'" => "Quote".to_string(),
        "[" => "BracketLeft".to_string(),
        "]" => "BracketRight".to_string(),
        "\\" => "Backslash".to_string(),
        "`" => "Backquote".to_string(),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_lowercase()) => {
            format!("Key{}", k.to_ascii_uppercase())
        }
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()) => format!("Digit{k}"),
        k if k.starts_with('F') && k[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => {
            k.to_string()
        }
        "Space" | "Enter" | "Backspace" | "Delete" | "Escape" | "Tab" | "ArrowUp" | "ArrowDown"
        | "ArrowLeft" | "ArrowRight" | "Home" | "End" | "PageUp" | "PageDown" | "Insert" => {
            k.to_string()
        }
        _ => return None,
    })
}

/// All leaves of a plan, in menu order.
pub fn items(plan: &[Plan]) -> Vec<&PlanItem> {
    fn walk<'a>(p: &'a Plan, out: &mut Vec<&'a PlanItem>) {
        match p {
            Plan::Item(i) => out.push(i),
            Plan::Sub { children, .. } => {
                for c in children {
                    walk(c, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for p in plan {
        walk(p, &mut out);
    }
    out
}

/// The check items whose state differs from `state` (path, new state); `shown` is what
/// the native menu shows now, updated.
pub fn check_changes(
    shown: &mut [(String, bool)],
    state: &dyn Fn(&str) -> Option<bool>,
) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    for (k, (path, on)) in shown.iter_mut().enumerate() {
        if let Some(now) = state(path) {
            if now != *on {
                *on = now;
                out.push((k, now));
            }
        }
    }
    out
}

/// The `muda` menu bar (macOS).
#[cfg(target_os = "macos")]
pub mod macos {
    use super::{items, NativeAccel, Plan};
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{
        AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem,
        Submenu,
    };
    use std::collections::HashMap;
    use std::str::FromStr;
    use std::sync::mpsc;

    /// The menu entry path of the application menu's Quit (runs `quitcheck`).
    pub const QUIT_PATH: &str = "File > Quit";

    /// The native menu bar, kept alive by the window.
    pub struct NativeMenu {
        _menu: Menu,
        /// Menu item → menu entry path.
        pub ids: HashMap<MenuId, String>,
        /// Check items, and their entry paths with the state they show.
        pub checks: Vec<CheckMenuItem>,
        pub check_paths: Vec<(String, bool)>,
        events: mpsc::Receiver<MenuEvent>,
        /// Leaf items created, and how many have a native accelerator.
        pub count: usize,
        pub accels: usize,
        /// Items whose shortcut is a single key (no Cmd), and that shortcut.
        plain: Vec<(PlainItem, Accelerator)>,
        plain_on: bool,
        /// Items with a Cmd shortcut, and that shortcut (off while a key is captured).
        cmd: Vec<(PlainItem, Accelerator)>,
        cmd_on: bool,
    }

    /// A menu item with a single-key shortcut.
    pub enum PlainItem {
        Item(MenuItem),
        Check(CheckMenuItem),
    }

    /// The muda accelerator of a native accelerator (Ctrl → Cmd).
    pub fn accelerator(a: &NativeAccel) -> Option<Accelerator> {
        let mut mods = if a.cmd {
            Modifiers::META
        } else {
            Modifiers::empty()
        };
        if a.alt {
            mods |= Modifiers::ALT;
        }
        if a.shift {
            mods |= Modifiers::SHIFT;
        }
        let name = super::code_name(&a.key)?;
        let code = Code::from_str(&name).ok()?;
        Some(Accelerator::new(mods, code))
    }

    fn add(
        parent: &Submenu,
        p: &Plan,
        ids: &mut HashMap<MenuId, String>,
        checks: &mut Vec<(CheckMenuItem, bool, String)>,
        plain: &mut Vec<(PlainItem, Accelerator)>,
        cmd: &mut Vec<(PlainItem, Accelerator)>,
        state: &dyn Fn(&str) -> Option<bool>,
    ) -> Result<(), String> {
        match p {
            Plan::Item(i) => {
                let acc = i.accel.as_ref().and_then(accelerator);
                let single = i.accel.as_ref().is_some_and(|a| !a.cmd);
                if i.check {
                    let on = state(&i.path).unwrap_or(false);
                    let item = CheckMenuItem::new(&i.label, true, on, acc);
                    parent.append(&item).map_err(|e| e.to_string())?;
                    ids.insert(item.id().clone(), i.path.clone());
                    match (single, acc) {
                        (true, Some(a)) => plain.push((PlainItem::Check(item.clone()), a)),
                        (false, Some(a)) => cmd.push((PlainItem::Check(item.clone()), a)),
                        _ => {}
                    }
                    checks.push((item, on, i.path.clone()));
                } else {
                    let item = MenuItem::new(&i.label, true, acc);
                    parent.append(&item).map_err(|e| e.to_string())?;
                    ids.insert(item.id().clone(), i.path.clone());
                    match (single, acc) {
                        (true, Some(a)) => plain.push((PlainItem::Item(item), a)),
                        (false, Some(a)) => cmd.push((PlainItem::Item(item), a)),
                        _ => {}
                    }
                }
            }
            Plan::Sub { label, children } => {
                let sub = Submenu::new(label, true);
                for c in children {
                    add(&sub, c, ids, checks, plain, cmd, state)?;
                }
                parent.append(&sub).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    impl NativeMenu {
        /// Build the menu bar of a plan and install it as the application's main menu.
        /// Must run on the main thread once `NSApplication` exists (the eframe app
        /// creator, or a frame).
        pub fn install(
            plan: &[Plan],
            state: &dyn Fn(&str) -> Option<bool>,
            ctx: &eframe::egui::Context,
        ) -> Result<NativeMenu, String> {
            // muda panics off the main thread: refuse instead
            if std::thread::current().name() != Some("main") {
                return Err("the native menu must be built on the main thread".into());
            }
            let menu = Menu::new();
            let mut ids = HashMap::new();
            let mut checks = Vec::new();
            let mut plain = Vec::new();
            let mut cmd = Vec::new();
            let app = Submenu::new("Rxcircuit", true);
            let about = AboutMetadata {
                name: Some("Rxcircuit".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                license: Some(env!("CARGO_PKG_LICENSE").into()),
                comments: Some("XCircuit, reimplemented in Rust".into()),
                ..Default::default()
            };
            let quit = MenuItem::new(
                "Quit Rxcircuit",
                true,
                Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
            );
            ids.insert(quit.id().clone(), QUIT_PATH.to_string());
            let err = |e: muda::Error| e.to_string();
            app.append(&PredefinedMenuItem::about(
                Some("About Rxcircuit"),
                Some(about),
            ))
            .map_err(err)?;
            app.append(&PredefinedMenuItem::separator()).map_err(err)?;
            app.append(&PredefinedMenuItem::hide(Some("Hide Rxcircuit")))
                .map_err(err)?;
            app.append(&PredefinedMenuItem::hide_others(None))
                .map_err(err)?;
            app.append(&PredefinedMenuItem::show_all(None))
                .map_err(err)?;
            app.append(&PredefinedMenuItem::separator()).map_err(err)?;
            app.append(&quit).map_err(err)?;
            menu.append(&app).map_err(err)?;
            for p in plan {
                match p {
                    Plan::Sub { label, children } => {
                        let sub = Submenu::new(label, true);
                        for c in children {
                            add(&sub, c, &mut ids, &mut checks, &mut plain, &mut cmd, state)?;
                        }
                        menu.append(&sub).map_err(err)?;
                    }
                    Plan::Item(_) => {
                        // a top-level entry: macOS shows only submenus in the menu bar
                        let sub = Submenu::new("More", true);
                        add(&sub, p, &mut ids, &mut checks, &mut plain, &mut cmd, state)?;
                        menu.append(&sub).map_err(err)?;
                    }
                }
            }
            let leaves = items(plan);
            let accels = leaves.iter().filter(|i| i.accel.is_some()).count();
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
                let _ = tx.send(e);
                ctx.request_repaint();
            })));
            menu.init_for_nsapp();
            let check_paths = checks.iter().map(|(_, on, p)| (p.clone(), *on)).collect();
            Ok(NativeMenu {
                _menu: menu,
                ids,
                checks: checks.into_iter().map(|(c, _, _)| c).collect(),
                check_paths,
                events: rx,
                count: leaves.len(),
                accels,
                plain,
                plain_on: true,
                cmd,
                cmd_on: true,
            })
        }

        /// The menu entry paths of the items activated since the last call.
        pub fn activated(&self) -> Vec<String> {
            let mut out = Vec::new();
            while let Ok(e) = self.events.try_recv() {
                if let Some(p) = self.ids.get(&e.id) {
                    out.push(p.clone());
                }
            }
            out
        }

        /// Switch the single-key shortcuts on or off. They are off while the user types
        /// (a label being edited, a text field focused), so typed letters go to the text
        /// instead of running menu entries.
        pub fn set_plain_keys(&mut self, on: bool) {
            if on == self.plain_on {
                return;
            }
            self.plain_on = on;
            for (item, a) in &self.plain {
                let acc = on.then_some(*a);
                let _ = match item {
                    PlainItem::Item(i) => i.set_accelerator(acc),
                    PlainItem::Check(i) => i.set_accelerator(acc),
                };
            }
        }

        /// Switch the Cmd shortcuts on or off. They are off while the Key Bindings
        /// window captures a key, so the key pressed reaches that window only.
        pub fn set_cmd_keys(&mut self, on: bool) {
            if on == self.cmd_on {
                return;
            }
            self.cmd_on = on;
            for (item, a) in &self.cmd {
                let acc = on.then_some(*a);
                let _ = match item {
                    PlainItem::Item(i) => i.set_accelerator(acc),
                    PlainItem::Check(i) => i.set_accelerator(acc),
                };
            }
        }

        /// Show the current on/off state of the check items.
        pub fn sync_checks(&mut self, state: &dyn Fn(&str) -> Option<bool>) {
            // a click toggles the item itself: compare with what it shows
            for (item, (_, on)) in self.checks.iter().zip(self.check_paths.iter_mut()) {
                *on = item.is_checked();
            }
            for (k, now) in super::check_changes(&mut self.check_paths, state) {
                if let Some(item) = self.checks.get(k) {
                    item.set_checked(now);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn xcircuit_key_names_become_menu_keys() {
        use super::base_key;
        assert_eq!(base_key("backslash"), Some(("\\".into(), false)));
        assert_eq!(base_key("percent"), Some(("5".into(), true)));
        assert_eq!(base_key("question"), Some(("/".into(), true)));
        assert_eq!(base_key("Return"), Some(("Enter".into(), false)));
        assert_eq!(base_key("BackSpace"), Some(("Backspace".into(), false)));
        assert_eq!(base_key("w"), Some(("w".into(), false)));
        assert_eq!(base_key("F5"), Some(("F5".into(), false)));
        assert_eq!(base_key("Button1"), None);
        for (k, _) in ["backslash", "percent", "Return", "Up", "space", "bar"]
            .iter()
            .filter_map(|k| base_key(k))
        {
            assert!(super::code_name(&k).is_some(), "{k}");
        }
    }

    #[test]
    fn mac_key_labels() {
        assert_eq!(super::mac_key_label("Ctrl+q"), "⌘Q");
        assert_eq!(super::mac_key_label("Ctrl+Z"), "⇧⌘Z");
        assert_eq!(super::mac_key_label("Ctrl+Alt+l"), "⌥⌘L");
        assert_eq!(super::mac_key_label("percent"), "%");
        assert_eq!(super::mac_key_label("W"), "W");
        assert_eq!(super::mac_key_label("w"), "w");
        assert_eq!(super::mac_key_label("Shift+Return"), "⇧↩");
        assert_eq!(super::mac_key_label("Hold+Button1"), "hold Button1");
    }

    use super::*;
    use crate::menus;

    fn combo(s: &str) -> Combo {
        Combo::parse(s).unwrap_or(Combo {
            ctrl: false,
            alt: false,
            shift: false,
            key: String::new(),
        })
    }

    #[test]
    fn eligible_keys() {
        for k in [
            "Ctrl+o",
            "Ctrl+W",
            "Ctrl+Alt+l",
            "Ctrl+Alt+F1",
            "Ctrl+r",
            "Ctrl+R",
            "Ctrl+g",
            "Ctrl+Alt+C",
        ] {
            assert!(eligible(&combo(k)), "{k}");
        }
        for k in [
            "r",
            "F1",
            "Shift+F4",
            "Alt+t",
            "Alt+A",
            "Ctrl+c",
            "Ctrl+x",
            "Ctrl+v",
            "Ctrl+z",
            "Ctrl+Z",
            "Ctrl+a",
            "Ctrl+h",
            "Ctrl+q",
            "Ctrl+Alt+h",
            "Ctrl+Delete",
            "Ctrl+Return",
            "Ctrl+space",
            "Ctrl+Left",
            "Ctrl+Up",
        ] {
            assert!(!eligible(&combo(k)), "{k}");
        }
    }

    #[test]
    fn engine_bindings_win() {
        let b = |key: &str, f: &str| Binding {
            window: None,
            keywstate: string_to_key(key),
            function: rxc_engine::keys::string_to_func(f, None),
            value: -1,
        };
        let none: Vec<Binding> = Vec::new();
        assert!(engine_allows(&combo("Ctrl+o"), None, &none));
        let bound = vec![b("Control_o", "Zoom In")];
        assert!(!engine_allows(&combo("Ctrl+o"), None, &bound));
        assert!(!engine_allows(&combo("Ctrl+o"), Some("Undo"), &bound));
        assert!(engine_allows(&combo("Ctrl+o"), Some("Zoom In"), &bound));
        // Shift does not change a letter's key state in the engine
        assert!(!engine_allows(&combo("Ctrl+O"), None, &bound));
        // the default bindings: only Ctrl+Alt+q among the Ctrl combos
        let d = rxc_engine::keys::KeyBindings::defaults().list;
        assert!(!engine_allows(&combo("Ctrl+Alt+q"), None, &d));
        assert!(engine_allows(&combo("Ctrl+Alt+l"), None, &d));
        assert!(engine_allows(&combo("Ctrl+Alt+F1"), Some("Wire"), &d));
    }

    fn default_plan() -> (Vec<MenuEntry>, Vec<Plan>) {
        let e = menus::entries();
        let t = menus::tree(&e);
        let shortcuts: Vec<String> = e.iter().map(|x| x.keys.join(", ")).collect();
        let d = rxc_engine::keys::KeyBindings::defaults().list;
        let p = plan(
            &t,
            &e,
            &shortcuts,
            &d,
            &menus::is_check,
            &menus::engine_function,
        );
        (e, p)
    }

    #[test]
    fn plan_mirrors_the_tree() {
        let (e, p) = default_plan();
        let names: Vec<&str> = p
            .iter()
            .filter_map(|n| match n {
                Plan::Sub { label, .. } => Some(label.as_str()),
                Plan::Item(_) => None,
            })
            .collect();
        assert_eq!(
            names,
            ["File", "Edit", "Text", "Options", "Window", "Netlist"]
        );
        // every entry appears once, in the entries' paths
        let leaves = items(&p);
        assert_eq!(leaves.len(), e.len());
        let mut paths: Vec<&str> = leaves.iter().map(|i| i.path.as_str()).collect();
        paths.sort();
        paths.dedup();
        assert_eq!(paths.len(), e.len());
        // no two items share a native accelerator
        let mut acc: Vec<&NativeAccel> = leaves.iter().filter_map(|i| i.accel.as_ref()).collect();
        let n = acc.len();
        assert!(n > 40, "{n} native accelerators");
        acc.dedup();
        let mut a2: Vec<String> = acc.iter().map(|a| format!("{a:?}")).collect();
        a2.sort();
        a2.dedup();
        assert_eq!(a2.len(), n);
    }

    #[test]
    fn plan_items() {
        let (_, p) = default_plan();
        let leaves = items(&p);
        let find = |path: &str| leaves.iter().find(|i| i.path == path).copied();
        let open = find("File > Read XCircuit File");
        assert_eq!(
            open.and_then(|i| i.accel.clone()),
            Some(NativeAccel {
                cmd: true,
                alt: false,
                shift: false,
                key: "o".into()
            })
        );
        assert_eq!(open.map(|i| i.label.as_str()), Some("Read XCircuit File"));
        // one format: no key text in labels; Cmd+C stays with text fields (with the
        // engine's bindings, Copy shows its single key "c"; see tests_menu)
        let copy = find("Edit > Copy");
        assert_eq!(copy.map(|i| i.label.as_str()), Some("Copy"));
        assert!(copy.and_then(|i| i.accel.clone()).is_none_or(|a| !a.cmd));
        // Alt combos are not native, and not written into the label either
        let mk = find("Text > Make Text");
        assert!(mk.is_some_and(|i| i.label == "Make Text"));
        assert!(
            leaves.iter().all(|i| !i.label.contains("  (")),
            "no bracket key text"
        );
        // Quit is in the application menu with Cmd+Q
        assert_eq!(find("File > Quit").and_then(|i| i.accel.clone()), None);
        let checks: Vec<&str> = leaves
            .iter()
            .filter(|i| i.check)
            .map(|i| i.path.as_str())
            .collect();
        // the check buttons offered here, the four styles, and the script and line
        // marks (no fonts loaded: no families, encodings)
        let offered = menus::CHECK_ENTRIES
            .iter()
            .filter(|p| leaves.iter().any(|i| i.path == **p))
            .count();
        assert_eq!(
            checks.len(),
            offered + 4 + menus::TEXT_MARKS.len(),
            "{checks:?}"
        );
        // every entry works now: no "(n/a)" marks
        let nw = find("File > New Window");
        assert!(nw.is_some_and(|i| i.label.starts_with("New Window") && !i.label.contains("n/a")));
    }

    #[test]
    fn checks_follow_state() {
        let mut shown = vec![("a".to_string(), false), ("b".to_string(), true)];
        let ch = check_changes(&mut shown, &|p| Some(p == "a"));
        assert_eq!(ch, vec![(0, true), (1, false)]);
        assert!(check_changes(&mut shown, &|p| Some(p == "a")).is_empty());
        assert!(check_changes(&mut shown, &|_| None).is_empty());
    }

    #[test]
    fn mnemonic_escaped() {
        assert_eq!(escape("A & B"), "A && B");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn muda_accelerators() {
        use macos::accelerator;
        let a = |alt, shift, key: &str| NativeAccel {
            cmd: true,
            alt,
            shift,
            key: key.into(),
        };
        assert!(accelerator(&a(false, false, "o")).is_some());
        assert!(accelerator(&a(true, true, "F1")).is_some());
        assert!(accelerator(&a(false, false, "=")).is_some());
        assert!(accelerator(&a(false, false, "7")).is_some());
        // named keys map to keyboard keys; a mouse button never does
        assert!(accelerator(&a(false, false, "Delete")).is_some());
        assert!(accelerator(&a(false, false, "Button1")).is_none());
        // every planned accelerator maps to a muda accelerator
        let (_, p) = default_plan();
        for i in items(&p) {
            if let Some(x) = &i.accel {
                assert!(accelerator(x).is_some(), "{x:?}");
            }
        }
    }
}
