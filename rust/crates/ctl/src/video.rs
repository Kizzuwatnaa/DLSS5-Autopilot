//! core/ui/ctl_video.py: the video player - DLSS 5 on any file, a YouTube
//! link, a webcam or a screen. Logic only - the video page draws it.
//!
//! The player is a portable MPC-HC with the feed installed into it, so it is
//! also a card in the library and installs like a game; this page is
//! everything else it can do. Every listing (cameras, screens) and every
//! download or render runs on a worker.
//!
//! VideoView (on top of View): `open_folder` (Explorer on the downloads or
//! processed folder) and `paint_progress` (the page repaints its progress
//! button in place; false when it is not on screen). The folder and file
//! pickers come from LibraryView.
//!
//! VideoCore (on top of Core): core/video.py - default_dir, prepare,
//! launch, the clipboard's link, play_url, ffmpeg, download, process (the
//! render), the neural-rendering toggle, the capture sources and the feed's
//! frame counts. Long jobs report through one `Prog` callback.

use std::cell::RefCell;

use dlss5_core::py::ops::{cmp, Op};
use dlss5_core::py::{self as py, path as pp};
use dlss5_i18n::t;

use super::*;

pub const PLAYER: &str = dlss5_video::PLAYER;
pub const DOWNLOADS: &str = dlss5_video::DOWNLOADS;
pub const PROCESSED: &str = dlss5_video::PROCESSED;
/// mirror.HOTKEY: the helper closes itself on it
pub const MIRROR_HOTKEY: &str = dlss5_mirror::HOTKEY;

pub trait VideoView {
    fn open_folder(&mut self, path: &str);
    fn paint_progress(&mut self) -> PyResult<bool>;
}

/// What a long video job reports: on_prog(p, m) and on_log(text).
pub enum Prog {
    P(J, J),
    Log(String),
}

pub trait VideoCore {
    fn video_default_dir(&self) -> PyResult<String>;
    fn video_prepare(&self, folder: &str, on: &mut dyn FnMut(Prog)) -> PyResult<G>;
    fn video_launch(&self, dir: &str, file: Option<&str>) -> PyResult<()>;
    fn video_clipboard_url(&self) -> PyResult<J>;
    fn video_play_url(&self, dir: &str, url: &str) -> PyResult<()>;
    fn video_has_ffmpeg(&self, dir: &str) -> PyResult<J>;
    fn video_ensure_ffmpeg(&self, dir: &str, on: &mut dyn FnMut(Prog)) -> PyResult<()>;
    fn video_download(&self, dir: &str, url: &str, full: bool, on: &mut dyn FnMut(Prog)) -> PyResult<J>;
    fn video_process(&self, dir: &str, file: &str, scale: &J, style: &J, on: &mut dyn FnMut(Prog)) -> PyResult<J>;
    fn video_toggle_nr(&self) -> PyResult<J>;
    fn video_list_cameras(&self, dir: &str) -> PyResult<J>;
    fn video_list_screens(&self) -> PyResult<J>;
    /// start_webcam (kind "webcam") or start_screen
    fn video_start_capture(&self, kind: &str, dir: &str, target: &str) -> PyResult<()>;
    /// (frames, motion alive)
    fn video_feed_frames_since(&self, dir: &str, t0: f64) -> PyResult<J>;
    fn video_capture_frames_sent(&self) -> PyResult<J>;
    fn video_stop_webcam(&self) -> PyResult<()>;

