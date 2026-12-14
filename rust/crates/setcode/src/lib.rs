//! core/setcode.py: settings codes. A route and its settings as
//! "D5-" + version + payload + check in Crockford base 32, and back. The
//! settings are exactly community's shared-result whitelist (SET_KEYS and
//! its ranges); decode() never trusts the bits - every value goes through
//! community::clean_settings, and a value outside its range is refused,
//! not clipped. The layout is described in the Python twin's docstring.

use dlss5_core::py::int::PyInt;
use dlss5_core::py::json::{Dict, J};
use dlss5_dlss::community::{clean_settings, SET_KEYS, SET_TAGS};

pub const PREFIX: &str = "D5-";
pub const VERSION: usize = 1;
pub const ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Frozen here, not taken from the route list: a code must still decode
/// after that list is reordered. Append only.
pub const ROUTES: [&str; 11] = [
    "renodx", "native", "upstream", "optiscaler", "bridge", "feeder", "standalone", "remix", "uplift", "amd", "foveated",
];
/// The OptiScaler builds, the common tags. Append only.
pub const TAGS: [&str; 5] = ["y4my4my4m", "wilsjo2", "wilsjo2-mfg", "janblade", "jlrouzies"];
pub const TAG_ALPHABET: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._+-() ";
const CHECK_CHARS: usize = 3;
const MAX_LEN: usize = 120;

pub const NOT_A_CODE: &str = "That is not a settings code - a code starts with D5-.";
pub const NEWER: &str = "That code was made by a newer version of DLSS5-Autopilot - update to use it.";
pub const TYPO: &str = "A character in the code is wrong or missing - check it against the original.";
pub const NO_ROUTE: &str = "That code names a route this version does not have.";
pub const OUT_OF_RANGE: &str = "That code holds a setting outside what DLSS5-Autopilot allows.";

fn width(key: &str) -> usize {
    match key {
        "fg" => 1,
        "pr" => 6,
        "wa" => 7,
        _ => 4, // mv, pa, st
    }
}

fn low(key: &str) -> i64 {
    match key {
        "pa" => 1,
        "wa" => 25,
        _ => 0,
    }
}

#[derive(Default)]
struct Bits {
    bits: Vec<u8>,
    at: usize,
}

impl Bits {
    fn put(&mut self, value: u64, width: usize) {
        for i in (0..width).rev() {
            self.bits.push(((value >> i) & 1) as u8);
        }
    }

    fn take(&mut self, width: usize) -> Result<u64, &'static str> {
        if self.at + width > self.bits.len() {
            return Err(TYPO);
        }
        let mut v = 0u64;
        for &b in &self.bits[self.at..self.at + width] {
            v = (v << 1) | b as u64;
        }
        self.at += width;
        Ok(v)
    }
}

fn bit_length(n: u64) -> usize {
    (64 - n.leading_zeros()) as usize
}

fn put_tag(b: &mut Bits, tag: &str) {
    if let Some(i) = TAGS.iter().position(|t| *t == tag) {
        b.put(0, 2);
        b.put(i as u64, 5);
        return;
    }
    let parts: Vec<&str> = tag.split('.').collect();
    let canon = |p: &str| {
        !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) && (p == "0" || !p.starts_with('0')) && p.len() <= 5 && p.parse::<u64>().map(|n| n < 1 << 15).unwrap_or(false)
    };
    if (1..=4).contains(&parts.len()) && parts.iter().all(|p| canon(p)) {
        b.put(1, 2);
        b.put(parts.len() as u64 - 1, 2);
        for p in parts {
            let n: u64 = p.parse().unwrap_or(0);
            b.put(bit_length(n) as u64, 4);
            b.put(n, bit_length(n));
        }
        return;
    }
    b.put(2, 2);
    b.put(tag.chars().count() as u64, 6);
    for c in tag.chars() {
        b.put(TAG_ALPHABET.find(c).unwrap_or(0) as u64, 7);
    }
}

fn take_tag(b: &mut Bits) -> Result<String, &'static str> {
    match b.take(2)? {
        0 => {
            let i = b.take(5)? as usize;
            TAGS.get(i).map(|t| t.to_string()).ok_or(NEWER)
        }
        1 => {
            let n = b.take(2)? + 1;
            let mut parts = Vec::new();
            for _ in 0..n {
                let w = b.take(4)? as usize;
                parts.push(b.take(w)?.to_string());
            }
            Ok(parts.join("."))
        }
        2 => {
            let n = b.take(6)?;
            let mut out = String::new();
            for _ in 0..n {
                let i = b.take(7)? as usize;
                out.push(TAG_ALPHABET.chars().nth(i).ok_or(OUT_OF_RANGE)?);
            }
            Ok(out)
        }
        _ => Err(NEWER),
    }
}

