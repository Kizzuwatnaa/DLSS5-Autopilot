// The page's doctor against the Python diagnosis, report by report.
//
//   node rust/crates/logdoctor/test/compare.js [--wasm PATH] [--live] [--min N] [--only N]
//
// Loads site/doctor/doctor.js and doctor.wasm exactly as the page does,
// hands every stored report in _tools/reports to it as a dropped file, and
// compares the headline with the verdict _tools/verdict_check.py gives the
// same report: the committed _tools/verdict_baseline.json by default (what
// verdict_check compares against, and what CI has), or with --live a fresh
// `python _tools/verdict_check.py --list` run.
//
// Exit 0 only when every report matches and at least --min (20) were read.
"use strict";
const fs = require("fs");
const path = require("path");

const SRC = path.resolve(__dirname, "..", "..", "..", "..");
const args = process.argv.slice(2);
const opt = (k, d) => { const i = args.indexOf(k); return i >= 0 ? args[i + 1] : d; };
const wasmPath = opt("--wasm", path.join(SRC, "site", "doctor", "doctor.wasm"));
const min = Number(opt("--min", "20"));
const only = opt("--only", "");
const live = args.includes("--live");

new Function(fs.readFileSync(path.join(SRC, "site", "doctor", "doctor.js"), "utf8"))();

function expected() {
  if (!live) {
    const base = JSON.parse(fs.readFileSync(path.join(SRC, "_tools", "verdict_baseline.json"), "utf8"));
    const out = {};
    for (const [n, r] of Object.entries(base)) out[n] = r.verdict !== undefined ? r.verdict : "ERROR " + r.error;
    return out;
  }
  const { execFileSync } = require("child_process");
  const py = process.platform === "win32" ? "python" : "python3";
  const text = execFileSync(py, [path.join(SRC, "_tools", "verdict_check.py"), "--list"],
                            { encoding: "utf8", maxBuffer: 64 << 20, env: { ...process.env, PYTHONIOENCODING: "utf8" } });
  const out = {};
  let cur = null;
  for (const line of text.split(/\r?\n/)) {
    const m = /^#(\S+)\s+route=/.exec(line);
    if (m) { cur = m[1]; continue; }
    const v = /^  VERDICT: (.*)$/.exec(line);
    if (v && cur) { out[cur] = v[1]; cur = null; }
  }
  return out;
}

(async () => {
  const doctor = await globalThis.DLSS5Doctor.load(fs.readFileSync(wasmPath));
  const want = expected();
  const dir = path.join(SRC, "_tools", "reports");
  const files = fs.readdirSync(dir).filter((f) => f.endsWith(".txt")).sort();
  let same = 0, read = 0;
  const off = [];
  const t0 = Date.now();
  for (const f of files) {
    const n = f.replace(/\.txt$/, "").replace(/^0+(?=.)/, "");
    if (only && n !== only) continue;
    if (!(n in want)) continue;
    const text = fs.readFileSync(path.join(dir, f), "utf8");
    const got = doctor.diagnose({ [f]: text }, {});
    read++;
    if (got.headline === want[n]) same++;
    else off.push(`  #${n}\n     verdict_check: ${want[n]}\n     doctor:        ${got.headline}${got.error ? "  (" + got.error + ")" : ""}`);
  }
  console.log("=".repeat(78));
  console.log(`LOG DOCTOR (wasm ${doctor.version()}) vs verdict_check${live ? " (live)" : " (baseline)"}: ` +
              `${same} of ${read} report(s) give the same headline, ${((Date.now() - t0) / 1000).toFixed(1)}s`);
  console.log("=".repeat(78));
  for (const l of off) console.log(l);
  if (read < min) { console.log(`only ${read} report(s) read, ${min} needed`); process.exit(1); }
  process.exit(off.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(2); });