    // DLSS 5 on any window: core/mirror.py, through the ported crate. The
    // bodies are here so a Backend needs nothing new; the probes and the
    // egui checks answer them from a script.
    fn mirror_default_dir(&self) -> PyResult<String> {
        Ok(dlss5_mirror::default_dir())
    }
    /// mirror.running_game(): the game running right now, or ""
    fn mirror_running_game(&self) -> PyResult<String> {
        Ok(dlss5_mirror::running_game())
    }
    fn mirror_ready(&self, dir: &str) -> PyResult<bool> {
        Ok(dlss5_mirror::ready(dir))
    }
    /// mirror.targets(): video.list_screens()'s entries
    fn mirror_targets(&self) -> PyResult<Vec<String>> {
        Ok(dlss5_mirror::targets())
    }
    /// mirror.prepare(dir, on_log): the helper in its folder, as a Game
    fn mirror_prepare(&self, dir: &str, on: &mut dyn FnMut(Prog)) -> PyResult<G> {
        dlss5_mirror::prepare(dir, &mut |t: &str| on(Prog::Log(t.to_string()))).map(G::new)
    }
    /// installer.install(g, Options(path=FEEDER, dxvk=False), on_step=, on_log=);
    /// each step reports Prog::P(percent, step name)
    fn mirror_install(&self, g: &G, on: &mut dyn FnMut(Prog)) -> PyResult<()> {
        let game = g.r().clone();
        let mut opt =
            dlss5_installer::Options { path: dlss5_installer::FEEDER.to_string(), dxvk: false, ..Default::default() };
        let on = RefCell::new(on);
        let mut rep = None;
        dlss5_installer::install(
            &game,
            &mut opt,
            &mut |i, n, name| {
                (on.borrow_mut())(Prog::P(ji((i * 100 / n.max(1)) as i64), js(name)));
                Ok(())
            },
            &mut |_, _| {},
            &mut |t| (on.borrow_mut())(Prog::Log(t.to_string())),
            &mut rep,
        )
    }
    /// mirror.start(dir, target): the helper's pid
    fn mirror_start(&self, dir: &str, target: &str) -> PyResult<u32> {
        dlss5_mirror::start(dir, target)
    }
    /// Popen.poll() is None: the pid is still the helper
    fn mirror_alive(&self, pid: u32) -> bool {
        mirror_pid_alive(pid)
    }
    /// Popen.terminate(), only while the pid is still the helper
    fn mirror_stop(&self, pid: u32) -> PyResult<()> {
        if !mirror_pid_alive(pid) {
            return Ok(());
        }
        let o = quiet(std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"]))
            .output()
            .map_err(|e| PyErr::new("OSError", e.to_string()))?;
        if o.status.success() {
            Ok(())
        } else {
            Err(PyErr::new("OSError", String::from_utf8_lossy(&o.stderr).trim().to_string()))
        }
    }
}

pub struct Video {
    /// "", "preparing", "downloading", "rendering"
    pub busy: String,
    pub progress: J,
    pub vprog_job: bool,
    pub cameras: Option<Vec<J>>,
    pub screens: Option<Vec<J>>,
    pub camera: J,
    pub screen: J,
    pub url: String,
    pub full: bool,
    pub scale: J,
    pub style: J,
    pub capturing: String,
    // DLSS 5 on any window (core/mirror.py)
    /// "", "setting up", "starting"
    pub mirror_busy: String,
    /// (percent, line) while it sets up or starts
    pub mirror_progress: Option<(i64, String)>,
    pub mprog_job: bool,
    /// (running game or "", ready) once read
    pub mirror_seen: Option<(String, bool)>,
    pub mirror_targets: Option<Vec<String>>,
    pub mirror_target: String,
    /// the helper's pid while it runs
    pub mirror_pid: Option<u32>,
    /// what it runs over
    pub mirror_on: String,
    /// the last failure, as the core said it
    pub mirror_error: String,
    pub mlook_job: bool,
}

impl Default for Video {
    fn default() -> Self {
        Video {
            busy: String::new(),
            progress: J::Null,
            vprog_job: false,
            cameras: None,
            screens: None,
            camera: js(""),
            screen: js(""),
            url: String::new(),
            full: false,
            scale: js("native"),
            style: ji(0),
            capturing: String::new(),
            mirror_busy: String::new(),
            mirror_progress: None,
            mprog_job: false,
            mirror_seen: None,
            mirror_targets: None,
            mirror_target: String::new(),
            mirror_pid: None,
            mirror_on: String::new(),
            mirror_error: String::new(),
            mlook_job: false,
        }
    }
}

fn poster(post: &mut dyn FnMut(Msg)) -> impl FnMut(Prog) + '_ {
    move |p| match p {
        Prog::P(a, b) => post(Msg::VProg(J::List(vec![a, b]))),
        Prog::Log(t) => post(Msg::Log(t, String::new())),
    }
}

fn head90(u: &str) -> String {
    u.chars().take(90).collect()
}

