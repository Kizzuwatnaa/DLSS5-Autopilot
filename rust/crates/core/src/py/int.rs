//! Python's int: arbitrary size, and the int()/float() conversions of
//! strings with Python's own rules (Unicode digits, underscores, the 4300
//! digit limit). settings.json is a file on a disk; whatever number is in
//! it, the port has to read it the way json.loads and int() read it.

use std::cmp::Ordering;

const BASE: u64 = 1_000_000_000;
/// sys.get_int_max_str_digits(): a longer decimal string is a ValueError.
pub const MAX_STR_DIGITS: usize = 4300;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PyInt {
    neg: bool,
    mag: Vec<u32>, // base 1e9, little endian, no high zero limbs
}

pub use super::chars::{decimal, decimal_class, DECIMAL_RUNS, SPACE_CLASS};

impl PyInt {
    pub fn zero() -> Self {
        PyInt { neg: false, mag: Vec::new() }
    }

    pub fn from_i64(v: i64) -> Self {
        let neg = v < 0;
        let mut m = v.unsigned_abs();
        let mut mag = Vec::new();
        while m > 0 {
            mag.push((m % BASE) as u32);
            m /= BASE;
        }
        PyInt { neg, mag }
    }

    /// From ASCII decimal digits (no sign, no underscores).
    pub fn from_digits(neg: bool, digits: &str) -> Self {
        let b = digits.as_bytes();
        let mut mag = Vec::new();
        let mut end = b.len();
        while end > 0 {
            let start = end.saturating_sub(9);
            let mut v: u32 = 0;
            for &c in &b[start..end] {
                v = v * 10 + (c - b'0') as u32;
            }
            mag.push(v);
            end = start;
        }
        let mut r = PyInt { neg, mag };
        r.trim();
        r
    }

    fn trim(&mut self) {
        while self.mag.last() == Some(&0) {
            self.mag.pop();
        }
        if self.mag.is_empty() {
            self.neg = false;
        }
    }

    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }

    pub fn is_neg(&self) -> bool {
        self.neg
    }

    pub fn to_i64(&self) -> Option<i64> {
        if self.mag.len() > 3 {
            return None;
        }
        let mut v: i128 = 0;
        for &l in self.mag.iter().rev() {
            v = v * BASE as i128 + l as i128;
        }
        if self.neg {
            v = -v;
        }
        i64::try_from(v).ok()
    }

    fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
        if a.len() != b.len() {
            return a.len().cmp(&b.len());
        }
        for i in (0..a.len()).rev() {
            match a[i].cmp(&b[i]) {
                Ordering::Equal => continue,
                o => return o,
            }
        }
        Ordering::Equal
    }

    fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
        let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
        let mut carry = 0u64;
        for i in 0..a.len().max(b.len()) {
            let s = *a.get(i).unwrap_or(&0) as u64 + *b.get(i).unwrap_or(&0) as u64 + carry;
            out.push((s % BASE) as u32);
            carry = s / BASE;
        }
        if carry > 0 {
            out.push(carry as u32);
        }
        out
    }

    /// a - b for |a| >= |b|
    fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
        let mut out = Vec::with_capacity(a.len());
        let mut borrow = 0i64;
        for (i, &x) in a.iter().enumerate() {
            let mut d = x as i64 - *b.get(i).unwrap_or(&0) as i64 - borrow;
            if d < 0 {
                d += BASE as i64;
                borrow = 1;
            } else {
                borrow = 0;
            }
            out.push(d as u32);
        }
        out
    }

    pub fn add(&self, o: &PyInt) -> PyInt {
        let mut r = if self.neg == o.neg {
            PyInt { neg: self.neg, mag: Self::add_mag(&self.mag, &o.mag) }
        } else if Self::cmp_mag(&self.mag, &o.mag) != Ordering::Less {
            PyInt { neg: self.neg, mag: Self::sub_mag(&self.mag, &o.mag) }
        } else {
            PyInt { neg: o.neg, mag: Self::sub_mag(&o.mag, &self.mag) }
        };
        r.trim();
        r
    }

    pub fn neg(&self) -> PyInt {
        let mut r = self.clone();
        r.neg = !r.neg;
        r.trim();
        r
    }

    pub fn sub(&self, o: &PyInt) -> PyInt {
        self.add(&o.neg())
    }

    pub fn abs(&self) -> PyInt {
        PyInt { neg: false, mag: self.mag.clone() }
    }

    pub fn cmp_i64(&self, v: i64) -> Ordering {
        self.cmp(&PyInt::from_i64(v))
    }

    /// float(int): correctly rounded, None where Python raises
    /// OverflowError ("int too large to convert to float").
    pub fn to_f64(&self) -> Option<f64> {
        let f: f64 = self.to_string().parse().ok()?;
        if f.is_infinite() {
            None
        } else {
            Some(f)
        }
    }

    /// int(float): Err("ValueError") for NaN, Err("OverflowError") for inf.
    pub fn from_f64(f: f64) -> Result<PyInt, &'static str> {
        if f.is_nan() {
            return Err("ValueError");
        }
        if f.is_infinite() {
            return Err("OverflowError");
        }
        let s = format!("{:.0}", f.trunc());
        let (neg, d) = match s.strip_prefix('-') {
            Some(d) => (true, d),
            None => (false, s.as_str()),
        };
        Ok(PyInt::from_digits(neg, d))
    }

    /// The hex digits of |self|, upper case, no prefix.
    pub fn hex_upper_mag(&self) -> String {
        if self.mag.is_empty() {
            return "0".into();
        }
        let mut limbs: Vec<u32> = self.mag.clone();
        let mut out = Vec::new();
        while !limbs.is_empty() {
            let mut rem = 0u64;
            for i in (0..limbs.len()).rev() {
                let cur = rem * BASE + limbs[i] as u64;
                limbs[i] = (cur / 16) as u32;
                rem = cur % 16;
            }
            out.push(b"0123456789ABCDEF"[rem as usize]);
            while limbs.last() == Some(&0) {
                limbs.pop();
            }
        }
        out.reverse();
        String::from_utf8(out).unwrap()
    }

    /// f"{v:02X}"
    pub fn fmt_02x(&self) -> String {
        let h = self.hex_upper_mag();
        let s = if self.neg { format!("-{h}") } else { h };
        format!("{s:0>2}").replacen("0-", "-0", 1)
    }

    /// int(s) for a str, Python's rules. Err("ValueError").
    pub fn parse_str(s: &str) -> Result<PyInt, &'static str> {
        let t = ascii_number(s).ok_or("ValueError")?;
        let (neg, body) = if let Some(r) = t.strip_prefix('-') {
            (true, r)
        } else if let Some(r) = t.strip_prefix('+') {
            (false, r)
        } else {
            (false, t.as_str())
        };
        let ascii = digits_with_underscores(body).ok_or("ValueError")?;
        if ascii.is_empty() || ascii.len() > MAX_STR_DIGITS {
            return Err("ValueError");
        }
        Ok(PyInt::from_digits(neg, &ascii))
    }
}

