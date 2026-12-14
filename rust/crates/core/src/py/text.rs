//! Python's bytes and text conversions: bytes.decode("utf8") with its
//! error text, errors="replace", read_text's universal newlines,
//! bytes.splitlines(keepends=True), and urllib.parse's quoting.

use super::err::{PyErr, PyResult};

/// bytes.decode("utf8") - the UnicodeDecodeError text included.
pub fn decode_utf8(b: &[u8]) -> PyResult<String> {
    match std::str::from_utf8(b) {
        Ok(s) => Ok(s.to_string()),
        Err(e) => {
            let start = e.valid_up_to();
            let (end, why) = match e.error_len() {
                Some(n) => {
                    let first = b[start];
                    let why = if (0x80..0xc2).contains(&first) || first >= 0xf5 {
                        "invalid start byte"
                    } else {
                        "invalid continuation byte"
                    };
                    (start + n, why)
                }
                None => (b.len(), "unexpected end of data"),
            };
            let msg = if end - start == 1 {
                format!("'utf-8' codec can't decode byte 0x{:02x} in position {start}: {why}", b[start])
            } else {
                format!("'utf-8' codec can't decode bytes in position {start}-{}: {why}", end - 1)
            };
            Err(PyErr::new("UnicodeDecodeError", msg))
        }
    }
}

/// bytes.decode("utf8", "replace")
pub fn decode_replace(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// urllib.parse.unquote(s): %XX runs decoded as UTF-8 with replacement.
pub fn unquote(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut buf: Vec<u8> = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let flush = |buf: &mut Vec<u8>, out: &mut String| {
        if !buf.is_empty() {
            out.push_str(&String::from_utf8_lossy(buf));
            buf.clear();
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if !c.is_ascii() {
            flush(&mut buf, &mut out);
            out.push(c);
            i += 1;
            continue;
        }
        if c == '%' && i + 2 < chars.len() && chars[i + 1].is_ascii_hexdigit() && chars[i + 2].is_ascii_hexdigit() {
            let h = u8::from_str_radix(&format!("{}{}", chars[i + 1], chars[i + 2]), 16).unwrap();
            buf.push(h);
            i += 3;
            continue;
        }
        buf.push(c as u8);
        i += 1;
    }
    flush(&mut buf, &mut out);
    out
}

/// urllib.parse.quote_from_bytes(b) with safe="/"
pub fn quote_from_bytes(b: &[u8]) -> String {
    let mut out = String::new();
    for &c in b {
        if c.is_ascii_alphanumeric() || b"_.-~/".contains(&c) {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// bytes.splitlines(keepends=True): \n, \r and \r\n only.
pub fn split_keepends(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        if c == b'\n' || c == b'\r' {
            let mut end = i + 1;
            if c == b'\r' && data.get(i + 1) == Some(&b'\n') {
                end += 1;
            }
            out.push(&data[start..end]);
            start = end;
            i = end;
        } else {
            i += 1;
        }
    }
    if start < data.len() {
        out.push(&data[start..]);
    }
    out
}

/// read_text()'s universal newlines: \r\n and \r become \n.
pub fn fold_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_string();
    }
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// binascii.a2b_base64(s, strict_mode=False): junk skipped, '=' ends a quad.
pub fn a2b_base64(s: &[u8]) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut quad, mut left, mut pads) = (0u8, 0u8, 0u8);
    for &c in s {
        if c == b'=' {
            if quad >= 2 {
                pads += 1;
                if quad + pads >= 4 {
                    return Some(out);
                }
            }
            continue;
        }
        let Some(v) = val(c) else { continue };
        pads = 0;
        match quad {
            0 => {
                quad = 1;
                left = v;
            }
            1 => {
                quad = 2;
                out.push((left << 2) | (v >> 4));
                left = v & 0x0f;
            }
            2 => {
                quad = 3;
                out.push((left << 4) | (v >> 2));
                left = v & 0x03;
            }
            _ => {
                quad = 0;
                out.push((left << 6) | v);
                left = 0;
            }
        }
    }
    if quad != 0 {
        return None;
    }
    Some(out)
}


/// str.splitlines(keepends=True)
pub fn splitlines_keep(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        cur.push(c);
        let brk = matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}');
        if brk {
            if c == '\r' && it.peek() == Some(&'\n') {
                cur.push(it.next().unwrap());
            }
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Where a lone surrogate U+DC80+b (surrogateescape's stand-in for byte b)
/// lives in a Rust string: dlss5-core's json uses the same plane-16 slot.
const SURR_BASE: u32 = super::json::SURR_BASE;

/// bytes.decode("utf-8", "surrogateescape")
pub fn decode_escape(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len());
    let mut rest = b;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                return out;
            }
            Err(e) => {
                let good = e.valid_up_to();
                out.push_str(std::str::from_utf8(&rest[..good]).unwrap());
                let bad = e.error_len().unwrap_or(rest.len() - good);
                for &x in &rest[good..good + bad] {
                    out.push(char::from_u32(SURR_BASE + (0xDC00 + x as u32 - 0xD800)).unwrap());
                }
                rest = &rest[good + bad..];
            }
        }
    }
}