fn starting() -> J {
    J::List(vec![ji(0), js("starting")])
}

impl Ctl {
    pub fn player(&self, c: &dyn Backend) -> PyResult<Option<G>> {
        c.video_known()
    }

    // ------------------------------------------------------------ set up
    pub fn video_setup(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if v.job_busy() || !self.video.busy.is_empty() {
            return Ok(());
        }
        let known = c.video_known()?;
        let mut folder = match &known {
            Some(g) => g.install_dir(),
            None => c.video_default_dir()?,
        };
        if known.is_none()
            && !v.ask(
                &t!("btn.setup_player"),
                &t!("video.ask_setup", player = PLAYER, folder = folder),
                &t!("btn.use_folder"),
                &t!("btn.choose_another"),
                false,
            )
        {
            let d = v.ask_directory(&t!("video.pick_folder"));
            if d.is_empty() {
                return Ok(());
            }
            folder = py::norm(&d).to_string_lossy().into_owned();
        }
        self.video.busy = "preparing".into();
        self.video.progress = starting();
        v.write("", "");
        v.write("=== video player ===", "head");
        v.write(&format!("> fetching {PLAYER} and yt-dlp into {folder}"), "");
        v.spawn(Box::new(move |c, post| {
            let r = c.video_prepare(&folder, &mut poster(post));
            match r {
                Ok(g) => post(Msg::VideoReady(g)),
                Err(e) if is_fetch_refusal(&e) => post(Msg::VFail(e.msg.clone())),
                Err(e) => {
                    c.log_exception("setting up the video player");
                    post(Msg::VFail(c.format_exc(&e)));
                }
            }
        }));
        v.refresh("video", true);
        Ok(())
    }

    /// Downloads report per chunk (170 MB of ffmpeg is ~680 of these), and
    /// each redrew the whole page. Kept, and painted at most every 100 ms,
    /// in place when the page's progress button is on screen.
    pub(crate) fn on_vprog(&mut self, v: &mut dyn Window, payload: J) {
        self.video.progress = payload;
        if self.video.vprog_job {
            return;
        }
        self.video.vprog_job = true;
        v.after(100, Timer::VideoPaint);
    }

    pub(crate) fn video_paint(&mut self, v: &mut dyn Window) {
        self.video.vprog_job = false;
        if v.page() == "video" {
            if let Ok(true) = v.paint_progress() {
                return;
            }
        }
        v.refresh("video", true);
    }

    pub(crate) fn on_vfail(&mut self, v: &mut dyn Window, text: &str) -> PyResult<()> {
        self.video.busy = String::new();
        self.video.progress = J::Null;
        v.write(text, "err");
        let t = py::strip(text);
        let last = if t.is_empty() { t!("video.it_stopped") } else { py::splitlines(t).last().unwrap_or(&"").to_string() };
        v.error(&t!("title.video"), &last);
        if text.contains("Traceback") {
            v.offer_crash_report();
        }
        v.refresh("video", false);
        Ok(())
    }

    pub(crate) fn on_video_ready(&mut self, v: &mut dyn Window, c: &dyn Backend, g: G) -> PyResult<()> {
        self.video.busy = String::new();
        self.video.progress = J::Null;
        let d = g.install_dir();
        self.lib.all_games.retain(|x| !same_path(&x.install_dir(), &d));
        self.lib.all_games.insert(0, g.clone());
        v.write("> player ready. install puts dlss 5 into it.", "ok");
        self.remember_library(c)?;
        v.open_game(&g);
        Ok(())
    }

