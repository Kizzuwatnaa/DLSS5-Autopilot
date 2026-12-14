//! What subprocess hands a child on Windows: the command line
//! (list2cmdline) and the environment (os.environ).

/// subprocess.list2cmdline: the MS C runtime's quoting rules.
pub fn list2cmdline(args: &[String]) -> String {
    let mut out = String::new();
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let quote = a.is_empty() || a.contains(' ') || a.contains('\t');
        if quote {
            out.push('"');
        }
        let mut bs = 0usize;
        for c in a.chars() {
            match c {
                '\\' => bs += 1,
                '"' => {
                    out.push_str(&"\\".repeat(bs * 2 + 1));
                    out.push('"');
                    bs = 0;
                }
                _ => {
                    out.push_str(&"\\".repeat(bs));
                    bs = 0;
                    out.push(c);
                }
            }
        }
        out.push_str(&"\\".repeat(bs));
        if quote {
            out.push_str(&"\\".repeat(bs));
            out.push('"');
        }
    }
    out
}

/// os.environ on Windows: names upper-cased, in the order the process
/// block has them, without the hidden per-drive "=D:" entries (Windows adds
/// one when the process sets a folder on that drive current; Python's
/// environ never lists them, so a child started with it does not get them).
pub fn environ() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (k, v) in std::env::vars_os() {
        let k = k.to_string_lossy().to_uppercase();
        if k.starts_with('=') {
            continue;
        }
        let v = v.to_string_lossy().into_owned();
        match out.iter_mut().find(|(a, _)| *a == k) {
            Some(slot) => slot.1 = v,
            None => out.push((k, v)),
        }
    }
    out
}

/// shutil.which(cmd) on Windows, Python 3.13, mode F_OK | X_OK.
pub fn which(cmd: &str) -> Option<String> {
    use super::path as pp;
    let (dirname, cmd) = pp::split(cmd);
    let mut path: Vec<String> = if !dirname.is_empty() {
        vec![dirname]
    } else {
        let p = std::env::var("PATH").unwrap_or_else(|_| ".;C:\\bin".into());
        if p.is_empty() {
            return None;
        }
        let mut v: Vec<String> = p.split(';').map(String::from).collect();
        if needs_curdir(&cmd) {
            v.insert(0, ".".into());
        }
        v
    };
    let src = std::env::var("PATHEXT")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".into());
    let pathext: Vec<String> =
        src.split(';').filter(|e| !e.is_empty()).map(|e| e.trim_end_matches('.').to_string()).collect();
    let mut files: Vec<String> = pathext.iter().map(|e| format!("{cmd}{e}")).collect();
    let up = cmd.to_uppercase();
    if pathext.iter().any(|e| up.ends_with(&e.to_uppercase())) {
        files.insert(0, cmd.clone());
    }
    let mut seen = std::collections::HashSet::new();
    for d in path.drain(..) {
        if seen.insert(pp::normcase(&d)) {
            for f in &files {
                let name = pp::join(&d, f);
                let m = std::fs::metadata(&name);
                if m.as_ref().is_ok_and(|m| !m.is_dir()) {
                    return Some(name);
                }
            }
        }
    }
    None
}

#[cfg(windows)]
fn needs_curdir(cmd: &str) -> bool {
    let w: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
    unsafe { windows_sys::Win32::System::Environment::NeedCurrentDirectoryForExePathW(w.as_ptr()) != 0 }
}

#[cfg(not(windows))]
fn needs_curdir(_cmd: &str) -> bool {
    true
}