/// What int() and float() parse (_PyUnicode_TransformDecimalAndSpaceToASCII
/// and the strip after it): ASCII stays as it is, other whitespace becomes a
/// space and other decimal digits their ASCII twin, then the ASCII blanks
/// " \t\n\v\f\r" come off both ends. So int("\x1c5") is a ValueError while
/// int("\x855") is 5. None when any other non-ASCII character is in it.
pub fn ascii_number(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else if crate::py::isspace(c) {
            out.push(' ');
        } else {
            out.push(char::from_digit(decimal(c)?, 10)?);
        }
    }
    Some(out.trim_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']).to_string())
}

/// Unicode digits to ASCII, underscores only between two digits.
/// None when anything else is in it.
fn digits_with_underscores(body: &str) -> Option<String> {
    let cs: Vec<char> = body.chars().collect();
    let mut out = String::new();
    for (i, &c) in cs.iter().enumerate() {
        if c == '_' {
            let prev = i > 0 && decimal(cs[i - 1]).is_some();
            let next = i + 1 < cs.len() && decimal(cs[i + 1]).is_some();
            if !prev || !next {
                return None;
            }
            continue;
        }
        out.push(char::from_digit(decimal(c)?, 10)?);
    }
    Some(out)
}

impl Ord for PyInt {
    fn cmp(&self, o: &PyInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => Self::cmp_mag(&self.mag, &o.mag),
            (true, true) => Self::cmp_mag(&o.mag, &self.mag),
        }
    }
}

impl PartialOrd for PyInt {
    fn partial_cmp(&self, o: &PyInt) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl std::fmt::Display for PyInt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.mag.is_empty() {
            return f.write_str("0");
        }
        let mut s = String::new();
        if self.neg {
            s.push('-');
        }
        s.push_str(&self.mag.last().unwrap().to_string());
        for l in self.mag.iter().rev().skip(1) {
            s.push_str(&format!("{l:09}"));
        }
        f.write_str(&s)
    }
}

