//! A JSON value the way Python's json module holds it: ints of any size,
//! NaN and Infinity, lone surrogates from \u escapes, dicts in insertion
//! order with the last duplicate key winning in the first one's place -
//! and json.loads (CPython 3.13's C scanner, error text included),
//! json.dumps, repr() and truthiness to go with it. settings.json is
//! written by this tool and read back after hand edits; serde_json reads
//! some of those files differently from json.loads, so the parse is done
//! here.
//!
//! loads_value() is the same parse handed back as serde_json values, for
//! code that holds JSON that way. serde_json cannot hold NaN, Infinity, a
//! float that overflows to inf or a lone surrogate, so there the first
//! three are refused and the last becomes U+FFFD; integers past 64 bits
//! become floats.

use std::cmp::Ordering;
use std::collections::HashMap;
use serde_json::{Map, Number, Value};

use super::err::{PyErr, PyResult};
use super::int::PyInt;
pub use super::repr::float_repr;

#[derive(Clone, Debug)]
pub enum J {
    Null,
    Bool(bool),
    Int(PyInt),
    Float(f64),
    Str(String),
    List(Vec<J>),
    Dict(Dict),
}

/// A dict: keys are JSON scalars, compared the way Python hashes them
/// (1 == 1.0 == True). Insertion order.
#[derive(Clone, Debug, Default)]
pub struct Dict(pub Vec<(J, J)>);

/// A lone surrogate (from a "\udc80" escape) has no Rust char; it is held
/// as a Plane 16 private-use character, U+100000 + (u - 0xD800).
pub const SURR_BASE: u32 = 0x10_0000;

pub fn is_surrogate_char(c: char) -> bool {
    let u = c as u32;
    (SURR_BASE..SURR_BASE + 0x800).contains(&u)
}

fn surrogate_char(u: u32) -> char {
    char::from_u32(SURR_BASE + (u - 0xD800)).unwrap()
}

/// The Python exception class the caller should report.
pub type ErrCls = &'static str;

impl Dict {
    pub fn new() -> Self {
        Dict(Vec::new())
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn pos(&self, k: &J) -> Option<usize> {
        self.0.iter().position(|(x, _)| key_eq(x, k))
    }
    pub fn get(&self, k: &J) -> Option<&J> {
        self.pos(k).map(|i| &self.0[i].1)
    }
    pub fn get_str(&self, k: &str) -> Option<&J> {
        self.0.iter().find(|(x, _)| matches!(x, J::Str(s) if s == k)).map(|(_, v)| v)
    }
    /// d[k] = v: an existing key keeps its place and its own key object.
    pub fn set(&mut self, k: J, v: J) {
        match self.pos(&k) {
            Some(i) => self.0[i].1 = v,
            None => self.0.push((k, v)),
        }
    }
    pub fn pop(&mut self, k: &J) -> Option<J> {
        self.pos(k).map(|i| self.0.remove(i).1)
    }
}

/// Is this value usable as a dict key (hashable)?
pub fn hashable(k: &J) -> bool {
    !matches!(k, J::List(_) | J::Dict(_))
}

/// Dict-key equality: Python's == restricted to hashable scalars.
pub fn key_eq(a: &J, b: &J) -> bool {
    match (a, b) {
        (J::Str(x), J::Str(y)) => x == y,
        (J::Null, J::Null) => true,
        _ => num_eq(a, b).unwrap_or(false),
    }
}

fn as_num(v: &J) -> Option<Num<'_>> {
    match v {
        J::Bool(b) => Some(Num::I(PyInt::from_i64(*b as i64))),
        J::Int(i) => Some(Num::IR(i)),
        J::Float(f) => Some(Num::F(*f)),
        _ => None,
    }
}

enum Num<'a> {
    I(PyInt),
    IR(&'a PyInt),
    F(f64),
}

fn int_eq_float(i: &PyInt, f: f64) -> bool {
    if !f.is_finite() || f.fract() != 0.0 {
        return false;
    }
    PyInt::from_f64(f).map(|x| x == *i).unwrap_or(false)
}

/// Some(a == b) when both are numbers.
fn num_eq(a: &J, b: &J) -> Option<bool> {
    let (x, y) = (as_num(a)?, as_num(b)?);
    let ir = |n: &Num| -> Option<PyInt> {
        match n {
            Num::I(i) => Some(i.clone()),
            Num::IR(i) => Some((*i).clone()),
            Num::F(_) => None,
        }
    };
    Some(match (&x, &y) {
        (Num::F(p), Num::F(q)) => p == q,
        (Num::F(p), _) => int_eq_float(&ir(&y).unwrap(), *p),
        (_, Num::F(q)) => int_eq_float(&ir(&x).unwrap(), *q),
        _ => ir(&x) == ir(&y),
    })
}

