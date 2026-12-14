//! The native pickers and the browser (tkinter.filedialog, webbrowser):
//! GetOpenFileNameW, SHBrowseForFolderW, ShellExecuteW. They block the
//! calling thread - the controller thread, never the UI thread (rt.rs).

use std::sync::atomic::{AtomicIsize, Ordering};

use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Shell::{
    SHBrowseForFolderW, SHGetPathFromIDListW, ShellExecuteW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// The main window, owner of every picker (set by the app on its first frame).
pub static OWNER: AtomicIsize = AtomicIsize::new(0);

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Tk's filetypes ("label", "*.exe *.dll") as the double-NUL filter list.
pub fn filter(filetypes: &[(&str, &str)]) -> Vec<u16> {
    let mut out: Vec<u16> = vec![];
    for (label, pat) in filetypes {
        let pat = pat.split_whitespace().collect::<Vec<_>>().join(";");
        out.extend(label.encode_utf16());
        out.push(0);
        out.extend(pat.encode_utf16());
        out.push(0);
    }
    if out.is_empty() {
        out.extend("all files".encode_utf16().chain([0]).chain("*.*".encode_utf16()).chain([0]));
    }
    out.push(0);
    out
}

fn slashes(s: &str) -> String {
    s.replace('\\', "/")
}

fn open(title: &str, filetypes: &[(&str, &str)], many: bool) -> Vec<String> {
    let f = filter(filetypes);
    let t = w(title);
    let mut buf = vec![0u16; 32768];
    let mut o: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = OWNER.load(Ordering::Relaxed) as _;
    o.lpstrFilter = f.as_ptr();
    o.nFilterIndex = 1;
    o.lpstrFile = buf.as_mut_ptr();
    o.nMaxFile = buf.len() as u32;
    o.lpstrTitle = t.as_ptr();
    o.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | if many { OFN_ALLOWMULTISELECT } else { 0 };
    if unsafe { GetOpenFileNameW(&mut o) } == 0 {
        return vec![];
    }
    // one path, or the folder then the names, each NUL-ended, then a NUL
    let parts: Vec<String> =
        buf.split(|c| *c == 0).take_while(|p| !p.is_empty()).map(String::from_utf16_lossy).collect();
    match parts.len() {
        0 => vec![],
        1 => vec![slashes(&parts[0])],
        _ => parts[1..].iter().map(|n| format!("{}/{}", slashes(&parts[0]), n)).collect(),
    }
}

/// askopenfilename: None when cancelled. Tk answers with forward slashes.
pub fn open_file(title: &str, filetypes: &[(&str, &str)]) -> Option<String> {
    open(title, filetypes, false).into_iter().next()
}

pub fn open_files(title: &str, filetypes: &[(&str, &str)]) -> Vec<String> {
    open(title, filetypes, true)
}

/// askdirectory: None when cancelled.
pub fn pick_folder(title: &str) -> Option<String> {
    let t = w(title);
    let mut name = vec![0u16; 260];
    let bi = BROWSEINFOW {
        hwndOwner: OWNER.load(Ordering::Relaxed) as _,
        pidlRoot: std::ptr::null_mut(),
        pszDisplayName: name.as_mut_ptr(),
        lpszTitle: t.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
        lpfn: None,
        lParam: 0,
        iImage: 0,
    };
    let pidl = unsafe { SHBrowseForFolderW(&bi) };
    if pidl.is_null() {
        return None;
    }
    let mut path = vec![0u16; 32768];
    let ok = unsafe { SHGetPathFromIDListW(pidl, path.as_mut_ptr()) } != 0;
    unsafe { windows_sys::Win32::System::Com::CoTaskMemFree(pidl as _) };
    if !ok {
        return None;
    }
    let n = path.iter().position(|c| *c == 0).unwrap_or(0);
    Some(slashes(&String::from_utf16_lossy(&path[..n])))
}

/// webbrowser.open / os.startfile: Err(text) when Windows refused.
/// DLSS5_UI_NO_BROWSER (checks and captures) records instead of opening.
pub fn open_url(url: &str) -> Result<(), String> {
    if std::env::var_os("DLSS5_UI_NO_BROWSER").is_some() {
        crate::rt_log(&format!("open (suppressed): {url}"));
        if let Ok(mut o) = OPENED.lock() {
            o.push(url.to_string());
        }
        return Ok(());
    }
    let (op, f) = (w("open"), w(url));
    let r = unsafe {
        ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), f.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL)
    };
    if (r as isize) <= 32 {
        return Err(format!("could not open {url} (error {})", r as isize));
    }
    Ok(())
}

/// What open_url was asked for while suppressed (the checks read it).
pub static OPENED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