    // ------------------------------------------------------------ playing
    fn need_player(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<Option<G>> {
        let g = c.video_known()?;
        if g.is_none() {
            v.info(&t!("title.video"), &t!("video.need_player"));
        }
        Ok(g)
    }

    pub fn video_open_player(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if let Some(g) = self.need_player(v, c)? {
            if let Err(e) = c.video_launch(&g.install_dir(), None) {
                v.error(&t!("video.player_title"), &t!("video.player_failed", err = e.msg));
            }
        }
        Ok(())
    }

    fn link_of(&self, c: &dyn Backend, url: &str) -> PyResult<Option<String>> {
        let u = py::strip(url);
        if !u.is_empty() {
            return Ok(Some(u.to_string()));
        }
        Ok(match c.video_clipboard_url()? {
            J::Str(s) => Some(s),
            _ => None,
        })
    }

    pub fn video_play_url(&mut self, v: &mut dyn Window, c: &dyn Backend, url: &str) -> PyResult<()> {
        let Some(g) = self.need_player(v, c)? else { return Ok(()) };
        let u = self.link_of(c, url)?;
        if !dlss5_video::looks_like_url(u.as_deref()) {
            v.info(&t!("video.play_link_title"), &t!("video.paste_first"));
            return Ok(());
        }
        let u = u.unwrap_or_default();
        self.video.url = u.clone();
        if !g.installed() {
            v.write(
                "!! dlss 5 is not installed into the player yet - install it first; the link still plays, but plain",
                "warn",
            );
        }
        match c.video_play_url(&g.install_dir(), &u) {
            Ok(()) => {
                v.write(&format!("> playing {}", head90(&u)), "ok");
                v.status(&t!("video.status_playing"));
            }
            Err(e) => v.error(&t!("video.player_title"), &t!("video.player_failed", err = e.msg)),
        }
        Ok(())
    }

    pub fn video_open_file(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let Some(g) = self.need_player(v, c)? else { return Ok(()) };
        let (fv, fa) = (t!("video.ft_video"), t!("video.ft_all"));
        let f = v.ask_open_file(&t!("video.pick_play"), &[(&fv, "*.mp4 *.mkv *.mov *.webm *.avi *.m4v *.ts *.wmv"), (&fa, "*.*")]);
        if f.is_empty() {
            return Ok(());
        }
        match c.video_launch(&g.install_dir(), Some(&f)) {
            Ok(()) => v.write(&format!("> playing {} - F6 toggles neural rendering", pp::name(&py::norm(&f).to_string_lossy())), "ok"),
            Err(e) => v.error(&t!("video.player_title"), &t!("video.player_failed", err = e.msg)),
        }
        Ok(())
    }

    pub fn video_download(&mut self, v: &mut dyn Window, c: &dyn Backend, url: &str) -> PyResult<()> {
        let g = self.need_player(v, c)?;
        let Some(g) = g else { return Ok(()) };
        if !self.video.busy.is_empty() {
            return Ok(());
        }
        let u = self.link_of(c, url)?;
        if !dlss5_video::looks_like_url(u.as_deref()) {
            v.info(&t!("video.download_title"), &t!("video.paste_first"));
            return Ok(());
        }
        let u = u.unwrap_or_default();
        self.video.url = u.clone();
        let (folder, full) = (g.install_dir(), self.video.full);
        self.video.busy = "downloading".into();
        self.video.progress = starting();
        v.write("", "");
        v.write(&format!("=== download: {} ===", head90(&u)), "head");
        v.write(&format!("> saving under {}", pp::pjoin(&folder, DOWNLOADS)), "");
        v.spawn(Box::new(move |c, post| {
            let r = (|| -> PyResult<J> {
                if !c.video_has_ffmpeg(&folder)?.truthy() {
                    post(Msg::Log(
                        "      fetching ffmpeg once (170 MB) - youtube serves video and audio apart, it joins them".into(),
                        String::new(),
                    ));
                    c.video_ensure_ffmpeg(&folder, &mut poster(post))?;
                }
                c.video_download(&folder, &u, full, &mut poster(post))
            })();
            match r {
                Ok(f) => post(Msg::VDone("downloaded".into(), f)),
                Err(e) => {
                    c.log_exception("downloading a video");
                    post(Msg::VFail(e.msg.clone()));
                }
            }
        }));
        v.refresh("video", true);
        Ok(())
    }

    pub fn video_render(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let Some(g) = self.need_player(v, c)? else { return Ok(()) };
        if !self.video.busy.is_empty() {
            return Ok(());
        }
        if !g.installed() {
            v.info(&t!("video.render_title"), &t!("video.render_install_first"));
            return Ok(());
        }
        let (fv, fa) = (t!("video.ft_video"), t!("video.ft_all"));
        let f = v.ask_open_file(&t!("video.pick_render"), &[(&fv, "*.mp4 *.mkv *.mov *.webm *.avi *.m4v *.ts"), (&fa, "*.*")]);
        if f.is_empty() {
            return Ok(());
        }
        let (folder, scale, style) = (g.install_dir(), self.video.scale.clone(), self.video.style.clone());
        self.video.busy = "rendering".into();
        self.video.progress = starting();
        v.write("", "");
        v.write(&format!("=== render: {} ===", pp::name(&py::norm(&f).to_string_lossy())), "head");
        v.write(
            "> this runs the model on every frame; a minute of 1080p takes a minute or two on an RTX 4060 Ti.",
            "",
        );
        let file = py::norm(&f).to_string_lossy().into_owned();
        v.spawn(Box::new(move |c, post| {
            let r = c.video_process(&folder, &file, &scale, &style, &mut poster(post));
            match r {
                Ok(out) => post(Msg::VDone("rendered".into(), out)),
                Err(e) => {
                    c.log_exception("rendering a video");
                    post(Msg::VFail(e.msg.clone()));
                }
            }
        }));
        v.refresh("video", true);
        Ok(())
    }

    pub(crate) fn on_vdone(&mut self, v: &mut dyn Window, c: &dyn Backend, what: &str, path: &J) -> PyResult<()> {
        self.video.busy = String::new();
        self.video.progress = J::Null;
        v.write(&format!("> {what}: {}", pstr(path)), "ok");
        let g = c.video_known()?;
        if let Some(g) = g {
            match c.video_launch(&g.install_dir(), Some(&pstr(path))) {
                Ok(()) => v.write("> opening it in the player", "ok"),
                Err(e) => v.write(&format!("!! could not start the player: {}", e.msg), "err"),
            }
        }
        v.status(&if what == "downloaded" { t!("video.status_downloaded") } else { t!("video.status_rendered") });
        v.refresh("video", false);
        Ok(())
    }

    pub fn video_folder(&mut self, v: &mut dyn Window, c: &dyn Backend, which: &str) -> PyResult<()> {
        let Some(g) = self.need_player(v, c)? else { return Ok(()) };
        let d = pp::pjoin(&g.install_dir(), if which == "downloads" { DOWNLOADS } else { PROCESSED });
        if let Err(e) = py::fs::mkdir(&d) {
            if !(e.cls == "FileExistsError" && py::fs::is_dir(&d).unwrap_or(false)) {
                return Err(e);
            }
        }
        v.open_folder(&d);
        Ok(())
    }

    pub fn video_toggle(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if !c.video_toggle_nr()?.truthy() {
            v.info(&t!("video.nr_title"), &t!("video.nr_not_running"));
        }
        Ok(())
    }

    // ------------------------------------------------------------ capture
    pub fn list_sources(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let Some(g) = c.video_known()? else { return Ok(()) };
        let folder = g.install_dir();
        v.spawn(Box::new(move |c, post| {
            let cams = c.video_list_cameras(&folder).unwrap_or(J::List(vec![]));
            let scr = c.video_list_screens().unwrap_or(J::List(vec![]));
            post(Msg::Sources(cams, scr));
        }));
        Ok(())
    }

    pub(crate) fn on_sources(&mut self, v: &mut dyn Window, cams: J, scr: J) -> PyResult<()> {
        let list = |x: J| -> PyResult<Vec<J>> { if x.truthy() { iter_j(&x) } else { Ok(vec![]) } };
        let cams = list(cams)?;
        let scr = list(scr)?;
        self.video.cameras = Some(cams.clone());
        self.video.screens = Some(scr.clone());
        if !cams.is_empty() && !cams.iter().any(|x| jeq(x, &self.video.camera)) {
            self.video.camera = cams[0].clone();
        }
        if !scr.is_empty() && !scr.iter().any(|x| jeq(x, &self.video.screen)) {
            self.video.screen = scr[0].clone();
        }
        v.refresh("video", true);
        Ok(())
    }

    pub fn capture_start(&mut self, v: &mut dyn Window, c: &dyn Backend, kind: &str) -> PyResult<()> {
        let Some(g) = self.need_player(v, c)? else { return Ok(()) };
        let target = if kind == "webcam" { self.video.camera.clone() } else { self.video.screen.clone() };
        if !target.truthy() {
            v.info(
                &dlss5_i18n::t(&format!("video.{kind}"), &[]),
                &if kind == "screen" { t!("video.no_screen") } else { t!("video.no_camera") },
            );
            return Ok(());
        }
        let target = pstr(&target);
        let (folder, t0) = (g.install_dir(), c.time());
        v.write(&format!("> '{target}': starting the capture..."), "");
        let kind = kind.to_string();
        v.spawn(Box::new(move |c, post| match c.video_start_capture(&kind, &folder, &target) {
            Ok(()) => post(Msg::Captured(target, t0)),
            Err(e) => post(Msg::CapFail(e.msg.clone())),
        }));
        Ok(())
    }

    pub(crate) fn on_captured(&mut self, v: &mut dyn Window, c: &dyn Backend, target: String, t0: f64) -> PyResult<()> {
        self.video.capturing = target.clone();
        v.write(&format!("> '{target}' started - checking in 10 s whether the feed is processing it..."), "");
        let Some(g) = c.video_known()? else { return Ok(()) };
        v.after(10000, Timer::CaptureVerify { target, folder: g.install_dir(), t0 });
        v.refresh("video", true);
        Ok(())
    }

    pub(crate) fn capture_verify(&mut self, v: &mut dyn Window, c: &dyn Backend, target: &str, folder: &str, t0: f64)
                                 -> PyResult<()> {
        let (frames, mv) = unpack2(&c.video_feed_frames_since(folder, t0)?)?;
        let sent = c.video_capture_frames_sent()?;
        if sent.truthy() {
            v.write(&format!("> capture: {} frames sent to the player so far", pstr(&sent)), "");
        }
        if cmp(&frames, &ji(3), Op::Ge)? {
            v.write(
                &format!(
                    "> '{target}' through DLSS 5: yes - {} frames processed so far{}. F6 toggles it.",
                    pstr(&frames),
                    if mv.truthy() { ", motion alive" } else { "" }
                ),
                "ok",
            );
            v.status(&t!("video.status_capture_yes", target = target));
        } else {
            v.write(
                "!! the feed has not processed any frames yet. if the player shows the picture, give it a few \
                 seconds; if it shows nothing, another app may hold the camera, or the window is minimised.",
                "warn",
            );
        }
        Ok(())
    }

    pub fn capture_stop(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        c.video_stop_webcam()?;
        self.video.capturing = String::new();
        v.write("> stream stopped", "");
        v.refresh("video", true);
        Ok(())
    }
}

// ------------------------------------------------------------ DLSS 5 on any window

/// ("mirror", (what, data)) on the queue.
pub enum MirrorMsg {
    /// (running game or "", ready, targets)
    Seen(String, bool, Vec<String>),
    Busy(String),
    Prog(i64, String),
    Refused(String),
    Started(u32, String),
    Polled(u32, bool),
    Failed(String),
}

/// The mirror's `root.after` callbacks.
pub enum MirrorTimer {
    Look,
    Paint,
    Poll(u32),
}

#[cfg(windows)]
fn quiet(cmd: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}

#[cfg(not(windows))]
fn quiet(cmd: &mut std::process::Command) -> &mut std::process::Command {
    cmd
}

/// Whether `pid` is still dlss5-mirror.exe (tasklist's own answer; a pid
/// Windows gave to another program since is not ours).
pub fn mirror_pid_alive(pid: u32) -> bool {
    let Ok(o) = quiet(std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"]))
        .output()
    else {
        return false;
    };
    let want = dlss5_mirror::HELPER.to_lowercase();
    String::from_utf8_lossy(&o.stdout).to_lowercase().lines().any(|l| {
        let mut f = l.split("\",\"");
        let name = f.next().unwrap_or("").trim_start_matches('"');
        let p = f.next().unwrap_or("");
        name == want && p == pid.to_string()
    })
}

fn mirror_poster(post: &mut dyn FnMut(Msg)) -> impl FnMut(Prog) + '_ {
    move |p| match p {
        Prog::P(a, b) => post(Msg::Mirror(MirrorMsg::Prog(a.to_float().unwrap_or(0.0) as i64, pstr(&b)))),
        Prog::Log(t) => post(Msg::Log(t, String::new())),
    }
}

impl Ctl {
    /// What the page draws: running, setting up, starting, reading, refused
    /// (a game runs), error, ready or absent (never set up).
    pub fn mirror_state(&self) -> String {
        let m = &self.video;
        if m.mirror_pid.is_some() {
            return "running".into();
        }
        if !m.mirror_busy.is_empty() {
            return m.mirror_busy.clone();
        }
        match &m.mirror_seen {
            None => "reading".into(),
            Some((g, _)) if !g.is_empty() => "refused".into(),
            _ if !m.mirror_error.is_empty() => "error".into(),
            Some((_, true)) => "ready".into(),
            _ => "absent".into(),
        }
    }