/// Python ==.
pub fn py_eq(a: &J, b: &J) -> bool {
    if let Some(r) = num_eq(a, b) {
        return r;
    }
    match (a, b) {
        (J::Null, J::Null) => true,
        (J::Str(x), J::Str(y)) => x == y,
        (J::List(x), J::List(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q)),
        (J::Dict(x), J::Dict(y)) => {
            x.len() == y.len()
                && x.0.iter().all(|(k, v)| y.get(k).map(|w| py_eq(v, w)).unwrap_or(false))
        }
        _ => false,
    }
}

impl J {
    pub fn truthy(&self) -> bool {
        match self {
            J::Null => false,
            J::Bool(b) => *b,
            J::Int(i) => !i.is_zero(),
            J::Float(f) => *f != 0.0,
            J::Str(s) => !s.is_empty(),
            J::List(l) => !l.is_empty(),
            J::Dict(d) => !d.is_empty(),
        }
    }

    pub fn s(v: &str) -> J {
        J::Str(v.to_string())
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            J::Str(s) => Some(s),
            _ => None,
        }
    }

    /// `for x in v`: a str yields its characters, a dict its keys.
    pub fn iter_py(&self) -> Result<Vec<J>, ErrCls> {
        match self {
            J::Str(s) => Ok(s.chars().map(|c| J::Str(c.to_string())).collect()),
            J::List(l) => Ok(l.clone()),
            J::Dict(d) => Ok(d.0.iter().map(|(k, _)| k.clone()).collect()),
            _ => Err("TypeError"),
        }
    }

    /// int(v)
    pub fn to_int(&self) -> Result<PyInt, ErrCls> {
        match self {
            J::Bool(b) => Ok(PyInt::from_i64(*b as i64)),
            J::Int(i) => Ok(i.clone()),
            J::Float(f) => PyInt::from_f64(*f),
            J::Str(s) => PyInt::parse_str(s),
            _ => Err("TypeError"),
        }
    }

    /// float(v)
    pub fn to_float(&self) -> Result<f64, ErrCls> {
        match self {
            J::Bool(b) => Ok(*b as i64 as f64),
            J::Int(i) => i.to_f64().ok_or("OverflowError"),
            J::Float(f) => Ok(*f),
            J::Str(s) => super::int::parse_float_str(s),
            _ => Err("TypeError"),
        }
    }

    /// dict(v), for what dict() accepts out of a JSON file.
    pub fn to_dict(&self) -> Result<Dict, ErrCls> {
        match self {
            J::Dict(d) => Ok(d.clone()),
            J::List(_) | J::Str(_) => {
                let mut d = Dict::new();
                for item in self.iter_py()? {
                    let pair = match &item {
                        J::List(_) | J::Str(_) | J::Dict(_) => item.iter_py()?,
                        _ => return Err("TypeError"),
                    };
                    if pair.len() != 2 {
                        return Err("ValueError");
                    }
                    if !hashable(&pair[0]) {
                        return Err("TypeError");
                    }
                    let mut it = pair.into_iter();
                    let k = it.next().unwrap();
                    let v = it.next().unwrap();
                    d.set(k, v);
                }
                Ok(d)
            }
            _ => Err("TypeError"),
        }
    }

    /// Python ordering of two numbers, None when they are not both numbers.
    pub fn num_cmp(&self, o: &J) -> Option<Ordering> {
        match (self.to_num_f_or_int(), o.to_num_f_or_int()) {
            (Some(NumK::I(a)), Some(NumK::I(b))) => Some(a.cmp(&b)),
            (Some(NumK::F(a)), Some(NumK::F(b))) => a.partial_cmp(&b),
            (Some(NumK::I(a)), Some(NumK::F(b))) => cmp_int_float(&a, b),
            (Some(NumK::F(a)), Some(NumK::I(b))) => cmp_int_float(&b, a).map(Ordering::reverse),
            _ => None,
        }
    }

    fn to_num_f_or_int(&self) -> Option<NumK> {
        match self {
            J::Bool(b) => Some(NumK::I(PyInt::from_i64(*b as i64))),
            J::Int(i) => Some(NumK::I(i.clone())),
            J::Float(f) => Some(NumK::F(*f)),
            _ => None,
        }
    }
}

enum NumK {
    I(PyInt),
    F(f64),
}

/// Exact comparison of an int with a float, as Python does it.
pub fn cmp_int_float(i: &PyInt, f: f64) -> Option<Ordering> {
    if f.is_nan() {
        return None;
    }
    if f.is_infinite() {
        return Some(if f > 0.0 { Ordering::Less } else { Ordering::Greater });
    }
    let fl = PyInt::from_f64(f.floor()).ok()?;
    match i.cmp(&fl) {
        Ordering::Equal => Some(if f.fract() != 0.0 { Ordering::Less } else { Ordering::Equal }),
        o => Some(o),
    }
}

// ------------------------------------------------------------------ loads

/// How deep json.loads nests before RecursionError: 2998 on CPython 3.13
/// (measured for arrays, objects and both mixed, at the top of a script
/// and 200 Python calls down - the C scanner's own count, not the stack).
pub const MAX_DEPTH: usize = 2998;

#[derive(Debug, PartialEq, Eq)]
pub enum LoadErr {
    Value,
    Recursion,
}