fn chars(bits: &[u8]) -> String {
    let mut v = bits.to_vec();
    while !v.len().is_multiple_of(5) {
        v.push(0);
    }
    let a = ALPHABET.as_bytes();
    v.chunks(5).map(|c| a[c.iter().fold(0usize, |acc, &x| (acc << 1) | x as usize)] as char).collect()
}

fn check(body: &str) -> String {
    let n = crc32fast::hash(body.as_bytes()) & ((1u32 << (5 * CHECK_CHARS)) - 1);
    let a = ALPHABET.as_bytes();
    (0..CHECK_CHARS).map(|i| a[((n >> (5 * (CHECK_CHARS - 1 - i))) & 31) as usize] as char).collect()
}

/// The code for `route` with `settings` (checked by clean_settings: a key
/// that does not pass is left out). Err(NO_ROUTE) for a route without a code.
pub fn encode(route: &str, settings: Option<&J>) -> Result<String, &'static str> {
    let r = ROUTES.iter().position(|x| *x == route).ok_or(NO_ROUTE)?;
    let s = clean_settings(settings);
    let J::Dict(d) = &s else { return Err(NO_ROUTE) };
    let mut b = Bits::default();
    b.put(r as u64, 5);
    for key in SET_KEYS {
        b.put(d.get_str(key).is_some() as u64, 1);
    }
    for key in SET_KEYS {
        match d.get_str(key) {
            None => {}
            Some(J::Str(t)) if SET_TAGS.contains(&key) => put_tag(&mut b, t),
            Some(J::Bool(v)) => b.put(*v as u64, width(key)),
            Some(J::Int(i)) => b.put((i.to_i64().unwrap_or(0) - low(key)) as u64, width(key)),
            Some(_) => {}
        }
    }
    let body = format!("{}{}", &ALPHABET[VERSION..VERSION + 1], chars(&b.bits));
    Ok(format!("{PREFIX}{body}{}", check(&body)))
}

/// The code as the alphabet spells it: upper case, no hyphens or spaces
/// after the prefix, O as 0, I and L as 1. "" for anything else.
pub fn normal(code: Option<&str>) -> String {
    let Some(code) = code else { return String::new() };
    if code.chars().count() > MAX_LEN {
        return String::new();
    }
    // ASCII upper case only: a letter whose Unicode upper case is an ASCII
    // one (dotless i, long s) is a typo, not a character of the code
    let t: String = code.chars().filter(|c| !"- \t\r\n".contains(*c)).map(|c| c.to_ascii_uppercase()).collect();
    let Some(rest) = t.strip_prefix("D5") else { return String::new() };
    rest.chars()
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            x => x,
        })
        .collect()
}

/// (route, settings) out of a code, or the sentence for the person.
pub fn decode(code: Option<&str>) -> Result<(String, J), &'static str> {
    let t = normal(code);
    if t.is_empty() {
        return Err(NOT_A_CODE);
    }
    if t.chars().any(|c| !ALPHABET.contains(c)) || t.len() < 1 + CHECK_CHARS + 3 {
        return Err(TYPO);
    }
    let (body, chk) = t.split_at(t.len() - CHECK_CHARS);
    if check(body) != chk {
        return Err(TYPO);
    }
    let idx = |c: u8| ALPHABET.as_bytes().iter().position(|&a| a == c).unwrap_or(0);
    let ver = idx(body.as_bytes()[0]);
    if ver != VERSION {
        return Err(if ver > VERSION { NEWER } else { TYPO });
    }
    let mut b = Bits::default();
    for &c in &body.as_bytes()[1..] {
        b.put(idx(c) as u64, 5);
    }
    let r = b.take(5)? as usize;
    if r >= ROUTES.len() {
        return Err(NO_ROUTE);
    }
    let mut present = Vec::new();
    for key in SET_KEYS {
        if b.take(1)? == 1 {
            present.push(key);
        }
    }
    let mut raw = Dict::new();
    for key in &present {
        let v = if SET_TAGS.contains(key) {
            J::s(&take_tag(&mut b)?)
        } else if *key == "fg" {
            J::Bool(b.take(1)? == 1)
        } else {
            J::Int(PyInt::from_i64(b.take(width(key))? as i64 + low(key)))
        };
        raw.set(J::s(key), v);
    }
    let rest = &b.bits[b.at..];
    if rest.len() >= 5 || rest.contains(&1) {
        return Err(TYPO);
    }
    let n = raw.len();
    let s = clean_settings(Some(&J::Dict(raw)));
    match &s {
        J::Dict(d) if d.len() == n => Ok((ROUTES[r].to_string(), s)),
        _ => Err(OUT_OF_RANGE),
    }
}
