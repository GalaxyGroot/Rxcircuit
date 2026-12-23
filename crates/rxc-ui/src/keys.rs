// SPDX-License-Identifier: MIT
//! Keyboard and mouse translation: egui events to the engine's X keysym names and
//! button numbers (the C program receives X events; its bindings use X keysym names).

use eframe::egui::{Key, Modifiers, PointerButton};
use rxc_engine::tools::Mods;

/// The engine modifiers of egui modifiers. Cmd counts as Control (the menus show
/// XCircuit's Control keys as Cmd keys on macOS).
pub fn mods(m: &Modifiers) -> Mods {
    Mods {
        shift: m.shift,
        ctrl: m.ctrl || m.mac_cmd,
        alt: m.alt,
        caps: false,
    }
}

/// X button number of a pointer button (1 left, 2 middle, 3 right).
pub fn button(b: PointerButton) -> Option<u8> {
    match b {
        PointerButton::Primary => Some(1),
        PointerButton::Middle => Some(2),
        PointerButton::Secondary => Some(3),
        _ => None,
    }
}

/// Whether a key normally produces text (then the egui `Text` event carries it, with
/// the shift state applied, unless Control or Alt is held).
pub fn produces_text(k: Key) -> bool {
    k == Key::Space || key_name(k).is_some_and(|n| n.chars().count() == 1)
}

/// The character of a punctuation key.
fn punct(k: Key) -> Option<char> {
    Some(match k {
        Key::Minus => '-',
        Key::Plus => '+',
        Key::Equals => '=',
        Key::Comma => ',',
        Key::Period => '.',
        Key::Slash => '/',
        Key::Backslash => '\\',
        Key::Semicolon => ';',
        Key::Colon => ':',
        Key::Quote => '\'',
        Key::Backtick => '`',
        Key::OpenBracket => '[',
        Key::CloseBracket => ']',
        Key::OpenCurlyBracket => '{',
        Key::CloseCurlyBracket => '}',
        Key::Pipe => '|',
        Key::Questionmark => '?',
        Key::Exclamationmark => '!',
        _ => return None,
    })
}

/// The X keysym name of a key: letters lower case (the shifted form comes through the
/// text event), function and cursor keys by their X names. `None` for keys XCircuit has
/// no name for.
pub fn key_name(k: Key) -> Option<String> {
    let named = match k {
        Key::Escape => "Escape",
        Key::Enter => "Return",
        Key::Tab => "Tab",
        Key::Backspace => "BackSpace",
        Key::Delete => "Delete",
        Key::Insert => "Insert",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "Prior",
        Key::PageDown => "Next",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::Space => "space",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    if let Some(c) = punct(k) {
        return Some(c.to_string());
    }
    let n = k.name();
    if let Some(d) = n.strip_prefix('F') {
        if let Ok(i) = d.parse::<u32>() {
            if (1..=35).contains(&i) {
                return Some(format!("F{i}"));
            }
        }
    }
    let mut cs = n.chars();
    match (cs.next(), cs.next()) {
        (Some(c), None) if c.is_ascii_graphic() => Some(c.to_ascii_lowercase().to_string()),
        _ => None,
    }
}

/// The X keysym name of a typed character, for key bindings: printable ASCII is its own
/// name ("a", "A", "<"), space is "space". `None` for others (they only go into text).
pub fn char_name(c: char) -> Option<String> {
    if c == ' ' {
        Some("space".into())
    } else if c.is_ascii_graphic() {
        Some(c.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rxc_engine::keys::string_to_key;

    #[test]
    fn names_are_x_keysyms() {
        assert_eq!(key_name(Key::Enter).as_deref(), Some("Return"));
        assert_eq!(key_name(Key::Backspace).as_deref(), Some("BackSpace"));
        assert_eq!(key_name(Key::PageUp).as_deref(), Some("Prior"));
        assert_eq!(key_name(Key::F19).as_deref(), Some("F19"));
        assert_eq!(key_name(Key::A).as_deref(), Some("a"));
        assert_eq!(key_name(Key::Num5).as_deref(), Some("5"));
        assert_eq!(key_name(Key::Minus).as_deref(), Some("-"));
        assert_eq!(char_name('W').as_deref(), Some("W"));
        assert_eq!(char_name(' ').as_deref(), Some("space"));
        assert_eq!(char_name('é'), None);
        assert!(produces_text(Key::A) && produces_text(Key::Space));
        assert!(!produces_text(Key::Enter) && !produces_text(Key::F1));
        // every name the translation produces is one the engine's binding parser knows
        for k in Key::ALL {
            if let Some(n) = key_name(*k) {
                assert!(string_to_key(&n) > 0, "{n}");
            }
        }
        for c in ' '..='~' {
            let n = char_name(c).unwrap();
            assert!(string_to_key(&n) > 0, "{n}");
        }
    }

    #[test]
    fn buttons_and_modifiers() {
        assert_eq!(button(PointerButton::Primary), Some(1));
        assert_eq!(button(PointerButton::Secondary), Some(3));
        assert_eq!(button(PointerButton::Extra1), None);
        let m = mods(&Modifiers {
            ctrl: true,
            ..Modifiers::default()
        });
        assert!(m.ctrl && !m.shift && !m.alt);
    }
}