/// What the two front doors differ in.
#[derive(Clone, Copy)]
struct Mode {
    /// loads_value(): refuse what serde_json cannot hold
    serde: bool,
    max_depth: usize,
}

fn errmsg(msg: &str, s: &[char], pos: usize) -> PyErr {
    let before = &s[..pos.min(s.len())];
    let lineno = before.iter().filter(|c| **c == '\n').count() + 1;
    let colno = match before.iter().rposition(|c| *c == '\n') {
        Some(i) => pos - i,
        None => pos + 1,
    };
    PyErr::new("JSONDecodeError", format!("{msg}: line {lineno} column {colno} (char {pos})"))
}

enum Fail {
    /// StopIteration(idx): becomes "Expecting value" at the top
    Stop(usize),
    Err(PyErr),
}

type Scan<T> = Result<T, Fail>;

struct P<'a> {
    s: &'a [char],
    depth: usize,
    mode: Mode,
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// json.loads(text)
pub fn loads(text: &str) -> Result<J, LoadErr> {
    match parse(text, Mode { serde: false, max_depth: MAX_DEPTH }) {
        Ok(v) => Ok(v),
        Err(e) if e.cls == "RecursionError" => Err(LoadErr::Recursion),
        Err(_) => Err(LoadErr::Value),
    }
}

/// json.loads(text) as serde_json values, with JSONDecodeError's own text
/// ("Expecting value: line 1 column 1 (char 0)"), because a captive
/// portal's HTML page answered with 200 ends up inside a message the user
/// reads (resolve_reshade's "GitHub tags: ...").
pub fn loads_value(text: &str) -> Result<Value, PyErr> {
    match parse_with(text, Mode { serde: true, max_depth: MAX_DEPTH }, |v| to_serde(&v)) {
        Err(e) if e.cls == "RecursionError" => Err(recursion_err(text)),
        r => r,
    }
}

fn parse(text: &str, mode: Mode) -> Result<J, PyErr> {
    parse_with(text, mode, |v| v)
}

