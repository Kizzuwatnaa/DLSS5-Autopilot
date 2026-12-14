//! What Python does to a value json.loads() handed it, for code that holds
//! JSON as serde_json values: .get(), [key], iteration, truthiness, ==, <,
//! a stable sort, str() and repr(), int() and float(), "{:.Nf}", and a dict
//! whose keys follow Python's equality (1 == 1.0 == True). The GitHub
//! answers the resolvers read are somebody else's JSON, so the port has to
//! fail where the Python fails and with the same words.
//!
//! LIMITS: integers past u64 come out of serde_json as floats.

use serde_json::{Map, Number, Value};

use super::err::{PyErr, PyResult};
use super::int::{parse_float_str, PyInt};
pub use super::repr::{fixed, float_repr, grouped, repr_bytes, repr_str};

pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn no_attr(v: &Value, attr: &str) -> PyErr {
    PyErr::new("AttributeError", format!("'{}' object has no attribute '{attr}'", type_name(v)))
}

/// v.get(key, default)
pub fn get<'a>(v: &'a Value, key: &str, default: &'a Value) -> PyResult<&'a Value> {
    match v {
        Value::Object(o) => Ok(o.get(key).unwrap_or(default)),
        _ => Err(no_attr(v, "get")),
    }
}

/// v.get(key) -> None when missing
pub fn get_opt<'a>(v: &'a Value, key: &str) -> PyResult<&'a Value> {
    static NONE: Value = Value::Null;
    get(v, key, &NONE)
}

/// v[key] with a str key.
pub fn index<'a>(v: &'a Value, key: &str) -> PyResult<&'a Value> {
    match v {
        Value::Object(o) => o.get(key).ok_or_else(|| PyErr::new("KeyError", repr_str(key))),
        Value::String(_) => Err(PyErr::new("TypeError", "string indices must be integers, not 'str'")),
        Value::Array(_) => Err(PyErr::new("TypeError", "list indices must be integers or slices, not str")),
        _ => Err(PyErr::new("TypeError", format!("'{}' object is not subscriptable", type_name(v)))),
    }
}

/// for x in v
pub fn iter(v: &Value) -> PyResult<Vec<Value>> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::Object(o) => Ok(o.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        _ => Err(PyErr::new("TypeError", format!("'{}' object is not iterable", type_name(v)))),
    }
}

/// v.lower() / v.startswith() / ... : the str or the AttributeError.
pub fn as_str<'a>(v: &'a Value, method: &str) -> PyResult<&'a str> {
    match v {
        Value::String(s) => Ok(s),
        _ => Err(no_attr(v, method)),
    }
}

/// a == b for JSON-decoded values.
pub fn eq(a: &Value, b: &Value) -> bool {
    match (num(a), num(b)) {
        (Some(x), Some(y)) => return x == y,
        (Some(_), None) | (None, Some(_)) => return false,
        _ => {}
    }
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).map(|w| eq(v, w)).unwrap_or(false))
        }
        _ => false,
    }
}

/// bool and numbers compare as numbers in Python.
fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// a < b, or Python's TypeError.
pub fn lt(a: &Value, b: &Value) -> PyResult<bool> {
    if let (Some(x), Some(y)) = (num(a), num(b)) {
        return Ok(x < y);
    }
    match (a, b) {
        (Value::String(x), Value::String(y)) => Ok(x.chars().lt(y.chars())),
        (Value::Array(x), Value::Array(y)) => {
            for (p, q) in x.iter().zip(y) {
                if !eq(p, q) {
                    return lt(p, q);
                }
            }
            Ok(x.len() < y.len())
        }
        _ => Err(PyErr::new(
            "TypeError",
            format!("'<' not supported between instances of '{}' and '{}'", type_name(a), type_name(b)),
        )),
    }
}

/// list.sort(key=..., reverse=...) over precomputed keys: stable, and for
/// keys of mixed types the TypeError of the first pair CPython compares.
pub fn sort_by_keys<T>(items: Vec<T>, keys: Vec<Value>, reverse: bool) -> PyResult<Vec<T>> {
    let n = items.len();
    let mut idx: Vec<usize> = (0..n).collect();
    // reverse=True: CPython reverses, sorts, reverses again (stable both ways)
    if reverse {
        idx.reverse();
    }
    let mut idx = sort_indices(idx, |a, b| lt(&keys[a], &keys[b]))?;
    if reverse {
        idx.reverse();
    }
    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    Ok(idx.into_iter().map(|i| slots[i].take().unwrap()).collect())
}

