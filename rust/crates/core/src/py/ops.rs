//! What Python does to a json.loads value the code does arithmetic and
//! lookups on: `x or {}`, .get/.values/.items on something that may not be
//! a dict, +, unary -, `* 2`, the comparisons, `in`, int * int and
//! int / int, v[k] and v[0] with their errors, float(), round(), divmod.

use std::cmp::Ordering;

use super::err::{PyErr, PyResult};
use super::int::PyInt;
use super::json::{self as pyjson, Dict, J};

/// `{}`
pub static EMPTY: J = J::Dict(Dict(Vec::new()));

pub fn int(v: i64) -> J {
    J::Int(PyInt::from_i64(v))
}

/// `x or {}`
pub fn or_empty(v: Option<&J>) -> &J {
    match v {
        Some(x) if x.truthy() => x,
        _ => &EMPTY,
    }
}

/// v.get(key) - AttributeError when v is not a dict.
pub fn get<'a>(v: &'a J, key: &str) -> PyResult<Option<&'a J>> {
    pyjson::jget(v, key)
}

/// v.get(key, default) `or` default: the value when truthy, else `d`.
pub fn get_or<'a>(v: &'a J, key: &str, d: &'a J) -> PyResult<&'a J> {
    Ok(get(v, key)?.unwrap_or(d))
}

fn no_attr(v: &J, what: &str) -> PyErr {
    PyErr::new("AttributeError", format!("'{}' object has no attribute '{what}'", v.type_name()))
}

/// d.items() - AttributeError when not a dict.
pub fn items(v: &J) -> PyResult<&[(J, J)]> {
    match v {
        J::Dict(d) => Ok(&d.0),
        _ => Err(no_attr(v, "items")),
    }
}

/// d.values()
pub fn values(v: &J) -> PyResult<Vec<&J>> {
    match v {
        J::Dict(d) => Ok(d.0.iter().map(|(_, x)| x).collect()),
        _ => Err(no_attr(v, "values")),
    }
}

pub fn is_dict(v: &J) -> bool {
    matches!(v, J::Dict(_))
}

/// int(v)
pub fn int_of(v: &J) -> PyResult<PyInt> {
    pyjson::int_of(v)
}

/// int(v or 0)
pub fn int_or0(v: &J) -> PyResult<PyInt> {
    if v.truthy() {
        int_of(v)
    } else {
        Ok(PyInt::zero())
    }
}

/// `name in container` for a str name: a list compares, a str is a
/// substring test, a dict looks at its keys. Err for TypeError.
pub fn contains(container: &J, name: &str) -> PyResult<bool> {
    let n = J::s(name);
    match container {
        J::List(l) => Ok(l.iter().any(|x| pyjson::py_eq(x, &n))),
        J::Str(s) => Ok(s.contains(name)),
        J::Dict(d) => Ok(d.get(&n).is_some()),
        _ => Err(PyErr::new("TypeError", format!("argument of type '{}' is not iterable", container.type_name()))),
    }
}

/// d[key] presence for a str key.
pub fn has_key(d: &J, key: &str) -> bool {
    match d {
        J::Dict(d) => d.get_str(key).is_some(),
        _ => false,
    }
}

fn is_num(v: &J) -> bool {
    matches!(v, J::Bool(_) | J::Int(_) | J::Float(_))
}

fn as_int(v: &J) -> Option<PyInt> {
    match v {
        J::Bool(b) => Some(PyInt::from_i64(*b as i64)),
        J::Int(i) => Some(i.clone()),
        _ => None,
    }
}

fn overflow() -> PyErr {
    PyErr::new("OverflowError", "int too large to convert to float")
}

/// float(int)
pub fn ifloat(i: &PyInt) -> PyResult<f64> {
    i.to_f64().ok_or_else(overflow)
}

fn op_err(op: &str, a: &J, b: &J) -> PyErr {
    PyErr::new("TypeError", format!("unsupported operand type(s) for {op}: '{}' and '{}'", a.type_name(), b.type_name()))
}

