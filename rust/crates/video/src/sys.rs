//! What video.py does to the machine, behind two traits so the diff can
//! stub it: `Sys` starts programs, sleeps, reads the clock and starts
//! threads; `Desktop` is the handful of user32/kernel32 calls the capture,
//! the window feed and the F6 toggle make. The real ones are here; the
//! probe has the fakes.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::time::Instant;

use dlss5_child::{self as child, CompletedText, Opts};
use dlss5_core::py::err::{PyErr, PyResult};

/// A started program, as video.py handles one.
pub trait Proc: Send {
    fn pid(&self) -> u32;
    /// Popen.poll()
    fn poll(&mut self) -> Option<i64>;
    /// Popen.wait(timeout); TimeoutExpired past the timeout
    fn wait(&mut self, timeout: Option<f64>) -> PyResult<i64>;
    fn kill(&mut self) -> PyResult<()>;
    /// p.stdin.write(b)
    fn write_stdin(&mut self, b: &[u8]) -> PyResult<()>;
    /// p.stdin.close()
    fn close_stdin(&mut self) -> PyResult<()>;
    /// one line of stdout (stderr merged when asked), up to and with b"\n";
    /// None at the end
    fn read_line(&mut self) -> PyResult<Option<Vec<u8>>>;
}

/// A started thread.
pub trait Handle: Send + Sync {
    fn alive(&self) -> bool;
}

/// Programs, the clock, threads.
pub trait Sys: Send + Sync {
    fn popen(&self, args: &[String], opts: &Opts) -> PyResult<Box<dyn Proc>>;
    /// child.run(..., capture_output=True, text=True)
    fn run_text(&self, args: &[String], opts: &Opts, timeout: Option<f64>, encoding: Option<&str>, replace: bool)
        -> PyResult<CompletedText>;
    /// process(): dec | tool | enc. Each line tool writes to stderr goes to
    /// on_line until it answers false. (enc's exit code, tool's, enc's stderr)
    fn pipeline(
        &self,
        dec: &[String],
        tool: &[String],
        tool_cwd: &str,
        enc: &[String],
        flags: u32,
        on_line: &mut dyn FnMut(&[u8]) -> bool,
    ) -> PyResult<(i64, Option<i64>, Vec<u8>)>;
    fn sleep(&self, secs: f64);
    fn monotonic(&self) -> f64;
    /// threading.Thread(target=f, daemon=True).start(); `name` is the
    /// target's __name__
    fn spawn(&self, name: &str, f: Box<dyn FnOnce() + Send>) -> Arc<dyn Handle>;
}

pub type Rect = (i32, i32, i32, i32);

/// The user32/kernel32 calls, one method each (rect is GetWindowRect's
/// left, top, right, bottom).
pub trait Desktop: Send + Sync {
    fn set_dpi_aware(&self);
    /// EnumDisplayMonitors, in its own order; Err when the call raised
    fn monitors(&self) -> PyResult<Vec<Rect>>;
    /// EnumWindows, in its own order
    fn windows(&self) -> PyResult<Vec<isize>>;
    fn is_visible(&self, h: isize) -> bool;
    fn text_length(&self, h: isize) -> i32;
    fn text(&self, h: isize, cap: i32) -> String;
    fn rect(&self, h: isize) -> Rect;
    fn is_window(&self, h: isize) -> bool;
    fn is_iconic(&self, h: isize) -> bool;
    fn show_window(&self, h: isize, cmd: i32);
    fn set_window_pos(&self, h: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32);
    fn find_window(&self, class: &str) -> isize;
    fn window_pid(&self, h: isize) -> u32;
    fn set_foreground(&self, h: isize);
    fn key(&self, vk: u8, scan: u8, flags: u32);
    fn kernel_sleep(&self, ms: u32);
    /// grab_window(): (width, height, BGRA) of the window's own content
    fn grab(&self, h: isize) -> (i32, i32, Vec<u8>);
}

// ------------------------------------------------------------ the real Sys

struct RealProc {
    p: child::Popen,
    out: Option<BufReader<Box<dyn Read + Send>>>,
    rc: Option<i64>,
}

