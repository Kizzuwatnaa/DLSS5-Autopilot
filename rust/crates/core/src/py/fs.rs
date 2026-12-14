//! Python's file operations on Windows, with the exceptions Python raises:
//! open()'s errors (the CRT's errno, "[Errno 13] Permission denied: 'x'"),
//! open(p, "wb")'s CREATE_ALWAYS (a hidden or system file is refused, where
//! std's File::create opens it), pathlib 3.13's stat-based is_dir/is_file/
//! exists (raising on the errors pathlib does not ignore), os.unlink/rmdir/
//! replace, shutil.copy2/rmtree, Path.mkdir(parents=True, exist_ok=True)
//! and Path.iterdir/glob.
//!
//! Paths are str(Path(...)) strings: what Python prints is what is compared.

use std::fs;
use std::io;
use std::path::Path;

use super::err::{winerror_to_errno, PyErr, PyResult};
use super::path as pp;
use super::repr::repr_str;
use super::scandir::scandir;

// ------------------------------------------------------------ open() errors

/// errno the CRT's _dosmaperr gives a Windows error.
pub fn crt_errno(w: i64) -> i64 {
    match w {
        2 | 3 | 15 | 18 | 53 | 67 | 161 | 206 => 2,
        4 => 24,
        5 | 16 | 19..=36 | 65 | 82 | 83 | 108 | 132 | 158 | 167 => 13,
        6 | 114 | 130 => 9,
        7..=10 | 1816 => 12,
        17 => 18,
        80 | 183 => 17,
        89 | 164 | 215 => 11,
        109 => 32,
        112 => 28,
        128 | 129 => 10,
        145 => 41,
        188..=202 => 8,
        _ => 22,
    }
}

/// strerror(errno) as the MS CRT words it.
pub fn strerror(errno: i64) -> &'static str {
    match errno {
        2 => "No such file or directory",
        8 => "Exec format error",
        9 => "Bad file descriptor",
        10 => "No child processes",
        11 => "Resource temporarily unavailable",
        12 => "Not enough space",
        13 => "Permission denied",
        17 => "File exists",
        18 => "Cross-device link",
        24 => "Too many open files",
        28 => "No space left on device",
        32 => "Broken pipe",
        41 => "Directory not empty",
        _ => "Invalid argument",
    }
}

/// The OSError subclass an errno makes.
pub fn errno_class(errno: i64) -> &'static str {
    match errno {
        2 => "FileNotFoundError",
        13 => "PermissionError",
        17 => "FileExistsError",
        20 => "NotADirectoryError",
        21 => "IsADirectoryError",
        _ => "OSError",
    }
}

/// The OSError open() raises: "[Errno 13] Permission denied: 'x'".
pub fn crt_err(e: &io::Error, path: &str) -> PyErr {
    let errno = match e.raw_os_error() {
        Some(w) => crt_errno(w as i64),
        None => match e.kind() {
            io::ErrorKind::NotFound => 2,
            io::ErrorKind::PermissionDenied => 13,
            _ => 22,
        },
    };
    let mut x = PyErr::os(errno_class(errno), Some(errno), None, strerror(errno));
    x.msg = format!("{}: {}", x.msg, repr_str(path));
    x.filename = Some(path.to_string());
    x
}

/// OSError(winerror) with no filename, the class picked by its errno.
pub fn win_err(w: i64) -> PyErr {
    let e = io::Error::from_raw_os_error(w as i32);
    PyErr::os(errno_class(winerror_to_errno(w)), None, Some(w), &super::err::win_text(&e))
}

// ------------------------------------------------------------ open()

#[cfg(windows)]
fn wide(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// open(p, "wb"): CreateFileW with CREATE_ALWAYS, which Windows refuses
/// for a hidden or system file (std's File::create does not).
#[cfg(windows)]
pub fn open_wb(p: &Path) -> io::Result<fs::File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    if p.as_os_str().encode_wide().any(|c| c == 0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded null"));
    }
    let w = wide(p);
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { fs::File::from_raw_handle(h as _) })
}

#[cfg(not(windows))]
pub fn open_wb(p: &Path) -> io::Result<fs::File> {
    fs::File::create(p)
}

/// open(p, "ab"): OPEN_ALWAYS, which a hidden file does not stop.
pub fn open_ab(p: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new().append(true).create(true).open(p)
}