/// Sort `idx` by a fallible `<` the way CPython's list.sort compares: a
/// short list is count_run + binary insertion, and that order is followed
/// for the comparisons so a TypeError comes from the same pair. (Past 64
/// items CPython merges; the order is the same for any total order.)
pub fn sort_indices(mut idx: Vec<usize>, cmp_lt: impl Fn(usize, usize) -> PyResult<bool>) -> PyResult<Vec<usize>> {
    let n = idx.len();
    if n > 1 {
        // count_run, as 3.13 has it: ascending first; a descending run may
        // hold equal keys, which keep their order
        let mut run = 1usize;
        while run < n && !cmp_lt(idx[run], idx[run - 1])? {
            run += 1;
        }
        if run < n {
            let mut ascending_done = false;
            if run > 1 {
                if cmp_lt(idx[0], idx[run - 1])? {
                    ascending_done = true;
                } else {
                    idx[..run].reverse();
                }
            }
            if !ascending_done {
                run += 1;
                let mut neq = 0usize;
                while run < n {
                    if cmp_lt(idx[run], idx[run - 1])? {
                        if neq > 0 {
                            idx[run - neq - 1..run].reverse();
                            neq = 0;
                        }
                    } else if cmp_lt(idx[run - 1], idx[run])? {
                        break;
                    } else {
                        neq += 1;
                    }
                    run += 1;
                }
                if neq > 0 {
                    idx[run - neq - 1..run].reverse();
                }
                idx[..run].reverse();
            }
        }
        // binary insertion for the rest
        for i in run..n {
            let pivot = idx[i];
            let (mut lo, mut hi) = (0usize, i);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if cmp_lt(pivot, idx[mid])? {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            idx[lo..=i].rotate_right(1);
        }
    }
    Ok(idx)
}

fn num_str(n: &Number) -> String {
    if n.is_f64() {
        float_repr(n.as_f64().unwrap())
    } else {
        n.to_string()
    }
}

/// repr(v)
pub fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => repr_str(s),
        _ => str_of(v),
    }
}

/// str(v)
pub fn str_of(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => num_str(n),
        Value::String(s) => s.clone(),
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter().map(|(k, v)| format!("{}: {}", repr_str(k), repr(v))).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// A Python dict built from JSON values: keys compare the way Python's do,
/// the first spelling of a key stays and the last value wins.
#[derive(Clone, Debug, Default)]
pub struct PyDict(pub Vec<(Value, Value)>);

impl PyDict {
    pub fn new() -> PyDict {
        PyDict(Vec::new())
    }
    fn hashable(k: &Value) -> PyResult<()> {
        match k {
            Value::Array(_) | Value::Object(_) => {
                Err(PyErr::new("TypeError", format!("unhashable type: '{}'", type_name(k))))
            }
            _ => Ok(()),
        }
    }
    fn pos(&self, k: &Value) -> Option<usize> {
        self.0.iter().position(|(x, _)| eq(x, k))
    }
    /// d[k] = v
    pub fn set(&mut self, k: Value, v: Value) -> PyResult<()> {
        Self::hashable(&k)?;
        match self.pos(&k) {
            Some(i) => self.0[i].1 = v,
            None => self.0.push((k, v)),
        }
        Ok(())
    }
    /// d.setdefault(k, v)
    pub fn setdefault(&mut self, k: Value, v: Value) -> PyResult<()> {
        Self::hashable(&k)?;
        if self.pos(&k).is_none() {
            self.0.push((k, v));
        }
        Ok(())
    }
    pub fn get(&self, k: &str) -> Option<&Value> {
        let k = Value::String(k.into());
        self.pos(&k).map(|i| &self.0[i].1)
    }
    pub fn contains(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
    pub fn keys(&self) -> impl Iterator<Item = &Value> {
        self.0.iter().map(|(k, _)| k)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The answer shape the diff compares: [[key, value], ...] in order.
    pub fn to_json(&self) -> Value {
        Value::Array(self.0.iter().map(|(k, v)| Value::Array(vec![k.clone(), v.clone()])).collect())
    }
    pub fn from_str_map(m: &[(String, String)]) -> PyDict {
        PyDict(m.iter().map(|(k, v)| (Value::String(k.clone()), Value::String(v.clone()))).collect())
    }
}

pub fn obj(pairs: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(k.to_string(), v);
    }
    Value::Object(m)
}

/// int(s) for a str as an i64 (saturating): whitespace, a sign, digits
/// (any script) with single underscores between them. The ValueError
/// text is Python's.
pub fn int_i64(s: &str) -> PyResult<i64> {
    let bad = || super::int::invalid_literal(s);
    let i = PyInt::parse_str(s).map_err(|_| bad())?;
    Ok(i.to_i64().unwrap_or(if i.is_neg() { i64::MIN } else { i64::MAX }))
}

/// re.findall(r"\d+", s) as ints.
pub fn ints_in(s: &str) -> Vec<i64> {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\d+").unwrap());
    re.find_iter(s).map(|m| int_i64(m.as_str()).unwrap_or(i64::MAX)).collect()
}

/// isinstance(v, float)
pub fn is_float(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.is_f64())
}

/// float(str): Some(value), or None where Python raises ValueError
pub fn parse_float(s: &str) -> Option<f64> {
    parse_float_str(s).ok()
}

/// int(str) in base 10, as its decimal text; None where Python raises
/// ValueError
pub fn parse_int(s: &str) -> Option<String> {
    PyInt::parse_str(s).ok().map(|i| i.to_string())
}

/// int(float): its decimal text, or the exception Python raises
pub fn int_of_float(x: f64) -> Result<String, &'static str> {
    PyInt::from_f64(x).map(|i| i.to_string())
}

