//! os.scandir(d) with the answers DirEntry gives on Windows. Python calls
//! only IO_REPARSE_TAG_SYMLINK a symlink: a junction (a mount point) is a
//! folder to is_dir(follow_symlinks=False) and os.walk descends into it,
//! while std's FileType::is_symlink() says yes to both. A true symlink is
//! not a folder to is_dir(follow_symlinks=False); is_dir() follows it.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;

/// One os.scandir entry.
pub struct Entry {
    pub name: OsString,
    pub path: PathBuf,
    attrs: u32,
    symlink: bool,
}

impl Entry {
    /// DirEntry.name, lossy.
    pub fn name_str(&self) -> String {
        self.name.to_string_lossy().into_owned()
    }

    /// DirEntry.is_symlink(): a reparse point tagged SYMLINK, nothing else.
    pub fn is_symlink(&self) -> bool {
        self.symlink
    }

    /// DirEntry.is_dir(follow_symlinks=False): a junction is a folder, a
    /// symlink is not.
    pub fn is_dir_nofollow(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_DIRECTORY != 0 && !self.symlink
    }

    /// DirEntry.is_dir(): a symlink is followed (stat), the rest is read
    /// off the listing.
    pub fn is_dir(&self) -> bool {
        if self.symlink {
            return fs::metadata(&self.path).map(|m| m.is_dir()).unwrap_or(false);
        }
        self.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
    }
}

/// The reparse tag of a reparse point, as FindFirstFileW reports it.
#[cfg(windows)]
fn reparse_tag(p: &Path) -> u32 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let mut data: WIN32_FIND_DATAW = std::mem::zeroed();
        let h = FindFirstFileW(wide.as_ptr(), &mut data);
        if h == INVALID_HANDLE_VALUE {
            return 0;
        }
        FindClose(h);
        data.dwReserved0
    }
}

#[cfg(windows)]
fn entry(e: &fs::DirEntry) -> io::Result<Entry> {
    use std::os::windows::fs::MetadataExt;
    // on Windows DirEntry::metadata comes off the listing, no extra call
    let attrs = e.metadata()?.file_attributes();
    let path = e.path();
    let symlink = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 && reparse_tag(&path) == IO_REPARSE_TAG_SYMLINK;
    Ok(Entry { name: e.file_name(), path, attrs, symlink })
}

#[cfg(not(windows))]
fn entry(e: &fs::DirEntry) -> io::Result<Entry> {
    let t = e.file_type()?;
    let attrs = if t.is_dir() { FILE_ATTRIBUTE_DIRECTORY } else { 0 };
    Ok(Entry { name: e.file_name(), path: e.path(), attrs, symlink: t.is_symlink() })
}

/// list(os.scandir(d)), in the order the file system hands them out. Err
/// when the folder cannot be listed, or when the listing fails part way
/// (os.walk drops such a folder).
pub fn scandir(d: &Path) -> io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in fs::read_dir(d)? {
        out.push(entry(&e?)?);
    }
    Ok(out)
}

/// The names of the entries is_dir(follow_symlinks=False) calls folders.
pub fn dir_names(d: &Path) -> io::Result<Vec<OsString>> {
    Ok(scandir(d)?.into_iter().filter(Entry::is_dir_nofollow).map(|e| e.name).collect())
}