/// open(p, "wb").write(data)
pub fn write_bytes(s: &str, data: &[u8]) -> PyResult<()> {
    use std::io::Write;
    let mut f = open_wb(Path::new(s)).map_err(|e| crt_err(&e, s))?;
    f.write_all(data).map_err(|e| crt_err(&e, s))
}

/// open(p, "rb").read(): a folder is refused the way _wopen refuses it.
pub fn read_bytes(s: &str) -> PyResult<Vec<u8>> {
    if fs::metadata(s).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(crt_err(&io::Error::from_raw_os_error(5), s));
    }
    fs::read(s).map_err(|e| crt_err(&e, s))
}

/// open(p, "rb").read(1): did the open succeed, or what did it raise.
pub fn open_rb(s: &str) -> PyResult<()> {
    use std::io::Read;
    if fs::metadata(s).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(crt_err(&io::Error::from_raw_os_error(5), s));
    }
    let mut f = fs::File::open(s).map_err(|e| crt_err(&e, s))?;
    let mut b = [0u8; 1];
    f.read(&mut b).map_err(|e| crt_err(&e, s))?;
    Ok(())
}

// ------------------------------------------------------------------ stat

/// The OSError pathlib 3.13's is_dir/is_file/exists swallow (_ignore_error):
/// ENOENT, ENOTDIR, EBADF, ELOOP by errno, 21/123/1921 by winerror.
fn ignorable(w: i64) -> bool {
    [21, 123, 1921].contains(&w) || [2, 20, 9].contains(&winerror_to_errno(w))
}

/// os.stat(p) as pathlib sees it: Ok(None) where pathlib answers False.
fn stat(s: &str) -> PyResult<Option<fs::Metadata>> {
    if s.contains('\0') {
        return Ok(None); // ValueError: pathlib answers False
    }
    match fs::metadata(s) {
        Ok(m) => Ok(Some(m)),
        Err(e) => match e.raw_os_error() {
            Some(w) if !ignorable(w as i64) => Err(PyErr::io(&e, Some(Path::new(s)))),
            _ => Ok(None),
        },
    }
}

/// Path.is_dir()
pub fn is_dir(s: &str) -> PyResult<bool> {
    Ok(stat(s)?.map(|m| m.is_dir()).unwrap_or(false))
}

/// Path.is_file()
pub fn is_file(s: &str) -> PyResult<bool> {
    Ok(stat(s)?.map(|m| m.is_file()).unwrap_or(false))
}

/// Path.exists()
pub fn exists(s: &str) -> PyResult<bool> {
    Ok(stat(s)?.is_some())
}

/// is_dir() that never raises.
pub fn isdir_quiet(s: &str) -> bool {
    is_dir(s).unwrap_or(false)
}

/// os.stat(p) itself: (int(st_mtime), st_size), the OSError, or the
/// ValueError of a NUL in the path.
pub fn stat_raw(s: &str) -> PyResult<(i64, u64)> {
    if s.contains('\0') {
        return Err(PyErr::new("ValueError", "stat: embedded null character in path"));
    }
    let m = fs::metadata(s).map_err(|e| PyErr::io(&e, Some(Path::new(s))))?;
    let mt = super::os::mtime(Path::new(s)).map_err(|e| PyErr::io(&e, Some(Path::new(s))))?;
    Ok((mt.trunc() as i64, m.len()))
}

/// Path.resolve() as a string; OSError where realpath raises.
pub fn resolve(s: &str) -> PyResult<String> {
    pp::resolve(s).map_err(|c| PyErr::new(c, ""))
}

// --------------------------------------------------------------- listing

/// list(Path.iterdir()): entry paths, the OSError of a listing that fails.
pub fn iterdir(s: &str) -> PyResult<Vec<String>> {
    let es = scandir(Path::new(s)).map_err(|e| PyErr::io(&e, Some(Path::new(s))))?;
    Ok(es.iter().map(|e| pp::pjoin(s, &e.name_str())).collect())
}

/// os.scandir entries: (name, is_file())
pub fn scandir_files(s: &str) -> io::Result<Vec<(String, bool)>> {
    let es = scandir(Path::new(s))?;
    Ok(es
        .iter()
        .map(|e| {
            let f = if e.is_symlink() { fs::metadata(&e.path).map(|m| m.is_file()).unwrap_or(false) } else { !e.is_dir() };
            (e.name_str(), f)
        })
        .collect())
}

