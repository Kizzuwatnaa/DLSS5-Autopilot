"""The watcher in the window: games starting and closing, the answer waiting
when they close, and the next route offered when this one did not work.

Opt-in beyond the window: with "keep watching in the tray" on, closing the
window leaves an icon in the notification area and the answers arrive as
Windows notifications. Off (the default), closing the window quits, as it
always did.
"""
from __future__ import annotations

import os
import threading
import time
from pathlib import Path

from .. import autopilot, clip, community, diagnose, dlss, gpu, i18n, installer, log, prefs, verdicts
from ..lookout import Lookout
from . import theme as T
from . import win
from .ctl_game import (CLOSING_FAULT_NOTE, crash_is_this_session, crashed_waiting, fault_in_this_folder,
                       fault_while_closing, note_closing_fault, waiting_verdict)


class WatchControl:
    def _watch_init(self) -> None:
        self.lookout = Lookout(lambda ev: self.q.put(("look", ev)))
        self.tray = None
        self.hidden_to_tray = False
        self.running: set = set()      # folders the watcher saw start and not yet close
        self.running_since: dict = {}  # ...and when (a 'did it work?' after that outranks the card)
        plans = prefs.get("autopilot_plans")
        # a hand-edited entry that is not a plan is dropped, not raised on
        self.plans: dict = ({k: v for k, v in plans.items() if isinstance(v, dict)}
                            if isinstance(plans, dict) else {})
        self._try_token = None

    def watch_on(self) -> bool:
        return bool(prefs.get("watch_games", True))

    def watch_refresh(self) -> None:
        """Watch every installed game in the library (after a scan, install, uninstall)."""
        if not self.watch_on():
            self.lookout.stop()
            # nothing will say 'closed' any more: a card left at 'is running'
            # would stay there, over every later result (gate 2.1.0)
            self.running.clear()
            self.running_since.clear()
            self._paint_watch()
            return
        n = self.lookout.set_games(self.all_games)
        # a folder no longer watched never sends 'closed' either
        watched = {self._folder_key(g.install_dir) for g in (self.all_games or [])
                   if getattr(g, "installed", False)}
        self.running.intersection_update(watched)
        for k in [k for k in self.running_since if k not in self.running]:
            self.running_since.pop(k, None)
        if n:
            self.lookout.start()
        self._paint_watch()

    def _paint_watch(self) -> None:
        n = self.lookout.count() if self.watch_on() else 0
        self.shell.watching = (bool(n), f"watching {n}" if n else "watch off")
        self.shell.draw_rail()

    def toggle_watch(self) -> None:
        top = self.shell.kit.top()
        if top is not None and getattr(self, "_watch_menu", None) is top:
            self.shell.kit.pop()
            return
        on, bg = self.watch_on(), bool(prefs.get("watch_background", False))
        n = self.lookout.count()
        items = [
            (("\u2022 " if on else "  ") + f"watch installed games ({n}) while the tool is open",
             lambda: (prefs.set_("watch_games", not on), self.watch_refresh())),
            (("\u2022 " if bg else "  ") + "keep watching in the tray when the window is closed",
             lambda: prefs.set_("watch_background", not bg)),
            None,
            ("when a watched game closes, its logs are read and the answer shown", lambda: None, False),
        ]
        self._watch_menu = self.shell.rail_menu(items, "nav_watch", T.px(560), max_rows=8)

    # ------------------------------------------------------------ events
    def _game_at(self, folder):
        key = Path(folder)
        for g in self.all_games:
            try:
                if g.exe and Path(g.install_dir) == key:
                    return g
            except Exception:
                continue
        return None

    def _job_on(self, folder) -> str:
        """What is rewriting this folder right now, or "". An install,
        uninstall or autopilot pass on this game, a DLSS update in the folder
        it sits in, or an "update all" (busy with no action of one game)."""
        def norm(p):
            try:
                return os.path.normcase(os.path.abspath(str(p)))
            except Exception:
                return ""
        key = norm(folder)
        if self.busy:
            g = self.game
            action = str(getattr(self, "action", "") or "")
            if not action:
                return "update all"
            if g is not None and key in (norm(g.install_dir), norm(g.folder)):
                return action
        job = getattr(self, "dlss_job", None)
        if job:
            j = norm(job)
            if key == j or key.startswith(j.rstrip(os.sep) + os.sep):
                return "the dlss update"
        return ""

    def _on_look(self, ev) -> None:
        kind, folder, extra = ev
        g = self._game_at(folder)
        name = g.name if g else Path(folder).name
        if kind == "started":
            self.running.add(self._folder_key(folder))
            self.running_since[self._folder_key(folder)] = time.time()
            self.shell.status(i18n.t("toast.started_watching", game=name))
            if self.game is g and g is not None:
                self.refresh("game", soft=True)
            self.write(f"> {name} started - the watcher read what it loaded", "ok")
            self._clip_watch(folder)
            return
        self.running.discard(self._folder_key(folder))
        self.running_since.pop(self._folder_key(folder), None)
        # A pass that waits for the game to close is rewriting this folder:
        # reading it now answered from half an install, overwrote the result
        # and offered the very route being installed.
        job = self._job_on(folder)
        if job:
            self.write(f"> {name} closed while {job} runs on it - that job gives the answer")
            return
        # closed: read the logs back, off the Tk thread
        self.shell.status(i18n.t("toast.closed_reading", game=name))
        sm = self._sm()

        def work():
            try:
                rep = diagnose.analyse(Path(folder), installer.last_failure(Path(folder)))
            except Exception:
                log.exception("reading a watched game's logs")
                return
            # Windows' fault record, as "did it work?" reads it: without it the
            # watcher said "working" about a session that ended in a crash.
            crash = None
            exe = getattr(getattr(g, "exe", None), "name", "") if g is not None else ""
            if exe:
                try:
                    crash, _said = diagnose.windows_crash(Path(folder), exe)
                except Exception:
                    crash = None
            # the person's own answer in the probe's overlay tab: a "works"
            # records the versions that worked, as "did it work?" yes does
            if g is not None:
                try:
                    autopilot.probe_verdict(g)
                except Exception:
                    log.exception("reading the probe's verdict")
            self.q.put(("lookdiag", (folder, rep, self.offered_routes(g, rep, sm), crash,
                                     self._card_measure(g, folder, rep))))
        threading.Thread(target=work, daemon=True).start()

    # ------------------------------------------------------------ in-game clips
    CLIP_POLL_MS = 1000

    def _clip_watch(self, folder) -> None:
        """While a watched game runs, the in-game tab's 'record' request (a
        file the add-on writes in the game folder) is looked for once a
        second; the clip itself is made off the Tk thread."""
        self.root.after(self.CLIP_POLL_MS, lambda: self._clip_tick(folder))

    def _clip_tick(self, folder) -> None:
        if self._folder_key(folder) not in self.running:
            return
        g = self._game_at(folder)
        target = g.exe if g is not None and g.exe else Path(folder)

        def work():
            try:
                out = clip.poll(target, on_log=lambda t: self.q.put(("log", (f"  {t}", ""))))
            except Exception as e:
                self.q.put(("clippoll", (folder, "", str(e) or type(e).__name__)))
                return
            self.q.put(("clippoll", (folder, str(out) if out else "", "")))
        threading.Thread(target=work, daemon=True).start()

    def _on_clippoll(self, payload) -> None:
        folder, out, err = payload
        g = self._game_at(folder)
        name = g.name if g else Path(folder).name
        if out:
            self.write(f"> {name}: clip saved - {out}", "ok")
            self.shell.status(f"clip saved: {Path(out).name}")
        elif err:
            self.write(f"[fail] {name}: no clip - {err}", "err")
        if self._folder_key(folder) in self.running:
            self._clip_watch(folder)

    @staticmethod
    def _folder_key(folder) -> str:
        try:
            return os.path.normcase(os.path.abspath(str(folder)))
        except Exception:
            return str(folder)

    def is_running(self, g) -> bool:
        return g is not None and self._folder_key(g.install_dir) in self.running

    def _card_measure(self, g, folder, rep):
        """What the session just closed cost, for the card - read the way
        'did it work?' reads it, and for the same routes. Worker thread; None
        when the route logs nothing to read or the game did not run."""
        if g is None or not getattr(rep, "ran", False):
            return None
        try:
            man = diagnose._manifest(Path(folder)) or {}
            route = str(man.get("path") or "")
            if route == dlss.OPTI:
                pass
            elif route == dlss.FEEDER:
                if not (g.bitness == 64 and g.api == "DX11" and not man.get("dxvk")):
                    return None
            else:
                return None
            return self._measure_session(folder, route, 100)
        except Exception:
            return None

    @staticmethod
    def ran(rep, seen: bool = True) -> bool:
        """Did the game run with this install? The diagnosis says so itself
        (`ran`), or its answer does not rest on there being no log
        (`never_ran` False: "DXVK ran and ReShade did not", "loaded nothing
        from this folder"), or the watcher saw the game start and close -
        which refutes "Not started since the install". Every "nothing of
        ours loaded" verdict has ran False, so asking for `ran` alone offered
        no route for the very kind that needs one."""
        return bool(getattr(rep, "ran", False) or seen or not getattr(rep, "never_ran", False))

    @staticmethod
    def offered_routes(g, rep, sm, seen: bool = True) -> list:
        """The routes this game is offered, in the order autopilot would
        try them - only worth the folder walk when the answer is one another
        route could change. Worker thread. `seen`: the watcher saw it run."""
        if g is None or not WatchControl.ran(rep, seen) or not verdicts.route_failed(rep.verdict):
            return []
        try:
            shared = community.cached()
            sup = dlss.detect(g.install_dir, g.folder, g.api, g.bitness or 0, sm, driver=gpu.driver_version(),
                              shared=shared, exe=g.exe)
            return autopilot.plan(sup.recommended, list(sup.options or []), shared or None, g,
                                  klass=community.game_class(g.api, sup.native_dlss, sup.upscaler),
                                  driver=gpu.driver_version() or "")
        except Exception:
            log.exception(f"routes for {g.name}")
            return []

    def _on_lookdiag(self, payload) -> None:
        folder, rep, offered = payload[:3]
        crash = payload[3] if len(payload) > 3 else None
        measured = payload[4] if len(payload) > 4 else None
        g = self._game_at(folder)
        if g is None:
            return
        job = self._job_on(folder)
        if job:
            # a job started while the logs were being read
            self.write(f"> {g.name} closed while {job} runs on it - that job gives the answer")
            return
        if crash is not None and not crash_is_this_session(crash, g.install_dir):
            crash = None                         # an earlier launch's fault
        closing = ""
        if crash is not None and fault_while_closing(g.install_dir, crash):
            # #289: shown - under the answer, and in the report - and not counted
            closing = note_closing_fault(rep, crash)
            crash = None
        mod = str(getattr(crash, "module", "") or "") if crash is not None else ""
        said = str(rep.verdict)
        if crash is not None:
            # the game page's wording (crash_overrides), so the two answers agree
            if said.startswith("Working"):
                said = "It ran, and then the game crashed - Windows recorded the fault" + (
                    f" in {mod}." if mod else ".")
            elif getattr(rep, "never_ran", False) and fault_in_this_folder(crash, g.install_dir):
                said = ("It started, and nothing here recorded the session - Windows recorded the fault"
                        + (f" in {mod}." if mod else "."))
            elif waiting_verdict(rep) and not getattr(rep, "never_ran", False):
                said = crashed_waiting(mod)
                rep.findings = [f for f in rep.findings
                                if "play once and check again" not in f"{f.title} {f.detail}"]
        working = said.startswith("Working") and crash is None
        nxt, why = self.next_route(g, rep, offered)
        if said != str(rep.verdict):
            # #294 #295: the report prints rep.verdict, and it said "Working."
            # beside Windows' fault record - the correction lived in `said`
            # alone. After next_route, which reads the verdict the offered
            # routes were worked out from.
            if getattr(rep, "never_ran", False):
                rep.never_ran = False
                rep.findings = diagnose.drop_never_ran(
                    [f for f in rep.findings if not f.title.startswith("If you DID start it")
                     and not f.title.startswith("The likeliest reason:")])
            rep.verdict = said
            rep.add(diagnose.BAD, f"Windows recorded {getattr(crash, 'exe', 'the game')} faulting"
                    + (f" in {mod}." if mod else "."))
        entry = {"ok": working, "said": said[:90], "fps": None}
        if nxt:
            # Kept with the answer, so "try <route>" outlives a restart. Every
            # other writer of this entry (install, uninstall, autopilot, did
            # it work?) replaces or drops it, and the offer with it.
            entry["next"], entry["why"] = nxt, why
        self.verdicts[str(g.install_dir)] = entry
        prefs.set_("last_verdicts", self.verdicts)
        if self.game is g:
            self._last_diag = rep
            self._last_crash = crash
            self._card_measured = measured if working else None
            self.result = {"kind": "diagnosis", "ok": working, "ran": bool(rep.ran), "title": said,
                           "at": time.time(),
                           "findings": [(f.level, f.title) for f in rep.findings if f.level in ("bad", "warn")][:3]}
        self.write("")
        self.write(f"=== {g.name} closed: {said} ===", "ok" if working else "warn")
        if closing:
            self.write(f"[--]   {closing}")
            self.write(CLOSING_FAULT_NOTE)
        title = i18n.t("toast.closed", game=g.name)
        if crash is not None:
            text = (i18n.t("toast.crashed_in", module=mod) if mod else i18n.t("toast.crashed")) + (f" - {why}" if why else "")
        else:
            text = i18n.t("toast.working") if working else (why or first_words(i18n.verdict(rep.verdict)))
        actions = [(i18n.t("btn.did_it_work"), lambda g=g: self.check_game(g), not nxt)]
        if nxt:
            # try_next runs the rest of the pass from nxt: with more than one
            # route left that is autopilot going on, and it says so
            plan = self.plans.get(str(g.install_dir))
            plan = plan if isinstance(plan, dict) else {}

            def names(v):
                return [r for r in v if isinstance(r, str)] if isinstance(v, list) else []
            done = set(names(plan.get("tried")))
            left = [r for r in names(plan.get("routes")) if r not in done]
            label = i18n.t("btn.try_rest") if len(left) > 1 else i18n.t("btn.try_route", route=community.route_name(nxt))
            actions.insert(0, (label, lambda g=g, nxt=nxt: self.try_next(g, nxt), True))
        toast = dict(title=title, text=text, actions=actions, accent=T.OK if working else T.WARN,
                     glyph="check" if working else "warn", timeout=15000)
        if self.hidden_to_tray and self.tray is not None:
            self.tray.notify(title, text + (" - " + i18n.t("toast.open_to_try", route=community.route_name(nxt)) if nxt else ""), warn=not working)
            # opening the window from the tray lands on this game with the same answer and offer
            self._pending_open = (g, toast)
        else:
            self.shell.toast(**toast)
        self.refresh("library", soft=True)
        self.refresh("game", soft=True)

    def next_route(self, g, rep, offered=None, seen: bool = True):
        """(route, why) when this verdict is one another route could change and
        a route is left to try: the rest of this game's autopilot pass,
        or - for a game that was installed by hand - the routes it is offered.
        `seen`: the watcher saw the game run (its close is why we are here)."""
        if not self.ran(rep, seen) or not verdicts.route_failed(rep.verdict):
            return "", ""
        man = diagnose._manifest(g.install_dir) or {}
        route = str(man.get("path") or getattr(rep, "route", "") or "")
        plan = self.plans.get(str(g.install_dir))
        if not isinstance(plan, dict) or not plan:
            if not offered:
                return "", ""
            # Kept, so "try <route>" continues from here and a later close
            # does not offer the route that just failed again.
            self.remember_plan(g, offered, [route] if route else [])
            plan = self.plans[str(g.install_dir)]
        elif route and route not in (plan.get("tried") or []):
            self.remember_plan(g, plan.get("routes") or [], list(plan.get("tried") or []) + [route])
            plan = self.plans[str(g.install_dir)]
        tried = set(plan.get("tried") or []) | ({route} if route else set())
        left = [r for r in plan.get("routes") or [] if r not in tried]
        if not left:
            return "", ""
        return left[0], verdicts.why_next(rep.verdict, community.route_name(route))

    TRY_WAIT = 10.0          # seconds "try <route>" waits for the game's page to be read

    def try_next(self, g, route) -> None:
        """Open the game and continue its pass from `route`. Waits for the
        page to be read, at most TRY_WAIT, and only while this game stays
        open: the first version polled forever, and a later visit to the game
        installed with no question asked."""
        if self.busy:
            self.shell.status(f"busy with {getattr(self, 'action', '') or 'another job'} - "
                              f"try {community.route_name(route)} when it ends")
            return
        plan = self.plans.get(str(g.install_dir))
        plan = plan if isinstance(plan, dict) else {}
        routes = [r for r in plan.get("routes") or [] if r not in set(plan.get("tried") or [])]
        if route in routes:
            routes = routes[routes.index(route):]
        self.open_game(g)
        token = object()
        self._try_token = token
        deadline = time.monotonic() + self.TRY_WAIT

        def go():
            if self._try_token is not token:
                return                          # a newer "try" replaced this one
            if self.game is not g:
                self._try_token = None          # another game was opened: not this one's install
                return
            if self.support is None:
                if time.monotonic() < deadline:
                    self.root.after(200, go)
                    return
                self._try_token = None
                self.shell.status(f"{g.name} could not be read in time - press autopilot on its page "
                                  f"to try {community.route_name(route)}")
                return
            self._try_token = None
            if self.busy:
                self.shell.status(f"busy with {getattr(self, 'action', '') or 'another job'} - "
                                  f"try {community.route_name(route)} when it ends")
                return
            self.autopilot(routes=routes, ask=False)
        self.root.after(200, go)

    def check_game(self, g) -> None:
        """The toast's 'did it work?': open the game and read its logs once
        its page is read - the same wait, and the same give-up, as try_next."""
        self.open_game(g)
        token = object()
        self._try_token = token
        deadline = time.monotonic() + self.TRY_WAIT

        def go():
            if self._try_token is not token:
                return
            if self.game is not g:
                self._try_token = None
                return
            if self.support is None:
                if time.monotonic() < deadline:
                    self.root.after(200, go)
                    return
                self._try_token = None
                self.shell.status(f"{g.name} could not be read in time - press 'did it work?' on its page")
                return
            self._try_token = None
            if self.busy:
                self.shell.status(f"busy with {getattr(self, 'action', '') or 'another job'} - "
                                  f"press 'did it work?' when it ends")
                return
            self.diagnose()
        self.root.after(200, go)

    def remember_plan(self, g, routes, tried) -> None:
        self.plans[str(g.install_dir)] = {"routes": list(routes), "tried": list(tried)}
        prefs.set_("autopilot_plans", self.plans)

    # ------------------------------------------------------------ the tray
    def on_close(self) -> None:
        # Never the reason the window does not close.
        try:
            self.shell.remember_window()
        except Exception:
            pass
        if prefs.get("watch_background", False) and self.watch_on() and self.lookout.count():
            from .tray import Tray
            if self.tray is None:
                self.tray = Tray("DLSS 5 Autopilot - watching your games", str(win.ico_path()),
                                 lambda ev: self.q.put(("tray", ev)))
            if self.tray.show():
                self.hidden_to_tray = True
                self.root.withdraw()
                self.tray.notify(i18n.t("toast.still_watching"),
                                 i18n.tn("toast.still_watching_text", self.lookout.count()))
                return
        self.quit()

    def _on_tray(self, ev) -> None:
        if ev == "open":
            self.hidden_to_tray = False
            self.root.deiconify()
            self.root.lift()
            try:
                self.root.focus_force()
            except Exception:
                pass
            pending = getattr(self, "_pending_open", None)
            if pending is not None:
                self._pending_open = None
                g, toast = pending
                self.open_game(g)
                self.root.after(400, lambda: self.shell.toast(**toast))
        elif ev == "quit":
            self.quit()

    def quit(self) -> None:
        try:
            self.lookout.stop()
            if self.tray is not None:
                self.tray.hide()
        except Exception:
            pass
        self.root.destroy()


def first_words(text: str, n: int = 60) -> str:
    t = " ".join(str(text or "").split())
    return t if len(t) <= n else t[:n - 1].rstrip() + "\u2026"
