//! time / datetime / calendar on Windows: local time goes through the C
//! runtime's _localtime64_s, the call CPython's datetime.fromtimestamp(),
//! datetime.timestamp() and time.localtime() make, so a stamp reads as the
//! same instant on both sides and fails where Python fails (before 1970,
//! after 3000).

use super::err::{PyErr, PyResult};

/// The C runtime's struct tm.
#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct Tm {
    pub tm_sec: i32,
    pub tm_min: i32,
    pub tm_hour: i32,
    pub tm_mday: i32,
    pub tm_mon: i32,
    pub tm_year: i32,
    pub tm_wday: i32,
    pub tm_yday: i32,
    pub tm_isdst: i32,
}

#[cfg(windows)]
extern "C" {
    fn _localtime64_s(tm: *mut Tm, time: *const i64) -> i32;
}

/// _localtime64_s; None where it refuses (before 1970, after 3000).
pub fn localtime_s(t: i64) -> Option<Tm> {
    let mut tm = Tm::default();
    #[cfg(windows)]
    {
        if unsafe { _localtime64_s(&mut tm, &t) } != 0 {
            return None;
        }
        Some(tm)
    }
    #[cfg(all(not(windows), target_arch = "wasm32"))]
    {
        // The log doctor (site/doctor): the page hands over the browser's
        // own UTC offset for that instant, DST included - the answer
        // _localtime64_s gives from Windows' time zone rules.
        #[link(wasm_import_module = "dlss5")]
        extern "C" {
            fn tz_offset_minutes(t: f64) -> i32;
        }
        // _localtime64_s's range: 1970-01-01 to 3000-12-31 23:59:59 UTC
        if !(0..=32_535_215_999).contains(&t) {
            return None;
        }
        let l = t + i64::from(unsafe { tz_offset_minutes(t as f64) }) * 60;
        if l < 0 {
            return None;
        }
        let (days, secs) = (l.div_euclid(86_400), l.rem_euclid(86_400));
        let mut y = 1970;
        let mut left = days;
        while left >= if is_leap(y) { 366 } else { 365 } {
            left -= if is_leap(y) { 366 } else { 365 };
            y += 1;
        }
        let yday = left;
        let mut mo = 1;
        while left >= days_in_month(y, mo) {
            left -= days_in_month(y, mo);
            mo += 1;
        }
        tm.tm_year = (y - 1900) as i32;
        tm.tm_mon = (mo - 1) as i32;
        tm.tm_mday = (left + 1) as i32;
        tm.tm_hour = (secs / 3600) as i32;
        tm.tm_min = (secs / 60 % 60) as i32;
        tm.tm_sec = (secs % 60) as i32;
        tm.tm_yday = yday as i32;
        tm.tm_wday = ((days + 4).rem_euclid(7)) as i32; // 1970-01-01 was a Thursday
        Some(tm)
    }
    #[cfg(all(not(windows), not(target_arch = "wasm32")))]
    {
        let _ = (t, &mut tm);
        None
    }
}

pub fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn days_before_year(y: i64) -> i64 {
    let y = y - 1;
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)
}

fn days_before_month(y: i64, m: i64) -> i64 {
    (1..m).map(|x| days_in_month(y, x)).sum()
}

/// Seconds since 0001-01-01 of a proleptic Gregorian UTC time (datetime's
/// own ordinal arithmetic).
fn utc_to_seconds(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    let ord = days_before_year(y) + days_before_month(y, mo) + d;
    ((ord * 24 + h) * 60 + mi) * 60 + s
}

const EPOCH: i64 = 719_163 * 24 * 60 * 60;

/// calendar.timegm of (y, mo, d, h, mi, s) - no range checks.
pub fn timegm(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    utc_to_seconds(y, mo, d, h, mi, s) - EPOCH
}

fn local(u: i64) -> Result<i64, &'static str> {
    let tm = localtime_s(u - EPOCH).ok_or("OSError")?;
    Ok(utc_to_seconds(
        tm.tm_year as i64 + 1900,
        tm.tm_mon as i64 + 1,
        tm.tm_mday as i64,
        tm.tm_hour as i64,
        tm.tm_min as i64,
        tm.tm_sec as i64,
    ))
}

/// CPython's local_to_seconds (fold 0): the UTC second a naive local time
/// names, the earlier one of a repeated hour, the later edge of a gap.
fn local_to_seconds(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Result<i64, &'static str> {
    let t = utc_to_seconds(y, mo, d, h, mi, s);
    let lt = local(t)?;
    let a = lt - t;
    let u1 = t - a;
    let t1 = local(u1)?;
    let b;
    if t1 == t {
        let u2 = u1 - 24 * 3600;
        let lt2 = local(u2)?;
        b = lt2 - u2;
        if a == b {
            return Ok(u1);
        }
    } else {
        b = t1 - u1;
    }
    let u2 = t - b;
    let t2 = local(u2)?;
    if t2 == t {
        return Ok(u2);
    }
    if t1 == t {
        return Ok(u1);
    }
    Ok(u1.max(u2))
}

/// datetime(y, mo, d, h, mi, s).timestamp(): Err("ValueError") for a date
/// that does not exist, Err("OSError") where localtime_s refuses.
pub fn naive_timestamp(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Result<f64, &'static str> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&mo) || d < 1 || d > days_in_month(y, mo) {
        return Err("ValueError");
    }
    if !(0..=23).contains(&h) || !(0..=59).contains(&mi) || !(0..=59).contains(&s) {
        return Err("ValueError");
    }
    Ok((local_to_seconds(y, mo, d, h, mi, s)? - EPOCH) as f64)
}