/// int(v) for a JSON value
pub fn int_of(v: &Value) -> Result<String, &'static str> {
    match v {
        Value::Bool(b) => Ok(if *b { "1" } else { "0" }.into()),
        Value::Number(n) if n.is_f64() => int_of_float(n.as_f64().unwrap_or(0.0)),
        Value::Number(n) => Ok(n.to_string()),
        Value::String(s) => parse_int(s).ok_or("ValueError"),
        _ => Err("TypeError"),
    }
}

/// format(v, ".Nf") for a JSON value: ints and bools go through float,
/// a str raises ValueError, anything else TypeError
pub fn fixed_of(v: &Value, prec: usize) -> Result<String, &'static str> {
    match v {
        Value::Bool(b) => Ok(fixed(if *b { 1.0 } else { 0.0 }, prec)),
        Value::Number(n) => Ok(fixed(n.as_f64().unwrap_or(0.0), prec)),
        Value::String(_) => Err("ValueError"),
        _ => Err("TypeError"),
    }
}

/// A non-finite float has no JSON form; the probes send its repr.
pub fn float_json(x: f64) -> Value {
    if x.is_finite() {
        serde_json::json!(x)
    } else {
        Value::String(float_repr(x))
    }
}

// ---- getattr-style readers (the window's controllers read Core answers so)

/// getattr(v, k) / v.get(k): Null when absent or v is not a dict.
pub fn at<'a>(v: &'a Value, k: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    v.get(k).unwrap_or(&NULL)
}

/// str(x or "")
pub fn txt(v: &Value) -> String {
    if truthy(v) {
        str_of(v)
    } else {
        String::new()
    }
}

/// list(x or []) as values: a list's items, a dict's keys, a str's
/// characters, nothing for anything else.
pub fn items(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        _ => vec![],
    }
}

/// x.get(k) on a value that must be a dict (AttributeError otherwise).
pub fn dget(v: &Value, k: &str) -> PyResult<Value> {
    match v {
        Value::Object(o) => Ok(o.get(k).cloned().unwrap_or(Value::Null)),
        _ => Err(no_attr(v, "get")),
    }
}

/// `x or {}`
pub fn or_dict(v: Value) -> Value {
    if truthy(&v) {
        v
    } else {
        Value::Object(Map::new())
    }
}

/// `x or []`
pub fn or_list(v: Value) -> Value {
    if truthy(&v) {
        v
    } else {
        Value::Array(vec![])
    }
}
