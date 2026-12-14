//! Starting somebody else's program from this one - the port of
//! core/child.py.
//!
//! The Python release is a PyInstaller onefile: its bootloader unpacks into
//! %TEMP%\_MEIxxxxx and calls SetDllDirectoryW on that folder, and Windows
//! hands that setting to every child, AHEAD of System32: a game started with
//! 'play' found OUR vcruntime140.dll first and RPCS3 refused to start
//! (#287). child.py lifts the DLL directory for the moment of creation.
//!
//! A Rust build has no bootloader, no unpack folder and never calls
//! SetDllDirectoryW, so there is nothing to lift: that half of child.py
//! (_set_dll_directory, the lock, the `_MEIPASS` branch) is the "running
//! from source" path here, for good. What stays is the environment: a child
//! gets selfupdate::clean_env() unless the caller passes one, so _PYI_*
//! variables inherited from a Python build never reach it (#136).
//!
//! The command line is built with subprocess.list2cmdline, so the program
//! sees the arguments Python would have given it. LIMIT: std quotes the
//! program name itself ("cmd" arrives as "\"cmd\"" in GetCommandLineW) and
//! resolves a bare name without looking in the current folder.
#![allow(clippy::result_large_err)] // PyErr is a whole Python exception: class, text, chain

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::repr::{float_repr, repr_str};
pub use dlss5_core::py::subprocess::list2cmdline;

/// subprocess's stdin/stdout/stderr values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Io {
    #[default]
    Inherit,
    Pipe,
    Null,
    /// stderr=subprocess.STDOUT: where stdout goes
    Stdout,
}

#[derive(Clone, Debug, Default)]
pub struct Opts {
    /// None: this process's environment without the bootloader's bookkeeping
    pub env: Option<Vec<(String, String)>>,
    pub cwd: Option<String>,
    pub creationflags: u32,
    pub stdin: Io,
    pub stdout: Io,
    pub stderr: Io,
}

fn stdio(io: Io) -> Stdio {
    match io {
        Io::Inherit | Io::Stdout => Stdio::inherit(),
        Io::Pipe => Stdio::piped(),
        Io::Null => Stdio::null(),
    }
}

/// A started program. With stdout=PIPE and stderr=STDOUT both go into one
/// pipe, read from `merged` (Child.stdout is None then).
pub struct Popen {
    pub child: Child,
    pub merged: Option<std::io::PipeReader>,
}

/// subprocess.Popen for a program that is not this tool.
///
/// `env` defaults to this process's without the bootloader's bookkeeping.
pub fn popen(args: &[String], opts: &Opts) -> PyResult<Popen> {
    let Some(prog) = args.first() else {
        return Err(PyErr::new("IndexError", "list index out of range"));
    };
    let mut cmd = Command::new(prog);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if args.len() > 1 {
            cmd.raw_arg(list2cmdline(&args[1..]));
        }
        cmd.creation_flags(opts.creationflags);
    }
    #[cfg(not(windows))]
    cmd.args(&args[1..]);
    let env = opts.env.clone().unwrap_or_else(dlss5_selfupdate::clean_env);
    cmd.env_clear().envs(env);
    if let Some(c) = &opts.cwd {
        cmd.current_dir(c);
    }
    cmd.stdin(stdio(opts.stdin));
    let ioe = |e: std::io::Error| PyErr::io(&e, None);
    let mut merged = None;
    match (opts.stdout, opts.stderr) {
        (Io::Pipe, Io::Stdout) => {
            let (r, w) = std::io::pipe().map_err(ioe)?;
            cmd.stdout(w.try_clone().map_err(ioe)?).stderr(w);
            merged = Some(r);
        }
        (Io::Null, Io::Stdout) => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
        (o, e) => {
            cmd.stdout(stdio(o)).stderr(stdio(e));
        }
    }
    let child = cmd.spawn().map_err(|e| {
        // std's own "program not found" carries no Windows code; CreateProcess
        // says ERROR_FILE_NOT_FOUND, in the system's language
        if e.kind() == std::io::ErrorKind::NotFound && e.raw_os_error().is_none() {
            ioe(std::io::Error::from_raw_os_error(2))
        } else {
            ioe(e)
        }
    })?;
    // the parent's copies of the write end go with `cmd`, or the reader
    // never sees the end of the pipe
    drop(cmd);
    Ok(Popen { child, merged })
}

