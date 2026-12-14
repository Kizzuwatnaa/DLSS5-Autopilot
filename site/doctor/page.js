/* The log doctor page: collects the files, runs doctor.js, shows the answer.
 * Everything stays in this tab: the only requests are for this page's own
 * files (doctor.wasm, build.json). */
(function () {
  "use strict";
  var $ = function (id) { return document.getElementById(id); };
  var picked = [];            // [{name, text}]
  var doctor = null;

  // used only when the diagnosis sends no label of its own; the label
  // already says whose it is, so it is shown once, after "Whose bug:"
  var WHOSE = {
    none: "Nothing to fix.",
    ours: "DLSS5-Autopilot's.",
    driver: "the NVIDIA driver's.",
    upstream: "the component's, not the installer's.",
    system: "something on this PC removed a file.",
    game: "a setting in the game or in its folder.",
    unknown: "the logs do not say."
  };

  function decode(buf) {
    var b = new Uint8Array(buf);
    if (b.length >= 2 && b[0] === 0xFF && b[1] === 0xFE) return new TextDecoder("utf-16le").decode(b.subarray(2));
    if (b.length >= 2 && b[0] === 0xFE && b[1] === 0xFF) return new TextDecoder("utf-16be").decode(b.subarray(2));
    return new TextDecoder("utf-8").decode(b);
  }

  function addFiles(list) {
    var jobs = Array.prototype.map.call(list, function (f) {
      return f.arrayBuffer().then(function (buf) {
        picked = picked.filter(function (p) { return p.name !== f.name; });
        picked.push({ name: f.name, text: decode(buf) });
      });
    });
    Promise.all(jobs).then(showPicked);
  }

  function showPicked() {
    var ul = $("picked");
    ul.textContent = "";
    picked.forEach(function (p, i) {
      var li = document.createElement("li");
      var name = document.createElement("span");
      name.textContent = p.name + "  (" + Math.max(1, Math.round(p.text.length / 1024)) + " KB)";
      var x = document.createElement("button");
      x.type = "button";
      x.textContent = "remove";
      x.setAttribute("aria-label", "remove " + p.name);
      x.onclick = function () { picked.splice(i, 1); showPicked(); };
      li.appendChild(name);
      li.appendChild(x);
      ul.appendChild(li);
    });
  }

  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  }

  function show(a) {
    $("result").hidden = false;
    var h = $("headline");
    h.textContent = a.headline || "No verdict.";
    h.className = /^Working/.test(a.headline || "") ? "good" : "";

    var w = a.whose_bug || {};
    var whose = $("whose");
    whose.textContent = "";
    if (w.kind !== "none") whose.appendChild(el("b", "", "Whose bug: "));
    whose.appendChild(document.createTextNode(w.label || WHOSE[w.kind] || WHOSE.unknown));
    if (w.link) {
      whose.appendChild(document.createTextNode(" "));
      var l = el("a", "", "Its issue tracker");
      l.href = w.link;
      l.rel = "noopener";
      whose.appendChild(l);
      whose.appendChild(document.createTextNode("."));
    }

    var nw = $("newer");
    nw.textContent = "";
    (a.newer || []).forEach(function (n) {
      nw.appendChild(el("p", "newer", "These logs are from a newer " + n.component + " (" + n.version +
        ") than this doctor knows (newest it was checked against: " + n.known + "), so the answer may miss what changed."));
    });

    var steps = $("steps");
    steps.textContent = "";
    (a.next_steps || []).forEach(function (s) { steps.appendChild(el("li", "", s)); });

    var notes = $("notes");
    notes.textContent = "";
    (a.notes || []).forEach(function (s) { notes.appendChild(el("p", "note", s)); });
    if (a.error) notes.appendChild(el("p", "note", "Error: " + a.error));

    var fd = $("findings");
    fd.textContent = "";
    (a.findings || []).forEach(function (f) {
      var d = el("div", "finding");
      d.appendChild(el("span", "lvl " + String(f.level).toLowerCase(), String(f.level).toUpperCase()));
      d.appendChild(document.createTextNode(f.title));
      if (f.detail) d.appendChild(el("div", "detail", f.detail));
      fd.appendChild(d);
    });
    if (!(a.findings || []).length) fd.appendChild(el("p", "note", "Nothing beyond the headline."));

    var bug = $("bug");
    bug.href = "https://github.com/Kizzuwatnaa/DLSS5-Autopilot/issues/new?title=" +
      encodeURIComponent("Log doctor: " + (a.headline || "").slice(0, 120));
    $("result").scrollIntoView({ behavior: "smooth", block: "start" });
  }

  function run() {
    var files = {};
    picked.forEach(function (p) { files[p.name] = p.text; });
    var pasted = $("paste").value;
    if (pasted.trim()) files["pasted.txt"] = pasted;
    if (!Object.keys(files).length) {
      $("status").textContent = "Drop a log or paste one first.";
      return;
    }
    var api = $("api").value;
    var hints = {
      route: $("route").value,
      api: api ? api + ($("bits").value ? " 32-bit" : "") : ($("bits").value ? "32-bit" : ""),
      gpu: $("gpu").value.trim() ? "driver " + $("gpu").value.trim().replace(/^driver\s*/i, "") : "",
      exe: $("exe").value.trim(),
      started: $("started").value,
      event: $("event").value.trim()
    };
    $("status").textContent = "Reading...";
    setTimeout(function () {
      var t0 = performance.now();
      var a = doctor.diagnose(files, hints);
      $("status").textContent = "Read in " + Math.round(performance.now() - t0) + " ms.";
      show(a);
    }, 10);
  }

  var drop = $("drop");
  drop.onclick = function () { $("files").click(); };
  drop.onkeydown = function (e) { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); $("files").click(); } };
  $("files").onchange = function () { addFiles(this.files); this.value = ""; };
  ["dragenter", "dragover"].forEach(function (t) {
    drop.addEventListener(t, function (e) { e.preventDefault(); drop.classList.add("over"); });
  });
  ["dragleave", "drop"].forEach(function (t) {
    drop.addEventListener(t, function (e) { e.preventDefault(); drop.classList.remove("over"); });
  });
  drop.addEventListener("drop", function (e) { if (e.dataTransfer) addFiles(e.dataTransfer.files); });
  // a file dropped anywhere else on the page is not opened by the browser
  window.addEventListener("dragover", function (e) { e.preventDefault(); });
  window.addEventListener("drop", function (e) { e.preventDefault(); if (e.dataTransfer && e.target !== drop) addFiles(e.dataTransfer.files); });
  $("go").onclick = run;
  $("paste").addEventListener("keydown", function (e) { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) run(); });
  $("clear").onclick = function () {
    picked = [];
    showPicked();
    $("paste").value = "";
    $("result").hidden = true;
    $("status").textContent = doctor ? "Ready." : "";
  };

  fetch("build.json").then(function (r) { return r.ok ? r.json() : null; }).then(function (b) {
    if (b) $("stamp").textContent = "Diagnosis from DLSS5-Autopilot " + b.version + " + commit " + b.commit + ", built " + b.built + ".";
  }).catch(function () {});

  DLSS5Doctor.load("doctor.wasm").then(function (d) {
    doctor = d;
    $("go").disabled = false;
    $("status").textContent = "Ready.";
  }).catch(function (e) {
    $("status").textContent = "The diagnosis did not load (" + e.message + "). Open this page from a web server, not as a file.";
  });
})();
