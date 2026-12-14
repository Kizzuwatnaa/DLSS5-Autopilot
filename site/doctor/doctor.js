/* DLSS5-Autopilot log doctor: runs doctor.wasm (the diagnosis of
 * DLSS5-Autopilot, rust/crates/logdoctor) on logs given to it in the page.
 *
 * The diagnosis reads a game folder through ordinary file calls. This file
 * is a small WASI host that answers those calls from memory: a folder that
 * exists only inside this tab, built fresh for every diagnosis and thrown
 * away after. Nothing is sent anywhere. Paths behave like Windows paths:
 * "\" and "/" both separate, and names match without regard to case.
 *
 * Classic script (no modules), so it runs the same in the page and in the
 * node test (rust/crates/logdoctor/test/compare.js).
 */
(function (root) {
  "use strict";

  var E = { OK: 0, BADF: 8, EXIST: 20, INVAL: 28, IO: 29, ISDIR: 31, NOENT: 44, NOSYS: 52, NOTDIR: 54, NOTEMPTY: 55 };
  var FT = { CHAR: 2, DIR: 3, FILE: 4 };
  var enc = new TextEncoder();
  var dec = new TextDecoder("utf-8");

  function now() { return BigInt(Date.now()) * 1000000n; }

  function Exit(code) { this.code = code; }

  // ------------------------------------------------------------ the folder

  function MemFS() {
    this.nodes = new Map();          // key (lower case, "/"-joined) -> node
    this.nodes.set("", this.mk("dir", ""));
  }
  MemFS.prototype.mk = function (type, name) {
    var t = now();
    return { type: type, name: name, data: new Uint8Array(0), size: 0, mtime: t, atime: t, ino: BigInt(this.nodes ? this.nodes.size + 1 : 1) };
  };
  MemFS.prototype.parts = function (base, path) {
    var out = base ? base.split("/") : [];
    var bits = path.split(/[\\/]+/);
    for (var i = 0; i < bits.length; i++) {
      var b = bits[i];
      if (!b || b === ".") continue;
      if (b === "..") { out.pop(); continue; }
      out.push(b);
    }
    return out;
  };
  MemFS.prototype.key = function (parts) { return parts.join("/").toLowerCase(); };
  MemFS.prototype.parentKey = function (parts) { return this.key(parts.slice(0, -1)); };
  MemFS.prototype.children = function (key) {
    var out = [];
    var pre = key ? key + "/" : "";
    this.nodes.forEach(function (n, k) {
      if (k && k.indexOf(pre) === 0 && k.slice(pre.length).indexOf("/") < 0) out.push(n);
    });
    out.sort(function (a, b) { return a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1; });
    return out;
  };

  // ------------------------------------------------------------ WASI host

  function Host(fs) {
    this.fs = fs;
    this.fds = new Map();
    this.fds.set(3, { key: "", dir: true, pre: "/" });
    this.next = 4;
    this.out = [];
    this.mem = null;
  }
  Host.prototype.view = function () { return new DataView(this.mem.buffer); };
  Host.prototype.bytes = function () { return new Uint8Array(this.mem.buffer); };
  Host.prototype.str = function (p, n) { return dec.decode(this.bytes().slice(p, p + n)); };
  Host.prototype.resolve = function (fd, p, n) {
    var d = this.fds.get(fd);
    if (!d || !d.dir) return null;
    var path = this.str(p, n);
    var parts = this.fs.parts(path.charAt(0) === "/" ? "" : d.key, path);
    return { parts: parts, key: this.fs.key(parts) };
  };
  Host.prototype.stat = function (node, buf) {
    var v = this.view();
    v.setBigUint64(buf, 0n, true);
    v.setBigUint64(buf + 8, node.ino, true);
    v.setUint8(buf + 16, node.type === "dir" ? FT.DIR : FT.FILE);
    v.setBigUint64(buf + 24, 1n, true);
    v.setBigUint64(buf + 32, BigInt(node.type === "dir" ? 0 : node.size), true);
    v.setBigUint64(buf + 40, node.atime, true);
    v.setBigUint64(buf + 48, node.mtime, true);
    v.setBigUint64(buf + 56, node.mtime, true);
  };
  Host.prototype.iovs = function (iovs, n, fn) {
    var v = this.view(), total = 0;
    for (var i = 0; i < n; i++) {
      var p = v.getUint32(iovs + i * 8, true), len = v.getUint32(iovs + i * 8 + 4, true);
      var done = fn(p, len);
      total += done;
      if (done < len) break;
    }
    return total;
  };
  Host.prototype.grow = function (node, size) {
    if (size <= node.data.length) return;
    var cap = Math.max(size, node.data.length * 2, 256);
    var d = new Uint8Array(cap);
    d.set(node.data.subarray(0, node.size));
    node.data = d;
  };

  Host.prototype.imports = function () {
    var self = this, fs = this.fs;
    var w = {
      args_get: function () { return E.OK; },
      args_sizes_get: function (c, s) { var v = self.view(); v.setUint32(c, 0, true); v.setUint32(s, 0, true); return E.OK; },
      environ_get: function () { return E.OK; },
      environ_sizes_get: function (c, s) { var v = self.view(); v.setUint32(c, 0, true); v.setUint32(s, 0, true); return E.OK; },
      clock_res_get: function (id, p) { self.view().setBigUint64(p, 1000000n, true); return E.OK; },
      clock_time_get: function (id, prec, p) {
        var t = id === 0 ? now() : BigInt(Math.round((typeof performance !== "undefined" ? performance.now() : Date.now()) * 1e6));
        self.view().setBigUint64(p, t, true);
        return E.OK;
      },
      random_get: function (p, n) {
        var b = self.bytes();
        for (var i = 0; i < n; i += 65536) {
          var chunk = b.subarray(p + i, p + Math.min(n, i + 65536));
          if (root.crypto && root.crypto.getRandomValues) root.crypto.getRandomValues(chunk);
          else for (var j = 0; j < chunk.length; j++) chunk[j] = (Math.random() * 256) | 0;
        }
        return E.OK;
      },
      proc_exit: function (code) { throw new Exit(code); },
      sched_yield: function () { return E.OK; },
      poll_oneoff: function () { return E.NOSYS; },
      fd_prestat_get: function (fd, p) {
        var d = self.fds.get(fd);
        if (!d || !d.pre) return E.BADF;
        var v = self.view();
        v.setUint8(p, 0);
        v.setUint32(p + 4, enc.encode(d.pre).length, true);
        return E.OK;
      },
      fd_prestat_dir_name: function (fd, p, n) {
        var d = self.fds.get(fd);
        if (!d || !d.pre) return E.BADF;
        self.bytes().set(enc.encode(d.pre).subarray(0, n), p);
        return E.OK;
      },
      fd_fdstat_get: function (fd, p) {
        var v = self.view();
        var d = self.fds.get(fd);
        var type = fd <= 2 ? FT.CHAR : d ? (d.dir ? FT.DIR : FT.FILE) : -1;
        if (type < 0) return E.BADF;
        v.setUint8(p, type);
        v.setUint16(p + 2, d && d.append ? 1 : 0, true);
        v.setBigUint64(p + 8, 0xFFFFFFFFFFFFFFFFn, true);
        v.setBigUint64(p + 16, 0xFFFFFFFFFFFFFFFFn, true);
        return E.OK;
      },
      fd_fdstat_set_flags: function () { return E.OK; },
      fd_close: function (fd) { if (!self.fds.delete(fd)) return E.BADF; return E.OK; },
      fd_sync: function () { return E.OK; },
      fd_datasync: function () { return E.OK; },
      fd_write: function (fd, iovs, n, out) {
        var wrote;
        if (fd === 1 || fd === 2) {
          wrote = self.iovs(iovs, n, function (p, len) { self.out.push(self.str(p, len)); return len; });
        } else {
          var d = self.fds.get(fd);
          if (!d || d.dir) return E.BADF;
          var node = fs.nodes.get(d.key);
          if (!node) return E.BADF;
          wrote = self.iovs(iovs, n, function (p, len) {
            if (d.append) d.pos = node.size;
            self.grow(node, d.pos + len);
            node.data.set(self.bytes().subarray(p, p + len), d.pos);
            d.pos += len;
            if (d.pos > node.size) node.size = d.pos;
            return len;
          });
          node.mtime = now();
        }
        self.view().setUint32(out, wrote, true);
        return E.OK;
      },
      fd_read: function (fd, iovs, n, out) {
        if (fd === 0) { self.view().setUint32(out, 0, true); return E.OK; }
        var d = self.fds.get(fd);
        if (!d || d.dir) return E.BADF;
        var node = fs.nodes.get(d.key);
        if (!node) return E.BADF;
        var got = self.iovs(iovs, n, function (p, len) {
          var k = Math.max(0, Math.min(len, node.size - d.pos));
          self.bytes().set(node.data.subarray(d.pos, d.pos + k), p);
          d.pos += k;
          return k;
        });
        self.view().setUint32(out, got, true);
        return E.OK;
      },
      fd_pread: function () { return E.NOSYS; },
      fd_pwrite: function () { return E.NOSYS; },
      fd_seek: function (fd, off, whence, out) {
        var d = self.fds.get(fd);
        if (!d || d.dir) return E.BADF;
        var node = fs.nodes.get(d.key);
        var base = whence === 0 ? 0 : whence === 1 ? d.pos : node.size;
        var pos = base + Number(off);
        if (pos < 0) return E.INVAL;
        d.pos = pos;
        self.view().setBigUint64(out, BigInt(pos), true);
        return E.OK;
      },
      fd_tell: function (fd, out) {
        var d = self.fds.get(fd);
        if (!d) return E.BADF;
        self.view().setBigUint64(out, BigInt(d.pos || 0), true);
        return E.OK;
      },
      fd_filestat_get: function (fd, p) {
        var d = self.fds.get(fd);
        if (!d) return E.BADF;
        var node = fs.nodes.get(d.key);
        if (!node) return E.BADF;
        self.stat(node, p);
        return E.OK;
      },
      fd_filestat_set_size: function (fd, size) {
        var d = self.fds.get(fd);
        var node = d && fs.nodes.get(d.key);
        if (!node || node.type !== "file") return E.BADF;
        self.grow(node, Number(size));
        node.size = Number(size);
        return E.OK;
      },
      fd_filestat_set_times: function (fd, atim, mtim, flags) {
        var d = self.fds.get(fd);
        var node = d && fs.nodes.get(d.key);
        if (!node) return E.BADF;
        if (flags & 1) node.atime = atim; else if (flags & 2) node.atime = now();
        if (flags & 4) node.mtime = mtim; else if (flags & 8) node.mtime = now();
        return E.OK;
      },
      fd_readdir: function (fd, buf, len, cookie, out) {
        var d = self.fds.get(fd);
        if (!d || !d.dir) return E.BADF;
        var list = [{ name: ".", type: "dir", ino: 1n }, { name: "..", type: "dir", ino: 1n }].concat(fs.children(d.key));
        var b = self.bytes(), used = 0;
        for (var i = Number(cookie); i < list.length && used < len; i++) {
          var name = enc.encode(list[i].name);
          var ent = new Uint8Array(24 + name.length);
          var v = new DataView(ent.buffer);
          v.setBigUint64(0, BigInt(i + 1), true);
          v.setBigUint64(8, list[i].ino, true);
          v.setUint32(16, name.length, true);
          v.setUint8(20, list[i].type === "dir" ? FT.DIR : FT.FILE);
          ent.set(name, 24);
          var k = Math.min(ent.length, len - used);
          b.set(ent.subarray(0, k), buf + used);
          used += k;
        }
        self.view().setUint32(out, used, true);
        return E.OK;
      },
      path_open: function (fd, dirflags, p, n, oflags, rb, ri, fdflags, out) {
        var r = self.resolve(fd, p, n);
        if (!r) return E.BADF;
        var node = fs.nodes.get(r.key);
        if (node && (oflags & 4) && (oflags & 1)) return E.EXIST;
        if (!node) {
          if (!(oflags & 1)) return E.NOENT;
          var parent = fs.nodes.get(fs.parentKey(r.parts));
          if (!parent) return E.NOENT;
          if (parent.type !== "dir") return E.NOTDIR;
          node = fs.mk("file", r.parts[r.parts.length - 1]);
          fs.nodes.set(r.key, node);
        }
        if ((oflags & 2) && node.type !== "dir") return E.NOTDIR;
        if (node.type === "file" && (oflags & 8)) { node.size = 0; node.mtime = now(); }
        var id = self.next++;
        self.fds.set(id, { key: r.key, dir: node.type === "dir", pos: 0, append: !!(fdflags & 1) });
        self.view().setUint32(out, id, true);
        return E.OK;
      },
      path_filestat_get: function (fd, flags, p, n, buf) {
        var r = self.resolve(fd, p, n);
        if (!r) return E.BADF;
        var node = fs.nodes.get(r.key);
        if (!node) return E.NOENT;
        self.stat(node, buf);
        return E.OK;
      },
      path_filestat_set_times: function (fd, flags, p, n, atim, mtim, fl) {
        var r = self.resolve(fd, p, n);
        var node = r && fs.nodes.get(r.key);
        if (!node) return E.NOENT;
        if (fl & 1) node.atime = atim; else if (fl & 2) node.atime = now();
        if (fl & 4) node.mtime = mtim; else if (fl & 8) node.mtime = now();
        return E.OK;
      },
      path_create_directory: function (fd, p, n) {
        var r = self.resolve(fd, p, n);
        if (!r) return E.BADF;
        if (fs.nodes.has(r.key)) return E.EXIST;
        // Parents too: on wasm, std's Path does not split "C:\a\b" at "\",
        // so create_dir_all asks for the whole Windows path in one call.
        for (var i = 1; i <= r.parts.length; i++) {
          var k = fs.key(r.parts.slice(0, i));
          var there = fs.nodes.get(k);
          if (there && there.type !== "dir") return E.NOTDIR;
          if (!there) fs.nodes.set(k, fs.mk("dir", r.parts[i - 1]));
        }
        return E.OK;
      },
      path_remove_directory: function (fd, p, n) {
        var r = self.resolve(fd, p, n);
        var node = r && fs.nodes.get(r.key);
        if (!node) return E.NOENT;
        if (node.type !== "dir") return E.NOTDIR;
        if (fs.children(r.key).length) return E.NOTEMPTY;
        fs.nodes.delete(r.key);
        return E.OK;
      },
      path_unlink_file: function (fd, p, n) {
        var r = self.resolve(fd, p, n);
        var node = r && fs.nodes.get(r.key);
        if (!node) return E.NOENT;
        if (node.type === "dir") return E.ISDIR;
        fs.nodes.delete(r.key);
        return E.OK;
      },
      path_rename: function () { return E.NOSYS; },
      path_link: function () { return E.NOSYS; },
      path_symlink: function () { return E.NOSYS; },
      path_readlink: function () { return E.INVAL; }
    };
    return {
      wasi_snapshot_preview1: w,
      // the local time the diagnosis prints, as the browser's time zone has it
      dlss5: { tz_offset_minutes: function (t) { return -new Date(t * 1000).getTimezoneOffset(); } }
    };
  };

  // ------------------------------------------------------------ the doctor

  /** source: an ArrayBuffer / Uint8Array of doctor.wasm, or its URL. */
  function load(source) {
    var bytes = typeof source === "string"
      ? fetch(source).then(function (r) {
          if (!r.ok) throw new Error("doctor.wasm: HTTP " + r.status);
          return r.arrayBuffer();
        })
      : Promise.resolve(source);
    return bytes.then(function (b) { return WebAssembly.compile(b); }).then(function (module) {
      return {
        /** files: {name: text}; hints: {route, api, gpu, exe}. Returns the answer object. */
        diagnose: function (files, hints) {
          var host = new Host(new MemFS());
          var inst = new WebAssembly.Instance(module, host.imports());
          host.mem = inst.exports.memory;
          try {
            if (inst.exports._initialize) inst.exports._initialize();
            var input = enc.encode(JSON.stringify({ files: files || {}, hints: hints || {} }));
            var p = inst.exports.ld_alloc(input.length);
            host.bytes().set(input, p);
            var packed = BigInt.asUintN(64, BigInt(inst.exports.ld_run(p, input.length)));
            var ptr = Number(packed >> 32n), len = Number(packed & 0xFFFFFFFFn);
            var answer = JSON.parse(host.str(ptr, len));
            if (hints && hints._debug) answer._debug = { folder: Array.from(host.fs.nodes.keys()), out: host.out.join("") };
            return answer;
          } catch (e) {
            var why = e instanceof Exit ? "exit " + e.code : String(e && e.message || e);
            return { ok: false, headline: "The diagnosis stopped on these logs.", error: why + (host.out.length ? " | " + host.out.join("").slice(-500) : ""),
                     whose_bug: { kind: "unknown", label: "" }, findings: [], next_steps: [], newer: [], notes: [] };
          }
        },
        version: function () {
          var inst = new WebAssembly.Instance(module, new Host(new MemFS()).imports());
          var v = inst.exports.ld_version();
          return (v >> 16) + "." + ((v >> 8) & 255) + "." + (v & 255);
        }
      };
    });
  }

  root.DLSS5Doctor = { load: load };
})(typeof globalThis !== "undefined" ? globalThis : this);
