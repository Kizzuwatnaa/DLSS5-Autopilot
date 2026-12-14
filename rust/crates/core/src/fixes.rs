//! Helpers of the fix round (PORTING.md "Fixed in the port"). These are
//! NOT Python behaviours: each one is where the port deliberately does
//! better than core/, and every caller names the finding it fixes.

use std::path::Path;

/// The file's attribute bits, or None when it cannot be read (missing).
#[cfg(windows)]
pub fn attrs(p: &Path) -> Option<u32> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let a = unsafe { windows_sys::Win32::Storage::FileSystem::GetFileAttributesW(w.as_ptr()) };
    (a != u32::MAX).then_some(a)
}
#[cfg(not(windows))]
pub fn attrs(_p: &Path) -> Option<u32> {
    None
}

#[cfg(windows)]
fn set_attrs(p: &Path, a: u32) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(w.as_ptr(), a) != 0 }
}
#[cfg(not(windows))]
fn set_attrs(_p: &Path, _a: u32) -> bool {
    false
}

pub const HIDDEN: u32 = 0x2;
pub const SYSTEM: u32 = 0x4;
pub const DIRECTORY: u32 = 0x10;

/// Run `write` on an existing hidden or system FILE with those two bits
/// lifted, then put the file's attributes back (also when the write
/// failed). Windows refuses CREATE_ALWAYS on such a file with access
/// denied, so a setting file someone hid could never be updated. A
/// read-only bit is left alone: that refusal is the person's.
pub fn lift_hidden<T>(p: &Path, write: impl FnOnce() -> T) -> T {
    let before = attrs(p).filter(|a| a & DIRECTORY == 0 && a & (HIDDEN | SYSTEM) != 0);
    let Some(a) = before else { return write() };
    let lifted = set_attrs(p, a & !(HIDDEN | SYSTEM));
    let out = write();
    if lifted {
        set_attrs(p, a);
    }
    out
}

/// Bytes of a text file another program may have written, decoded the way
/// a person means them: a UTF-16 file (FF FE / FE FF) as UTF-16, a UTF-8
/// BOM dropped, everything else UTF-8 with U+FFFD for what does not
/// decode. Newlines are not touched.
pub fn decode_text(b: &[u8]) -> String {
    let utf16 = |le: bool| {
        let body = &b[2..];
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) })
            .collect();
        let mut s: String = char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect();
        if body.len() % 2 == 1 {
            s.push('\u{FFFD}');
        }
        s
    };
    if b.starts_with(&[0xFF, 0xFE]) {
        return utf16(true);
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return utf16(false);
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

/// The characters str.splitlines() breaks on: a value holding one, written
/// as `key=value`, would come back as more than one line.
pub fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// `s` with every line break replaced by a space, so `key=value` stays one
/// line (feedcfg-newline, optiscaler-newline).
pub fn one_line(s: &str) -> String {
    if !s.chars().any(is_line_break) {
        return s.to_string();
    }
    s.chars().map(|c| if is_line_break(c) { ' ' } else { c }).collect()
}

/// Clear the read-only bit, FILE_ATTRIBUTE_NORMAL when nothing else is
/// left (delete-readonly: CPython's chmod leaves a file whose only
/// attribute is read-only as it was).
pub fn clear_readonly(p: &Path) -> bool {
    match attrs(p) {
        Some(a) if a & 0x1 != 0 => {
            let rest = a & !0x1;
            set_attrs(p, if rest == 0 { 0x80 } else { rest })
        }
        Some(_) => true,
        None => false,
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn hidden_lifted_and_put_back() {
        let d = std::env::temp_dir().join(format!("bf_fixes_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("x.cfg");
        std::fs::write(&f, b"a").unwrap();
        assert!(set_attrs(&f, HIDDEN | SYSTEM));
        // CREATE_ALWAYS on a hidden file is refused; lifted it is not
        assert!(crate::py::os::write_bytes(&f, b"b").is_err());
        assert!(lift_hidden(&f, || crate::py::os::write_bytes(&f, b"c")).is_ok());
        assert_eq!(std::fs::read(&f).unwrap(), b"c");
        assert_eq!(attrs(&f).unwrap() & (HIDDEN | SYSTEM), HIDDEN | SYSTEM);
        // read-only only: cleared, then deletable
        assert!(set_attrs(&f, 0x1));
        assert!(clear_readonly(&f));
        assert!(std::fs::remove_file(&f).is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn decode_and_one_line() {
        assert_eq!(decode_text(b"\xef\xbb\xbfa=1"), "a=1");
        assert_eq!(decode_text(b"\xff\xfea\x00=\x001\x00"), "a=1");
        assert_eq!(decode_text(b"\xfe\xff\x00a"), "a");
        assert_eq!(decode_text(b"\xff\xfea\x00\x00"), "a\u{FFFD}");
        assert_eq!(one_line("a\nb\u{2028}c"), "a b c");
    }
}