    /// A running game, a finished install and what it can run over - a
    /// process walk and a window listing, so on a worker.
    pub fn mirror_look(&mut self, v: &mut dyn Window, _c: &dyn Backend) -> PyResult<()> {
        v.spawn(Box::new(|c, post| {
            let game = c.mirror_running_game().unwrap_or_default();
            let ready = c.mirror_default_dir().and_then(|d| c.mirror_ready(&d)).unwrap_or(false);
            let found = c.mirror_targets().unwrap_or_default();
            post(Msg::Mirror(MirrorMsg::Seen(game, ready, found)));
        }));
        Ok(())
    }

    /// The button: stops the mirror while it runs; otherwise sets it up the
    /// first time (the feeder route into its own folder) and starts it.
    pub fn mirror_go(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        if self.video.mirror_pid.is_some() {
            return self.mirror_stop(v, c);
        }
        if !self.video.mirror_busy.is_empty() {
            return Ok(());
        }
        if v.job_busy() {
            v.info(&t!("mirror.label"), &t!("ask.wait_job"));
            return Ok(());
        }
        if matches!(&self.video.mirror_seen, Some((g, _)) if !g.is_empty()) {
            return Ok(()); // greyed: the page names the game
        }
        let target = self.video.mirror_target.clone();
        if target.is_empty() {
            v.info(&t!("mirror.label"), &t!("mirror.no_target"));
            return Ok(());
        }
        let ready = matches!(self.video.mirror_seen, Some((_, true)));
        self.video.mirror_busy = if ready { "starting" } else { "setting up" }.into();
        self.video.mirror_progress = Some((0, String::new()));
        self.video.mirror_error = String::new();
        v.set_job_busy(true);
        v.set_job_action("mirror");
        v.write("", "");
        v.write("=== dlss 5 on any window ===", "head");
        v.write(&format!("> {target}"), "");
        v.spawn(Box::new(move |c, post| {
            let r = (|| -> PyResult<Option<u32>> {
                let name = c.mirror_running_game()?;
                if !name.is_empty() {
                    post(Msg::Mirror(MirrorMsg::Refused(name)));
                    return Ok(None);
                }
                let d = c.mirror_default_dir()?;
                let g = c.mirror_prepare(&d, &mut mirror_poster(&mut *post))?;
                if !c.mirror_ready(&d)? {
                    post(Msg::Mirror(MirrorMsg::Busy("setting up".into())));
                    c.mirror_install(&g, &mut mirror_poster(&mut *post))?;
                    if !c.mirror_ready(&d)? {
                        return Err(PyErr::new("MirrorError", t!("mirror.not_ready", folder = d)));
                    }
                }
                c.mirror_start(&d, &target).map(Some)
            })();
            match r {
                Ok(Some(pid)) => post(Msg::Mirror(MirrorMsg::Started(pid, target))),
                Ok(None) => {}
                Err(e) => {
                    if e.cls != "MirrorError" {
                        c.log_exception("starting the mirror");
                    }
                    let text = if e.msg.is_empty() { e.cls.clone() } else { e.msg.clone() };
                    post(Msg::Mirror(MirrorMsg::Failed(text)));
                }
            }
        }));
        v.refresh("video", true);
        Ok(())
    }

