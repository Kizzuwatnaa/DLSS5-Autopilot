//! The pathlib and ntpath behaviours of Python 3.13 on Windows:
//! ntpath.splitroot/join/normpath/split/isabs/abspath, str(Path(s)) and
//! str(Path(a) / b), WindowsPath == and its sort key, Path.parents,
//! Path.as_uri(), os.path.realpath as Path.resolve() calls it (the real
//! case of every part that exists, junctions followed, the missing tail
//! kept as written), Path.home(), and Path.glob("prefix*suffix") in one
//! folder.

use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------- ntpath

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

fn sl(s: &str, a: usize, b: usize) -> String {
    s.chars().skip(a).take(b.saturating_sub(a)).collect()
}

/// ntpath.splitroot -> (drive, root, tail)
pub fn splitroot(p: &str) -> (String, String, String) {
    let normp: Vec<char> = p.chars().map(|c| if c == '/' { '\\' } else { c }).collect();
    let n = normp.len();
    let pc: Vec<char> = p.chars().collect();
    let cat = |a: usize, b: usize| -> String { pc[a.min(n)..b.min(n)].iter().collect() };
    if n >= 1 && normp[0] == '\\' {
        if n >= 2 && normp[1] == '\\' {
            let head: String = normp.iter().take(8).collect::<String>().to_uppercase();
            let start = if head == "\\\\?\\UNC\\" { 8 } else { 2 };
            let find = |from: usize| (from..n).find(|&i| normp[i] == '\\');
            let Some(i1) = find(start) else { return (p.into(), String::new(), String::new()) };
            let Some(i2) = find(i1 + 1) else { return (p.into(), String::new(), String::new()) };
            return (cat(0, i2), cat(i2, i2 + 1), cat(i2 + 1, n));
        }
        return (String::new(), cat(0, 1), cat(1, n));
    }
    if n >= 2 && normp[1] == ':' {
        if n >= 3 && normp[2] == '\\' {
            return (cat(0, 2), cat(2, 3), cat(3, n));
        }
        return (cat(0, 2), String::new(), cat(2, n));
    }
    (String::new(), String::new(), p.into())
}

/// ntpath.isabs (3.13): UNC/device, or a drive and a root.
pub fn isabs(s: &str) -> bool {
    let t: String = s.chars().take(3).map(|c| if c == '/' { '\\' } else { c }).collect();
    t.starts_with("\\\\") || sl(&t, 1, 3) == ":\\"
}

/// ntpath.join(a, b)
pub fn join(a: &str, b: &str) -> String {
    let (mut rd, mut rr, mut rp) = splitroot(a);
    let (pd, pr, pp) = splitroot(b);
    let mut done = false;
    if !pr.is_empty() {
        if !pd.is_empty() || rd.is_empty() {
            rd = pd.clone();
        }
        rr = pr;
        rp = pp.clone();
        done = true;
    } else if !pd.is_empty() && pd != rd {
        if pd.to_lowercase() != rd.to_lowercase() {
            rd = pd;
            rr = pr;
            rp = pp.clone();
            done = true;
        } else {
            rd = pd;
        }
    }
    if !done {
        if !rp.is_empty() && !rp.ends_with(is_sep) {
            rp.push('\\');
        }
        rp.push_str(&pp);
    }
    if !rp.is_empty() && rr.is_empty() && !rd.is_empty() && !rd.ends_with([':', '\\', '/']) {
        return format!("{rd}\\{rp}");
    }
    format!("{rd}{rr}{rp}")
}

