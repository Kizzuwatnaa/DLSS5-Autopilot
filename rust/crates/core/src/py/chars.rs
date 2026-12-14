//! Python's Unicode character classes: str.isdecimal (and the value of a
//! decimal digit, which int() and float() read in any script),
//! str.isdigit, re's \w, \d and \s for str patterns, and str.isprintable.
//!
//! LIMITS: \w and isprintable() come from the regex crate's Unicode
//! tables, not Python 15.1's; a code point assigned in a later Unicode
//! version reads as a letter or as printable here and not in Python.

use std::sync::OnceLock;

use regex::Regex;

/// The Unicode decimal digits (str.isdecimal) of Python 3.13 / Unicode
/// 15.1. Every run starts at a zero and is a multiple of ten long.
pub const DECIMAL_RUNS: &[(u32, u32)] = &[
    (0x30, 0x39), (0x660, 0x669), (0x6F0, 0x6F9), (0x7C0, 0x7C9), (0x966, 0x96F),
    (0x9E6, 0x9EF), (0xA66, 0xA6F), (0xAE6, 0xAEF), (0xB66, 0xB6F), (0xBE6, 0xBEF),
    (0xC66, 0xC6F), (0xCE6, 0xCEF), (0xD66, 0xD6F), (0xDE6, 0xDEF), (0xE50, 0xE59),
    (0xED0, 0xED9), (0xF20, 0xF29), (0x1040, 0x1049), (0x1090, 0x1099), (0x17E0, 0x17E9),
    (0x1810, 0x1819), (0x1946, 0x194F), (0x19D0, 0x19D9), (0x1A80, 0x1A89), (0x1A90, 0x1A99),
    (0x1B50, 0x1B59), (0x1BB0, 0x1BB9), (0x1C40, 0x1C49), (0x1C50, 0x1C59), (0xA620, 0xA629),
    (0xA8D0, 0xA8D9), (0xA900, 0xA909), (0xA9D0, 0xA9D9), (0xA9F0, 0xA9F9), (0xAA50, 0xAA59),
    (0xABF0, 0xABF9), (0xFF10, 0xFF19), (0x104A0, 0x104A9), (0x10D30, 0x10D39),
    (0x11066, 0x1106F), (0x110F0, 0x110F9), (0x11136, 0x1113F), (0x111D0, 0x111D9),
    (0x112F0, 0x112F9), (0x11450, 0x11459), (0x114D0, 0x114D9), (0x11650, 0x11659),
    (0x116C0, 0x116C9), (0x11730, 0x11739), (0x118E0, 0x118E9), (0x11950, 0x11959),
    (0x11C50, 0x11C59), (0x11D50, 0x11D59), (0x11DA0, 0x11DA9), (0x11F50, 0x11F59),
    (0x16A60, 0x16A69), (0x16AC0, 0x16AC9), (0x16B50, 0x16B59), (0x1D7CE, 0x1D7FF),
    (0x1E140, 0x1E149), (0x1E2F0, 0x1E2F9), (0x1E4F0, 0x1E4F9), (0x1E950, 0x1E959),
    (0x1FBF0, 0x1FBF9),
];

/// unicodedata.decimal(c), or None.
pub fn decimal(c: char) -> Option<u32> {
    let u = c as u32;
    if u < 0x80 {
        return c.is_ascii_digit().then(|| u - 0x30);
    }
    DECIMAL_RUNS
        .iter()
        .find(|(a, b)| u >= *a && u <= *b)
        .map(|(a, _)| (u - a) % 10)
}

/// str.isdecimal() for one character, which is also re's \d.
pub fn is_decimal(c: char) -> bool {
    decimal(c).is_some()
}

/// A regex class body matching exactly Python's \d (str.isdecimal).
pub fn decimal_class() -> String {
    DECIMAL_RUNS
        .iter()
        .map(|(a, b)| format!("\\x{{{a:X}}}-\\x{{{b:X}}}"))
        .collect()
}