    pub fn mirror_stop(&mut self, v: &mut dyn Window, c: &dyn Backend) -> PyResult<()> {
        let Some(pid) = self.video.mirror_pid else { return Ok(()) };
        if c.mirror_stop(pid).is_err() {
            c.log_exception("stopping the mirror");
        }
        self.video.mirror_pid = None;
        self.video.mirror_on = String::new();
        v.write("> the mirror stopped", "");
        v.refresh("video", true);
        Ok(())
    }

    fn mirror_done(&mut self, v: &mut dyn Window) {
        self.video.mirror_busy = String::new();
        self.video.mirror_progress = None;
        if v.job_action() == "mirror" {
            v.set_job_busy(false);
            v.set_job_action("");
        }
    }

    /// While a game runs the button stays grey; look again every 5 s while
    /// the page is on screen, so it comes back when the game closes.
    fn mirror_relook_later(&mut self, v: &mut dyn Window) {
        if !self.video.mlook_job {
            self.video.mlook_job = true;
            v.after(5000, Timer::Mirror(MirrorTimer::Look));
        }
    }

    pub(crate) fn mirror_timer(&mut self, v: &mut dyn Window, c: &dyn Backend, t: MirrorTimer) -> PyResult<()> {
        match t {
            MirrorTimer::Look => {
                self.video.mlook_job = false;
                if v.page() == "video" && self.video.mirror_pid.is_none() && self.video.mirror_busy.is_empty() {
                    self.mirror_look(v, c)?;
                }
            }
            MirrorTimer::Paint => {
                self.video.mprog_job = false;
                v.refresh("video", true);
            }
            MirrorTimer::Poll(pid) => {
                // the helper closes itself on its hotkey: noticed here,
                // every 2 s, asked on a worker
                if self.video.mirror_pid != Some(pid) {
                    return Ok(());
                }
                v.spawn(Box::new(move |c, post| {
                    let alive = c.mirror_alive(pid);
                    post(Msg::Mirror(MirrorMsg::Polled(pid, alive)));
                }));
            }
        }
        Ok(())
    }