/// Path.glob("<one star pattern>") in one folder, as path strings; a folder
/// that cannot be listed yields nothing.
pub fn glob(s: &str, pattern: &str) -> Vec<String> {
    match scandir(Path::new(s)) {
        Ok(es) => es
            .iter()
            .map(|e| e.name_str())
            .filter(|n| pp::glob_match(n, pattern))
            .map(|n| pp::pjoin(s, &n))
            .collect(),
        Err(_) => Vec::new(),
    }
}

// ------------------------------------------------------------- deleting

/// os.unlink: a directory link (symlink or junction) goes with
/// RemoveDirectoryW, the rest with DeleteFileW, which refuses a read-only
/// file (std's remove_file clears the attribute first).
#[cfg(windows)]
pub fn unlink_io(p: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{DeleteFileW, RemoveDirectoryW};
    let w = wide(p);
    let dirlink = fs::symlink_metadata(p).map(|m| m.file_attributes() & 0x410 == 0x410).unwrap_or(false);
    let ok = unsafe { if dirlink { RemoveDirectoryW(w.as_ptr()) } else { DeleteFileW(w.as_ptr()) } };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn unlink_io(p: &Path) -> io::Result<()> {
    fs::remove_file(p)
}

/// Path.unlink() with the OSError as Python words it.
pub fn unlink(s: &str) -> PyResult<()> {
    unlink_io(Path::new(s)).map_err(|e| PyErr::io(&e, Some(Path::new(s))))
}

/// Path.unlink(missing_ok=True)
pub fn unlink_missing_ok(p: &Path) -> io::Result<()> {
    match unlink_io(p) {
        Err(e) if super::os::is_fnf(&e) => Ok(()),
        r => r,
    }
}

/// os.rmdir
#[cfg(windows)]
pub fn rmdir_io(p: &Path) -> io::Result<()> {
    let w = wide(p);
    if unsafe { windows_sys::Win32::Storage::FileSystem::RemoveDirectoryW(w.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn rmdir_io(p: &Path) -> io::Result<()> {
    fs::remove_dir(p)
}

#[cfg(windows)]
fn is_link_or_junction(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_type().is_symlink() || (m.file_attributes() & 0x400 != 0 && m.is_dir())
}

#[cfg(not(windows))]
fn is_link_or_junction(m: &fs::Metadata) -> bool {
    m.file_type().is_symlink()
}

/// shutil.rmtree(path, ignore_errors): os.walk bottom-up, each folder's
/// subfolders rmdir'ed and then its files unlinked; a missing file is no
/// error, any other one ends it unless ignored.
pub fn rmtree(path: &Path, ignore: bool) -> PyResult<()> {
    let fail = |e: PyErr| if ignore { Ok(()) } else { Err(e) };
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => return fail(PyErr::io(&e, Some(path))),
    };
    if is_link_or_junction(&md) {
        return fail(PyErr::new("OSError", "Cannot call rmtree on a symbolic link"));
    }
    fn walk(d: &Path, ignore: bool) -> PyResult<()> {
        let fail = |e: PyErr| if ignore { Ok(()) } else { Err(e) };
        let rd = match fs::read_dir(d) {
            Ok(r) => r,
            Err(e) if super::os::is_fnf(&e) => return Ok(()),
            Err(e) => return fail(PyErr::io(&e, Some(d))),
        };
        let (mut dirs, mut files) = (Vec::new(), Vec::new());
        for e in rd {
            let Ok(e) = e else { return Ok(()) };
            let p = e.path();
            let real_dir = fs::symlink_metadata(&p).map(|m| m.is_dir() && !is_link_or_junction(&m)).unwrap_or(false);
            if real_dir {
                dirs.push(p);
            } else {
                files.push(p);
            }
        }
        for x in &dirs {
            walk(x, ignore)?;
        }
        for x in &dirs {
            match rmdir_io(x) {
                Err(e) if super::os::is_fnf(&e) => {}
                Err(e) => fail(PyErr::io(&e, Some(x)))?,
                Ok(()) => {}
            }
        }
        for x in &files {
            match unlink_io(x) {
                Err(e) if super::os::is_fnf(&e) => {}
                Err(e) => fail(PyErr::io(&e, Some(x)))?,
                Ok(()) => {}
            }
        }
        Ok(())
    }
    walk(path, ignore)?;
    match rmdir_io(path) {
        Err(e) if super::os::is_fnf(&e) => Ok(()),
        Err(e) => fail(PyErr::io(&e, Some(path))),
        Ok(()) => Ok(()),
    }
}

// ------------------------------------------------------- moving, copying

/// os.replace: MoveFileExW(MOVEFILE_REPLACE_EXISTING)
#[cfg(windows)]
pub fn replace_io(a: &Path, b: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};
    let (wa, wb) = (wide(a), wide(b));
    if unsafe { MoveFileExW(wa.as_ptr(), wb.as_ptr(), MOVEFILE_REPLACE_EXISTING) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn replace_io(a: &Path, b: &Path) -> io::Result<()> {
    fs::rename(a, b)
}

/// os.replace(src, dst) with the OSError as Python words it: both names,
/// "[WinError 5] Access is denied: 'a' -> 'b'".
pub fn replace(src: &str, dst: &str) -> PyResult<()> {
    replace_io(Path::new(src), Path::new(dst)).map_err(|e| {
        let w = e.raw_os_error().unwrap_or(0) as i64;
        let mut x = win_err(w);
        x.msg = format!("{}: {} -> {}", x.msg, repr_str(src), repr_str(dst));
        x.filename = Some(src.to_string());
        x
    })
}

/// shutil.copy2(src, dst) on Windows 3.13: CopyFile2, and on access denied
/// the old copyfile + copystat.
#[cfg(windows)]
pub fn copy2(src: &str, dst: &str) -> PyResult<()> {
    use windows_sys::Win32::Storage::FileSystem::{CopyFile2, COPYFILE2_EXTENDED_PARAMETERS};
    let dst = if fs::metadata(dst).map(|m| m.is_dir()).unwrap_or(false) { pp::pjoin(dst, &pp::name(src)) } else { dst.to_string() };
    let (a, b) = (wide(Path::new(src)), wide(Path::new(&dst)));
    let params = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: 0x8, // COPY_FILE_ALLOW_DECRYPTED_DESTINATION
        pfCancel: std::ptr::null_mut(),
        pProgressRoutine: None,
        pvCallbackContext: std::ptr::null_mut(),
    };
    let hr = unsafe { CopyFile2(a.as_ptr(), b.as_ptr(), &params) };
    if hr >= 0 {
        return Ok(());
    }
    let hr = hr as u32;
    let w = if (hr >> 16) & 0x1FFF == 7 { (hr & 0xFFFF) as i64 } else { hr as i32 as i64 };
    if w != 5 {
        return Err(win_err(w));
    }
    // copyfile: open(src, "rb"), open(dst, "wb"), then copystat
    let data = read_bytes(src)?;
    write_bytes(&dst, &data)?;
    let md = fs::metadata(src).map_err(|e| PyErr::io(&e, Some(Path::new(src))))?;
    if let Ok(f) = fs::OpenOptions::new().write(true).open(&dst) {
        let mut t = fs::FileTimes::new();
        if let Ok(m) = md.modified() {
            t = t.set_modified(m);
        }
        if let Ok(a) = md.accessed() {
            t = t.set_accessed(a);
        }
        let _ = f.set_times(t);
    }
    let mut perm = fs::metadata(&dst).map_err(|e| PyErr::io(&e, Some(Path::new(&dst))))?.permissions();
    perm.set_readonly(md.permissions().readonly());
    fs::set_permissions(&dst, perm).map_err(|e| PyErr::io(&e, Some(Path::new(&dst))))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn copy2(src: &str, dst: &str) -> PyResult<()> {
    fs::copy(src, dst).map(|_| ()).map_err(|e| PyErr::io(&e, Some(Path::new(src))))
}

// -------------------------------------------------------------- folders

/// Path.mkdir(parents=True, exist_ok=True), pathlib's own recursion: the
/// error names the piece that failed, not the leaf (a file mid-path makes
/// FileExistsError for that file).
pub fn mkdirs(d: &str) -> PyResult<()> {
    let p = pp::pathlib_str(d);
    match fs::create_dir(&p) {
        Ok(()) => Ok(()),
        Err(e) => {
            let pe = PyErr::io(&e, Some(Path::new(&p)));
            if pe.cls == "FileNotFoundError" {
                let parent = pp::parent(&p);
                if pp::path_eq(&parent, &p) {
                    return Err(pe);
                }
                mkdirs(&parent)?;
                return match fs::create_dir(&p) {
                    Ok(()) => Ok(()),
                    Err(_) if super::os::is_dir(Path::new(&p)) => Ok(()),
                    Err(e) => Err(PyErr::io(&e, Some(Path::new(&p)))),
                };
            }
            if super::os::is_dir(Path::new(&p)) {
                Ok(())
            } else {
                Err(pe)
            }
        }
    }
}

/// Path.mkdir(exist_ok=True), no parents: os.mkdir's WinError text.
pub fn mkdir(d: &str) -> PyResult<()> {
    if d.contains('\0') {
        return Err(PyErr::new("ValueError", "mkdir: embedded null character in path"));
    }
    match fs::create_dir(d) {
        Ok(()) => Ok(()),
        Err(_) if is_dir(d).unwrap_or(false) => Ok(()),
        Err(e) => Err(PyErr::io(&e, Some(Path::new(d)))),
    }
}

// ------------------------------------------------------- shutil and os

/// os.rename(src, dst) on Windows: MoveFileExW with no flags, so an
/// existing destination is refused; the OSError names both paths.
#[cfg(windows)]
pub fn rename(src: &str, dst: &str) -> PyResult<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (a, b) = (wide(Path::new(src)), wide(Path::new(dst)));
    if unsafe { MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } == 0 {
        let e = io::Error::last_os_error();
        let mut x = win_err(e.raw_os_error().unwrap_or(0) as i64);
        x.msg = format!("{}: {} -> {}", x.msg, repr_str(src), repr_str(dst));
        x.filename = Some(src.to_string());
        return Err(x);
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn rename(src: &str, dst: &str) -> PyResult<()> {
    fs::rename(src, dst).map_err(|e| PyErr::io(&e, Some(Path::new(src))))
}

/// shutil.copyfile(src, dst): open(src, "rb") (a folder refused), then
/// open(dst, "wb") (refused on a hidden or system dst), the bytes streamed.
pub fn copyfile(src: &str, dst: &str) -> PyResult<()> {
    use std::io::{Read, Write};
    if fs::metadata(src).map(|m| m.is_dir()).unwrap_or(false) {
        return Err(crt_err(&io::Error::from_raw_os_error(5), src));
    }
    let mut f = fs::File::open(src).map_err(|e| crt_err(&e, src))?;
    let mut o = open_wb(Path::new(dst)).map_err(|e| crt_err(&e, dst))?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).map_err(|e| PyErr::io(&e, Some(Path::new(src))))?;
        if n == 0 {
            break;
        }
        o.write_all(&buf[..n]).map_err(|e| PyErr::io(&e, Some(Path::new(dst))))?;
    }
    Ok(())
}

/// os.path.lexists
pub fn lexists(p: &str) -> bool {
    !p.contains('\0') && fs::symlink_metadata(p).is_ok()
}

/// os.access(p, os.W_OK) on Windows: exists, and not read-only unless a folder.
pub fn access_w(p: &str) -> bool {
    match fs::metadata(p) {
        Ok(m) => m.is_dir() || !m.permissions().readonly(),
        Err(_) => false,
    }
}

/// shutil.disk_usage(path).free
#[cfg(windows)]
pub fn disk_free(path: &str) -> PyResult<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let w: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let (mut a, mut t, mut f) = (0u64, 0u64, 0u64);
    if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut a, &mut t, &mut f) } == 0 {
        return Err(PyErr::io(&io::Error::last_os_error(), Some(Path::new(path))));
    }
    Ok(f)
}

#[cfg(not(windows))]
pub fn disk_free(_path: &str) -> PyResult<u64> {
    Ok(u64::MAX)
}

/// Path.rglob(literal name) as Python 3.13 runs it: every folder under base
/// (base included, symlinks not entered) where lexists(folder / name),
/// spelled as the pattern spells it, not as the disk does.
pub fn rglob_name(base: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![base.to_string()];
    while let Some(d) = stack.pop() {
        let Ok(es) = scandir(Path::new(&d)) else { continue };
        let p = pp::pjoin(&d, name);
        if fs::symlink_metadata(&p).is_ok() {
            out.push(p);
        }
        for e in es.iter() {
            if e.is_dir_nofollow() {
                stack.push(pp::pjoin(&d, &e.name_str()));
            }
        }
    }
    out
}