/// Parse, then `then` on the result, both on a thread with room when the
/// text nests deep (to_serde recurses as deep as the parse did).
fn parse_with<T: Send + 'static>(text: &str, mode: Mode, then: fn(J) -> T) -> Result<T, PyErr> {
    // Deep nesting would overflow a 1 MB main-thread stack long before
    // Python's own limit; such text is parsed on a thread with room.
    let mut depth = 0usize;
    let mut most = 0usize;
    for b in text.bytes() {
        match b {
            b'[' | b'{' => {
                depth += 1;
                most = most.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    if most > 200 {
        let t = text.to_string();
        return std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || parse_here(&t, mode).map(then))
            .ok()
            .and_then(|h| h.join().ok())
            .unwrap_or_else(|| Err(recursion()));
    }
    parse_here(text, mode).map(then)
}

fn recursion() -> PyErr {
    PyErr::new("RecursionError", "maximum recursion depth exceeded while decoding a JSON object from a unicode string")
}

fn parse_here(text: &str, mode: Mode) -> Result<J, PyErr> {
    let s: Vec<char> = text.chars().collect();
    if s.first() == Some(&'\u{feff}') {
        return Err(errmsg("Unexpected UTF-8 BOM (decode using utf-8-sig)", &s, 0));
    }
    let mut p = P { s: &s, depth: 0, mode };
    let start = p.skip(0);
    let (v, end) = match p.scan(start) {
        Ok(x) => x,
        Err(Fail::Stop(i)) => return Err(errmsg("Expecting value", &s, i)),
        Err(Fail::Err(e)) => return Err(e),
    };
    let end = p.skip(end);
    if end != s.len() {
        return Err(errmsg("Extra data", &s, end));
    }
    Ok(v)
}

impl P<'_> {
    fn at(&self, i: usize) -> Option<char> {
        self.s.get(i).copied()
    }
    fn skip(&self, mut i: usize) -> usize {
        while i < self.s.len() && is_ws(self.s[i]) {
            i += 1;
        }
        i
    }
    fn err(&self, msg: &str, pos: usize) -> Fail {
        Fail::Err(errmsg(msg, self.s, pos))
    }

    /// A constant serde_json cannot hold: refused there, a float here.
    fn constant(&self, idx: usize, f: f64, what: &str, len: usize) -> Scan<(J, usize)> {
        if self.mode.serde {
            return Err(self.err(&format!("{what} is not supported by the port"), idx));
        }
        Ok((J::Float(f), idx + len))
    }

    fn scan(&mut self, idx: usize) -> Scan<(J, usize)> {
        let Some(c) = self.at(idx) else { return Err(Fail::Stop(idx)) };
        match c {
            '"' => {
                let (s, end) = self.string(idx + 1)?;
                Ok((J::Str(s), end))
            }
            '{' => self.nest(|p| p.object(idx + 1)),
            '[' => self.nest(|p| p.array(idx + 1)),
            'n' if self.word(idx, "null") => Ok((J::Null, idx + 4)),
            't' if self.word(idx, "true") => Ok((J::Bool(true), idx + 4)),
            'f' if self.word(idx, "false") => Ok((J::Bool(false), idx + 5)),
            'N' if self.word(idx, "NaN") => self.constant(idx, f64::NAN, "NaN", 3),
            'I' if self.word(idx, "Infinity") => self.constant(idx, f64::INFINITY, "Infinity", 8),
            '-' if self.word(idx, "-Infinity") => self.constant(idx, f64::NEG_INFINITY, "Infinity", 9),
            _ => self.number(idx),
        }
    }

    fn nest(&mut self, f: impl FnOnce(&mut Self) -> Scan<(J, usize)>) -> Scan<(J, usize)> {
        self.depth += 1;
        if self.depth > self.mode.max_depth {
            return Err(Fail::Err(recursion()));
        }
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn word(&self, idx: usize, w: &str) -> bool {
        let n = w.chars().count();
        idx + n <= self.s.len() && self.s[idx..idx + n].iter().copied().eq(w.chars())
    }

    fn number(&self, start: usize) -> Scan<(J, usize)> {
        let s = self.s;
        let end_idx = s.len() as isize - 1;
        let mut idx = start as isize;
        let dig = |i: isize| i >= 0 && i <= end_idx && s[i as usize].is_ascii_digit();
        if s[idx as usize] == '-' {
            idx += 1;
            if idx > end_idx {
                return Err(Fail::Stop(start));
            }
        }
        let c = s[idx as usize];
        if ('1'..='9').contains(&c) {
            idx += 1;
            while dig(idx) {
                idx += 1;
            }
        } else if c == '0' {
            idx += 1;
        } else {
            return Err(Fail::Stop(start));
        }
        let mut is_float = false;
        if idx < end_idx && s[idx as usize] == '.' && dig(idx + 1) {
            is_float = true;
            idx += 2;
            while dig(idx) {
                idx += 1;
            }
        }
        if idx < end_idx && matches!(s[idx as usize], 'e' | 'E') {
            let e_start = idx;
            idx += 1;
            if idx < end_idx && matches!(s[idx as usize], '-' | '+') {
                idx += 1;
            }
            while dig(idx) {
                idx += 1;
            }
            if dig(idx - 1) {
                is_float = true;
            } else {
                idx = e_start;
            }
        }
        let text: String = s[start..idx as usize].iter().collect();
        let v = if is_float {
            let f: f64 = text.parse().unwrap_or(f64::INFINITY);
            if self.mode.serde && !f.is_finite() {
                return Err(self.err("a float that overflows is not supported by the port", start));
            }
            J::Float(f)
        } else {
            let (neg, d) = match text.strip_prefix('-') {
                Some(d) => (true, d),
                None => (false, text.as_str()),
            };
            // int() of the digits: past 4300 of them Python raises ValueError
            if !self.mode.serde && d.len() > super::int::MAX_STR_DIGITS {
                return Err(Fail::Err(PyErr::new("ValueError", "Exceeds the limit (4300 digits) for integer string conversion")));
            }
            J::Int(PyInt::from_digits(neg, d))
        };
        Ok((v, idx as usize))
    }

    /// scanstring: `end` is just past the opening quote.
    fn string(&self, end: usize) -> Scan<(String, usize)> {
        let s = self.s;
        let len = s.len();
        let begin = end - 1;
        let mut out = String::new();
        let mut end = end;
        loop {
            let mut c: char = '\0';
            let mut next = end;
            while next < len {
                c = s[next];
                if c == '"' || c == '\\' {
                    break;
                } else if (c as u32) <= 0x1f {
                    return Err(self.err("Invalid control character at", next));
                }
                next += 1;
            }
            if next >= len || (c != '"' && c != '\\') {
                return Err(self.err("Unterminated string starting at", begin));
            }
            out.extend(&s[end..next]);
            next += 1;
            if c == '"' {
                return Ok((out, next));
            }
            if next == len {
                return Err(self.err("Unterminated string starting at", begin));
            }
            let c = s[next];
            if c != 'u' {
                end = next + 1;
                let r = match c {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => return Err(self.err("Invalid \\escape", end - 2)),
                };
                out.push(r);
            } else {
                next += 1;
                end = next + 4;
                if end >= len {
                    return Err(self.err("Invalid \\uXXXX escape", next - 1));
                }
                let hex = |from: usize, to: usize| -> Scan<u32> {
                    let mut v = 0u32;
                    for &h in &s[from..to] {
                        match h.to_digit(16) {
                            Some(d) if h.is_ascii() => v = v * 16 + d,
                            _ => return Err(self.err("Invalid \\uXXXX escape", to - 5)),
                        }
                    }
                    Ok(v)
                };
                let mut u = hex(next, end)?;
                if (0xd800..0xdc00).contains(&u) && end + 6 < len && s[end] == '\\' && s[end + 1] == 'u' {
                    let u2 = hex(end + 2, end + 6)?;
                    if (0xdc00..0xe000).contains(&u2) {
                        u = 0x10000 + ((u - 0xd800) << 10) + (u2 - 0xdc00);
                        end += 6;
                    }
                }
                out.push(match char::from_u32(u) {
                    Some(ch) => ch,
                    None if self.mode.serde => '\u{fffd}',
                    None => surrogate_char(u),
                });
            }
        }
    }

    fn object(&mut self, idx: usize) -> Scan<(J, usize)> {
        let mut d: Vec<(J, J)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut idx = self.skip(idx);
        if self.at(idx) != Some('}') {
            loop {
                if self.at(idx) != Some('"') {
                    return Err(self.err("Expecting property name enclosed in double quotes", idx));
                }
                let (key, next) = self.string(idx + 1)?;
                idx = self.skip(next);
                if self.at(idx) != Some(':') {
                    return Err(self.err("Expecting ':' delimiter", idx));
                }
                idx = self.skip(idx + 1);
                let (val, next) = self.scan(idx)?;
                match at.get(&key) {
                    Some(&p) => d[p].1 = val,
                    None => {
                        at.insert(key.clone(), d.len());
                        d.push((J::Str(key), val));
                    }
                }
                idx = self.skip(next);
                if self.at(idx) == Some('}') {
                    break;
                }
                if self.at(idx) != Some(',') {
                    return Err(self.err("Expecting ',' delimiter", idx));
                }
                let comma = idx;
                idx = self.skip(idx + 1);
                if self.at(idx) == Some('}') {
                    return Err(self.err("Illegal trailing comma before end of object", comma));
                }
            }
        }
        Ok((J::Dict(Dict(d)), idx + 1))
    }

    fn array(&mut self, idx: usize) -> Scan<(J, usize)> {
        let mut v = Vec::new();
        let mut idx = self.skip(idx);
        if self.at(idx) != Some(']') {
            loop {
                let (val, next) = self.scan(idx)?;
                v.push(val);
                idx = self.skip(next);
                if self.at(idx) == Some(']') {
                    break;
                }
                if self.at(idx) != Some(',') {
                    return Err(self.err("Expecting ',' delimiter", idx));
                }
                let comma = idx;
                idx = self.skip(idx + 1);
                if self.at(idx) == Some(']') {
                    return Err(self.err("Illegal trailing comma before end of array", comma));
                }
            }
        }
        Ok((J::List(v), idx + 1))
    }
}

/// A parsed value as serde_json holds it (loads_value's side): ints past
/// 64 bits become floats, as serde_json's own parser makes them.
pub fn to_serde(v: &J) -> Value {
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::Int(i) => {
            if let Some(x) = i.to_i64() {
                Value::Number(x.into())
            } else if let Ok(u) = i.to_string().parse::<u64>() {
                Value::Number(u.into())
            } else {
                let f: f64 = i.to_string().parse().unwrap_or(0.0);
                Value::Number(Number::from_f64(f).unwrap_or_else(|| 0.into()))
            }
        }
        J::Float(f) => Number::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
        J::Str(s) => Value::String(s.clone()),
        J::List(l) => Value::Array(l.iter().map(to_serde).collect()),
        J::Dict(d) => {
            let mut m = Map::new();
            for (k, x) in &d.0 {
                if let J::Str(k) = k {
                    m.insert(k.clone(), to_serde(x));
                }
            }
            Value::Object(m)
        }
    }
}

