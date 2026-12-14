//! The few Python behaviours the ported code leans on, spelled out so a
//! port reads the same input the same way: str.isspace/strip/splitlines,
//! Path.parts/parents/stem, and the case-insensitive path order Windows
//! pathlib sorts by. The submodules hold the rest, one copy each:
//!
//! - chars: Unicode classes (isdecimal, isdigit, \w, \s, isprintable)
//! - int: int of any size, int(str) and float(str) by Python's rules
//! - repr: repr() of str/bytes/float, "{:.Nf}", "{:,}"
//! - text: bytes.decode, bytes.splitlines(keepends=True), urllib quoting
//! - err: a Python exception as a value (class, str(), errno, cause)
//! - val: what Python does to a serde_json value (get, [], ==, <, str)
//! - json: json.loads/dumps over Python's own value model, and a
//!   serde_json view of the same parse
//! - os: Python's file reading and writing on Windows, the CRT's errors
//! - path: ntpath and pathlib string forms, realpath, glob, relpath,
//!   commonpath
//! - fs: open()/os/shutil/pathlib file operations with Python's errors
//!   (CRT errno texts, CREATE_ALWAYS, stat-based is_dir, unlink, replace,
//!   copy2, copyfile, rename, rmtree, mkdir, lexists, access, disk_usage,
//!   rglob)
//! - scandir: os.scandir entries with DirEntry's is_dir/is_symlink answers
//! - zip: zipfile reading and extraction, and a writestr-only writer
//! - re: Python's re on the regex crate (search/finditer/sub, \d \s \w, re.I)
//! - hashlib: sha1
//! - tempfile: gettempdir, mkdtemp
//! - subprocess: list2cmdline, os.environ as a child gets it, shutil.which
//! - ops: arithmetic, comparisons, subscripts, float() and round() on
//!   json.loads values, with Python's errors
//! - url: urllib.parse.urlparse
//! - time: localtime_s, time.localtime/strftime, datetime.fromtimestamp/
//!   timestamp(), calendar.timegm

pub mod chars;
pub mod err;
pub mod fs;
pub mod hashlib;
pub mod int;
pub mod json;
pub mod ops;
pub mod os;
pub mod path;
pub mod re;
pub mod repr;
pub mod scandir;
pub mod subprocess;
pub mod tempfile;
pub mod text;
pub mod time;
pub mod url;
pub mod val;
pub mod zip;

use std::path::{Component, Path, PathBuf};

/// Python's str.isspace() for one character.
pub fn isspace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\x0b' | '\x0c' | '\r' | '\x1c'..='\x1f' | ' ' | '\u{85}')
        || (c > '\u{7f}' && c.is_whitespace())
}

/// str.strip() with no argument.
pub fn strip(s: &str) -> &str {
    s.trim_matches(isspace)
}

/// str.splitlines(): every line boundary Python knows, no keepends.
pub fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b: Vec<(usize, char)> = s.char_indices().collect();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        let (pos, c) = b[i];
        let brk = matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if brk {
            out.push(&s[start..pos]);
            let mut next = pos + c.len_utf8();
            if c == '\r' && i + 1 < b.len() && b[i + 1].1 == '\n' {
                next += 1;
                i += 1;
            }
            start = next;
        }
        i += 1;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// str.lower() for a path piece.
pub fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Path.name, lossy. Through pathlib's own parse: Rust's file_name() has
/// none for "..", where Python's name is "..".
pub fn name(p: &Path) -> String {
    path::name(&path::pathlib_str(&p.to_string_lossy()))
}

/// Path.name.lower()
pub fn lname(p: &Path) -> String {
    lower(&name(p))
}

/// Path.stem: the name without its last suffix (".exe" itself stays whole).
pub fn stem(p: &Path) -> String {
    path::stem_of(&name(p))
}

/// Path.suffix, lower-cased.
pub fn lsuffix(p: &Path) -> String {
    let n = name(p);
    match n.rfind('.') {
        Some(i) if i > 0 && i < n.len() - 1 => lower(&n[i..]),
        _ => String::new(),
    }
}

/// Path.parents as a list: parent, grandparent, ... up to the anchor.
pub fn parents(p: &Path) -> Vec<PathBuf> {
    p.ancestors().skip(1).map(Path::to_path_buf).filter(|a| !a.as_os_str().is_empty()).collect()
}

/// Path.parts: the drive and root as one part, then each name.
pub fn parts(p: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut anchor = String::new();
    for c in p.components() {
        match c {
            Component::Prefix(x) => anchor.push_str(&x.as_os_str().to_string_lossy()),
            Component::RootDir => anchor.push('\\'),
            Component::CurDir => {}
            Component::ParentDir => {
                if !anchor.is_empty() {
                    out.push(std::mem::take(&mut anchor));
                }
                out.push("..".into());
            }
            Component::Normal(n) => {
                if !anchor.is_empty() {
                    out.push(std::mem::take(&mut anchor));
                }
                out.push(n.to_string_lossy().into_owned());
            }
        }
    }
    if !anchor.is_empty() {
        out.push(anchor);
    }
    out
}

/// What Path(s) turns a string into on Windows: forward slashes become
/// backslashes and a trailing separator goes, except on a root.
pub fn norm(s: &str) -> PathBuf {
    let mut t = s.replace('/', "\\");
    while t.len() > 1 && t.ends_with('\\') && !t.ends_with(":\\") {
        t.pop();
    }
    // Path collapses doubled separators and "\.\" pieces too
    let lead = if t.starts_with("\\\\") { "\\\\" } else { "" };
    let body = &t[lead.len()..];
    let mut pieces: Vec<&str> = Vec::new();
    for (i, piece) in body.split('\\').enumerate() {
        if piece.is_empty() && i > 0 {
            continue;
        }
        if piece == "." && i > 0 {
            continue;
        }
        pieces.push(piece);
    }
    let mut joined = pieces.join("\\");
    if joined.ends_with(':') {
        joined.push('\\');
    }
    PathBuf::from(format!("{lead}{joined}"))
}

/// Sort paths the way sorted() sorts WindowsPath objects: case-folded.
pub fn sort_paths(v: &mut [PathBuf]) {
    v.sort_by_cached_key(|p| lower(&p.to_string_lossy()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_like_python() {
        assert_eq!(splitlines("a\r\nb\rc\nd\u{85}e"), vec!["a", "b", "c", "d", "e"]);
        assert_eq!(splitlines("a\n"), vec!["a"]);
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("\n\n"), vec!["", ""]);
    }

    #[test]
    fn strip_like_python() {
        assert_eq!(strip("\x1c x \t"), "x");
    }

    #[test]
    fn path_pieces() {
        let p = Path::new(r"C:\Games\X\Binaries\Win32\g.exe");
        assert_eq!(parts(p), vec!["C:\\", "Games", "X", "Binaries", "Win32", "g.exe"]);
        assert_eq!(parents(p).len(), 5);
        assert_eq!(stem(p), "g");
        assert_eq!(stem(Path::new(".exe")), ".exe");
        assert_eq!(name(Path::new(r"C:\a\..")), "..");
        assert_eq!(stem(Path::new("..")), "..");
        assert_eq!(name(Path::new(".")), "");
        assert_eq!(lsuffix(Path::new("A.DLL")), ".dll");
        assert_eq!(norm("C:/Games/X/"), PathBuf::from(r"C:\Games\X"));
        assert_eq!(norm("C:/"), PathBuf::from(r"C:\"));
    }
}