/// A regex class body matching exactly Python's \s (str.isspace).
pub const SPACE_CLASS: &str =
    "\\t\\n\\x0B\\x0C\\r\\x1C-\\x1F \\x{85}\\x{A0}\\x{1680}\\x{2000}-\\x{200A}\\x{2028}\\x{2029}\\x{202F}\\x{205F}\\x{3000}";

/// A regex class body for Python's \w: str.isalnum() plus "_" - letters
/// and every number category, not Rust's word class (which adds marks and
/// drops No).
pub const WORD_CLASS: &str = r"\p{L}\p{N}_";

fn class_match(re: &'static OnceLock<Regex>, pat: &str, c: char) -> bool {
    let mut b = [0u8; 4];
    re.get_or_init(|| Regex::new(pat).unwrap()).is_match(c.encode_utf8(&mut b))
}

/// re's \w for str patterns: str.isalnum() or "_" (categories L and N).
pub fn isword(c: char) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    class_match(&R, r"^[\p{L}\p{N}]$", c)
}

/// re.search(r"\b" + pat + r"\b") with Python's word characters: `pat` is
/// tried from each start in turn and the match is kept when the boundaries
/// hold. Only for patterns that match at most one way from a given start.
pub fn search_b(re: &Regex, hay: &str, lead: bool, trail: bool) -> Option<(usize, usize)> {
    let mut at = 0usize;
    while at <= hay.len() {
        let m = re.find_at(hay, at)?;
        let before = hay[..m.start()].chars().next_back();
        let after = hay[m.end()..].chars().next();
        let ok_lead = !lead || {
            let first = hay[m.start()..].chars().next();
            before.is_some_and(isword) != first.is_some_and(isword)
        };
        let ok_trail = !trail || {
            let last = hay[..m.end()].chars().next_back();
            last.is_some_and(isword) != after.is_some_and(isword)
        };
        if ok_lead && ok_trail {
            return Some((m.start(), m.end()));
        }
        at = m.start() + hay[m.start()..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

/// The characters str.isdigit() takes beyond the decimal digits
/// (Numeric_Type=Digit, Unicode 15.1 as Python 3.13 has it).
const DIGIT_EXTRA: &[(u32, u32)] = &[
    (0xB2, 0xB3), (0xB9, 0xB9), (0x1369, 0x1371), (0x19DA, 0x19DA), (0x2070, 0x2070),
    (0x2074, 0x2079), (0x2080, 0x2089), (0x2460, 0x2468), (0x2474, 0x247C), (0x2488, 0x2490),
    (0x24EA, 0x24EA), (0x24F5, 0x24FD), (0x24FF, 0x24FF), (0x2776, 0x277E), (0x2780, 0x2788),
    (0x278A, 0x2792), (0x10A40, 0x10A43), (0x10E60, 0x10E68), (0x11052, 0x1105A),
    (0x1F100, 0x1F10A),
];

/// str.isdigit() for one character.
pub fn char_isdigit(c: char) -> bool {
    is_decimal(c) || DIGIT_EXTRA.iter().any(|&(a, b)| (a..=b).contains(&(c as u32)))
}

/// str.isdigit(): non-empty and every character a digit.
pub fn isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char_isdigit)
}

/// str.isprintable() for one character: not C* and not Z* (but space).
pub fn printable(c: char) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let u = c as u32;
    if u < 0x7f {
        return u >= 0x20;
    }
    !class_match(&R, r"^[\p{C}\p{Z}]$", c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        assert_eq!(decimal('\u{663}'), Some(3));
        assert_eq!(decimal('7'), Some(7));
        assert!(decimal('\u{b2}').is_none() && char_isdigit('\u{b2}'));
        assert!(isdigit("\u{b2}") && !isdigit(""));
        assert!(isword('\u{e9}') && !isword('-'));
        assert!(printable(' ') && !printable('\u{a0}') && !printable('\u{378}') && printable('\u{e9}'));
    }
}