// ------------------------------------------------------------------ dumps

fn float_json(f: f64) -> String {
    if f.is_nan() {
        "NaN".into()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else {
        float_repr(f)
    }
}

/// json.dumps(v, separators=(",", ":"), sort_keys=True)
pub fn dumps_compact_sorted(v: &J) -> PyResult<String> {
    fn go(v: &J, out: &mut String) -> PyResult<()> {
        match v {
            J::Null => out.push_str("null"),
            J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            J::Int(i) => out.push_str(&i.to_string()),
            J::Float(f) => out.push_str(&float_json(*f)),
            J::Str(x) => out.push_str(&encode_str(x, true)),
            J::List(l) => {
                out.push('[');
                for (n, x) in l.iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    go(x, out)?;
                }
                out.push(']');
            }
            J::Dict(d) => {
                let mut keys: Vec<&(J, J)> = d.0.iter().collect();
                if keys.iter().any(|(k, _)| !matches!(k, J::Str(_))) {
                    return Err(PyErr::new("TypeError", "'<' not supported"));
                }
                keys.sort_by(|a, b| a.0.as_str().unwrap().cmp(b.0.as_str().unwrap()));
                out.push('{');
                for (n, (k, x)) in keys.iter().enumerate() {
                    if n > 0 {
                        out.push(',');
                    }
                    out.push_str(&encode_str(k.as_str().unwrap(), true));
                    out.push(':');
                    go(x, out)?;
                }
                out.push('}');
            }
        }
        Ok(())
    }
    let mut out = String::new();
    go(v, &mut out)?;
    Ok(out)
}