fn code(st: std::process::ExitStatus) -> i64 {
    st.code().map(|c| c as u32 as i64).unwrap_or(1)
}

fn ioe(e: std::io::Error) -> PyErr {
    PyErr::io(&e, None)
}

impl Proc for RealProc {
    fn pid(&self) -> u32 {
        self.p.child.id()
    }
    fn poll(&mut self) -> Option<i64> {
        if self.rc.is_none() {
            if let Ok(Some(st)) = self.p.child.try_wait() {
                self.rc = Some(code(st));
            }
        }
        self.rc
    }
    fn wait(&mut self, timeout: Option<f64>) -> PyResult<i64> {
        let Some(t) = timeout else {
            let st = self.p.child.wait().map_err(ioe)?;
            self.rc = Some(code(st));
            return Ok(code(st));
        };
        let end = Instant::now() + std::time::Duration::from_secs_f64(t.max(0.0));
        loop {
            if let Some(rc) = self.poll() {
                return Ok(rc);
            }
            if Instant::now() >= end {
                return Err(PyErr::new("TimeoutExpired", format!("timed out after {t} seconds")));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    fn kill(&mut self) -> PyResult<()> {
        if self.rc.is_some() {
            return Ok(());
        }
        self.p.child.kill().map_err(ioe)
    }
    fn write_stdin(&mut self, b: &[u8]) -> PyResult<()> {
        let Some(s) = self.p.child.stdin.as_mut() else {
            return Err(PyErr::new("ValueError", "write to closed file"));
        };
        s.write_all(b).and_then(|_| s.flush()).map_err(|e| {
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                PyErr::new("BrokenPipeError", "[Errno 32] Broken pipe")
            } else {
                ioe(e)
            }
        })
    }
    fn close_stdin(&mut self) -> PyResult<()> {
        drop(self.p.child.stdin.take());
        Ok(())
    }
    fn read_line(&mut self) -> PyResult<Option<Vec<u8>>> {
        if self.out.is_none() {
            let r: Option<Box<dyn Read + Send>> = match self.p.merged.take() {
                Some(m) => Some(Box::new(m)),
                None => self.p.child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
            };
            match r {
                Some(r) => self.out = Some(BufReader::new(r)),
                None => return Ok(None),
            }
        }
        let mut buf = Vec::new();
        let n = self.out.as_mut().unwrap().read_until(b'\n', &mut buf).map_err(ioe)?;
        Ok(if n == 0 { None } else { Some(buf) })
    }
}

struct RealHandle(std::thread::JoinHandle<()>);

impl Handle for RealHandle {
    fn alive(&self) -> bool {
        !self.0.is_finished()
    }
}

/// The machine itself.
pub struct RealSys {
    t0: Instant,
}

impl Default for RealSys {
    fn default() -> Self {
        RealSys { t0: Instant::now() }
    }
}

fn command(args: &[String], flags: u32) -> PyResult<std::process::Command> {
    let Some(prog) = args.first() else {
        return Err(PyErr::new("IndexError", "list index out of range"));
    };
    let mut cmd = std::process::Command::new(prog);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if args.len() > 1 {
            cmd.raw_arg(child::list2cmdline(&args[1..]));
        }
        cmd.creation_flags(flags);
    }
    #[cfg(not(windows))]
    {
        let _ = flags;
        cmd.args(&args[1..]);
    }
    cmd.env_clear().envs(dlss5_selfupdate::clean_env());
    Ok(cmd)
}

impl Sys for RealSys {
    fn popen(&self, args: &[String], opts: &Opts) -> PyResult<Box<dyn Proc>> {
        let p = child::popen(args, opts)?;
        Ok(Box::new(RealProc { p, out: None, rc: None }))
    }

    fn run_text(&self, args: &[String], opts: &Opts, timeout: Option<f64>, encoding: Option<&str>, replace: bool)
        -> PyResult<CompletedText> {
        child::run_text(args, opts, None, true, timeout, false, encoding, replace)
    }