/// time.localtime(t): Err("ValueError") for NaN, Err("OverflowError")
/// outside time_t, Err("OSError") where localtime_s refuses.
pub fn localtime(t: f64) -> Result<Tm, &'static str> {
    if t.is_nan() {
        return Err("ValueError");
    }
    let f = t.floor();
    if !(-9.223_372_036_854_776e18..9.223_372_036_854_776e18).contains(&f) {
        return Err("OverflowError");
    }
    localtime_s(f as i64).ok_or("OSError")
}

/// time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(t)) with any
/// separators between those fields; Err as time.localtime raises.
pub fn strftime_local(t: f64, sep_date: &str, sep_mid: &str, sep_time: &str) -> Result<String, &'static str> {
    let tm = localtime(t)?;
    Ok(format!(
        "{:04}{sep_date}{:02}{sep_date}{:02}{sep_mid}{:02}{sep_time}{:02}{sep_time}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    ))
}

/// (year, month, day, hour, minute, second, microsecond) of
/// datetime.fromtimestamp(t), with its errors.
pub fn fromtimestamp(t: f64) -> PyResult<(i64, i64, i64, i64, i64, i64, i64)> {
    if t.is_nan() {
        return Err(PyErr::new("ValueError", "Invalid value NaN (not a number)"));
    }
    if t.is_infinite() || t.abs() > 9.2e18 {
        return Err(PyErr::new("OverflowError", "timestamp out of range for platform time_t"));
    }
    let mut secs = t.floor();
    let mut us = ((t - secs) * 1e6).round_ties_even();
    if us >= 1e6 {
        secs += 1.0;
        us -= 1e6;
    }
    let secs = secs as i64;
    let tm = if secs < 0 { None } else { localtime_s(secs) };
    let Some(tm) = tm else {
        return Err(PyErr::os("OSError", Some(22), None, "Invalid argument"));
    };
    Ok((
        tm.tm_year as i64 + 1900,
        tm.tm_mon as i64 + 1,
        tm.tm_mday as i64,
        tm.tm_hour as i64,
        tm.tm_min as i64,
        tm.tm_sec as i64,
        us as i64,
    ))
}

/// The local time now as (y, mo, d, h, mi, s); None where it cannot be read.
pub fn now_local() -> Option<(i64, i64, i64, i64, i64, i64)> {
    fromtimestamp(time().floor()).ok().map(|(y, mo, d, h, mi, s, _)| (y, mo, d, h, mi, s))
}

/// time.strptime(s, "%Y-%m-%d<sep>%H:%M:%S") as (y, mo, d, h, mi, s), with
/// sep " " (any run of whitespace, as _strptime's \s+) or "T"; None where
/// Python raises ValueError. CPython 3.13's own patterns, re.IGNORECASE,
/// \d any decimal digit, the whole string matched, the day checked against
/// the month and year 0 refused (datetime_date raises).
pub fn strptime_ymd_hms(s: &str, sep: &str) -> Option<(i64, i64, i64, i64, i64, i64)> {
    use std::sync::OnceLock;
    static SPACE: OnceLock<regex::Regex> = OnceLock::new();
    static T: OnceLock<regex::Regex> = OnceLock::new();
    let build = |mid: &str| {
        let p = format!(
            r"(?i)^(?P<Y>\d\d\d\d)-(?P<m>1[0-2]|0[1-9]|[1-9])-(?P<d>3[0-1]|[1-2]\d|0[1-9]|[1-9]| [1-9]){mid}(?P<H>2[0-3]|[0-1]\d|\d| \d):(?P<M>[0-5]\d|\d):(?P<S>6[0-1]|[0-5]\d|\d)"
        );
        let d = format!("[{}]", super::chars::decimal_class());
        regex::Regex::new(&p.replace(r"\d", &d)).unwrap()
    };
    let re = if sep == "T" {
        T.get_or_init(|| build("T"))
    } else {
        SPACE.get_or_init(|| build(&format!("[{}]+", super::chars::SPACE_CLASS)))
    };
    let c = re.captures(s)?;
    if c.get(0)?.end() != s.len() {
        return None;
    }
    let n = |k: &str| -> i64 {
        let t = super::strip(c.name(k).map(|m| m.as_str()).unwrap_or(""));
        super::int::PyInt::parse_str(t).ok().and_then(|i| i.to_i64()).unwrap_or(-1)
    };
    let (y, mo, d) = (n("Y"), n("m"), n("d"));
    if y < 1 || d < 1 || d > days_in_month(y, mo) {
        return None;
    }
    Some((y, mo, d, n("H"), n("M"), n("S")))
}

/// time.time()
pub fn time() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timegm_matches_calendar() {
        assert_eq!(timegm(1970, 1, 1, 0, 0, 0), 0);
        assert_eq!(timegm(2026, 11, 28, 12, 34, 56), 1_795_869_296);
        assert_eq!(timegm(1969, 12, 31, 23, 59, 59), -1);
        assert_eq!(timegm(2000, 2, 29, 0, 0, 0), 951_782_400);
    }
}

/// time.gmtime(t)[:6] for 0 <= t (no range check above: the caller bounds
/// it). Days to civil date by Howard Hinnant's algorithm.
pub fn gmtime(t: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, secs / 3600, secs % 3600 / 60, secs % 60)
}