fn push_u(out: &mut String, u: u32) {
    out.push_str(&format!("\\u{u:04x}"));
}

/// json's string encoder, ensure_ascii on or off.
pub fn encode_str(s: &str, ascii: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => push_u(&mut out, c as u32),
            c if ascii && is_surrogate_char(c) => push_u(&mut out, c as u32 - SURR_BASE + 0xD800),
            c if ascii && (c as u32) > 0x7e => {
                let u = c as u32;
                if u >= 0x10000 {
                    let v = u - 0x10000;
                    push_u(&mut out, 0xD800 | (v >> 10));
                    push_u(&mut out, 0xDC00 | (v & 0x3FF));
                } else {
                    push_u(&mut out, u);
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// json.dumps(v, ensure_ascii=ascii, indent=indent). Err("TypeError") for
/// a dict key json cannot write.
pub fn dumps(v: &J, indent: Option<usize>, ascii: bool) -> Result<String, ErrCls> {
    let mut out = String::new();
    dump_into(v, indent, ascii, 0, &mut out)?;
    Ok(out)
}

fn key_text(k: &J) -> Result<String, ErrCls> {
    Ok(match k {
        J::Str(s) => s.clone(),
        J::Float(f) => float_json(*f),
        J::Bool(true) => "true".into(),
        J::Bool(false) => "false".into(),
        J::Null => "null".into(),
        J::Int(i) => i.to_string(),
        _ => return Err("TypeError"),
    })
}

fn dump_into(v: &J, indent: Option<usize>, ascii: bool, level: usize, out: &mut String) -> Result<(), ErrCls> {
    match v {
        J::Null => out.push_str("null"),
        J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        J::Int(i) => out.push_str(&i.to_string()),
        J::Float(f) => out.push_str(&float_json(*f)),
        J::Str(s) => out.push_str(&encode_str(s, ascii)),
        J::List(l) => {
            if l.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            let (nl, sep) = seps(indent, level + 1);
            out.push_str(&nl);
            for (n, x) in l.iter().enumerate() {
                if n > 0 {
                    out.push_str(&sep);
                }
                dump_into(x, indent, ascii, level + 1, out)?;
            }
            out.push_str(&seps(indent, level).0);
            out.push(']');
        }
        J::Dict(d) => {
            if d.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push('{');
            let (nl, sep) = seps(indent, level + 1);
            out.push_str(&nl);
            for (n, (k, x)) in d.0.iter().enumerate() {
                if n > 0 {
                    out.push_str(&sep);
                }
                out.push_str(&encode_str(&key_text(k)?, ascii));
                out.push_str(": ");
                dump_into(x, indent, ascii, level + 1, out)?;
            }
            out.push_str(&seps(indent, level).0);
            out.push('}');
        }
    }
    Ok(())
}

/// (newline+indent at this level, item separator)
fn seps(indent: Option<usize>, level: usize) -> (String, String) {
    match indent {
        Some(n) => {
            let nl = format!("\n{}", " ".repeat(n * level));
            (nl.clone(), format!(",{nl}"))
        }
        None => (String::new(), ", ".into()),
    }
}

// ------------------------------------------------------------------ repr

/// repr(str); a lone surrogate prints as the \udXXX it stands for.
pub fn str_repr(s: &str) -> String {
    super::repr::repr_str_with(s, |c| is_surrogate_char(c).then(|| c as u32 - SURR_BASE + 0xD800))
}

/// repr(v)
pub fn repr(v: &J) -> String {
    match v {
        J::Null => "None".into(),
        J::Bool(b) => if *b { "True".into() } else { "False".into() },
        J::Int(i) => i.to_string(),
        J::Float(f) => float_repr(*f),
        J::Str(s) => str_repr(s),
        J::List(l) => format!("[{}]", l.iter().map(repr).collect::<Vec<_>>().join(", ")),
        J::Dict(d) => format!(
            "{{{}}}",
            d.0.iter().map(|(k, x)| format!("{}: {}", repr(k), repr(x))).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// str(v)
pub fn py_str(v: &J) -> String {
    match v {
        J::Str(s) => s.clone(),
        _ => repr(v),
    }
}

// ------------------------------------------------------- serde_json bridge

/// A request value, as Python's json.loads of the same line reads it.
pub fn from_serde(v: &serde_json::Value) -> J {
    use serde_json::Value as V;
    match v {
        V::Null => J::Null,
        V::Bool(b) => J::Bool(*b),
        V::Number(n) => {
            if let Some(i) = n.as_i64() {
                J::Int(PyInt::from_i64(i))
            } else if let Some(u) = n.as_u64() {
                J::Int(PyInt::from_digits(false, &u.to_string()))
            } else {
                J::Float(n.as_f64().unwrap_or(f64::NAN))
            }
        }
        V::String(s) => J::Str(s.clone()),
        V::Array(a) => J::List(a.iter().map(from_serde).collect()),
        V::Object(o) => {
            let mut d = Dict::new();
            for (k, x) in o {
                d.set(J::Str(k.clone()), from_serde(x));
            }
            J::Dict(d)
        }
    }
}

// ------------------------------------------------- Python's words around a value

impl J {
    /// type(v).__name__
    pub fn type_name(&self) -> &'static str {
        match self {
            J::Null => "NoneType",
            J::Bool(_) => "bool",
            J::Int(_) => "int",
            J::Float(_) => "float",
            J::Str(_) => "str",
            J::List(_) => "list",
            J::Dict(_) => "dict",
        }
    }
}

/// `for x in v`: the items, or "TypeError: 'int' object is not iterable".
pub fn iter_j(v: &J) -> PyResult<Vec<J>> {
    v.iter_py().map_err(|_| PyErr::new("TypeError", format!("'{}' object is not iterable", v.type_name())))
}

/// v.get(key), or the AttributeError of a value that is not a dict.
pub fn jget<'a>(v: &'a J, key: &str) -> PyResult<Option<&'a J>> {
    match v {
        J::Dict(d) => Ok(d.get_str(key)),
        _ => Err(PyErr::new("AttributeError", format!("'{}' object has no attribute 'get'", v.type_name()))),
    }
}

/// int(v), with Python's words.
pub fn int_of(v: &J) -> PyResult<PyInt> {
    match v {
        J::Float(f) if f.is_nan() => Err(PyErr::new("ValueError", "cannot convert float NaN to integer")),
        J::Float(f) if f.is_infinite() => Err(PyErr::new("OverflowError", "cannot convert float infinity to integer")),
        J::Str(s) => PyInt::parse_str(s).map_err(|_| super::int::invalid_literal(s)),
        J::Null | J::List(_) | J::Dict(_) => Err(PyErr::new(
            "TypeError",
            format!("int() argument must be a string, a bytes-like object or a real number, not '{}'", v.type_name()),
        )),
        _ => v.to_int().map_err(|c| PyErr::new(c, "")),
    }
}

/// json.loads(text) with the exception: JSONDecodeError (no text), or the
/// RecursionError json's scanner words.
pub fn loads_py(text: &str) -> PyResult<J> {
    match loads(text) {
        Ok(v) => Ok(v),
        Err(LoadErr::Value) => Err(PyErr::new("JSONDecodeError", "")),
        Err(LoadErr::Recursion) => Err(recursion_err(text)),
    }
}

fn lt_type_err(a: &J, b: &J) -> PyErr {
    PyErr::new("TypeError", format!("'<' not supported between instances of '{}' and '{}'", a.type_name(), b.type_name()))
}

/// a < b for two values, or Python's TypeError.
pub fn py_lt(a: &J, b: &J) -> PyResult<bool> {
    let num = |v: &J| matches!(v, J::Bool(_) | J::Int(_) | J::Float(_));
    if num(a) && num(b) {
        return Ok(a.num_cmp(b) == Some(Ordering::Less));
    }
    match (a, b) {
        (J::Str(x), J::Str(y)) => Ok(x.chars().lt(y.chars())),
        (J::List(x), J::List(y)) => {
            for (p, q) in x.iter().zip(y) {
                if !py_eq(p, q) {
                    return py_lt(p, q);
                }
            }
            Ok(x.len() < y.len())
        }
        _ => Err(lt_type_err(a, b)),
    }
}

// ------------------------------------------------------- json.loads(bytes)

fn surrogate(u: u32) -> char {
    char::from_u32(SURR_BASE + (u - 0xD800)).unwrap()
}

/// bytes.decode(enc, "surrogatepass") for what json.detect_encoding names.
pub fn decode_bytes(b: &[u8]) -> Option<String> {
    let units = |b: &[u8], n: usize, be: bool| -> Option<Vec<u32>> {
        if !b.len().is_multiple_of(n) {
            return None;
        }
        Some(
            b.chunks(n)
                .map(|c| {
                    let mut v = 0u32;
                    for i in 0..n {
                        let byte = if be { c[i] } else { c[n - 1 - i] } as u32;
                        v = (v << 8) | byte;
                    }
                    v
                })
                .collect(),
        )
    };
    let utf16 = |u: Vec<u32>| -> Option<String> {
        let mut s = String::new();
        let mut i = 0;
        while i < u.len() {
            let c = u[i];
            if (0xD800..0xDC00).contains(&c) && i + 1 < u.len() && (0xDC00..0xE000).contains(&u[i + 1]) {
                s.push(char::from_u32(0x10000 + ((c - 0xD800) << 10) + (u[i + 1] - 0xDC00))?);
                i += 2;
                continue;
            }
            s.push(if (0xD800..0xE000).contains(&c) { surrogate(c) } else { char::from_u32(c)? });
            i += 1;
        }
        Some(s)
    };
    let utf32 = |u: Vec<u32>| -> Option<String> {
        u.into_iter().map(|c| if (0xD800..0xE000).contains(&c) { Some(surrogate(c)) } else { char::from_u32(c) }).collect()
    };
    let starts = |p: &[u8]| b.starts_with(p);
    if starts(b"\x00\x00\xfe\xff") {
        return utf32(units(&b[4..], 4, true)?);
    }
    if starts(b"\xff\xfe\x00\x00") {
        return utf32(units(&b[4..], 4, false)?);
    }
    if starts(b"\xfe\xff") {
        return utf16(units(&b[2..], 2, true)?);
    }
    if starts(b"\xff\xfe") {
        return utf16(units(&b[2..], 2, false)?);
    }
    if starts(b"\xef\xbb\xbf") {
        return utf8_pass(&b[3..]);
    }
    if b.len() >= 4 {
        if b[0] == 0 {
            return if b[1] != 0 { utf16(units(b, 2, true)?) } else { utf32(units(b, 4, true)?) };
        }
        if b[1] == 0 {
            return if b[2] != 0 || b[3] != 0 { utf16(units(b, 2, false)?) } else { utf32(units(b, 4, false)?) };
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            return utf16(units(b, 2, true)?);
        }
        if b[1] == 0 {
            return utf16(units(b, 2, false)?);
        }
    }
    utf8_pass(b)
}

/// UTF-8 with surrogatepass: ED A0..BF xx is a lone surrogate.
fn utf8_pass(b: &[u8]) -> Option<String> {
    if let Ok(s) = std::str::from_utf8(b) {
        return Some(s.to_string());
    }
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        match std::str::from_utf8(&b[i..]) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(e) => {
                let ok = e.valid_up_to();
                out.push_str(std::str::from_utf8(&b[i..i + ok]).unwrap());
                i += ok;
                if i + 2 < b.len() && b[i] == 0xED && (0xA0..0xC0).contains(&b[i + 1]) && (0x80..0xC0).contains(&b[i + 2]) {
                    let u = 0xD000 | (((b[i + 1] & 0x3f) as u32) << 6) | (b[i + 2] & 0x3f) as u32;
                    out.push(surrogate(u));
                    i += 3;
                } else {
                    return None;
                }
            }
        }
    }
    Some(out)
}

/// json.loads(bytes): json.detect_encoding, then surrogatepass.
pub fn loads_bytes(b: &[u8]) -> Result<J, LoadErr> {
    let s = decode_bytes(b).ok_or(LoadErr::Value)?;
    loads(&s)
}

/// RecursionError as json's C scanner words it: the container that went
/// one level too deep names itself.
pub fn recursion_err(text: &str) -> PyErr {
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    let mut what = "array";
    for c in text.chars() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' | '{' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    what = if c == '[' { "array" } else { "object" };
                    break;
                }
            }
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    PyErr::new("RecursionError", format!("maximum recursion depth exceeded while decoding a JSON {what} from a unicode string"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprs() {
        for (f, want) in [(1e16, "1e+16"), (1e15, "1000000000000000.0"), (1e-5, "1e-05"),
                          (0.0001, "0.0001"), (1.5, "1.5"), (-2.0, "-2.0"), (1.5e300, "1.5e+300"),
                          (123.456, "123.456"), (5e-324, "5e-324")] {
            assert_eq!(float_repr(f), want);
        }
        assert_eq!(str_repr("it's"), "\"it's\"");
        assert_eq!(str_repr("a'\""), "'a\\'\"'");
    }

    #[test]
    fn roundtrip() {
        let v = loads("{\"a\": [1, 2.0, {}], \"a\": 3, \"b\": \"\\ud800x\\ud83d\\ude00\"}").unwrap();
        assert_eq!(dumps(&v, None, true).unwrap(), "{\"a\": 3, \"b\": \"\\ud800x\\ud83d\\ude00\"}");
        assert!(matches!(loads("[1,]"), Err(LoadErr::Value)));
        assert!(matches!(loads(&"[".repeat(5000)), Err(LoadErr::Recursion)));
        assert!(loads("01").is_err());
        assert!(loads("1.").is_err());
        assert!(matches!(loads("1e5").unwrap(), J::Float(_)));
    }

    fn msg(s: &str) -> String {
        loads_value(s).unwrap_err().msg
    }

    #[test]
    fn messages_like_cpython() {
        assert_eq!(msg("{\"a\":1,}"), "Illegal trailing comma before end of object: line 1 column 7 (char 6)");
        assert_eq!(msg("[1,]"), "Illegal trailing comma before end of array: line 1 column 3 (char 2)");
        assert_eq!(msg(""), "Expecting value: line 1 column 1 (char 0)");
        assert_eq!(msg("\"\\u12\""), "Invalid \\uXXXX escape: line 1 column 3 (char 2)");
        assert_eq!(msg(" \n [\n 1,\n x]"), "Expecting value: line 4 column 2 (char 10)");
        assert_eq!(msg("1."), "Extra data: line 1 column 2 (char 1)");
        assert_eq!(msg("{\"a\":}"), "Expecting value: line 1 column 6 (char 5)");
        assert_eq!(loads_value("[18446744073709551616, \"\\ud800\"]").unwrap(), serde_json::json!([1.8446744073709552e19, "\u{fffd}"]));
    }
}
