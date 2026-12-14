"""The video player: DLSS 5 on any file, a YouTube link, a webcam or a screen.

Logic only - vidpage draws it. The player is a portable MPC-HC with the feed
installed into it, so it is also a card in the library and installs like a
game; this page is everything else it can do. Every listing (cameras,
screens) and every download or render runs on a worker - the 1.9 window
listed screens on the Tk thread.
"""
from __future__ import annotations

import threading
import time
import traceback
from pathlib import Path

from .. import i18n, installer, log, mirror, sources, video
from ..i18n import t


class VideoControl:
    def _video_init(self) -> None:
        self.video_busy = ""          # "", "preparing", "downloading", "rendering"
        self.video_progress: tuple | None = None
        self._vprog_job = None
        self.cameras: list[str] | None = None
        self.screens: list[str] | None = None
        self.camera = ""
        self.screen = ""
        self.video_url = ""
        self.video_full = False
        self.video_scale = "native"
        self.video_style = 0
        # DLSS 5 on any window (core/mirror.py)
        self.mirror_busy = ""         # "", "setting up", "starting"
        self.mirror_progress: tuple | None = None
        self._mprog_job = None
        self.mirror_seen: tuple | None = None    # (running game or "", ready) once read
        self.mirror_targets: list[str] | None = None
        self.mirror_target = ""
        self.mirror_proc = None       # the helper's Popen while it runs
        self.mirror_on = ""           # what it runs over
        self.mirror_error = ""        # the last failure, as the core said it
        self._mlook_job = None

    def player(self):
        return video.known()

    # ------------------------------------------------------------ set up
    def video_setup(self) -> None:
        if self.busy or self.video_busy:
            return
        known = video.known()
        folder = known.install_dir if known else video.default_dir()
        if not known:
            if not self.shell.ask(t("btn.setup_player"), t("video.ask_setup", player=video.PLAYER, folder=folder),
                                  t("btn.use_folder"), t("btn.choose_another")):
                from tkinter import filedialog
                d = filedialog.askdirectory(title=t("video.pick_folder"), parent=self.root)
                if not d:
                    return
                folder = Path(d)
        self.video_busy, self.video_progress = "preparing", (0, "starting")
        self.write("")
        self.write("=== video player ===", "head")
        self.write(f"> fetching {video.PLAYER} and yt-dlp into {folder}")

        def work():
            try:
                g = video.prepare(folder, on_prog=lambda p, m: self.q.put(("vprog", (p, m))),
                                  on_log=lambda t: self.q.put(("log", t)))
                self.q.put(("video_ready", g))
            except (sources.RateLimited, sources.Unavailable) as e:
                self.q.put(("vfail", str(e)))
            except Exception:
                log.exception("setting up the video player")
                self.q.put(("vfail", traceback.format_exc()))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("video", soft=True)

    def _on_vprog(self, payload) -> None:
        """Downloads report per chunk (170 MB of ffmpeg is ~680 of these), and
        each redrew the whole page. Kept, and painted at most every 100 ms,
        in place when the page's progress button is on screen."""
        self.video_progress = payload
        if getattr(self, "_vprog_job", None) is not None:
            return

        def paint():
            self._vprog_job = None
            page = getattr(self.shell, "page", None)
            try:
                if page is not None and page.name == "video" and page.paint_progress():
                    return
            except Exception:
                pass
            self.refresh("video", soft=True)
        try:
            self._vprog_job = self.root.after(100, paint)
        except Exception:
            self._vprog_job = None
            self.refresh("video", soft=True)

    def _on_vfail(self, text) -> None:
        self.video_busy, self.video_progress = "", None
        text = str(text)
        self.write(text, "err")
        self.shell.error(t("title.video"), text.strip().splitlines()[-1] if text.strip() else t("video.it_stopped"))
        if "Traceback" in text:
            self.offer_crash_report()
        self.refresh("video")

    def _on_video_ready(self, g) -> None:
        self.video_busy, self.video_progress = "", None
        self.all_games = [x for x in self.all_games if x.install_dir != g.install_dir]
        self.all_games.insert(0, g)
        self.write("> player ready. install puts dlss 5 into it.", "ok")
        self.remember_library()
        self.open_game(g)

    # ------------------------------------------------------------ playing
    def _need_player(self):
        g = video.known()
        if g is None:
            self.shell.info(t("title.video"), t("video.need_player"))
        return g

    def video_open_player(self) -> None:
        g = self._need_player()
        if g:
            try:
                video.launch(g.install_dir)
            except Exception as e:
                self.shell.error(t("video.player_title"), t("video.player_failed", err=e))

    def video_play_url(self, url: str) -> None:
        g = self._need_player()
        if not g:
            return
        u = (url or "").strip() or video.clipboard_url(self.root)
        if not video.looks_like_url(u):
            self.shell.info(t("video.play_link_title"), t("video.paste_first"))
            return
        self.video_url = u
        if not g.installed:
            self.write("!! dlss 5 is not installed into the player yet - install it first; the link still plays, "
                       "but plain", "warn")
        try:
            video.play_url(g.install_dir, u)
            self.write(f"> playing {u[:90]}", "ok")
            self.shell.status(t("video.status_playing"))
        except Exception as e:
            self.shell.error(t("video.player_title"), t("video.player_failed", err=e))

    def video_open_file(self) -> None:
        g = self._need_player()
        if not g:
            return
        from tkinter import filedialog
        f = filedialog.askopenfilename(title=t("video.pick_play"), parent=self.root,
                                       filetypes=[(t("video.ft_video"), "*.mp4 *.mkv *.mov *.webm *.avi *.m4v *.ts *.wmv"),
                                                  (t("video.ft_all"), "*.*")])
        if not f:
            return
        try:
            video.launch(g.install_dir, f)
            self.write(f"> playing {Path(f).name} - F6 toggles neural rendering", "ok")
        except Exception as e:
            self.shell.error(t("video.player_title"), t("video.player_failed", err=e))

    def video_download(self, url: str) -> None:
        g = self._need_player()
        if not g or self.video_busy:
            return
        u = (url or "").strip() or video.clipboard_url(self.root)
        if not video.looks_like_url(u):
            self.shell.info(t("video.download_title"), t("video.paste_first"))
            return
        self.video_url = u
        folder, full = g.install_dir, self.video_full
        self.video_busy, self.video_progress = "downloading", (0, "starting")
        self.write("")
        self.write(f"=== download: {u[:90]} ===", "head")
        self.write(f"> saving under {folder / video.DOWNLOADS}")

        def work():
            try:
                if not video.has_ffmpeg(folder):
                    self.q.put(("log", "      fetching ffmpeg once (170 MB) - youtube serves video and audio "
                                       "apart, it joins them"))
                    video.ensure_ffmpeg(folder, on_prog=lambda p, m: self.q.put(("vprog", (p, m))),
                                        on_log=lambda t: self.q.put(("log", t)))
                f_ = video.download(folder, u, full_quality=full,
                                    on_prog=lambda p, m: self.q.put(("vprog", (p, m))),
                                    on_log=lambda t: self.q.put(("log", t)))
                self.q.put(("vdone", ("downloaded", f_)))
            except Exception as e:
                log.exception("downloading a video")
                self.q.put(("vfail", str(e)))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("video", soft=True)

    def video_render(self) -> None:
        g = self._need_player()
        if not g or self.video_busy:
            return
        if not g.installed:
            self.shell.info(t("video.render_title"), t("video.render_install_first"))
            return
        from tkinter import filedialog
        f = filedialog.askopenfilename(title=t("video.pick_render"), parent=self.root,
                                       filetypes=[(t("video.ft_video"), "*.mp4 *.mkv *.mov *.webm *.avi *.m4v *.ts"),
                                                  (t("video.ft_all"), "*.*")])
        if not f:
            return
        folder, scale, style = g.install_dir, self.video_scale, self.video_style
        self.video_busy, self.video_progress = "rendering", (0, "starting")
        self.write("")
        self.write(f"=== render: {Path(f).name} ===", "head")
        self.write("> this runs the model on every frame; a minute of 1080p takes a minute or two on an RTX 4060 Ti.")

        def work():
            try:
                out = video.process(folder, Path(f), scale=scale, style=style,
                                    on_prog=lambda p, m: self.q.put(("vprog", (p, m))),
                                    on_log=lambda t: self.q.put(("log", t)))
                self.q.put(("vdone", ("rendered", out)))
            except Exception as e:
                log.exception("rendering a video")
                self.q.put(("vfail", str(e)))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("video", soft=True)

    def _on_vdone(self, payload) -> None:
        what, path = payload
        self.video_busy, self.video_progress = "", None
        self.write(f"> {what}: {path}", "ok")
        g = video.known()
        try:
            if g:
                video.launch(g.install_dir, str(path))
                self.write("> opening it in the player", "ok")
        except Exception as e:
            self.write(f"!! could not start the player: {e}", "err")
        self.shell.status(t("video.status_downloaded") if what == "downloaded" else t("video.status_rendered"))
        self.refresh("video")

    def video_folder(self, which: str) -> None:
        import webbrowser
        g = self._need_player()
        if not g:
            return
        d = g.install_dir / (video.DOWNLOADS if which == "downloads" else video.PROCESSED)
        d.mkdir(exist_ok=True)
        webbrowser.open(str(d))

    def video_toggle(self) -> None:
        if not video.toggle_nr():
            self.shell.info(t("video.nr_title"), t("video.nr_not_running"))

    # ------------------------------------------------------------ capture
    def list_sources(self) -> None:
        g = video.known()
        if g is None:
            return
        folder = g.install_dir

        def work():
            try:
                cams = video.list_cameras(folder)
            except Exception:
                cams = []
            try:
                scr = video.list_screens()
            except Exception:
                scr = []
            self.q.put(("sources", (cams, scr)))
        threading.Thread(target=work, daemon=True).start()

    def _on_sources(self, payload) -> None:
        cams, scr = payload
        self.cameras, self.screens = list(cams or []), list(scr or [])
        if self.cameras and self.camera not in self.cameras:
            self.camera = self.cameras[0]
        if self.screens and self.screen not in self.screens:
            self.screen = self.screens[0]
        self.refresh("video", soft=True)

    def capture_start(self, kind: str) -> None:
        g = self._need_player()
        if not g:
            return
        target = self.camera if kind == "webcam" else self.screen
        if not target:
            self.shell.info(t("video." + kind), t("video.no_screen") if kind == "screen" else t("video.no_camera"))
            return
        folder, t0 = g.install_dir, time.time()
        self.write(f"> '{target}': starting the capture...")

        def work():
            try:
                (video.start_webcam if kind == "webcam" else video.start_screen)(folder, target)
                self.q.put(("captured", (target, t0)))
            except Exception as e:
                self.q.put(("capfail", str(e)))
        threading.Thread(target=work, daemon=True).start()

    def _on_captured(self, payload) -> None:
        target, t0 = payload
        self.capturing = target
        self.write(f"> '{target}' started - checking in 10 s whether the feed is processing it...")
        g = video.known()
        if g is None:
            return
        folder = g.install_dir

        def verify():
            frames, mv = video.feed_frames_since(folder, t0)
            sent = video.capture_frames_sent()
            if sent:
                self.write(f"> capture: {sent} frames sent to the player so far")
            if frames >= 3:
                self.write(f"> '{target}' through DLSS 5: yes - {frames} frames processed so far"
                           + (", motion alive" if mv else "") + ". F6 toggles it.", "ok")
                self.shell.status(t("video.status_capture_yes", target=target))
            else:
                self.write("!! the feed has not processed any frames yet. if the player shows the picture, give it "
                           "a few seconds; if it shows nothing, another app may hold the camera, or the window is "
                           "minimised.", "warn")
        self.root.after(10000, verify)
        self.refresh("video", soft=True)

    def _on_capfail(self, text) -> None:
        self.write(f"!! capture: {text}", "err")
        self.shell.error(t("video.capture_title"), str(text))

    def capture_stop(self) -> None:
        video.stop_webcam()
        self.capturing = ""
        self.write("> stream stopped")
        self.refresh("video", soft=True)

    # ------------------------------------------------------------ DLSS 5 on any window
    def mirror_state(self) -> str:
        """What the page draws: running, setting up, starting, reading,
        refused (a game runs), error, ready or absent (never set up)."""
        if self.mirror_proc is not None:
            return "running"
        if self.mirror_busy:
            return self.mirror_busy
        if self.mirror_seen is None:
            return "reading"
        if self.mirror_seen[0]:
            return "refused"
        if self.mirror_error:
            return "error"
        return "ready" if self.mirror_seen[1] else "absent"

    def mirror_look(self) -> None:
        """A running game, a finished install and what it can run over - a
        process walk and a window listing, so on a worker."""
        def work():
            try:
                game = mirror.running_game()
            except Exception:
                game = ""
            try:
                ready = bool(mirror.ready(mirror.default_dir()))
            except Exception:
                ready = False
            try:
                found = [str(x) for x in mirror.targets()]
            except Exception:
                found = []
            self.q.put(("mirror", ("seen", (game, ready, found))))
        threading.Thread(target=work, daemon=True).start()

    def mirror_go(self) -> None:
        """The button: stops the mirror while it runs; otherwise sets it up
        the first time (the feeder route into its own folder) and starts it."""
        if self.mirror_proc is not None:
            self.mirror_stop()
            return
        if self.mirror_busy:
            return
        if self.busy:
            self.shell.info(t("mirror.label"), t("ask.wait_job"))
            return
        if self.mirror_seen is not None and self.mirror_seen[0]:
            return                       # greyed: the page names the game
        target = self.mirror_target
        if not target:
            self.shell.info(t("mirror.label"), t("mirror.no_target"))
            return
        ready = bool(self.mirror_seen and self.mirror_seen[1])
        self.mirror_busy = "starting" if ready else "setting up"
        self.mirror_progress, self.mirror_error = (0, ""), ""
        self.busy, self.action = True, "mirror"
        self.write("")
        self.write("=== dlss 5 on any window ===", "head")
        self.write(f"> {target}")

        def step(i, n, name):
            self.q.put(("mirror", ("prog", (int(i * 100 / max(1, n)), str(name)))))

        def work():
            try:
                name = mirror.running_game()
                if name:
                    self.q.put(("mirror", ("refused", name)))
                    return
                d = mirror.default_dir()
                g = mirror.prepare(d, on_log=lambda s: self.q.put(("log", s)))
                if not mirror.ready(d):
                    self.q.put(("mirror", ("busy", "setting up")))
                    installer.install(g, installer.Options(path=installer.FEEDER, dxvk=False), on_step=step,
                                      on_log=lambda s: self.q.put(("log", s)))
                    if not mirror.ready(d):
                        raise mirror.MirrorError(t("mirror.not_ready", folder=d))
                proc = mirror.start(d, target)
                self.q.put(("mirror", ("started", (proc, target))))
            except mirror.MirrorError as e:
                self.q.put(("mirror", ("failed", str(e))))
            except Exception as e:
                log.exception("starting the mirror")
                self.q.put(("mirror", ("failed", str(e) or type(e).__name__)))
        threading.Thread(target=work, daemon=True).start()
        self.refresh("video", soft=True)

    def mirror_stop(self) -> None:
        p = self.mirror_proc
        if p is None:
            return
        try:
            p.terminate()
        except Exception:
            log.exception("stopping the mirror")
        self.mirror_proc, self.mirror_on = None, ""
        self.write("> the mirror stopped")
        self.refresh("video", soft=True)

    def _mirror_done(self) -> None:
        self.mirror_busy, self.mirror_progress = "", None
        if getattr(self, "action", "") == "mirror":
            self.busy, self.action = False, ""

    def _mirror_relook_later(self) -> None:
        """While a game runs the button stays grey; look again every 5 s
        while the page is on screen, so it comes back when the game closes."""
        if self._mlook_job is None:
            self._mlook_job = self.root.after(5000, self._mirror_relook)

    def _mirror_relook(self) -> None:
        self._mlook_job = None
        page = getattr(self.shell, "page", None)
        if page is not None and page.name == "video" and self.mirror_proc is None and not self.mirror_busy:
            self.mirror_look()

    def _mirror_paint(self) -> None:
        self._mprog_job = None
        self.refresh("video", soft=True)

    def _mirror_poll(self, p) -> None:
        """The helper closes itself on its hotkey: noticed here, every 2 s,
        asked on a worker."""
        if self.mirror_proc is not p:
            return

        def work():
            try:
                alive = p.poll() is None
            except Exception:
                alive = False
            self.q.put(("mirror", ("polled", (p, alive))))
        threading.Thread(target=work, daemon=True).start()

    def _on_mirror(self, payload) -> None:
        what, data = payload
        if what == "seen":
            game, ready, found = data
            self.mirror_seen = (str(game or ""), bool(ready))
            self.mirror_targets = list(found)
            if self.mirror_targets and self.mirror_target not in self.mirror_targets:
                self.mirror_target = self.mirror_targets[0]
            if self.mirror_seen[0]:
                self._mirror_relook_later()
            self.refresh("video", soft=True)
        elif what == "busy":
            self.mirror_busy = data
            self.refresh("video", soft=True)
        elif what == "prog":
            self.mirror_progress = data
            if self._mprog_job is None:
                self._mprog_job = self.root.after(100, self._mirror_paint)
        elif what == "refused":
            self._mirror_done()
            self.mirror_seen = (str(data), bool(self.mirror_seen and self.mirror_seen[1]))
            self.write(f"!! {mirror.refusal(data)}", "warn")
            self._mirror_relook_later()
            self.refresh("video", soft=True)
        elif what == "started":
            p, target = data
            self._mirror_done()
            self.mirror_proc, self.mirror_on = p, target
            self.mirror_seen = ("", True)
            self.write(f"> the mirror runs over {target} - {mirror.HOTKEY} closes it", "ok")
            self.shell.status(t("mirror.status_running", target=target))
            self.root.after(2000, lambda: self._mirror_poll(p))
            self.refresh("video", soft=True)
        elif what == "polled":
            p, alive = data
            if self.mirror_proc is not p:
                return
            if alive:
                self.root.after(2000, lambda: self._mirror_poll(p))
                return
            self.mirror_proc, self.mirror_on = None, ""
            self.write("> the mirror closed")
            self.refresh("video", soft=True)
        elif what == "failed":
            self._mirror_done()
            self.mirror_error = str(data)
            self.write(f"!! {data}", "err")
            self.mirror_look()
            self.refresh("video", soft=True)