/// float(s) for a str, Python's rules. Err("ValueError").
pub fn parse_float_str(s: &str) -> Result<f64, &'static str> {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r"^[+-]?(?:[0-9](?:_?[0-9])*(?:\.(?:[0-9](?:_?[0-9])*)?)?|\.[0-9](?:_?[0-9])*)(?:[eE][+-]?[0-9](?:_?[0-9])*)?$",
        )
        .unwrap()
    });
    let t = ascii_number(s).ok_or("ValueError")?;
    let low = t.to_ascii_lowercase();
    let (neg, body) = match low.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, low.strip_prefix('+').unwrap_or(&low)),
    };
    if body == "inf" || body == "infinity" {
        return Ok(if neg { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if body == "nan" {
        return Ok(if neg { -f64::NAN } else { f64::NAN });
    }
    if !re.is_match(&t) {
        return Err("ValueError");
    }
    t.replace('_', "").parse::<f64>().map_err(|_| "ValueError")
}

/// int(s, base) for an ASCII field already stripped (a tar header's octal
/// numbers): sign, an optional 0o/0x/0b of that base, digits with single
/// underscores between them; None where Python raises ValueError.
pub fn parse_radix(s: &str, base: u32) -> Option<i128> {
    let (neg, mut t) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut lead_us = false;
    let pre = match base {
        8 => Some('o'),
        16 => Some('x'),
        2 => Some('b'),
        _ => None,
    };
    if t.len() >= 2 && pre.is_some_and(|c| t.as_bytes()[0] == b'0' && (t.as_bytes()[1] as char).to_ascii_lowercase() == c) {
        t = &t[2..];
        lead_us = true;
    }
    if t.is_empty() {
        return None;
    }
    let mut n: i128 = 0;
    let mut prev_us = !lead_us;
    let mut any = false;
    for (i, c) in t.bytes().enumerate() {
        if c == b'_' {
            if prev_us || i == t.len() - 1 {
                return None;
            }
            prev_us = true;
            continue;
        }
        let d = (c as char).to_digit(base)?;
        n = n.checked_mul(base as i128)?.checked_add(d as i128)?;
        prev_us = false;
        any = true;
    }
    if !any {
        return None;
    }
    Some(if neg { -n } else { n })
}

/// int(s)'s ValueError: "invalid literal for int() with base 10: 'x'".
pub fn invalid_literal(s: &str) -> super::err::PyErr {
    super::err::PyErr::new("ValueError", format!("invalid literal for int() with base 10: {}", super::json::str_repr(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints() {
        let a = PyInt::parse_str(" 1_000 ").unwrap();
        assert_eq!(a.to_string(), "1000");
        assert_eq!(PyInt::parse_str("\u{663}").unwrap().to_string(), "3");
        assert!(PyInt::parse_str("1__0").is_err());
        assert!(PyInt::parse_str("_1").is_err());
        assert_eq!(PyInt::parse_str("-0").unwrap().to_string(), "0");
        let big = PyInt::parse_str("123456789012345678901234567890").unwrap();
        assert_eq!(big.to_string(), "123456789012345678901234567890");
        assert_eq!(big.sub(&big).to_string(), "0");
        assert_eq!(PyInt::from_i64(255).fmt_02x(), "FF");
        assert_eq!(PyInt::from_i64(5).fmt_02x(), "05");
        assert_eq!(PyInt::from_i64(-5).fmt_02x(), "-5");
        assert_eq!(PyInt::from_i64(-0x1F).fmt_02x(), "-1F");
        assert_eq!(PyInt::from_f64(1e20).unwrap().to_string(), "100000000000000000000");
        assert_eq!(PyInt::from_f64(-0.5).unwrap().to_string(), "0");
        assert_eq!(PyInt::from_i64(-7).add(&PyInt::from_i64(3)).to_string(), "-4");
    }

    #[test]
    fn floats() {
        assert_eq!(format!("{:.1}", 0.25), "0.2");
        assert_eq!(format!("{:.0}", 2.5), "2");
        assert_eq!(format!("{:.2}", 0.125), "0.12");
        assert_eq!(parse_float_str(" 1_0.5 ").unwrap(), 10.5);
        assert!(parse_float_str("1__0").is_err());
        assert!(parse_float_str("0x10").is_err());
        assert!(parse_float_str("inf").unwrap().is_infinite());
    }
}