    pub(crate) fn on_mirror(&mut self, v: &mut dyn Window, c: &dyn Backend, m: MirrorMsg) -> PyResult<()> {
        match m {
            MirrorMsg::Seen(game, ready, found) => {
                let refused = !game.is_empty();
                self.video.mirror_seen = Some((game, ready));
                if !found.is_empty() && !found.contains(&self.video.mirror_target) {
                    self.video.mirror_target = found[0].clone();
                }
                self.video.mirror_targets = Some(found);
                if refused {
                    self.mirror_relook_later(v);
                }
                v.refresh("video", true);
            }
            MirrorMsg::Busy(b) => {
                self.video.mirror_busy = b;
                v.refresh("video", true);
            }
            MirrorMsg::Prog(p, line) => {
                self.video.mirror_progress = Some((p, line));
                if !self.video.mprog_job {
                    self.video.mprog_job = true;
                    v.after(100, Timer::Mirror(MirrorTimer::Paint));
                }
            }
            MirrorMsg::Refused(name) => {
                self.mirror_done(v);
                let ready = matches!(self.video.mirror_seen, Some((_, true)));
                v.write(&format!("!! {}", dlss5_mirror::refusal(&name)), "warn");
                self.video.mirror_seen = Some((name, ready));
                self.mirror_relook_later(v);
                v.refresh("video", true);
            }
            MirrorMsg::Started(pid, target) => {
                self.mirror_done(v);
                self.video.mirror_pid = Some(pid);
                self.video.mirror_on = target.clone();
                self.video.mirror_seen = Some((String::new(), true));
                v.write(&format!("> the mirror runs over {target} - {} closes it", dlss5_mirror::HOTKEY), "ok");
                v.status(&t!("mirror.status_running", target = target));
                v.after(2000, Timer::Mirror(MirrorTimer::Poll(pid)));
                v.refresh("video", true);
            }
            MirrorMsg::Polled(pid, alive) => {
                if self.video.mirror_pid != Some(pid) {
                    return Ok(());
                }
                if alive {
                    v.after(2000, Timer::Mirror(MirrorTimer::Poll(pid)));
                    return Ok(());
                }
                self.video.mirror_pid = None;
                self.video.mirror_on = String::new();
                v.write("> the mirror closed", "");
                v.refresh("video", true);
            }
            MirrorMsg::Failed(text) => {
                self.mirror_done(v);
                v.write(&format!("!! {text}"), "err");
                self.video.mirror_error = text;
                self.mirror_look(v, c)?;
                v.refresh("video", true);
            }
        }
        Ok(())
    }
}