/// a + b
pub fn add(a: &J, b: &J) -> PyResult<J> {
    if let (Some(x), Some(y)) = (as_int(a), as_int(b)) {
        return Ok(J::Int(x.add(&y)));
    }
    match (a, b) {
        (J::Float(x), J::Float(y)) => Ok(J::Float(x + y)),
        (J::Float(x), _) if is_num(b) => Ok(J::Float(x + ifloat(&as_int(b).unwrap())?)),
        (_, J::Float(y)) if is_num(a) => Ok(J::Float(ifloat(&as_int(a).unwrap())? + y)),
        (J::Str(x), J::Str(y)) => Ok(J::Str(format!("{x}{y}"))),
        (J::List(x), J::List(y)) => Ok(J::List(x.iter().chain(y.iter()).cloned().collect())),
        _ => Err(op_err("+", a, b)),
    }
}

/// -a
pub fn neg(a: &J) -> PyResult<J> {
    match a {
        J::Float(x) => Ok(J::Float(-x)),
        _ => match as_int(a) {
            Some(i) => Ok(J::Int(i.neg())),
            None => Err(PyErr::new("TypeError", format!("bad operand type for unary -: '{}'", a.type_name()))),
        },
    }
}

/// a * k for a small int k
pub fn mul_k(a: &J, k: i64) -> PyResult<J> {
    let reps = k.max(0) as usize;
    match a {
        J::Float(x) => Ok(J::Float(x * k as f64)),
        J::Str(s) => Ok(J::Str(s.repeat(reps))),
        J::List(l) => Ok(J::List((0..reps).flat_map(|_| l.iter().cloned()).collect())),
        _ => match as_int(a) {
            Some(i) => Ok(J::Int(imul(&i, &PyInt::from_i64(k)))),
            None => Err(op_err("*", a, &int(k))),
        },
    }
}

/// sum(items) with start 0
pub fn sum(items: impl IntoIterator<Item = PyResult<J>>) -> PyResult<J> {
    let mut acc = int(0);
    for x in items {
        acc = add(&acc, &x?)?;
    }
    Ok(acc)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Lt,
    Le,
    Gt,
    Ge,
}

fn apply(o: Option<Ordering>, op: Op) -> bool {
    match (o, op) {
        (None, _) => false,
        (Some(o), Op::Lt) => o == Ordering::Less,
        (Some(o), Op::Le) => o != Ordering::Greater,
        (Some(o), Op::Gt) => o == Ordering::Greater,
        (Some(o), Op::Ge) => o != Ordering::Less,
    }
}

fn op_sym(op: Op) -> &'static str {
    match op {
        Op::Lt => "<",
        Op::Le => "<=",
        Op::Gt => ">",
        Op::Ge => ">=",
    }
}

/// a <op> b, Python's rules: numbers with numbers, str with str, a list
/// (or tuple) by its first unequal item, else TypeError.
pub fn cmp(a: &J, b: &J, op: Op) -> PyResult<bool> {
    if is_num(a) && is_num(b) {
        return Ok(apply(a.num_cmp(b), op));
    }
    match (a, b) {
        (J::Str(x), J::Str(y)) => Ok(apply(Some(x.chars().cmp(y.chars())), op)),
        (J::List(x), J::List(y)) => {
            for (p, q) in x.iter().zip(y) {
                if !pyjson::py_eq(p, q) {
                    return cmp(p, q, op);
                }
            }
            Ok(apply(Some(x.len().cmp(&y.len())), op))
        }
        _ => Err(PyErr::new(
            "TypeError",
            format!("'{}' not supported between instances of '{}' and '{}'", op_sym(op), a.type_name(), b.type_name()),
        )),
    }
}