/// subprocess.CompletedProcess
#[derive(Clone, Debug)]
pub struct Completed {
    pub args: Vec<String>,
    pub returncode: i64,
    pub stdout: Option<Vec<u8>>,
    pub stderr: Option<Vec<u8>>,
}

fn args_repr(args: &[String]) -> String {
    format!("[{}]", args.iter().map(|a| repr_str(a)).collect::<Vec<_>>().join(", "))
}

fn code(st: std::process::ExitStatus) -> i64 {
    st.code().map(|c| c as u32 as i64).unwrap_or(1)
}

/// subprocess.run for a program that is not this tool.
///
/// In Python the DLL directory is lifted while the program is CREATED, not
/// while it is waited for (an `ffmpeg -list_devices` held the lock for 20 s
/// behind a hung camera driver). Here there is nothing to lift. LIMIT:
/// capture_output together with an explicit stdout/stderr is not refused
/// as the original refuses it.
pub fn run(args: &[String], opts: &Opts, input: Option<&[u8]>, capture_output: bool, timeout: Option<f64>, check: bool) -> PyResult<Completed> {
    let mut o = opts.clone();
    if capture_output {
        o.stdout = Io::Pipe;
        o.stderr = Io::Pipe;
    }
    if input.is_some() {
        o.stdin = Io::Pipe;
    }
    let Popen { child: mut p, merged } = popen(args, &o)?;
    let feed = p.stdin.take().map(|mut w| {
        let data = input.unwrap_or_default().to_vec();
        thread::spawn(move || {
            let _ = w.write_all(&data);
        })
    });
    let reader = |r: Option<Box<dyn Read + Send>>| {
        r.map(|mut r| {
            thread::spawn(move || {
                let mut v = Vec::new();
                let _ = r.read_to_end(&mut v);
                v
            })
        })
    };
    let out_t = match merged {
        Some(m) => reader(Some(Box::new(m) as Box<dyn Read + Send>)),
        None => reader(p.stdout.take().map(|x| Box::new(x) as Box<dyn Read + Send>)),
    };
    let err_t = reader(p.stderr.take().map(|x| Box::new(x) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match p.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(e) => return Err(PyErr::io(&e, None)),
        }
        if let Some(t) = timeout {
            if start.elapsed().as_secs_f64() >= t {
                let _ = p.kill();
                let _ = p.wait();
                let _ = out_t.map(|h| h.join());
                let _ = err_t.map(|h| h.join());
                return Err(PyErr::new(
                    "TimeoutExpired",
                    format!("Command '{}' timed out after {} seconds", args_repr(args), float_repr(t)),
                ));
            }
        }
        thread::sleep(Duration::from_millis(5));
    };
    if let Some(f) = feed {
        let _ = f.join();
    }
    let stdout = out_t.map(|h| h.join().unwrap_or_default());
    let stderr = err_t.map(|h| h.join().unwrap_or_default());
    let rc = code(status);
    if check && rc != 0 {
        return Err(PyErr::new(
            "CalledProcessError",
            format!("Command '{}' returned non-zero exit status {rc}.", args_repr(args)),
        ));
    }
    Ok(Completed { args: args.to_vec(), returncode: rc, stdout, stderr })
}

/// What text=True makes of captured bytes: decoded with `encoding` (None:
/// the ANSI code page, Python's locale encoding), then universal newlines.
pub fn text(b: &[u8], encoding: Option<&str>, replace: bool) -> PyResult<String> {
    let s = match encoding.map(|e| e.to_lowercase().replace(['-', '_'], "")) {
        Some(e) if e == "utf8" => {
            if replace {
                dlss5_core::py::text::decode_replace(b)
            } else {
                dlss5_core::py::text::decode_utf8(b)?
            }
        }
        _ => ansi(b, replace)?,
    };
    Ok(s.replace("\r\n", "\n").replace('\r', "\n"))
}