/// ntpath.normpath
pub fn normpath(path: &str) -> String {
    let path = path.replace('/', "\\");
    let (d, r, rest) = splitroot(&path);
    let prefix = format!("{d}{r}");
    let mut comps: Vec<&str> = rest.split('\\').collect();
    let mut i = 0usize;
    while i < comps.len() {
        if comps[i].is_empty() || comps[i] == "." {
            comps.remove(i);
        } else if comps[i] == ".." {
            if i > 0 && comps[i - 1] != ".." {
                comps.drain(i - 1..=i);
                i -= 1;
            } else if i == 0 && !r.is_empty() {
                comps.remove(i);
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    if prefix.is_empty() && comps.is_empty() {
        return ".".into();
    }
    format!("{prefix}{}", comps.join("\\"))
}

/// ntpath.split
pub fn split(p: &str) -> (String, String) {
    let (d, r, rest) = splitroot(p);
    let cs: Vec<char> = rest.chars().collect();
    let mut i = cs.len();
    while i > 0 && !is_sep(cs[i - 1]) {
        i -= 1;
    }
    let head: String = cs[..i].iter().collect();
    let tail: String = cs[i..].iter().collect();
    (format!("{d}{r}{}", head.trim_end_matches(is_sep)), tail)
}

// --------------------------------------------------------------- pathlib

/// str(Path(s)) on Windows (3.13): slashes folded, empty and "." parts
/// dropped, a bare drive-relative first part protected with ".".
pub fn pathlib_str(s: &str) -> String {
    if s.is_empty() {
        return ".".into();
    }
    let path = s.replace('/', "\\");
    let (drv, mut root, rel) = splitroot(&path);
    if root.is_empty() && drv.starts_with('\\') && !drv.ends_with('\\') {
        let n = drv.split('\\').count();
        let parts: Vec<&str> = drv.split('\\').collect();
        // `parts[2] not in '?.'` is a substring test: "" is in it too
        if (n == 4 && !"?.".contains(parts[2])) || n == 6 {
            root = "\\".into();
        }
    }
    let tail: Vec<&str> = rel.split('\\').filter(|x| !x.is_empty() && *x != ".").collect();
    if !drv.is_empty() || !root.is_empty() {
        return format!("{drv}{root}{}", tail.join("\\"));
    }
    let mut t: Vec<&str> = tail;
    if let Some(first) = t.first() {
        if !splitroot(first).0.is_empty() {
            t.insert(0, ".");
        }
    }
    let j = t.join("\\");
    if j.is_empty() { ".".into() } else { j }
}

/// str(Path(a) / b)
pub fn pjoin(a: &str, b: &str) -> String {
    pathlib_str(&join(a, b))
}

/// Path.is_absolute()
pub fn is_absolute(s: &str) -> bool {
    isabs(&pathlib_str(s))
}

/// The key WindowsPath sorts and compares by: str(path).lower() split on
/// the separator.
pub fn path_key(s: &str) -> Vec<String> {
    pathlib_str(s).to_lowercase().split('\\').map(str::to_string).collect()
}

/// WindowsPath ==
pub fn path_eq(a: &str, b: &str) -> bool {
    pathlib_str(a).to_lowercase() == pathlib_str(b).to_lowercase()
}

// -------------------------------------------------------------- realpath

#[cfg(windows)]
fn finalpath(p: &str) -> Result<String, i32> {
    match fs::canonicalize(p) {
        Ok(x) => Ok(x.to_string_lossy().into_owned()),
        Err(e) => Err(e.raw_os_error().unwrap_or(87)),
    }
}

#[cfg(windows)]
fn findfirst_name(p: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let wide: Vec<u16> = std::ffi::OsStr::new(p).encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut d: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileW(wide.as_ptr(), &mut d);
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        FindClose(h);
        let n = d.cFileName.iter().position(|&c| c == 0).unwrap_or(d.cFileName.len());
        Some(String::from_utf16_lossy(&d.cFileName[..n]))
    }
}

#[cfg(windows)]
fn finalpath_nonstrict(mut path: String) -> Result<String, i32> {
    const ALLOWED: &[i32] = &[1, 2, 3, 5, 21, 32, 50, 53, 65, 67, 87, 123, 161, 1005, 1920, 1921];
    let mut tail = String::new();
    while !path.is_empty() {
        match finalpath(&path) {
            Ok(p) => return Ok(if tail.is_empty() { p } else { join(&p, &tail) }),
            Err(code) => {
                if !ALLOWED.contains(&code) {
                    return Err(code);
                }
                let name;
                if [1, 5, 32, 50, 87, 1920, 1921].contains(&code) {
                    match findfirst_name(&path) {
                        Some(n) => {
                            name = n;
                            path = split(&path).0;
                        }
                        None => {
                            let (h, t) = split(&path);
                            path = h;
                            name = t;
                        }
                    }
                } else {
                    let (h, t) = split(&path);
                    path = h;
                    name = t;
                }
                if !path.is_empty() && name.is_empty() {
                    return Ok(format!("{path}{tail}"));
                }
                tail = if tail.is_empty() { name } else { join(&name, &tail) };
            }
        }
    }
    Ok(tail)
}

/// os.path.realpath(s) (strict=False), which is Path.resolve(). Broken
/// symlinks are not followed by hand (_readlink_deep); everything else is.
/// Err(class) where Python raises.
#[cfg(windows)]
pub fn realpath(s: &str) -> Result<String, &'static str> {
    let mut path = normpath(s);
    let prefix = "\\\\?\\";
    if path.to_lowercase() == "nul" {
        return Ok("\\\\.\\NUL".into());
    }
    let had_prefix = path.starts_with(prefix);
    if !had_prefix && !isabs(&path) {
        let cwd = std::env::current_dir().map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
        path = join(&cwd, &path);
    }
    if path.contains('\0') {
        return Ok(normpath(&path));
    }
    let initial;
    match finalpath(&path) {
        Ok(p) => {
            path = p;
            initial = 0;
        }
        Err(code) => {
            initial = code;
            path = finalpath_nonstrict(path).map_err(|_| "OSError")?;
        }
    }
    if !had_prefix && path.starts_with(prefix) {
        let spath = match path.strip_prefix("\\\\?\\UNC\\") {
            Some(rest) => format!("\\\\{rest}"),
            None => path[4..].to_string(),
        };
        match finalpath(&spath) {
            Ok(p) if p == path => path = spath,
            Ok(_) => {}
            Err(code) if code == initial => path = spath,
            Err(_) => {}
        }
    }
    Ok(path)
}

#[cfg(not(windows))]
pub fn realpath(s: &str) -> Result<String, &'static str> {
    Ok(fs::canonicalize(s).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| s.to_string()))
}