/// int * int, any size
pub fn imul(a: &PyInt, b: &PyInt) -> PyInt {
    if let (Some(x), Some(y)) = (a.to_i64(), b.to_i64()) {
        if let Some(p) = x.checked_mul(y) {
            return PyInt::from_i64(p);
        }
    }
    let limbs = |i: &PyInt| -> (bool, Vec<u64>) {
        let s = i.to_string();
        let (neg, d) = match s.strip_prefix('-') {
            Some(r) => (true, r.to_string()),
            None => (false, s),
        };
        let b = d.as_bytes();
        let mut out = Vec::new();
        let mut end = b.len();
        while end > 0 {
            let start = end.saturating_sub(9);
            out.push(std::str::from_utf8(&b[start..end]).unwrap().parse::<u64>().unwrap());
            end = start;
        }
        (neg, out)
    };
    let (na, la) = limbs(a);
    let (nb, lb) = limbs(b);
    let mut acc = vec![0u64; la.len() + lb.len() + 1];
    for (i, x) in la.iter().enumerate() {
        let mut carry = 0u64;
        for (j, y) in lb.iter().enumerate() {
            let cur = acc[i + j] + x * y + carry;
            acc[i + j] = cur % 1_000_000_000;
            carry = cur / 1_000_000_000;
        }
        let mut k = i + lb.len();
        while carry > 0 {
            let cur = acc[k] + carry;
            acc[k] = cur % 1_000_000_000;
            carry = cur / 1_000_000_000;
            k += 1;
        }
    }
    while acc.len() > 1 && *acc.last().unwrap() == 0 {
        acc.pop();
    }
    let mut digits = acc.last().unwrap().to_string();
    for l in acc.iter().rev().skip(1) {
        digits.push_str(&format!("{l:09}"));
    }
    PyInt::from_digits(na != nb, &digits)
}

const EXACT: i64 = 1 << 53;

fn to_u128(i: &PyInt) -> Option<u128> {
    i.to_string().trim_start_matches('-').parse().ok()
}

/// a / b for 0 < a, b < 2**64, correctly rounded: a quotient of at least
/// 55 bits with a sticky bit for the remainder, then one rounding.
fn div_u64(a: u128, b: u128) -> f64 {
    let bits = |x: u128| 128 - x.leading_zeros() as i32;
    let shift = (55 + bits(b) - bits(a)).max(0);
    let num = a << shift;
    let (q, r) = (num / b, num % b);
    let x = if r != 0 { q | 1 } else { q };
    (x as f64) * 2f64.powi(-shift)
}

/// int / int (true division), correctly rounded as CPython does for ints
/// below 2**64. Past that the two are scaled into float range first, which
/// can differ from CPython in the last bit (see the crate's report).
pub fn idiv(a: &PyInt, b: &PyInt) -> PyResult<f64> {
    if b.is_zero() {
        return Err(PyErr::new("ZeroDivisionError", "division by zero"));
    }
    if let (Some(x), Some(y)) = (a.to_i64(), b.to_i64()) {
        if x.abs() <= EXACT && y.abs() <= EXACT {
            return Ok(x as f64 / y as f64);
        }
    }
    if a.is_zero() {
        return Ok(if a.is_neg() != b.is_neg() { -0.0 } else { 0.0 });
    }
    if let (Some(x), Some(y)) = (to_u128(a), to_u128(b)) {
        if x < (1u128 << 64) && y < (1u128 << 64) {
            let q = div_u64(x, y);
            return Ok(if a.is_neg() != b.is_neg() { -q } else { q });
        }
    }
    let (sa, sb) = (a.to_string(), b.to_string());
    let digits = |s: &str| s.trim_start_matches('-').len() as i64;
    let cut = (digits(&sa).max(digits(&sb)) - 300).max(0);
    let scaled = |s: &str| -> f64 {
        let neg = s.starts_with('-');
        let d = s.trim_start_matches('-');
        let keep = (d.len() as i64 - cut).max(0) as usize;
        let v: f64 = if keep == 0 { 0.0 } else { d[..keep].parse().unwrap_or(0.0) };
        if neg {
            -v
        } else {
            v
        }
    };
    let q = scaled(&sa) / scaled(&sb);
    if q.is_infinite() {
        return Err(PyErr::new("OverflowError", "integer division result too large for a float"));
    }
    Ok(q)
}

// ------------------------------------------------- subscripts, float(), round()

fn index_err(v: &J, k: &J) -> PyErr {
    match v {
        J::List(_) => PyErr::new("TypeError", format!("list indices must be integers or slices, not {}", k.type_name())),
        J::Str(_) => PyErr::new("TypeError", format!("string indices must be integers, not '{}'", k.type_name())),
        _ => PyErr::new("TypeError", format!("'{}' object is not subscriptable", v.type_name())),
    }
}

