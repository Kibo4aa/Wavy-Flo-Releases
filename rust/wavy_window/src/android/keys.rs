//! Keys, of a keyboard joined to it or of the one on its screen, as egui knows them.

use egui::{Key, Modifiers};

/// The key of a number Android gives it (AKEYCODE).
pub fn key(code: i32) -> Option<Key> {
    const DIGITS: [Key; 10] = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    const LETTERS: [Key; 26] = [
        Key::A, Key::B, Key::C, Key::D, Key::E, Key::F, Key::G, Key::H, Key::I, Key::J, Key::K, Key::L, Key::M, Key::N, Key::O, Key::P, Key::Q, Key::R, Key::S, Key::T, Key::U, Key::V, Key::W, Key::X, Key::Y, Key::Z,
    ];
    const FUNCTIONS: [Key; 12] = [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12];
    Some(match code {
        4 => Key::BrowserBack,
        7..=16 => DIGITS[code as usize - 7],
        19 => Key::ArrowUp,
        20 => Key::ArrowDown,
        21 => Key::ArrowLeft,
        22 => Key::ArrowRight,
        29..=54 => LETTERS[code as usize - 29],
        55 | 159 => Key::Comma,
        56 | 158 => Key::Period,
        61 => Key::Tab,
        62 => Key::Space,
        66 | 160 => Key::Enter,
        67 => Key::Backspace,
        68 => Key::Backtick,
        69 | 156 => Key::Minus,
        70 | 161 => Key::Equals,
        71 => Key::OpenBracket,
        72 => Key::CloseBracket,
        73 => Key::Backslash,
        74 => Key::Semicolon,
        75 => Key::Quote,
        76 | 154 => Key::Slash,
        81 | 157 => Key::Plus,
        92 => Key::PageUp,
        93 => Key::PageDown,
        111 => Key::Escape,
        112 => Key::Delete,
        122 => Key::Home,
        123 => Key::End,
        124 => Key::Insert,
        131..=142 => FUNCTIONS[code as usize - 131],
        144..=153 => DIGITS[code as usize - 144],
        _ => return None,
    })
}

/// The keys held with it (AMETA).
pub fn held(meta: i32) -> Modifiers {
    let has = |bit: i32| meta & bit != 0;
    let ctrl = has(0x1000);
    Modifiers { alt: has(0x02), ctrl, shift: has(0x01), mac_cmd: false, command: ctrl }
}