    fn pipeline(
        &self,
        dec: &[String],
        tool: &[String],
        tool_cwd: &str,
        enc: &[String],
        flags: u32,
        on_line: &mut dyn FnMut(&[u8]) -> bool,
    ) -> PyResult<(i64, Option<i64>, Vec<u8>)> {
        use std::process::Stdio;
        let mut c1 = command(dec, flags)?;
        let mut p1 = c1.stdout(Stdio::piped()).spawn().map_err(ioe)?;
        let mut c2 = command(tool, flags)?;
        c2.stdin(Stdio::from(p1.stdout.take().unwrap())).stdout(Stdio::piped()).stderr(Stdio::piped());
        c2.current_dir(tool_cwd);
        let mut p2 = c2.spawn().map_err(ioe)?;
        let mut c3 = command(enc, flags)?;
        c3.stdin(Stdio::from(p2.stdout.take().unwrap())).stderr(Stdio::piped());
        let mut p3 = c3.spawn().map_err(ioe)?;
        let mut e3 = p3.stderr.take().unwrap();
        let enc_err = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = e3.read_to_end(&mut b);
            b
        });
        // DIVERGENCE: when the reader stops (a line it could not parse), the
        // rest of the tool's stderr is drained here so the tool never blocks
        // on a full pipe; Python's dead pump thread leaves it unread.
        let mut r = BufReader::new(p2.stderr.take().unwrap());
        let mut reading = true;
        loop {
            let mut line = Vec::new();
            match r.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if reading {
                        reading = on_line(&line);
                    }
                }
            }
        }
        let rc3 = code(p3.wait().map_err(ioe)?);
        let rc2 = code(p2.wait().map_err(ioe)?);
        let _ = p1.wait();
        Ok((rc3, Some(rc2), enc_err.join().unwrap_or_default()))
    }

    fn sleep(&self, secs: f64) {
        if secs > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(secs));
        }
    }

    fn monotonic(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }

    fn spawn(&self, _name: &str, f: Box<dyn FnOnce() + Send>) -> Arc<dyn Handle> {
        Arc::new(RealHandle(std::thread::spawn(f)))
    }
}

// -------------------------------------------------------- the real Desktop

/// user32 and kernel32 themselves.
#[derive(Default)]
pub struct RealDesktop;

