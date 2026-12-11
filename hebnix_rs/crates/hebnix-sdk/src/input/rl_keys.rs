//! Rocket League's key names (Unreal's, as TAInput.ini and the save file spell them) and
//! the names Hebnix uses for the same keys ("left ctrl", "num 1", "mouse_middle").

/// (Rocket League name, Hebnix name). Letters and digits are handled in code.
const NAMED: &[(&str, &str)] = &[
    ("SpaceBar", "space"),
    ("Enter", "enter"),
    ("BackSpace", "backspace"),
    ("Tab", "tab"),
    ("Escape", "escape"),
    ("CapsLock", "caps lock"),
    ("LeftShift", "left shift"),
    ("RightShift", "right shift"),
    ("LeftControl", "left ctrl"),
    ("RightControl", "right ctrl"),
    ("LeftAlt", "left alt"),
    ("RightAlt", "right alt"),
    ("Up", "up"),
    ("Down", "down"),
    ("Left", "left"),
    ("Right", "right"),
    ("Home", "home"),
    ("End", "end"),
    ("Insert", "insert"),
    ("Delete", "delete"),
    ("PageUp", "page up"),
    ("PageDown", "page down"),
    ("Pause", "pause"),
    ("ScrollLock", "scroll lock"),
    ("NumLock", "num lock"),
    ("NumPadZero", "num 0"),
    ("NumPadOne", "num 1"),
    ("NumPadTwo", "num 2"),
    ("NumPadThree", "num 3"),
    ("NumPadFour", "num 4"),
    ("NumPadFive", "num 5"),
    ("NumPadSix", "num 6"),
    ("NumPadSeven", "num 7"),
    ("NumPadEight", "num 8"),
    ("NumPadNine", "num 9"),
    ("Multiply", "num *"),
    ("Add", "num +"),
    ("Subtract", "num -"),
    ("Decimal", "num ."),
    ("Divide", "num /"),
    ("F1", "f1"),
    ("F2", "f2"),
    ("F3", "f3"),
    ("F4", "f4"),
    ("F5", "f5"),
    ("F6", "f6"),
    ("F7", "f7"),
    ("F8", "f8"),
    ("F9", "f9"),
    ("F10", "f10"),
    ("F11", "f11"),
    ("F12", "f12"),
    ("Semicolon", ";"),
    ("Equals", "="),
    ("Comma", ","),
    ("Underscore", "-"),
    ("Period", "."),
    ("Slash", "/"),
    ("Tilde", "`"),
    ("LeftBracket", "["),
    ("Backslash", "\\"),
    ("RightBracket", "]"),
    ("Quote", "'"),
    ("LeftMouseButton", "mouse_left"),
    ("RightMouseButton", "mouse_right"),
    ("MiddleMouseButton", "mouse_middle"),
    ("ThumbMouseButton", "mouse_x1"),
    ("ThumbMouseButton2", "mouse_x2"),
];

/// Other Hebnix spellings of a key in NAMED, by the name NAMED uses.
const ALIASES: &[(&str, &str)] = &[
    ("ctrl", "left ctrl"),
    ("control", "left ctrl"),
    ("shift", "left shift"),
    ("alt", "left alt"),
    ("return", "enter"),
    ("esc", "escape"),
    ("left mouse button", "mouse_left"),
    ("right mouse button", "mouse_right"),
    ("+", "="),
];

const DIGITS: [&str; 10] = ["Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"];

/// Hebnix's name for the Rocket League key `rl` ("LeftControl" -> "left ctrl",
/// "NumPadOne" -> "num 1", "Q" -> "q"). Case does not matter, as in the game.
pub fn from_rl(rl: &str) -> Option<String> {
    let rl = rl.trim();
    if let Some((_, name)) = NAMED.iter().find(|(key, _)| key.eq_ignore_ascii_case(rl)) {
        return Some((*name).to_owned());
    }
    if let Some(digit) = DIGITS.iter().position(|word| word.eq_ignore_ascii_case(rl)) {
        return Some(digit.to_string());
    }
    let mut chars = rl.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if letter.is_ascii_alphabetic() => Some(letter.to_ascii_lowercase().to_string()),
        _ => None,
    }
}

/// Rocket League's name for the Hebnix key `name` ("ctrl" -> "LeftControl", "num 1" ->
/// "NumPadOne", "q" -> "Q", "1" -> "One"). None for a key the game has no name for.
pub fn to_rl(name: &str) -> Option<String> {
    let lower = name.trim().to_lowercase();
    let lower = ALIASES.iter().find(|(alias, _)| *alias == lower).map_or(lower.as_str(), |(_, name)| name);
    if let Some((key, _)) = NAMED.iter().find(|(_, hebnix)| *hebnix == lower) {
        return Some((*key).to_owned());
    }
    let mut chars = lower.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase().to_string()),
        (Some(digit), None) if digit.is_ascii_digit() => Some(DIGITS[digit as usize - '0' as usize].to_owned()),
        _ => None,
    }
}