/// str(Path(s).resolve())
pub fn resolve(s: &str) -> Result<String, &'static str> {
    realpath(&pathlib_str(s)).map(|r| pathlib_str(&r))
}

/// str(Path(a) / b / c ...)
pub fn pjoin_all(base: &str, parts: &[&str]) -> String {
    let mut s = base.to_string();
    for p in parts {
        s = join(&s, p);
    }
    pathlib_str(&s)
}

fn cwd() -> String {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// ntpath.abspath: GetFullPathNameW(normpath(p)), as Python 3.13 calls it,
/// so drive-relative and rooted paths go through the current directory
/// and a trailing separator goes ("C:\a\" -> "C:\a"; a root keeps its own).
pub fn abspath(p: &str) -> String {
    #[cfg(windows)]
    {
        if let Some(full) = full_path_name(&normpath(p)) {
            return full;
        }
    }
    let p = if isabs(p) { p.to_string() } else { join(&cwd(), p) };
    normpath(&p)
}

#[cfg(windows)]
fn full_path_name(p: &str) -> Option<String> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Storage::FileSystem::GetFullPathNameW;
    if p.is_empty() || p.contains('\0') {
        return None;
    }
    let w: Vec<u16> = std::ffi::OsStr::new(p).encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    loop {
        let n = unsafe { GetFullPathNameW(w.as_ptr(), buf.len() as u32, buf.as_mut_ptr(), std::ptr::null_mut()) };
        if n == 0 {
            return None;
        }
        if (n as usize) < buf.len() {
            buf.truncate(n as usize);
            return Some(std::ffi::OsString::from_wide(&buf).to_string_lossy().into_owned());
        }
        buf.resize(n as usize + 1, 0);
    }
}

/// Path.parents, as strings
pub fn parents_str(p: &str) -> Vec<String> {
    let (d, r, rest) = splitroot(&pathlib_str(p));
    let parts: Vec<&str> = rest.split('\\').filter(|x| !x.is_empty()).collect();
    let mut out = Vec::new();
    for n in (0..parts.len()).rev() {
        let s = format!("{d}{r}{}", parts[..n].join("\\"));
        out.push(if s.is_empty() { ".".into() } else { s });
    }
    out
}

/// Path.as_uri()
pub fn as_uri(p: &str) -> Result<String, super::err::PyErr> {
    let s = pathlib_str(p);
    if !is_absolute(&s) {
        return Err(super::err::PyErr::new("ValueError", "relative path can't be expressed as a file URI"));
    }
    let (d, _, _) = splitroot(&s);
    let posix = s.replace('\\', "/");
    let (prefix, path) = if d.len() == 2 && d.ends_with(':') {
        (format!("file:///{d}"), posix[2..].to_string())
    } else {
        ("file:".to_string(), posix)
    };
    Ok(prefix + &super::text::quote_from_bytes(path.as_bytes()))
}