#[cfg(windows)]
mod win {
    use super::Rect;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HDC, HMONITOR,
    };
    use windows_sys::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::keybd_event;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, SetProcessDPIAware, SetWindowPos, ShowWindow,
        SET_WINDOW_POS_FLAGS, SHOW_WINDOW_CMD,
    };

    pub fn h(v: isize) -> HWND {
        v as HWND
    }

    unsafe extern "system" fn mon_cb(_m: HMONITOR, _dc: HDC, r: *mut RECT, lp: LPARAM) -> BOOL {
        let out = &mut *(lp as *mut Vec<Rect>);
        let r = &*r;
        out.push((r.left, r.top, r.right, r.bottom));
        1
    }

    unsafe extern "system" fn win_cb(hw: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp as *mut Vec<isize>);
        out.push(hw as isize);
        1
    }

    pub fn monitors() -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(mon_cb), &mut out as *mut _ as LPARAM) };
        out
    }

    pub fn windows() -> Vec<isize> {
        let mut out: Vec<isize> = Vec::new();
        unsafe { EnumWindows(Some(win_cb), &mut out as *mut _ as LPARAM) };
        out
    }

    pub fn dpi() {
        unsafe { SetProcessDPIAware() };
    }
    pub fn visible(v: isize) -> bool {
        unsafe { IsWindowVisible(h(v)) != 0 }
    }
    pub fn text_length(v: isize) -> i32 {
        unsafe { GetWindowTextLengthW(h(v)) }
    }
    pub fn text(v: isize, cap: i32) -> String {
        let mut b = vec![0u16; cap.max(1) as usize];
        let n = unsafe { GetWindowTextW(h(v), b.as_mut_ptr(), cap) };
        b.truncate(n.max(0) as usize);
        String::from_utf16_lossy(&b)
    }
    pub fn rect(v: isize) -> Rect {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(h(v), &mut r) };
        (r.left, r.top, r.right, r.bottom)
    }
    pub fn is_window(v: isize) -> bool {
        unsafe { IsWindow(h(v)) != 0 }
    }
    pub fn is_iconic(v: isize) -> bool {
        unsafe { IsIconic(h(v)) != 0 }
    }
    pub fn show(v: isize, cmd: i32) {
        unsafe { ShowWindow(h(v), cmd as SHOW_WINDOW_CMD) };
    }
    pub fn pos(v: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) {
        unsafe { SetWindowPos(h(v), h(after), x, y, cx, cy, flags as SET_WINDOW_POS_FLAGS) };
    }
    pub fn find(class: &str) -> isize {
        let w: Vec<u16> = class.encode_utf16().chain(Some(0)).collect();
        unsafe { FindWindowW(w.as_ptr(), std::ptr::null()) as isize }
    }
    pub fn pid(v: isize) -> u32 {
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(h(v), &mut p) };
        p
    }
    pub fn foreground(v: isize) {
        unsafe { SetForegroundWindow(h(v)) };
    }
    pub fn key(vk: u8, scan: u8, flags: u32) {
        unsafe { keybd_event(vk, scan, flags, 0) };
    }
    pub fn ksleep(ms: u32) {
        unsafe { windows_sys::Win32::System::Threading::Sleep(ms) };
    }

    /// grab_window: PrintWindow(PW_RENDERFULLCONTENT) into a top-down DIB.
    pub fn grab(v: isize) -> (i32, i32, Vec<u8>) {
        let (l, t, r, b) = rect(v);
        let wd = (r - l) & !1;
        let ht = (b - t) & !1;
        if wd < 2 || ht < 2 {
            return (0, 0, Vec::new());
        }
        unsafe {
            let hdc = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(hdc);
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: 44,
                biWidth: wd,
                biHeight: -ht,
                biPlanes: 1,
                biBitCount: 32,
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbm = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if hbm.is_null() || bits.is_null() {
                DeleteDC(mem);
                ReleaseDC(std::ptr::null_mut(), hdc);
                return (0, 0, Vec::new());
            }
            let old = SelectObject(mem, hbm);
            PrintWindow(h(v), mem, super::super::PW_RENDERFULLCONTENT as PRINT_WINDOW_FLAGS);
            let buf = std::slice::from_raw_parts(bits as *const u8, (wd * ht * 4) as usize).to_vec();
            SelectObject(mem, old);
            DeleteObject(hbm);
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), hdc);
            (wd, ht, buf)
        }
    }
}

#[cfg(windows)]
impl Desktop for RealDesktop {
    fn set_dpi_aware(&self) {
        win::dpi()
    }
    fn monitors(&self) -> PyResult<Vec<Rect>> {
        Ok(win::monitors())
    }
    fn windows(&self) -> PyResult<Vec<isize>> {
        Ok(win::windows())
    }
    fn is_visible(&self, h: isize) -> bool {
        win::visible(h)
    }
    fn text_length(&self, h: isize) -> i32 {
        win::text_length(h)
    }
    fn text(&self, h: isize, cap: i32) -> String {
        win::text(h, cap)
    }
    fn rect(&self, h: isize) -> Rect {
        win::rect(h)
    }
    fn is_window(&self, h: isize) -> bool {
        win::is_window(h)
    }
    fn is_iconic(&self, h: isize) -> bool {
        win::is_iconic(h)
    }
    fn show_window(&self, h: isize, cmd: i32) {
        win::show(h, cmd)
    }
    fn set_window_pos(&self, h: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) {
        win::pos(h, after, x, y, cx, cy, flags)
    }
    fn find_window(&self, class: &str) -> isize {
        win::find(class)
    }
    fn window_pid(&self, h: isize) -> u32 {
        win::pid(h)
    }
    fn set_foreground(&self, h: isize) {
        win::foreground(h)
    }
    fn key(&self, vk: u8, scan: u8, flags: u32) {
        win::key(vk, scan, flags)
    }
    fn kernel_sleep(&self, ms: u32) {
        win::ksleep(ms)
    }
    fn grab(&self, h: isize) -> (i32, i32, Vec<u8>) {
        win::grab(h)
    }
}