/// v[k] for a str key: KeyError, or the TypeError a list/str/number makes.
pub fn sub(v: &J, k: &str) -> PyResult<J> {
    match v {
        J::Dict(d) => d.get_str(k).cloned().ok_or_else(|| PyErr::new("KeyError", pyjson::str_repr(k))),
        _ => Err(index_err(v, &J::s(k))),
    }
}

/// v[0]
pub fn first(v: &J) -> PyResult<J> {
    match v {
        J::List(l) => l.first().cloned().ok_or_else(|| PyErr::new("IndexError", "list index out of range")),
        J::Str(s) => s
            .chars()
            .next()
            .map(|c| J::Str(c.to_string()))
            .ok_or_else(|| PyErr::new("IndexError", "string index out of range")),
        J::Dict(d) => d.get(&J::Int(PyInt::from_i64(0))).cloned().ok_or_else(|| PyErr::new("KeyError", "0")),
        _ => Err(PyErr::new("TypeError", format!("'{}' object is not subscriptable", v.type_name()))),
    }
}

/// float(s) of a str, with Python's words.
pub fn float_str(s: &str) -> PyResult<f64> {
    super::int::parse_float_str(s)
        .map_err(|c| PyErr::new(c, format!("could not convert string to float: {}", pyjson::str_repr(s))))
}

/// float(v) of a value, with Python's words.
pub fn float_of(v: &J) -> PyResult<f64> {
    match v {
        J::Str(s) => float_str(s),
        J::Int(_) | J::Bool(_) | J::Float(_) => v.to_float().map_err(|c| PyErr::new(c, "int too large to convert to float")),
        _ => Err(PyErr::new(
            "TypeError",
            format!("float() argument must be a string or a real number, not '{}'", v.type_name()),
        )),
    }
}

/// round(x) of a float, as an int (half to even).
pub fn round_int(x: f64) -> PyResult<PyInt> {
    if x.is_nan() {
        return Err(PyErr::new("ValueError", "cannot convert float NaN to integer"));
    }
    if x.is_infinite() {
        return Err(PyErr::new("OverflowError", "cannot convert float infinity to integer"));
    }
    PyInt::from_f64(x.round_ties_even()).map_err(|c| PyErr::new(c, ""))
}

/// round(x, n) of a float: the correctly rounded decimal, read back.
pub fn round_digits(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    super::repr::fixed(x, n).parse().unwrap_or(x)
}

/// Python's float divmod: (x // y, x % y), floatobject.c's rules.
pub fn float_divmod(vx: f64, wx: f64) -> (f64, f64) {
    let mut m = vx % wx;
    let mut div = (vx - m) / wx;
    if m != 0.0 {
        if (wx < 0.0) != (m < 0.0) {
            m += wx;
            div -= 1.0;
        }
    } else {
        m = 0.0f64.copysign(wx);
    }
    let fd = if div != 0.0 {
        let mut f = div.floor();
        if div - f > 0.5 {
            f += 1.0;
        }
        f
    } else {
        0.0f64.copysign(vx / wx)
    };
    (fd, m)
}

fn float_v(v: &serde_json::Value) -> Option<f64> {
    use serde_json::Value as V;
    match v {
        V::Bool(b) => Some(*b as i64 as f64),
        V::Number(n) => n.as_f64(),
        V::String(s) => super::int::parse_float_str(s).ok(),
        _ => None,
    }
}

/// int(float(v)) of a serde_json value (bool, number, str), None where
/// Python raises; past i64 it saturates.
pub fn int_float(v: &serde_json::Value) -> Option<i64> {
    let f = float_v(v)?;
    if !f.is_finite() {
        return None;
    }
    Some(f.trunc() as i64)
}

/// int(round(float(v))) of a serde_json value, None where Python raises
/// or the answer does not fit an i64.
pub fn int_round(v: &serde_json::Value) -> Option<i64> {
    round_int(float_v(v)?).ok()?.to_i64()
}