/// The case-insensitive `*` match Path.glob does on Windows for a pattern
/// with one star and no folders.
pub fn glob_match(name: &str, pattern: &str) -> bool {
    let n = name.to_lowercase();
    let p = pattern.to_lowercase();
    match p.split_once('*') {
        Some((a, b)) => n.len() >= a.len() + b.len() && n.starts_with(a) && n.ends_with(b),
        None => n == p,
    }
}

/// Path(dir).glob(pattern): entries in directory order (files and folders).
pub fn glob(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter(|e| glob_match(&e.file_name().to_string_lossy(), pattern))
        .map(|e| e.path())
        .collect()
}

/// Path.name of a str(Path) string ("" for "." and for an anchor alone;
/// ".." is a name, as Python has it).
pub fn name(s: &str) -> String {
    if s == "." {
        return String::new();
    }
    let (_, _, tail) = splitroot(s);
    tail.rsplit('\\').next().unwrap_or("").to_string()
}

/// Path.parent of a str(Path) string
pub fn parent(s: &str) -> String {
    let (d, r, tail) = splitroot(s);
    if tail.is_empty() || s == "." {
        return s.to_string();
    }
    let head = match tail.rsplit_once('\\') {
        Some((h, _)) => h,
        None => "",
    };
    let out = format!("{d}{r}{head}");
    if out.is_empty() {
        ".".into()
    } else {
        out
    }
}

/// Path.parts of a str(Path) string: the anchor as one part, then each name.
pub fn parts(s: &str) -> Vec<String> {
    let (d, r, tail) = splitroot(s);
    let mut out = Vec::new();
    let anchor = format!("{d}{r}");
    if !anchor.is_empty() {
        out.push(anchor);
    }
    out.extend(tail.split('\\').filter(|x| !x.is_empty()).map(str::to_string));
    out
}

/// The key a WindowsPath hashes and compares by, for a str(Path) string:
/// str.lower() (not ntpath.normcase).
pub fn key(s: &str) -> String {
    s.to_lowercase()
}

/// WindowsPath == for two str(Path) strings
pub fn eq(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

/// PurePath.with_name
pub fn with_name(s: &str, n: &str) -> String {
    pjoin(&parent(s), n)
}

/// Path.stem of a name: without its last suffix (".exe" itself stays whole).
pub fn stem_of(n: &str) -> String {
    match n.rfind('.') {
        Some(i) if i > 0 && i < n.len() - 1 => n[..i].to_string(),
        _ => n.to_string(),
    }
}

/// PurePath.with_suffix (3.13): ValueError for an empty stem or a suffix
/// that does not start with a dot.
pub fn with_suffix(s: &str, suffix: &str) -> Result<String, super::err::PyErr> {
    let s = pathlib_str(s);
    let stem = stem_of(&name(&s));
    if stem.is_empty() {
        return Err(super::err::PyErr::new(
            "ValueError",
            format!("WindowsPath({}) has an empty name", super::repr::repr_str(&s)),
        ));
    }
    if !suffix.is_empty() && !suffix.starts_with('.') {
        return Err(super::err::PyErr::new("ValueError", format!("Invalid suffix {}", super::repr::repr_str(suffix))));
    }
    Ok(with_name(&s, &format!("{stem}{suffix}")))
}

/// ntpath.splitext
pub fn splitext(p: &str) -> (String, String) {
    let sep = match (p.rfind('\\'), p.rfind('/')) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    if let Some(dot) = p.rfind('.') {
        let start = sep.map(|i| i + 1).unwrap_or(0);
        if sep.is_none_or(|s| dot > s) && p[start..dot].chars().any(|c| c != '.') {
            return (p[..dot].to_string(), p[dot..].to_string());
        }
    }
    (p.to_string(), String::new())
}

/// os.path.basename (ntpath)
pub fn basename(p: &str) -> String {
    split(p).1
}

/// ntpath.normcase (3.13): LCMapStringEx(LOCALE_NAME_INVARIANT,
/// LCMAP_LOWERCASE) after "/" becomes "\", which is not str.lower(): it
/// keeps U+0130 and U+1E9E and differs on 420 code points (title-case
/// digraphs, Cherokee).
pub fn normcase(s: &str) -> String {
    let t = s.replace('/', "\\");
    if t.is_empty() {
        return t;
    }
    #[cfg(windows)]
    {
        lcmap_lower(&t)
    }
    #[cfg(not(windows))]
    {
        t.to_lowercase()
    }
}

#[cfg(windows)]
fn lcmap_lower(s: &str) -> String {
    use windows_sys::Win32::Globalization::{LCMapStringEx, LCMAP_LOWERCASE};
    let src: Vec<u16> = s.encode_utf16().collect();
    let loc: [u16; 1] = [0];
    let call = |dst: *mut u16, n: i32| unsafe {
        LCMapStringEx(loc.as_ptr(), LCMAP_LOWERCASE, src.as_ptr(), src.len() as i32, dst, n,
                      std::ptr::null(), std::ptr::null(), 0)
    };
    let n = call(std::ptr::null_mut(), 0);
    if n <= 0 {
        return s.to_lowercase();
    }
    let mut buf = vec![0u16; n as usize];
    let m = call(buf.as_mut_ptr(), n);
    buf.truncate(m.max(0) as usize);
    String::from_utf16_lossy(&buf)
}

/// Path.home() on Windows: USERPROFILE, else HOMEDRIVE + HOMEPATH.
pub fn home() -> PathBuf {
    if let Some(u) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(pathlib_str(&u.to_string_lossy()));
    }
    match (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH")) {
        (d, Some(h)) => {
            let d = d.map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            PathBuf::from(pathlib_str(&join(&d, &h.to_string_lossy())))
        }
        _ => PathBuf::from("~"),
    }
}

