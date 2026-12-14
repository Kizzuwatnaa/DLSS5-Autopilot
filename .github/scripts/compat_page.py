"""The compatibility list as one page people can search (#304).

compatibility.py adds the shared results up per game for the tool to read
before an install. That sum hides what #304 asked for: a result is a fact
about a game on one card, one driver and one build, not about the game. So
the workflow also hands this script one row per configuration - the same
results, kept apart instead of added up - and it writes a single static
page for GitHub Pages:

    python .github/scripts/compat_page.py              # docs/compatibility.json -> _site/
    python .github/scripts/compat_page.py --out DIR

Beside it, one page per game (/games/<slug>/), a searchable index of them
(/games/), sitemap.xml and robots.txt - see write_games(). The log doctor
(/doctor/) is built by doctor.yml and added to the same Pages artifact by
both workflows after this script runs; every page links it.

Run on its own it has only the per-game sums, and the page says so instead
of offering filters it cannot apply. Everything is inline: no CDN, nothing
fetched after the page loads. Every string in the data was typed by
whoever opened an issue, so the page builds its rows with textContent and
the data block cannot close its own script tag.
"""
from __future__ import annotations

import argparse
import html
import json
import math
import os
import re
import shutil
import sys
import unicodedata
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from core.gpu import SM_NAMES               # noqa: E402  one table of card families
from core.community import MIN_REPORTS      # noqa: E402  the tool's own "enough to say" line
from core.community import (MIN_SETTINGS, PAGE_URL, SET_KEYS,  # noqa: E402
                            clean_settings, route_name)
from core import setcode                    # noqa: E402  the D5- settings codes

# The fields of one configuration row, in the order compatibility.py keys them.
KEYS = ("exe", "route", "build", "api", "sm", "gpu", "driver", "tool")
REPO_URL = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot"


def family(sm: str) -> str:
    """'sm_89' -> 'RTX 40', or 'other'. The filter's own short name."""
    try:
        name = SM_NAMES.get(int(str(sm).lower().replace("sm_", "")), "")
    except ValueError:
        name = ""
    return name.split(" (")[0].split(" /")[0] if name.startswith("RTX") else "other"


def bench(rows) -> list[list]:
    """A game's "benchmarks by graphics card" rows (community.bench_rows) as
    the page reads them: [card, route, "WxH" or "", results, fps on, fps
    off]. A row of any other shape is dropped - the file is published, and
    this page must not stop on one bad row."""
    out = []
    for r in rows if isinstance(rows, list) else []:
        if not isinstance(r, dict):
            continue
        on, off, n = r.get("on"), r.get("off"), r.get("n")
        if (not isinstance(r.get("gpu"), str) or not isinstance(r.get("route"), str)
                or not all(isinstance(v, (int, float)) and not isinstance(v, bool)
                           and math.isfinite(v) and v > 0
                           for v in (on, off, n))):
            continue
        w, h = r.get("w"), r.get("h")
        size = f"{w}x{h}" if isinstance(w, int) and isinstance(h, int) and w > 0 and h > 0 else ""
        out.append([r["gpu"][:40], r["route"][:20], size, int(n), float(on), float(off)])
    return out


def data(payload: dict, rows: list[dict]) -> dict:
    """What the page reads: every game, and its configurations when there are any."""
    by_exe: dict[str, list] = {}
    for r in rows:
        if not isinstance(r, dict) or not r.get("exe"):
            continue
        gpu = str(r.get("gpu") or "")
        for word in ("NVIDIA ", "GeForce "):
            gpu = gpu.replace(word, "")
        by_exe.setdefault(str(r["exe"]), []).append([
            str(r.get("route") or ""), str(r.get("build") or ""),
            str(r.get("api") or ""), family(str(r.get("sm") or "")), gpu.strip(),
            str(r.get("driver") or ""), str(r.get("tool") or ""),
            int(r.get("worked") or 0), int(r.get("failed") or 0),
            str(r.get("last") or "")])
    games = []
    for exe, g in (payload.get("games") or {}).items():
        if not isinstance(g, dict):
            continue
        games.append({"exe": exe, "name": str(g.get("name") or exe),
                      "routes": g.get("routes") or {},
                      "measured": g.get("measured") or {},
                      "drivers": g.get("drivers") or {},
                      "bench": bench(g.get("bench")),
                      "configs": sorted(by_exe.get(exe, []), key=lambda c: c[9], reverse=True)})
    return {"generated": str(payload.get("generated") or ""),
            "min": MIN_REPORTS,
            "reports": int(payload.get("reports") or 0),
            "detailed": bool(rows), "games": games}


