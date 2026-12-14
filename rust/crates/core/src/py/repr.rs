//! repr() of a str, of bytes and of a float, and the "{:.Nf}" and "{:,}"
//! formats - the way an f-string prints what the ported code prints.

use super::chars::printable;

/// repr(float), which is also str(float): the shortest round-trip digits,
/// in Python's layout.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let e = format!("{f:e}"); // shortest round-trip digits: "-1.5e-7"
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let sign = if neg { "-" } else { "" };
    let decpt = exp + 1;
    if decpt > -4 && decpt <= 16 {
        let n = digits.len() as i32;
        let body = if decpt <= 0 {
            format!("0.{}{}", "0".repeat((-decpt) as usize), digits)
        } else if decpt >= n {
            format!("{}{}.0", digits, "0".repeat((decpt - n) as usize))
        } else {
            format!("{}.{}", &digits[..decpt as usize], &digits[decpt as usize..])
        };
        format!("{sign}{body}")
    } else {
        let m = if digits.len() > 1 { format!("{}.{}", &digits[..1], &digits[1..]) } else { digits.clone() };
        let es = if exp < 0 { format!("-{:02}", -exp) } else { format!("+{exp:02}") };
        format!("{sign}{m}e{es}")
    }
}

/// repr(str): the quote Python picks and its escapes.
pub fn repr_str(s: &str) -> String {
    repr_str_with(s, |_| None)
}

/// repr(str) where some characters stand for something else: `special`
/// answers the code point to escape a character as (the JSON model holds a
/// lone surrogate as a private-use character and prints it as one).
pub fn repr_str_with(s: &str, special: impl Fn(char) -> Option<u32>) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => {
                if let Some(u) = special(c) {
                    out.push_str(&format!("\\u{u:04x}"));
                } else if printable(c) {
                    out.push(c);
                } else {
                    let u = c as u32;
                    if u < 0x100 {
                        out.push_str(&format!("\\x{u:02x}"));
                    } else if u < 0x10000 {
                        out.push_str(&format!("\\u{u:04x}"));
                    } else {
                        out.push_str(&format!("\\U{u:08x}"));
                    }
                }
            }
        }
    }
    out.push(q);
    out
}

/// repr(bytes)
pub fn repr_bytes(b: &[u8]) -> String {
    let q = if b.contains(&b'\'') && !b.contains(&b'"') { b'"' } else { b'\'' };
    let mut out = String::from("b");
    out.push(q as char);
    for &c in b {
        match c {
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            c if c == q => {
                out.push('\\');
                out.push(c as char);
            }
            0x20..=0x7e => out.push(c as char),
            c => out.push_str(&format!("\\x{c:02x}")),
        }
    }
    out.push(q as char);
    out
}

/// f"{x:.{prec}f}" for a float
pub fn fixed(x: f64, prec: usize) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    format!("{:.*}", prec, x)
}

/// f"{n:,}" for an integer's decimal text
pub fn grouped(s: &str) -> String {
    let (neg, d) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let mut out = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprs() {
        for (f, want) in [(1e16, "1e+16"), (1e15, "1000000000000000.0"), (1e-5, "1e-05"),
                          (0.0001, "0.0001"), (1.5, "1.5"), (-2.0, "-2.0"), (1.5e300, "1.5e+300"),
                          (123.456, "123.456"), (5e-324, "5e-324"), (-0.0, "-0.0")] {
            assert_eq!(float_repr(f), want);
        }
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_str("a'\""), "'a\\'\"'");
        assert_eq!(repr_str("\u{7f}\u{a0}\u{e9}"), "'\\x7f\\xa0\u{e9}'");
        assert_eq!(repr_bytes(b"a'\x00"), "b\"a'\\x00\"");
        assert_eq!(grouped("-1234567"), "-1,234,567");
    }
}