/// PurePath.suffix of a name, case kept ("" for ".x", "x." and "..").
pub fn suffix(name: &str) -> String {
    let n: Vec<char> = name.chars().collect();
    match n.iter().rposition(|c| *c == '.') {
        Some(i) if i > 0 && i < n.len() - 1 => n[i..].iter().collect(),
        _ => String::new(),
    }
}

/// str(PurePath(p).relative_to(other)) (3.13, walk_up=False), or its
/// ValueError.
pub fn relative_to(p: &str, other: &str) -> Result<String, super::err::PyErr> {
    let p = pathlib_str(p);
    let other = pathlib_str(other);
    let ok = eq(&other, &p) || parents_str(&p).iter().any(|x| eq(x, &other));
    if !ok {
        return Err(super::err::PyErr::new(
            "ValueError",
            format!("{} is not in the subpath of {}", super::repr::repr_str(&p), super::repr::repr_str(&other)),
        ));
    }
    let tail = |s: &str| -> Vec<String> {
        let (_, _, t) = splitroot(s);
        t.split('\\').filter(|x| !x.is_empty()).map(str::to_string).collect()
    };
    let n = tail(&other).len();
    let rest: Vec<String> = tail(&p).into_iter().skip(n).collect();
    Ok(if rest.is_empty() { ".".into() } else { rest.join("\\") })
}

/// posixpath.normpath
pub fn posix_normpath(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let lead = if p.starts_with("//") && !p.starts_with("///") {
        2
    } else if p.starts_with('/') {
        1
    } else {
        0
    };
    let mut out: Vec<&str> = Vec::new();
    for c in p.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c != ".." || (lead == 0 && out.is_empty()) || out.last() == Some(&"..") {
            out.push(c);
        } else if !out.is_empty() {
            out.pop();
        }
    }
    let s = format!("{}{}", "/".repeat(lead), out.join("/"));
    if s.is_empty() {
        ".".into()
    } else {
        s
    }
}

/// ntpath.relpath(path, start)
pub fn relpath(path: &str, start: &str) -> Result<String, super::err::PyErr> {
    if path.is_empty() {
        return Err(super::err::PyErr::new("ValueError", "no path specified"));
    }
    let sa = abspath(&normpath(start));
    let pa = abspath(&normpath(path));
    let (sd, _, sr) = splitroot(&sa);
    let (pd, _, pr) = splitroot(&pa);
    if normcase(&sd) != normcase(&pd) {
        return Err(super::err::PyErr::new("ValueError", format!("path is on mount {pd:?}, start on mount {sd:?}")));
    }
    let sl: Vec<&str> = sr.split('\\').filter(|x| !x.is_empty()).collect();
    let pl: Vec<&str> = pr.split('\\').filter(|x| !x.is_empty()).collect();
    let mut i = 0;
    for (a, b) in sl.iter().zip(pl.iter()) {
        if normcase(a) != normcase(b) {
            break;
        }
        i += 1;
    }
    let mut rel: Vec<&str> = vec![".."; sl.len() - i];
    rel.extend_from_slice(&pl[i..]);
    if rel.is_empty() {
        return Ok(".".into());
    }
    Ok(rel.join("\\"))
}