PAGE = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>DLSS 5 Autopilot - compatibility</title>
<meta name="description" content="Shared DLSS 5 Autopilot results: which route worked in which game, on which card and driver.">
<style>
:root{color-scheme:dark light;--bg:#0a0b0d;--surf:#14161a;--surf2:#1b1e23;--line:#23272d;--text:#ece9e2;--muted:#8c929b;--dim:#767c86;--amber:#e6ac50;--ok:#86d493;--bad:#ec6f5f}
@media (prefers-color-scheme:light){:root{--bg:#f6f4ef;--surf:#fff;--surf2:#efece5;--line:#d9d5cc;--text:#1d1f23;--muted:#555b64;--dim:#6a7079;--amber:#8a5a00;--ok:#1e6b2e;--bad:#b3261e}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 "Cascadia Mono",Consolas,ui-monospace,monospace}
main{max-width:1100px;margin:0 auto;padding:24px 16px 48px}
h1{font-size:18px;margin:0 0 4px;color:var(--amber);font-weight:600}
a{color:var(--amber)}
.sub{color:var(--muted);margin:0 0 20px}
.bar{display:flex;flex-wrap:wrap;gap:8px;margin-bottom:8px}
input,select{background:var(--surf);color:var(--text);border:1px solid var(--line);border-radius:4px;padding:8px 10px;font:inherit;min-width:0}
input:focus,select:focus{outline:1px solid var(--amber);border-color:var(--amber)}
#q{flex:1 1 260px}
select{flex:0 1 auto}
.count{color:var(--dim);margin:0 0 12px}
.game{border:1px solid var(--line);background:var(--surf);border-radius:4px;margin-bottom:8px}
.game>button{all:unset;display:flex;flex-wrap:wrap;gap:4px 12px;align-items:baseline;width:100%;padding:10px 12px;cursor:pointer;box-sizing:border-box}
.game>button:hover .name,.game>button:focus-visible .name{color:var(--amber)}
.game>button:focus-visible{outline:1px solid var(--amber)}
.name{font-weight:600;flex:1 1 220px}
.chips{display:flex;flex-wrap:wrap;gap:6px}
.chip{background:var(--surf2);border:1px solid var(--line);border-radius:3px;padding:0 6px;color:var(--muted);white-space:nowrap}
.chip b{font-weight:600}
.all{color:var(--ok)}.none{color:var(--bad)}.some{color:var(--amber)}
.detail{display:none;border-top:1px solid var(--line);padding:8px 12px 12px}
.open .detail{display:block}
.cost{color:var(--muted);margin:4px 0 8px}
.wrap{overflow-x:auto}
table{border-collapse:collapse;width:100%;min-width:640px}
th,td{text-align:left;padding:4px 8px;border-bottom:1px solid var(--line);white-space:nowrap}
th{color:var(--dim);font-weight:400}
.note{color:var(--muted);background:var(--surf2);border-radius:4px;padding:6px 10px;margin:0 0 16px}
.best{color:var(--muted);flex-basis:100%}
.best b{color:var(--text);font-weight:600}
@media (max-width:600px){input,select{font-size:16px;flex:1 1 45%}#q{flex-basis:100%}}
footer{color:var(--dim);margin-top:24px}
</style>
</head>
<body>
<main>
<h1>DLSS 5 Autopilot - compatibility</h1>
<p class="sub"><span id="sub"></span> <a href="__REPO__/releases/latest">Latest release</a></p>
<p class="sub"><a href="games/">One page per game</a>__DOCTOR__</p>
<p class="note" id="note" hidden></p>
<div class="bar">
<input id="q" type="search" placeholder="search a game" aria-label="search a game" autocomplete="off">
<select id="route" aria-label="route"><option value="">every route</option></select>
<select id="api" aria-label="graphics API"><option value="">every API</option></select>
<select id="fam" aria-label="card family"><option value="">every card</option></select>
<select id="drv" aria-label="driver"><option value="">every driver</option></select>
<select id="res" aria-label="result"><option value="">any result</option><option value="w">worked</option><option value="f">did not work</option></select>
</div>
<p class="count" id="count"></p>
<div id="list"></div>
<footer>A result gets here when somebody presses <b>share the result</b> in the tool and posts the issue it opens.
Results the tool could not see and nobody confirmed are left out. <a href="__REPO__">DLSS 5 Autopilot</a></footer>
</main>
<script type="application/json" id="data">__DATA__</script>
<script>
(function(){
var D=JSON.parse(document.getElementById("data").textContent);
var $=function(id){return document.getElementById(id)};
function el(tag,cls,txt){var e=document.createElement(tag);if(cls)e.className=cls;if(txt!=null)e.textContent=txt;return e}
function tone(w,t){return w===t?"all":(w===0?"none":"some")}
/*best*/function best(by,min){var t=0,ks=Object.keys(by).sort();ks.forEach(function(r){t+=by[r][0]+by[r][1]});if(t<min)return null;var r=ks.slice().sort(function(a,b){return by[b][0]-by[a][0]||by[a][1]-by[b][1]})[0];return r&&by[r][0]?r:null}/*end*/
function dkey(v){return v.split(".").map(function(n){return ("0000"+n).slice(-4)}).join(".")}
$("sub").textContent=D.reports+" shared results across "+D.games.length+" games"+(D.generated?", rebuilt "+D.generated.slice(0,10):"")+". A result belongs to one card, driver and build - the same game can work on one and fail on another.";
var routes={},fams={},drvs={},apis={};
D.games.forEach(function(g){Object.keys(g.routes).forEach(function(r){routes[r]=1});g.configs.forEach(function(c){if(c[2])apis[c[2]]=1;if(c[3])fams[c[3]]=1;if(c[5])drvs[c[5]]=1})});
function fill(sel,vals){vals.forEach(function(v){var o=el("option",null,v);o.value=v;sel.appendChild(o)})}
fill($("route"),Object.keys(routes).sort());
fill($("api"),Object.keys(apis).sort());
fill($("fam"),Object.keys(fams).sort());
fill($("drv"),Object.keys(drvs).sort(function(a,b){return dkey(b)<dkey(a)?-1:1}));
if(!D.detailed){$("api").disabled=$("fam").disabled=$("drv").disabled=true;$("note").hidden=false;$("note").textContent="This copy has only the totals per game and route; API, card and driver filters appear once the list is rebuilt with every configuration."}
var open={};
function rowsOf(g,f){
  if(!D.detailed){var out=[];Object.keys(g.routes).forEach(function(r){var c=g.routes[r];if(f.route&&r!==f.route)return;out.push(["",r,c.worked,c.failed])});return out}
  return g.configs.filter(function(c){return(!f.route||c[0]===f.route)&&(!f.api||c[2]===f.api)&&(!f.fam||c[3]===f.fam)&&(!f.drv||c[5]===f.drv)});
}
function sums(g,f){
  var by={};
  if(!D.detailed){rowsOf(g,f).forEach(function(r){by[r[1]]=[r[2],r[3]]});return by}
  rowsOf(g,f).forEach(function(c){var s=by[c[0]]||(by[c[0]]=[0,0]);s[0]+=c[7];s[1]+=c[8]});return by;
}
function render(){
  var f={q:$("q").value.trim().toLowerCase(),route:$("route").value,api:$("api").value,fam:$("fam").value,drv:$("drv").value,res:$("res").value};
  var list=$("list");list.textContent="";var shown=0;
  var gs=D.games.map(function(g){var by=sums(g,f),w=0,t=0;Object.keys(by).forEach(function(r){w+=by[r][0];t+=by[r][0]+by[r][1]});return{g:g,by:by,w:w,t:t}})
   .filter(function(x){if(!x.t)return false;if(f.q&&x.g.name.toLowerCase().indexOf(f.q)<0&&x.g.exe.indexOf(f.q)<0)return false;if(f.res==="w"&&!x.w)return false;if(f.res==="f"&&x.w===x.t)return false;return true})
   .sort(function(a,b){return b.t-a.t||a.g.name.localeCompare(b.g.name)});
  gs.forEach(function(x){
    var g=x.g,box=el("div","game"+(open[g.exe]?" open":"")),head=el("button");
    head.setAttribute("aria-expanded",open[g.exe]?"true":"false");
    head.appendChild(el("span","name",g.name));
    head.appendChild(el("span",tone(x.w,x.t),"worked in "+x.w+" of "+x.t));
    var chips=el("span","chips");
    Object.keys(x.by).sort().forEach(function(r){var s=x.by[r],c=el("span","chip");c.appendChild(document.createTextNode(r+" "));c.appendChild(el("b",tone(s[0],s[0]+s[1]),s[0]+"/"+(s[0]+s[1])));chips.appendChild(c)});
    head.appendChild(chips);
    var b=best(x.by,D.min);
    if(b){var bl=el("span","best","most often worked: ");bl.appendChild(el("b",null,b));bl.appendChild(document.createTextNode(", "+x.by[b][0]+" of "+(x.by[b][0]+x.by[b][1])));head.appendChild(bl)}
    head.onclick=function(){open[g.exe]=!open[g.exe];box.classList.toggle("open");head.setAttribute("aria-expanded",open[g.exe]?"true":"false")};
    box.appendChild(head);
    var det=el("div","detail");
    var dv=Object.keys(g.drivers||{}).sort(function(a,b){return dkey(b)<dkey(a)?-1:1});
    if(dv.length)det.appendChild(el("p","cost","drivers: "+dv.map(function(d){var s=g.drivers[d],w=s.worked||0,n=w+(s.failed||0);return d+" "+w+"/"+n}).join(", ")));
    Object.keys(g.measured).sort().forEach(function(r){var m=g.measured[r];det.appendChild(el("p","cost",r+": "+m.res+"% work area"+(m.fps?", "+m.fps+" fps":"")+(m.ms?", "+m.ms+(r==="feeder"?" ms a frame for the model and feed together":" ms of model a frame"):"")+" - the middle of "+m.n+" measured result"+(m.n>1?"s":"")))});
    if(g.bench.length){det.appendChild(el("p","cost","benchmarks by graphics card - the middle frame rate of each card's runs"));var bw=el("div","wrap"),bt=el("table"),bh=el("tr");["card","route","size","with DLSS 5","without","DLSS 5 costs","runs"].forEach(function(h){bh.appendChild(el("th",null,h))});bt.appendChild(bh);g.bench.forEach(function(b){var tr=el("tr"),cost=1000/b[4]-1000/b[5];[b[0],b[1],b[2]||"-",b[4]+" fps",b[5]+" fps",cost>0?cost.toFixed(2)+" ms a frame":"nothing measurable",String(b[3])].forEach(function(v){tr.appendChild(el("td",null,v))});bt.appendChild(tr)});bw.appendChild(bt);det.appendChild(bw)}
    if(D.detailed){
      var wrap=el("div","wrap"),t=el("table"),hr=el("tr");
      ["route","build","api","card","driver","tool","result","last seen"].forEach(function(h){hr.appendChild(el("th",null,h))});
      t.appendChild(hr);
      rowsOf(g,f).forEach(function(c){var tr=el("tr");[c[0],c[1]||"-",c[2]||"-",c[4]||c[3]||"-",c[5]||"-",c[6]||"-"].forEach(function(v){tr.appendChild(el("td",null,v))});var n=c[7]+c[8];tr.appendChild(el("td",tone(c[7],n),n>1?"worked "+c[7]+" of "+n:(c[7]?"worked":"did not work")));tr.appendChild(el("td",null,c[9]||"-"));t.appendChild(tr)});
      wrap.appendChild(t);det.appendChild(wrap);
    }else if(!det.firstChild){det.appendChild(el("p","cost","No configuration detail in this copy."))}
    box.appendChild(det);list.appendChild(box);shown++;
  });
  $("count").textContent=shown?shown+" game"+(shown>1?"s":""):"Nothing matches. Clear a filter, or be the first: install it with the tool and share the result.";
}
["q","route","api","fam","drv","res"].forEach(function(id){$(id).addEventListener("input",render)});
render();
})();
</script>
</body>
</html>
"""


def render(payload: dict, rows: list[dict] | None = None, doctor: bool = False) -> str:
    blob = json.dumps(data(payload, rows or []), separators=(",", ":"), sort_keys=True)
    # A game name is somebody's text: "</script>" inside it must not end the block.
    blob = blob.replace("</", "<\\/").replace("<!--", "<\\!--")
    return (PAGE.replace("__REPO__", html.escape(REPO_URL))
            .replace("__DOCTOR__", ' - <a href="doctor/">log doctor</a>' if doctor else "")
            .replace("__DATA__", blob))


def write(payload: dict, rows: list[dict] | None, out_dir: Path,
          extra: dict | None = None) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    page = out_dir / "index.html"
    page.write_text(render(payload, rows, True), encoding="utf8")
    write_games(payload, rows, out_dir, extra)
    # The machine-readable sum beside it, for anyone who wants the numbers.
    (out_dir / "compatibility.json").write_text(
        json.dumps(payload, indent=1, sort_keys=True) + "\n", encoding="utf8")
    return page


# ------------------------------------------------------------ one page per game
#
# /games/<slug>/ for every game with a shared result, /games/ to search them,
# and sitemap.xml + robots.txt beside the list. Static HTML, inline CSS, no
# script on a game page; the index carries its data inline and filters the
# rows that are already on it, so a search engine and a browser without
# JavaScript both see every link. Every string from an issue is escaped.

GAMES = "games"
SITE = "DLSS5-Autopilot"
RELEASE_URL = REPO_URL + "/releases/latest"
# Built by doctor.yml and added beside /games/ after this script runs: the
# pages link it, and broken_links() leaves it to that workflow's own check.
OUTSIDE = ("doctor/",)
PASTE_LINE = "Paste this code in DLSS5-Autopilot to use these settings."
SET_LABELS = {"wa": "work area", "pa": "passes", "pr": "preset", "st": "style",
              "mv": "motion vectors", "nr": "DLSSNR build", "ob": "OptiScaler build",
              "fg": "frame generation"}
MAX_PROBLEMS_SHOWN = 12

CSS = """:root{color-scheme:dark light;--bg:#0a0b0d;--surf:#14161a;--surf2:#1b1e23;--line:#23272d;--text:#ece9e2;--muted:#8c929b;--dim:#767c86;--amber:#e6ac50;--ok:#86d493;--bad:#ec6f5f;--untried:#a8916a}
@media (prefers-color-scheme:light){:root{--bg:#f6f4ef;--surf:#fff;--surf2:#efece5;--line:#d9d5cc;--text:#1d1f23;--muted:#555b64;--dim:#6a7079;--amber:#8a5a00;--ok:#1e6b2e;--bad:#b3261e;--untried:#6d5a33}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 "Cascadia Mono",Consolas,ui-monospace,monospace}
main{max-width:1000px;margin:0 auto;padding:24px 16px 48px}
h1{font-size:20px;margin:0 0 6px;color:var(--amber);font-weight:600}
h2{font-size:15px;margin:28px 0 8px;color:var(--text);font-weight:600;border-bottom:1px solid var(--line);padding-bottom:4px}
a{color:var(--amber)}
nav{display:flex;flex-wrap:wrap;gap:6px 16px;margin:0 0 18px;color:var(--muted)}
.lead{font-size:16px;margin:0 0 6px}
.sub,.note{color:var(--muted)}
.all{color:var(--ok)}.none{color:var(--bad)}.some{color:var(--amber)}.untried{color:var(--untried)}
.wrap{overflow-x:auto}
table{border-collapse:collapse;width:100%}
th,td{text-align:left;padding:4px 10px 4px 0;border-bottom:1px solid var(--line);white-space:nowrap}
td.t{white-space:normal}
th{color:var(--dim);font-weight:400}
.code{display:inline-block;font-size:18px;letter-spacing:1px;background:var(--surf);border:1px solid var(--amber);border-radius:4px;padding:6px 12px;margin:6px 0;user-select:all}
.box{background:var(--surf);border:1px solid var(--line);border-radius:4px;padding:10px 12px;margin:8px 0}
ul{margin:4px 0;padding-left:20px}
footer{color:var(--dim);margin-top:32px;border-top:1px solid var(--line);padding-top:10px}
.bar{display:flex;flex-wrap:wrap;gap:8px;margin:12px 0 8px}
input,select{background:var(--surf);color:var(--text);border:1px solid var(--line);border-radius:4px;padding:8px 10px;font:inherit;min-width:0}
input:focus,select:focus{outline:1px solid var(--amber);border-color:var(--amber)}
#q{flex:1 1 260px}
#list{list-style:none;margin:0;padding:0}
#list li{display:flex;flex-wrap:wrap;gap:2px 14px;align-items:baseline;padding:8px 10px;border:1px solid var(--line);background:var(--surf);border-radius:4px;margin-bottom:6px}
#list li a{font-weight:600;flex:1 1 240px;text-decoration:none}
#list li a:hover,#list li a:focus-visible{text-decoration:underline}
#list .d,#list .c{color:var(--muted)}
@media (max-width:600px){input,select{font-size:16px;flex:1 1 45%}#q{flex-basis:100%}}"""


def esc(v) -> str:
    return html.escape(str(v), quote=True)


def script_json(obj) -> str:
    """JSON for inside a <script> element: no "<" or ">" at all, so nothing
    in it can end the element or open a comment; JSON reads them back."""
    return (json.dumps(obj, separators=(",", ":"), sort_keys=True, ensure_ascii=True)
            .replace("<", "\\u003c").replace(">", "\\u003e").replace("&", "\\u0026"))


def base_url() -> str:
    url = os.environ.get("SITE_URL") or PAGE_URL
    return url if url.endswith("/") else url + "/"


def route_label(route: str) -> str:
    return route_name(route) if route else "-"


def slugify(text: str) -> str:
    t = unicodedata.normalize("NFKD", str(text or "")).encode("ascii", "ignore").decode()
    return "-".join(re.findall(r"[a-z0-9]+", t.lower()))[:60].strip("-")


def slugs(games: list[dict]) -> None:
    """Give every game an address. The name decides it; when two games
    share a name, the one with the earliest result keeps the plain address
    and the others get their executable's name added - so an address,
    once a search engine has it, does not move when another game arrives."""
    taken: set[str] = set()
    for g in sorted(games, key=lambda g: (g["first"] or "9999", g["exe"])):
        stem = slugify(g["exe"].rsplit(".", 1)[0]) or "game"
        base = (slugify(g["name"]) if g["name"] != g["exe"] else stem) or stem
        slug = base if base not in taken else f"{base}-{stem}"
        n = 2
        while slug in taken:
            slug, n = f"{base}-{stem}-{n}", n + 1
        taken.add(slug)
        g["slug"] = slug


def tone(w: int, n: int) -> str:
    return "all" if n and w == n else ("none" if w == 0 else "some")


def plural(n: int, word: str) -> str:
    return f"{n} {word}{'' if n == 1 else 's'}"


def sample(w: int, n: int, low: int | None = None) -> str:
    """'worked in 3 of 4 - too few to call' below the tool's own line."""
    low = MIN_REPORTS if low is None else low
    words = f"worked in {w} of {n}"
    return words + (" - too few to call" if n < low else "")


def best_route(by: dict) -> str:
    """The page list's best(): only from MIN_REPORTS results on, the route
    with the most that worked, fewer failures breaking a tie."""
    total = sum(c["worked"] + c["failed"] for c in by.values())
    if total < MIN_REPORTS or not by:
        return ""
    r = sorted(sorted(by), key=lambda k: (-by[k]["worked"], by[k]["failed"]))[0]
    return r if by[r]["worked"] else ""


def _tally(into: dict, key: str, worked: int, failed: int, last: str) -> None:
    row = into.setdefault(key, {"worked": 0, "failed": 0, "last": ""})
    row["worked"] += worked
    row["failed"] += failed
    row["last"] = max(row["last"], last or "")


def _counts(raw) -> dict:
    out = {}
    for k, c in (raw or {}).items() if isinstance(raw, dict) else []:
        if isinstance(c, dict):
            out[str(k)] = {"worked": int(c.get("worked") or 0),
                           "failed": int(c.get("failed") or 0), "last": ""}
    return out


def all_routes() -> tuple:
    try:
        from core import dlss
        return tuple(dlss.ALL_ROUTES)
    except Exception:
        return tuple(setcode.ROUTES)


# The routes the tool offers a game on each graphics API, before the card and
# the game's own files narrow it further: core/dlss.py _detect_routes' options
# for both bitnesses, with and without the game's own DLSS or an FSR/XeSS
# runtime, plus GITC-Uplift (uplift_fits) and CheekyFoveatedDLSS
# (foveated_fits), each kept only where fit() calls it
# usable. A mirror, because the site cannot run detection on a folder it has
# never seen; test_all checks it against core/dlss.py itself, so the two
# cannot drift. DirectX 8 is only ever 32-bit. Detection adds Remix wherever a
# Remix mod is installed, and Remix replaces d3d9.dll, so on the site it is a
# DirectX 8/9 route. The amd route is the APIs fit() lets DLSSNR-AMD run on,
# and it is listed only once a Radeon result is on the site: every other
# reader has an NVIDIA card, and the tool never offers it to them.
ROUTES_BY_API = {
    "DX8": ("feeder",),
    "DX9": ("feeder", "renodx", "uplift"),
    "DX10": ("feeder", "uplift"),
    "DX11": ("bridge", "feeder", "foveated", "optiscaler", "renodx", "standalone", "uplift"),
    "DX12": ("bridge", "feeder", "foveated", "native", "optiscaler", "renodx", "standalone", "uplift", "upstream"),
    "VULKAN": ("bridge", "feeder", "foveated", "uplift"),
    "OPENGL": ("feeder", "uplift"),
}
REMIX_APIS = ("DX8", "DX9")
AMD_APIS = ("DX10", "DX11", "DX12", "VULKAN")
API_NAMES = {"VULKAN": "Vulkan", "OPENGL": "OpenGL"}


def _api(v) -> str:
    """A result's API the way ROUTES_BY_API spells it; "" when not known."""
    a = str(v or "").strip().upper()
    return "" if a in ("UNKNOWN", "?") else a


def offered(api: str, radeon: bool = False) -> set | None:
    """The routes the tool offers a game on this API, or None when the API
    is not one the table knows - then nothing can be ruled out."""
    a = _api(api)
    if a not in ROUTES_BY_API:
        return None
    out = set(ROUTES_BY_API[a])
    if a in REMIX_APIS:
        out.add("remix")
    if radeon and a in AMD_APIS:
        out.add("amd")
    return out


def untried_routes(g: dict) -> list[str]:
    """Routes nobody has reported for this game that the tool would offer it.

    A game reported on several APIs (a DX11 and a DX12 build) gets the routes
    of each; one result with no API keeps every route, as before."""
    apis = g.get("apis") or [""]
    fits: set = set()
    for a in apis:
        got = offered(a, bool(g.get("radeon")))
        if got is None:
            fits = None
            break
        fits |= got
    return [r for r in all_routes() if r not in g["routes"] and (fits is None or r in fits)]


def model(payload: dict, rows: list[dict], extra: dict | None = None) -> list[dict]:
    """Every game as its page reads it. From the configuration rows when
    there are any (with dates), from the per-game sums when there are not."""
    extra = extra if isinstance(extra, dict) else {}
    by_exe: dict[str, list] = {}
    for r in rows or []:
        if isinstance(r, dict) and r.get("exe"):
            by_exe.setdefault(str(r["exe"]), []).append(r)
    # A Radeon on the site: somebody reads it with the amd route in their list.
    radeon = any(isinstance(r, dict) and ("radeon" in str(r.get("gpu") or "").lower()
                                          or str(r.get("route") or "").strip() == "amd")
                 for r in rows or [])
    games = []
    for exe, g in (payload.get("games") or {}).items():
        if not isinstance(g, dict):
            continue
        cfg = by_exe.get(exe, [])
        routes, fams, drivers = {}, {}, {}
        if cfg:
            for r in cfg:
                w, f, last = int(r.get("worked") or 0), int(r.get("failed") or 0), str(r.get("last") or "")
                _tally(routes, str(r.get("route") or ""), w, f, last)
                _tally(fams, family(str(r.get("sm") or "")) if r.get("sm") else "unknown", w, f, last)
                if r.get("driver"):
                    _tally(drivers, str(r["driver"]), w, f, last)
        else:
            routes, drivers = _counts(g.get("routes")), _counts(g.get("drivers"))
        routes.pop("", None)
        if not routes:
            continue
        ex = extra.get(exe) if isinstance(extra.get(exe), dict) else {}
        dates = [c["last"] for c in routes.values() if c["last"]]
        worked = sum(c["worked"] for c in routes.values())
        tried = worked + sum(c["failed"] for c in routes.values())
        probs = ex.get("problems") if isinstance(ex.get("problems"), dict) else {}
        games.append({
            # A name with no letter in it ("1.2.1": a version typed where the
            # name goes) says nothing; the executable does.
            "exe": exe, "name": (str(g.get("name") or "") if any(c.isalpha() for c in str(g.get("name") or ""))
                                 else exe)[:80],
            "worked": worked, "tried": tried, "routes": routes, "fams": fams,
            "drivers": drivers, "bench": bench(g.get("bench")),
            # the APIs the results were on; none (the per-game sums) is unknown
            "apis": sorted({_api(r.get("api")) for r in cfg}) or [""],
            "radeon": radeon,
            "settings": g.get("settings") if isinstance(g.get("settings"), dict) else {},
            "measured": g.get("measured") if isinstance(g.get("measured"), dict) else {},
            "problems": sorted(((str(k), int(v.get("n") or 0), str(v.get("last") or ""))
                                for k, v in probs.items() if isinstance(v, dict)),
                               key=lambda p: (-p[1], p[0])),
            "first": str(ex.get("first") or min(dates, default="")),
            "last": str(ex.get("last") or max(dates, default="")),
        })
    slugs(games)
    return sorted(games, key=lambda g: g["slug"])


def _dkey(v: str) -> tuple:
    return tuple(int(p) if p.isdigit() else 0 for p in v.split("."))


def _table(head: list[str], body: list[list[str]]) -> str:
    """Rows of already-escaped cells (a cell may be (html, css class))."""
    out = ['<div class="wrap"><table><tr>'] + [f"<th>{esc(h)}</th>" for h in head] + ["</tr>"]
    for row in body:
        out.append("<tr>")
        for cell in row:
            text, cls = cell if isinstance(cell, tuple) else (cell, "")
            out.append(f'<td class="{cls}">{text}</td>' if cls else f"<td>{text}</td>")
        out.append("</tr>")
    out.append("</table></div>")
    return "".join(out)


def _count_rows(by: dict, label=lambda k: k, order=None) -> list[list]:
    keys = order(by) if order else sorted(by, key=lambda k: (-(by[k]["worked"] + by[k]["failed"]), k))
    rows = []
    for k in keys:
        c = by[k]
        n = c["worked"] + c["failed"]
        rows.append([esc(label(k)), (esc(f"{c['worked']} of {n}"), tone(c["worked"], n)),
                     esc(c["last"] or "-")])
    return rows


def settings_words(s: dict) -> list[str]:
    out = []
    for k in SET_KEYS:
        if k in s:
            v = s[k]
            v = ("on" if v else "off") if k == "fg" else (f"{v}%" if k == "wa" else v)
            out.append(f"{SET_LABELS.get(k, k)}: {v}")
    return out


def describe(g: dict) -> str:
    n, w = g["tried"], g["worked"]
    small = " Too few to call yet." if n < MIN_REPORTS else ""
    has = ["routes", "graphics cards"] + (["drivers"] if g["drivers"] else []) \
        + (["settings"] if g["settings"] else []) + (["benchmarks"] if g["bench"] else [])
    return (f"Does DLSS 5 work in {g['name']}? {plural(n, 'shared result')}: worked in {w} of {n}."
            f"{small} By {', '.join(has[:-1])} and {has[-1]}, from DLSS5-Autopilot users.")[:300]


def head(title: str, desc: str, url: str, ld: list | None = None, kind: str = "website") -> str:
    out = ["<!doctype html>", '<html lang="en">', "<head>", '<meta charset="utf-8">',
           '<meta name="viewport" content="width=device-width, initial-scale=1">',
           f"<title>{esc(title)}</title>",
           f'<meta name="description" content="{esc(desc)}">',
           f'<link rel="canonical" href="{esc(url)}">',
           f'<meta property="og:type" content="{kind}">',
           f'<meta property="og:site_name" content="{SITE}">',
           f'<meta property="og:title" content="{esc(title)}">',
           f'<meta property="og:description" content="{esc(desc)}">',
           f'<meta property="og:url" content="{esc(url)}">',
           '<meta name="twitter:card" content="summary">',
           f"<style>{CSS}</style>"]
    for block in ld or []:
        out.append(f'<script type="application/ld+json">{script_json(block)}</script>')
    out += ["</head>", "<body>", "<main>"]
    return "\n".join(out)


def nav(up: str, doctor: bool) -> str:
    links = [f'<a href="{up}{GAMES}/">all games</a>', f'<a href="{up}">compatibility list</a>']
    if doctor:
        links.append(f'<a href="{up}doctor/">log doctor</a>')
    links.append(f'<a href="{esc(RELEASE_URL)}">download {SITE}</a>')
    return "<nav>" + "".join(links) + "</nav>"


def footer(generated: str) -> str:
    return (f"<footer>Counts from results people shared with the <b>share the result</b> button in "
            f"<a href=\"{esc(REPO_URL)}\">{SITE}</a>. A result belongs to one card, driver and build. "
            f"Results the tool could not see and nobody confirmed are left out. No names or accounts are shown."
            + (f" Rebuilt {esc(generated[:10])}." if generated else "") + "</footer>")


def game_page(g: dict, generated: str, base: str, doctor: bool) -> str:
    url = f"{base}{GAMES}/{g['slug']}/"
    n, w = g["tried"], g["worked"]
    title = f"Does DLSS 5 work in {g['name']}? {plural(n, 'shared result')}"
    desc = describe(g)
    ld = [{"@context": "https://schema.org", "@graph": [
        {"@type": "WebPage", "@id": url, "url": url, "name": title, "description": desc,
         "dateModified": g["last"] or generated[:10], "about": {"@id": url + "#game"},
         "isPartOf": {"@type": "WebSite", "name": f"{SITE} compatibility", "url": base}},
        {"@type": "VideoGame", "@id": url + "#game", "name": g["name"]},
        {"@type": "SoftwareApplication", "name": SITE, "url": REPO_URL,
         "applicationCategory": "UtilitiesApplication", "operatingSystem": "Windows",
         "downloadUrl": RELEASE_URL},
        {"@type": "Dataset", "name": f"DLSS 5 results for {g['name']}", "url": url,
         "description": desc, "isAccessibleForFree": True,
         "dateModified": g["last"] or generated[:10],
         "variableMeasured": [
             {"@type": "PropertyValue", "name": "shared results", "value": n},
             {"@type": "PropertyValue", "name": "results that worked", "value": w}]}]}]
    p = [head(title, desc, url, ld, "article"), nav("../../", doctor),
         f"<h1>Does DLSS 5 work in {esc(g['name'])}?</h1>",
         f'<p class="lead"><span class="{tone(w, n)}">Worked in {w} of {plural(n, "shared result")}.</span></p>'
         + (f'<p class="sub">{plural(n, "result")} - too few to call.</p>' if n < MIN_REPORTS else ""),
         f'<p class="sub">Executable: {esc(g["exe"])}. Last result: {esc(g["last"] or "-")}.</p>']
    b = best_route(g["routes"])
    if b:
        c = g["routes"][b]
        p.append(f'<p class="lead">Most often worked: <b>{esc(route_label(b))}</b>, '
                 f"{c['worked']} of {c['worked'] + c['failed']}.</p>")
    else:
        p.append(f'<p class="sub">No route named yet: the list names one from {MIN_REPORTS} results on.</p>')

    p.append("<h2>By route</h2>")
    p.append(_table(["route", "worked", "last result"], _count_rows(g["routes"], route_label)))
    sets = []
    for route, row in sorted(g["settings"].items(), key=lambda kv: (-int((kv[1] or {}).get("n") or 0), kv[0])):
        s = clean_settings((row or {}).get("set")) if isinstance(row, dict) else {}
        if not s:
            continue
        agree, of = int(row.get("n") or 0), int(row.get("of") or 0)
        try:
            code = setcode.encode(route, s)
        except setcode.CodeError:
            code = ""
        sets.append((route, s, agree, of, code))
    if sets:
        p.append("<h2>Settings that worked most often</h2>")
        for route, s, agree, of, code in sets:
            small = (f" - too few to call; the tool offers settings once {MIN_SETTINGS} working results agree"
                     if agree < MIN_SETTINGS else "")
            p.append('<div class="box">'
                     f"<p><b>{esc(route_label(route))}</b>: {agree} of {plural(of, 'working result')} "
                     f"that said their settings used these{esc(small)}.</p>"
                     "<ul>" + "".join(f"<li>{esc(x)}</li>" for x in settings_words(s)) + "</ul>"
                     + (f'<p><span class="code">{esc(code)}</span><br>{esc(PASTE_LINE)}</p>' if code else "")
                     + "</div>")
    if g["bench"]:
        p.append("<h2>Benchmarks by graphics card</h2>")
        p.append('<p class="sub">The middle frame rate of each card\'s benchmark runs, from results that worked.</p>')
        p.append(_table(["card", "route", "size", "with DLSS 5", "without", "runs"],
                        [[esc(r[0]), esc(route_label(r[1])), esc(r[2] or "-"), esc(f"{r[4]} fps"),
                          esc(f"{r[5]} fps"), esc(r[3])] for r in g["bench"]]))
    if g["fams"]:
        p.append("<h2>By graphics card family</h2>")
        p.append(_table(["cards", "worked", "last result"], _count_rows(g["fams"])))
    if g["drivers"]:
        p.append("<h2>By driver</h2>")
        p.append(_table(["driver", "worked", "last result"],
                        _count_rows(g["drivers"], order=lambda by: sorted(by, key=_dkey, reverse=True))))
    if g["problems"]:
        p.append("<h2>Known problems</h2>")
        p.append('<p class="sub">The headlines of the results that did not work, each from the diagnosis '
                 "in the reporter's own version of the tool.</p>")
        p.append(_table(["diagnosis", "results", "last"],
                        [[(esc(t), "t"), esc(k), esc(d or "-")] for t, k, d in g["problems"][:MAX_PROBLEMS_SHOWN]]))
        if doctor:
            p.append('<p class="sub">Your own log can be read in the <a href="../../doctor/">log doctor</a>.</p>')
    untried = untried_routes(g)
    if untried:
        apis = [a for a in g.get("apis") or [] if a]
        known = apis and all(a in ROUTES_BY_API for a in apis)
        p.append("<h2>Routes nobody has tried here yet</h2>")
        p.append('<p class="untried">' + esc(", ".join(route_label(r) for r in untried)) + "</p>")
        p.append('<p class="sub">'
                 + (esc("The routes the tool offers for " + " / ".join(API_NAMES.get(a, a) for a in apis)
                        + " games; your own files can narrow it further. ") if known else
                    "Not every route fits every game; the tool lists the ones that fit yours. ")
                 + "A result on any of these is the first one for this game.</p>")
    p.append(footer(generated))
    p.append("</main>\n</body>\n</html>\n")
    return "\n".join(p)


INDEX_JS = """(function(){
var D=JSON.parse(document.getElementById("data").textContent),$=function(i){return document.getElementById(i)};
var rows={};D.games.forEach(function(g){rows[g.s]=document.getElementById("g-"+g.s)});
var fams={};D.games.forEach(function(g){Object.keys(g.f).forEach(function(k){fams[k]=1})});
Object.keys(fams).sort().forEach(function(k){var o=document.createElement("option");o.value=o.textContent=k;$("card").appendChild(o)});
try{var saved=localStorage.getItem("d5card");if(saved&&fams[saved])$("card").value=saved}catch(e){}
function render(){
  var q=$("q").value.trim().toLowerCase(),card=$("card").value,res=$("res").value,sort=$("sort").value;
  try{localStorage.setItem("d5card",card)}catch(e){}
  var gs=D.games.filter(function(g){
    var c=card?g.f[card]:[g.w,g.t];if(!c)return false;
    if(q&&g.n.toLowerCase().indexOf(q)<0&&g.x.indexOf(q)<0)return false;
    if(res==="w"&&!c[0])return false;if(res==="f"&&c[0])return false;return true});
  gs.sort(function(a,b){
    if(sort==="name")return a.n.localeCompare(b.n);
    if(sort==="last")return(b.d<a.d?-1:b.d>a.d?1:0)||a.n.localeCompare(b.n);
    var ta=card?a.f[card][1]:a.t,tb=card?b.f[card][1]:b.t;return tb-ta||a.n.localeCompare(b.n)});
  var list=$("list"),shown={};
  gs.forEach(function(g){var li=rows[g.s];shown[g.s]=1;li.hidden=false;
    var c=li.querySelector(".c");c.textContent=card?"on "+card+": worked in "+g.f[card][0]+" of "+g.f[card][1]:"";
    list.appendChild(li)});
  D.games.forEach(function(g){if(!shown[g.s])rows[g.s].hidden=true});
  $("count").textContent=gs.length?gs.length+" game"+(gs.length>1?"s":""):"Nothing matches. Clear a filter, or be the first: install it with the tool and share the result.";
}
["q","card","res","sort"].forEach(function(i){$(i).addEventListener("input",render)});
render();
})();"""


def index_data(games: list[dict]) -> dict:
    return {"games": [{"s": g["slug"], "n": g["name"], "x": g["exe"], "w": g["worked"],
                       "t": g["tried"], "d": g["last"],
                       "f": {k: [c["worked"], c["worked"] + c["failed"]]
                             for k, c in sorted(g["fams"].items())}} for g in games]}


def index_page(games: list[dict], payload: dict, base: str, doctor: bool) -> str:
    url = f"{base}{GAMES}/"
    reports = sum(g["tried"] for g in games)
    title = f"Does DLSS 5 work? {plural(len(games), 'game')}, {plural(reports, 'shared result')}"
    desc = (f"DLSS 5 results for {plural(len(games), 'game')} from {SITE} users: which route worked, "
            "on which graphics card and driver, with the settings and benchmarks.")
    ld = [{"@context": "https://schema.org", "@type": "CollectionPage", "url": url, "name": title,
           "description": desc, "dateModified": str(payload.get("generated") or "")[:10]}]
    p = [head(title, desc, url, ld), nav("../", doctor),
         f"<h1>Does DLSS 5 work? {plural(len(games), 'game')}</h1>",
         f'<p class="sub">{plural(reports, "shared result")}. Below {MIN_REPORTS} results a game is too few to call.</p>',
         '<div class="bar">'
         '<input id="q" type="search" placeholder="search a game" aria-label="search a game" autocomplete="off">'
         '<select id="card" aria-label="your card"><option value="">your card: any</option></select>'
         '<select id="res" aria-label="result"><option value="">any result</option>'
         '<option value="w">worked at least once</option><option value="f">never worked</option></select>'
         '<select id="sort" aria-label="sort"><option value="n">most results</option>'
         '<option value="name">name</option><option value="last">last update</option></select>'
         "</div>", '<p class="sub" id="count"></p>', '<ol id="list">']
    for g in sorted(games, key=lambda g: (-g["tried"], g["name"].lower())):
        n, w = g["tried"], g["worked"]
        p.append(f'<li id="g-{esc(g["slug"])}"><a href="{esc(g["slug"])}/">{esc(g["name"])}</a>'
                 f'<span class="{tone(w, n)}">{esc(sample(w, n))}</span><span class="c"></span>'
                 f'<span class="d">last result {esc(g["last"] or "-")}</span></li>')
    p.append("</ol>")
    p.append(footer(str(payload.get("generated") or "")))
    p.append(f'</main>\n<script type="application/json" id="data">{script_json(index_data(games))}</script>')
    p.append(f"<script>{INDEX_JS}</script>\n</body>\n</html>\n")
    return "\n".join(p)


def sitemap(games: list[dict], generated: str, base: str, doctor: bool) -> str:
    day = generated[:10]
    urls = [(base, day), (f"{base}{GAMES}/", day)]
    if doctor:
        urls.append((f"{base}doctor/", ""))
    urls += [(f"{base}{GAMES}/{g['slug']}/", g["last"]) for g in games]
    out = ['<?xml version="1.0" encoding="UTF-8"?>',
           '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">']
    for loc, last in urls:
        out.append(f"<url><loc>{esc(loc)}</loc>" + (f"<lastmod>{esc(last)}</lastmod>" if last else "") + "</url>")
    out.append("</urlset>\n")
    return "\n".join(out)


def write_games(payload: dict, rows: list[dict] | None, out_dir: Path,
                extra: dict | None = None) -> list[dict]:
    """games/<slug>/index.html, games/index.html + index.json, sitemap.xml,
    robots.txt. Every page links the log doctor at /doctor/."""
    base = base_url()
    doctor = True
    generated = str(payload.get("generated") or "")
    games = model(payload, rows or [], extra)
    root = out_dir / GAMES
    if root.is_dir():
        shutil.rmtree(root)            # a game that left the list leaves the site
    root.mkdir(parents=True)
    for g in games:
        d = root / g["slug"]
        d.mkdir()
        (d / "index.html").write_text(game_page(g, generated, base, doctor), encoding="utf8")
    (root / "index.html").write_text(index_page(games, payload, base, doctor), encoding="utf8")
    (root / "index.json").write_text(json.dumps(index_data(games), separators=(",", ":"),
                                                sort_keys=True) + "\n", encoding="utf8")
    (out_dir / "sitemap.xml").write_text(sitemap(games, generated, base, doctor), encoding="utf8")
    # Read by search engines only at the host's root: on a project page this
    # copy is for a custom domain; the sitemap is also linked from here.
    (out_dir / "robots.txt").write_text(f"User-agent: *\nAllow: /\nSitemap: {base}sitemap.xml\n",
                                        encoding="utf8")
    return games


class _Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links: list[str] = []

    def handle_starttag(self, tag, attrs):
        for k, v in attrs:
            if k in ("href", "src") and v:
                self.links.append(v)


def broken_links(out_dir: Path, base: str | None = None,
                 outside: tuple = OUTSIDE) -> list[str]:
    """Every link in every page that points into the site and finds nothing
    there, as 'page -> link'. Absolute links under the site's own address
    (canonical, og:url) are checked as the folder they name. A link into a
    folder in `outside` counts only when that folder is not in `out_dir`
    yet (another workflow adds it); once it is there, it is checked too."""
    base = base or base_url()
    skip = [out_dir / o for o in outside if not (out_dir / o).is_dir()]
    bad = []
    for page in sorted(out_dir.rglob("*.html")):
        p = _Links()
        p.feed(page.read_text(encoding="utf8"))
        for link in p.links:
            target = link.split("#")[0].split("?")[0]
            if link.startswith(base):
                path = out_dir / target[len(base):]
            elif re.match(r"^[a-z]+:|^//", link) or not target:
                continue
            elif target.startswith("/"):
                bad.append(f"{page.relative_to(out_dir)} -> {link} (root-absolute)")
                continue
            else:
                path = page.parent / target
            if any(path.resolve() == s.resolve() or s.resolve() in path.resolve().parents
                   for s in skip):
                continue
            if target.endswith("/") or path.is_dir():
                path = path / "index.html"
            if not path.is_file():
                bad.append(f"{page.relative_to(out_dir).as_posix()} -> {link}")
    return bad


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--json", default=str(ROOT / "docs" / "compatibility.json"))
    ap.add_argument("--out", default=str(ROOT / "_site"))
    a = ap.parse_args()
    payload = json.loads(Path(a.json).read_text(encoding="utf8"))
    out = write(payload, [], Path(a.out))
    print(out, "+", len(list((Path(a.out) / GAMES).glob("*/index.html"))), "game pages")
    bad = broken_links(Path(a.out))
    for b in bad:
        print("broken link:", b)
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main())