/// str.encode("utf-8", "surrogateescape")
pub fn encode_escape(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let lo = SURR_BASE + (0xDC80 - 0xD800);
    for c in s.chars() {
        let u = c as u32;
        if (lo..lo + 0x80).contains(&u) {
            out.push((u - lo + 0x80) as u8);
        } else {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    out
}

/// str.strip(chars) for one character set.
pub fn strip_chars<'a>(s: &'a str, chars: &[char]) -> &'a str {
    s.trim_matches(|c| chars.contains(&c))
}

/// str.splitlines() of text mode's universal newlines: "\r\n", "\r" and
/// "\n" each end a line (no other boundary).
pub fn universal_lines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\n' || b[i] == b'\r' {
            out.push(&s[start..i]);
            if b[i] == b'\r' && i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// str.title() of one character where it is not str.upper() (CPython
/// 3.13's table: digraphs, ligatures, Georgian, Greek with iota).
fn titlecase(c: char) -> Option<String> {
    let u = c as u32;
    let one = |x: u32| char::from_u32(x).map(String::from);
    let many = |xs: &[u32]| Some(xs.iter().filter_map(|x| char::from_u32(*x)).collect::<String>());
    match u {
        0x00DF => many(&[0x53, 0x73]),
        0x01C4..=0x01C6 => one(0x01C5),
        0x01C7..=0x01C9 => one(0x01C8),
        0x01CA..=0x01CC => one(0x01CB),
        0x01F1..=0x01F3 => one(0x01F2),
        0x0587 => many(&[0x0535, 0x0582]),
        0x10D0..=0x10FA | 0x10FD..=0x10FF => one(u),
        0x1F80..=0x1F87 | 0x1F90..=0x1F97 | 0x1FA0..=0x1FA7 => one(u + 8),
        0x1F88..=0x1F8F | 0x1F98..=0x1F9F | 0x1FA8..=0x1FAF | 0x1FBC | 0x1FCC | 0x1FFC => one(u),
        0x1FB2 => many(&[0x1FBA, 0x0345]),
        0x1FB3 => one(0x1FBC),
        0x1FB4 => many(&[0x0386, 0x0345]),
        0x1FB7 => many(&[0x0391, 0x0342, 0x0345]),
        0x1FC2 => many(&[0x1FCA, 0x0345]),
        0x1FC3 => one(0x1FCC),
        0x1FC4 => many(&[0x0389, 0x0345]),
        0x1FC7 => many(&[0x0397, 0x0342, 0x0345]),
        0x1FF2 => many(&[0x1FFA, 0x0345]),
        0x1FF3 => one(0x1FFC),
        0x1FF4 => many(&[0x038F, 0x0345]),
        0x1FF7 => many(&[0x03A9, 0x0342, 0x0345]),
        0xFB00 => many(&[0x46, 0x66]),
        0xFB01 => many(&[0x46, 0x69]),
        0xFB02 => many(&[0x46, 0x6C]),
        0xFB03 => many(&[0x46, 0x66, 0x69]),
        0xFB04 => many(&[0x46, 0x66, 0x6C]),
        0xFB05 | 0xFB06 => many(&[0x53, 0x74]),
        0xFB13 => many(&[0x0544, 0x0576]),
        0xFB14 => many(&[0x0544, 0x0565]),
        0xFB15 => many(&[0x0544, 0x056B]),
        0xFB16 => many(&[0x054E, 0x0576]),
        0xFB17 => many(&[0x0544, 0x056D]),
        _ => None,
    }
}

/// str.capitalize(): the first character title-cased, the rest lowered
/// in the whole string's context (a final sigma after the first letter).
pub fn capitalize(s: &str) -> String {
    let Some(f) = s.chars().next() else { return String::new() };
    let head = titlecase(f).unwrap_or_else(|| f.to_uppercase().collect());
    let low = s.to_lowercase();
    let skip = f.to_lowercase().map(char::len_utf8).sum::<usize>();
    head + &low[skip..]
}

#[cfg(test)]
mod capitalize_tests {
    use super::capitalize;

    #[test]
    fn like_python() {
        assert_eq!(capitalize(""), "");
        assert_eq!(capitalize("hELLO wORLD"), "Hello world");
        assert_eq!(capitalize("\u{df}x"), "Ssx");
        assert_eq!(capitalize("\u{1c6}A"), "\u{1c5}a");
        assert_eq!(capitalize("\u{10d0}\u{10d1}"), "\u{10d0}\u{10d1}");
        assert_eq!(capitalize("\u{fb01}X"), "Fix");
        assert_eq!(capitalize("A\u{3a3}"), "A\u{3c2}");
        assert_eq!(capitalize("\u{130}X"), "\u{130}x");
    }
}