/// subprocess.run(..., text=True): CompletedProcess with str output.
#[derive(Clone, Debug)]
pub struct CompletedText {
    pub args: Vec<String>,
    pub returncode: i64,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
}

/// How many of stdin/stdout/stderr are pipes: communicate() reads two or
/// more on threads, one in place.
pub fn pipes(opts: &Opts, input: bool, capture_output: bool) -> usize {
    [input || opts.stdin == Io::Pipe, capture_output || opts.stdout == Io::Pipe, capture_output || opts.stderr == Io::Pipe]
        .iter()
        .filter(|x| **x)
        .count()
}

/// Decode one captured stream of text-mode output.
///
/// FIXED (child-decode): communicate() gave a stream the decoder refuses
/// back as None with two or more pipes (the reader thread's traceback went
/// to stderr) and raised UnicodeDecodeError with one. The person's own
/// code page (cp1254: 81, 8D-90, 9D, 9E undefined) is enough to hit it,
/// and video._probe then failed on `.stdout.splitlines()`. A refused
/// stream is decoded with errors="replace" instead; `pipes` no longer
/// changes the answer.
pub fn decode_stream(b: Option<Vec<u8>>, _pipes: usize, encoding: Option<&str>, replace: bool) -> PyResult<Option<String>> {
    match b {
        None => Ok(None),
        Some(b) => match text(&b, encoding, replace) {
            Ok(s) => Ok(Some(s)),
            Err(_) => text(&b, encoding, true).map(Some),
        },
    }
}

/// run() in text mode.
#[allow(clippy::too_many_arguments)]
pub fn run_text(
    args: &[String],
    opts: &Opts,
    input: Option<&str>,
    capture_output: bool,
    timeout: Option<f64>,
    check: bool,
    encoding: Option<&str>,
    replace: bool,
) -> PyResult<CompletedText> {
    // stdin is a TextIOWrapper: "\n" goes out as "\r\n". LIMIT: the text is
    // sent as UTF-8, not in the ANSI code page.
    let input = input.map(|s| s.replace('\n', "\r\n"));
    let c = run(args, opts, input.as_deref().map(str::as_bytes), capture_output, timeout, check)?;
    let n = pipes(opts, input.is_some(), capture_output);
    Ok(CompletedText {
        args: c.args,
        returncode: c.returncode,
        stdout: decode_stream(c.stdout, n, encoding, replace)?,
        stderr: decode_stream(c.stderr, n, encoding, replace)?,
    })
}

/// Python's cpXXXX codecs leave undefined the bytes Windows passes through
/// as C1 controls (cp1252: 81 8D 8F 90 9D; cp1254 adds 8E 9E).
#[cfg(windows)]
fn ansi(b: &[u8], replace: bool) -> PyResult<String> {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
    let conv = |x: &[u8]| -> Vec<u16> {
        if x.is_empty() {
            return Vec::new();
        }
        unsafe {
            let n = MultiByteToWideChar(CP_ACP, 0, x.as_ptr(), x.len() as i32, std::ptr::null_mut(), 0);
            let mut w = vec![0u16; n.max(0) as usize];
            if n > 0 {
                MultiByteToWideChar(CP_ACP, 0, x.as_ptr(), x.len() as i32, w.as_mut_ptr(), n);
            }
            w
        }
    };
    let undefined = |c: u8| (0x80..0xa0).contains(&c) && conv(&[c]) == [c as u16];
    let mut out = String::new();
    let mut start = 0;
    for (i, &c) in b.iter().enumerate() {
        if undefined(c) {
            if !replace {
                return Err(PyErr::new(
                    "UnicodeDecodeError",
                    format!("'charmap' codec can't decode byte 0x{c:02x} in position {i}: character maps to <undefined>"),
                ));
            }
            out.push_str(&String::from_utf16_lossy(&conv(&b[start..i])));
            out.push('\u{fffd}');
            start = i + 1;
        }
    }
    out.push_str(&String::from_utf16_lossy(&conv(&b[start..])));
    Ok(out)
}

#[cfg(not(windows))]
fn ansi(b: &[u8], _replace: bool) -> PyResult<String> {
    Ok(String::from_utf8_lossy(b).into_owned())
}