/// ntpath.commonpath(paths)
pub fn commonpath(paths: &[String]) -> Result<String, super::err::PyErr> {
    if paths.is_empty() {
        return Err(super::err::PyErr::new("ValueError", "commonpath() arg is an empty sequence"));
    }
    let splits: Vec<(String, String, String)> =
        paths.iter().map(|p| splitroot(&p.replace('/', "\\").to_lowercase())).collect();
    let roots: std::collections::BTreeSet<&String> = splits.iter().map(|x| &x.1).collect();
    if roots.len() != 1 {
        return Err(super::err::PyErr::new("ValueError", "Can't mix absolute and relative paths"));
    }
    let drives: std::collections::BTreeSet<&String> = splits.iter().map(|x| &x.0).collect();
    if drives.len() != 1 {
        return Err(super::err::PyErr::new("ValueError", "Paths don't have the same drive"));
    }
    let (drive, root, path) = splitroot(&paths[0].replace('/', "\\"));
    let common: Vec<&str> = path.split('\\').filter(|c| !c.is_empty() && *c != ".").collect();
    let sp: Vec<Vec<&str>> =
        splits.iter().map(|x| x.2.split('\\').filter(|c| !c.is_empty() && *c != ".").collect()).collect();
    let s1 = sp.iter().min().unwrap();
    let s2 = sp.iter().max().unwrap();
    let mut n = s1.len();
    for (i, c) in s1.iter().enumerate() {
        if *c != s2[i] {
            n = i;
            break;
        }
    }
    let common = &common[..n.min(common.len())];
    Ok(format!("{drive}{root}{}", common.join("\\")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(join("C:\\a", "D:b"), "D:b");
        assert_eq!(join("C:\\a", "\\b"), "C:\\b");
        assert_eq!(join("C:\\a", "c:b"), "c:\\a\\b");
        assert_eq!(join("C:\\a\\", "b"), "C:\\a\\b");
        assert_eq!(normpath("C:/a/./b/../c//"), "C:\\a\\c");
        assert_eq!(normpath("..\\a"), "..\\a");
        assert_eq!(pathlib_str("C:/x//y/./z/"), "C:\\x\\y\\z");
        assert_eq!(pathlib_str("a/../b"), "a\\..\\b");
        assert_eq!(pathlib_str(""), ".");
        assert_eq!(pathlib_str("//server/share/x"), "\\\\server\\share\\x");
        assert_eq!(split("C:\\a\\b"), ("C:\\a".into(), "b".into()));
        assert_eq!(split("C:\\"), ("C:\\".into(), "".into()));
        assert!(isabs("C:\\x") && !isabs("\\x") && !isabs("C:x"));
    }

    /// ntpath.abspath on CPython 3.13.7, the cases that do not hang on the
    /// current directory.
    #[cfg(windows)]
    #[test]
    fn abspath_like_python_313() {
        for (p, want) in [
            ("C:\\a\\", "C:\\a"),
            ("C:\\", "C:\\"),
            ("\\\\srv\\sh\\", "\\\\srv\\sh\\"),
            ("\\\\srv\\sh", "\\\\srv\\sh"),
            ("C:/a/./b//", "C:\\a\\b"),
            ("\\\\?\\C:\\a\\", "\\\\?\\C:\\a"),
            ("C:\\a\\..", "C:\\"),
            ("C:\\a. ", "C:\\a"),
            ("//?/c:/x/", "\\\\?\\c:\\x"),
            ("C:\\a\\...", "C:\\a\\"),
            ("nul", "\\\\.\\nul"),
            ("C:\\a\\con", "C:\\a\\con"),
            ("C:\\a\\b\\..\\..\\..\\..", "C:\\"),
        ] {
            assert_eq!(abspath(p), want, "{p}");
        }
    }
}
