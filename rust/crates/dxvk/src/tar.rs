//! tarfile.open(path, "r:gz") + getmembers() + extractfile(), the way
//! Python 3.13's tarfile and gzip modules read an archive, errors included.
//!
//! The gzip stream is decompressed up front. GzipFile delivers every byte it
//! can and raises only when a read asks for one past the last good byte, so
//! the stream is (bytes, what happens after them): a clean end, or the error
//! the next read would raise (EOFError on a cut file, BadGzipFile on a bad
//! trailer or a second member that is not gzip, zlib's error on bad data).
//!
//! LIMITS: on corrupt deflate data, CPython loses the output of the failing
//! decompress() call, whose size depends on the read sizes; here every byte
//! decoded before the error counts. GNU sparse members in pax form
//! (GNU.sparse.map / .offset, sparse 1.0) are not expanded.

use std::io::Write;
use std::path::Path;

use dlss5_core::py::err::{PyErr, PyResult};
use dlss5_core::py::repr::repr_bytes;

const BLOCK: i128 = 512;
const EOF_MSG: &str = "Compressed file ended before the end-of-stream marker was reached";

pub struct Gz {
    pub data: Vec<u8>,
    /// None: a clean end. Some: what a read past `data` raises.
    pub end: Option<PyErr>,
}

fn bad_gzip(msg: impl Into<String>) -> PyErr {
    PyErr::new("BadGzipFile", msg)
}

/// gzip.GzipFile(...).read() over every member, lazily-raised error kept.
pub fn gunzip(raw: &[u8]) -> Gz {
    let mut out: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let n = raw.len();
    let fail = |out: Vec<u8>, e: PyErr| Gz { data: out, end: Some(e) };
    loop {
        if pos >= n {
            return Gz { data: out, end: None };
        }
        let magic = &raw[pos..(pos + 2).min(n)];
        if magic != [0x1f, 0x8b] {
            let m = format!("Not a gzipped file ({})", repr_bytes(magic));
            return fail(out, bad_gzip(m));
        }
        pos += 2;
        if n - pos < 8 {
            return fail(out, PyErr::new("EOFError", EOF_MSG));
        }
        let (method, flag) = (raw[pos], raw[pos + 1]);
        pos += 8;
        if method != 8 {
            return fail(out, bad_gzip("Unknown compression method"));
        }
        if flag & 4 != 0 {
            if n - pos < 2 {
                return fail(out, PyErr::new("EOFError", EOF_MSG));
            }
            let xlen = u16::from_le_bytes([raw[pos], raw[pos + 1]]) as usize;
            pos += 2;
            if n - pos < xlen {
                return fail(out, PyErr::new("EOFError", EOF_MSG));
            }
            pos += xlen;
        }
        for bit in [8u8, 16] {
            if flag & bit != 0 {
                while pos < n {
                    let c = raw[pos];
                    pos += 1;
                    if c == 0 {
                        break;
                    }
                }
            }
        }
        if flag & 2 != 0 {
            if n - pos < 2 {
                return fail(out, PyErr::new("EOFError", EOF_MSG));
            }
            pos += 2;
        }
        let start = out.len();
        let mut d = flate2::Decompress::new(false);
        loop {
            out.reserve(1 << 16);
            let (bi, bo) = (d.total_in(), d.total_out());
            match d.decompress_vec(&raw[pos..], &mut out, flate2::FlushDecompress::None) {
                Err(e) => {
                    let m = format!("Error -3 while decompressing data: {e}");
                    return fail(out, PyErr::new("error", m));
                }
                Ok(st) => {
                    let used = (d.total_in() - bi) as usize;
                    let made = (d.total_out() - bo) as usize;
                    pos += used;
                    if st == flate2::Status::StreamEnd {
                        break;
                    }
                    if used == 0 && made == 0 && pos >= n {
                        return fail(out, PyErr::new("EOFError", EOF_MSG));
                    }
                }
            }
        }
        if n - pos < 8 {
            return fail(out, PyErr::new("EOFError", EOF_MSG));
        }
        let want_crc = u32::from_le_bytes(raw[pos..pos + 4].try_into().unwrap());
        let isize = u32::from_le_bytes(raw[pos + 4..pos + 8].try_into().unwrap());
        pos += 8;
        let mut h = crc32fast::Hasher::new();
        h.update(&out[start..]);
        let crc = h.finalize();
        if want_crc != crc {
            return fail(out, bad_gzip(format!("CRC check failed {want_crc:#x} != {crc:#x}")));
        }
        if isize != ((out.len() - start) as u64 & 0xffff_ffff) as u32 {
            return fail(out, bad_gzip("Incorrect length of data produced"));
        }
        while pos < n && raw[pos] == 0 {
            pos += 1;
        }
    }
}

// ------------------------------------------------------------------ tar

/// Old GNU sparse header: (structs, isextended, origsize).
type Sparse = (Vec<(i128, i128)>, bool, i128);

/// A tar member, as much of TarInfo as reading needs.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub typ: u8,
    pub size: i128,
    pub offset_data: i128,
    pub sparse: Option<Vec<(i128, i128)>>,
    sparse_structs: Option<Sparse>,
}

impl Member {
    pub fn isreg(&self) -> bool {
        matches!(self.typ, b'0' | 0 | b'7' | b'S')
    }
    pub fn isdir(&self) -> bool {
        self.typ == b'5'
    }
    fn supported(&self) -> bool {
        matches!(self.typ, b'0' | 0 | b'1' | b'2' | b'5' | b'6' | b'7' | b'3' | b'4' | b'L' | b'K' | b'S')
    }
}

/// The HeaderError family, and anything else raised while reading one.
enum He {
    Empty,
    Truncated,
    EofHeader,
    Invalid(&'static str),
    Subsequent(String),
    Raw(PyErr),
}

impl He {
    fn text(&self) -> String {
        match self {
            He::Empty => "empty header".into(),
            He::Truncated => "truncated header".into(),
            He::EofHeader => "end of file header".into(),
            He::Invalid(m) => (*m).into(),
            He::Subsequent(m) => m.clone(),
            He::Raw(e) => e.msg.clone(),
        }
    }
}

fn read_error(msg: impl Into<String>) -> PyErr {
    PyErr::new("ReadError", msg)
}

/// nts(): up to the first NUL, utf-8 with surrogateescape (lossy here).
fn nts(b: &[u8]) -> String {
    let end = memchr::memchr(0, b).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// nti(): a number field; s[0] of an empty field is Python's IndexError.
fn nti(s: &[u8]) -> Result<i128, He> {
    let Some(&first) = s.first() else {
        return Err(He::Raw(PyErr::new("IndexError", "index out of range")));
    };
    if first == 0o200 || first == 0o377 {
        let mut n: i128 = 0;
        for &b in &s[1..] {
            n = n.wrapping_shl(8).wrapping_add(b as i128);
        }
        if first == 0o377 {
            n -= 1i128 << (8 * (s.len() as u32 - 1)).min(126);
        }
        return Ok(n);
    }
    let end = memchr::memchr(0, s).unwrap_or(s.len());
    let f = &s[..end];
    if !f.is_ascii() {
        return Err(He::Invalid("invalid header"));
    }
    let txt = std::str::from_utf8(f).unwrap();
    let t = dlss5_core::py::strip(txt);
    if t.is_empty() {
        return Ok(0);
    }
    dlss5_core::py::int::parse_radix(t, 8).ok_or(He::Invalid("invalid header"))
}

fn block(count: i128) -> Result<i128, He> {
    if count < 0 {
        return Err(He::Invalid("invalid offset"));
    }
    Ok((count + BLOCK - 1) / BLOCK * BLOCK)
}

fn chksums(buf: &[u8]) -> (i128, i128) {
    let mut u: i128 = 256;
    let mut s: i128 = 256;
    for (i, &b) in buf.iter().enumerate() {
        if (148..156).contains(&i) {
            continue;
        }
        u += b as i128;
        s += b as i8 as i128;
    }
    (u, s)
}

fn sub(buf: &[u8], a: usize, b: usize) -> &[u8] {
    &buf[a.min(buf.len())..b.min(buf.len())]
}

fn frombuf(buf: &[u8]) -> Result<Member, He> {
    if buf.is_empty() {
        return Err(He::Empty);
    }
    if buf.len() != 512 {
        return Err(He::Truncated);
    }
    if buf.iter().all(|&b| b == 0) {
        return Err(He::EofHeader);
    }
    let chk = nti(&buf[148..156])?;
    let (u, s) = chksums(buf);
    if chk != u && chk != s {
        return Err(He::Invalid("bad checksum"));
    }
    let mut name = nts(&buf[0..100]);
    for (a, b) in [(100, 108), (108, 116), (116, 124)] {
        nti(&buf[a..b])?;
    }
    let size = nti(&buf[124..136])?;
    nti(&buf[136..148])?;
    let mut typ = buf[156];
    nti(&buf[329..337])?;
    nti(&buf[337..345])?;
    let prefix = nts(&buf[345..500]);
    if typ == 0 && name.ends_with('/') {
        typ = b'5';
    }
    let mut sparse_structs = None;
    if typ == b'S' {
        let mut pos = 386;
        let mut structs = Vec::new();
        for _ in 0..4 {
            let off = nti(&buf[pos..pos + 12])?;
            let num = nti(&buf[pos + 12..pos + 24])?;
            structs.push((off, num));
            pos += 24;
        }
        let ext = buf[482] != 0;
        let orig = nti(&buf[483..495])?;
        sparse_structs = Some((structs, ext, orig));
    }
    if typ == b'5' {
        name = name.trim_end_matches('/').to_string();
    }
    if !prefix.is_empty() && !matches!(typ, b'L' | b'K' | b'S') {
        name = format!("{prefix}/{name}");
    }
    Ok(Member { name, typ, size, offset_data: 0, sparse: None, sparse_structs })
}

pub struct Tar<'a> {
    gz: &'a Gz,
    pos: i128,
    offset: i128,
    pax: Vec<(String, String)>,
}

fn set(d: &mut Vec<(String, String)>, k: String, v: String) {
    match d.iter_mut().find(|(a, _)| *a == k) {
        Some(e) => e.1 = v,
        None => d.push((k, v)),
    }
}

fn get<'b>(d: &'b [(String, String)], k: &str) -> Option<&'b str> {
    d.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str())
}

/// int(str) for a pax value, None on ValueError.
fn py_int(v: &str) -> Option<i128> {
    let i = dlss5_core::py::int::PyInt::parse_str(v).ok()?;
    Some(match i.to_i64() {
        Some(x) => x as i128,
        None if i.is_neg() => -1,
        None => i128::MAX / 4,
    })
}

fn apply_pax(m: &mut Member, pax: &[(String, String)]) -> Result<(), He> {
    for (k, v) in pax {
        match k.as_str() {
            "GNU.sparse.name" | "path" => {
                m.name = if k == "path" { v.trim_end_matches('/').to_string() } else { v.clone() };
            }
            "GNU.sparse.size" | "GNU.sparse.realsize" => {
                m.size = py_int(v).ok_or_else(|| {
                    He::Raw(PyErr::new(
                        "ValueError",
                        dlss5_core::py::int::invalid_literal(v).msg,
                    ))
                })?;
            }
            "size" => m.size = py_int(v).unwrap_or(0),
            _ => {}
        }
    }
    Ok(())
}

impl<'a> Tar<'a> {
    fn len(&self) -> i128 {
        self.gz.data.len() as i128
    }

    fn read(&mut self, n: i128) -> Result<Vec<u8>, PyErr> {
        let l = self.len();
        if self.pos + n <= l {
            let a = self.pos as usize;
            self.pos += n;
            return Ok(self.gz.data[a..a + n as usize].to_vec());
        }
        if let Some(e) = &self.gz.end {
            return Err(e.clone());
        }
        let a = self.pos.min(l) as usize;
        self.pos = l;
        Ok(self.gz.data[a..].to_vec())
    }

    fn seek(&mut self, x: i128) -> Result<(), PyErr> {
        if x <= self.len() {
            self.pos = x;
            return Ok(());
        }
        if let Some(e) = &self.gz.end {
            return Err(e.clone());
        }
        self.pos = self.len();
        Ok(())
    }

    fn fromtarfile(&mut self) -> Result<Member, He> {
        let buf = self.read(BLOCK).map_err(He::Raw)?;
        let m = frombuf(&buf)?;
        self.proc_member(m)
    }

    fn sub_header(&mut self) -> Result<Member, He> {
        self.fromtarfile().map_err(|e| match e {
            He::Raw(x) => He::Raw(x),
            other => He::Subsequent(other.text()),
        })
    }

    fn proc_member(&mut self, mut m: Member) -> Result<Member, He> {
        match m.typ {
            b'L' | b'K' => {
                let buf = self.read(block(m.size)?).map_err(He::Raw)?;
                let mut next = self.sub_header()?;
                if m.typ == b'L' {
                    next.name = nts(&buf);
                }
                if next.isdir() {
                    if let Some(s) = next.name.strip_suffix('/') {
                        next.name = s.to_string();
                    }
                }
                Ok(next)
            }
            b'S' => {
                let (mut structs, mut ext, orig) = m.sparse_structs.take().unwrap();
                while ext {
                    let buf = self.read(BLOCK).map_err(He::Raw)?;
                    // FIXED (dxvk-sparse): a cut extension block is a cut
                    // archive (ReadError, what every other short read here
                    // says); core/'s tarfile raised IndexError on it.
                    if (buf.len() as u64) < BLOCK as u64 {
                        return Err(He::Raw(read_error("unexpected end of data")));
                    }
                    let mut pos = 0usize;
                    for _ in 0..21 {
                        let off = nti(sub(&buf, pos, pos + 12))?;
                        let num = nti(sub(&buf, pos + 12, pos + 24))?;
                        if off != 0 && num != 0 {
                            structs.push((off, num));
                        }
                        pos += 24;
                    }
                    let Some(&b) = buf.get(504) else {
                        return Err(He::Raw(PyErr::new("IndexError", "index out of range")));
                    };
                    ext = b != 0;
                }
                m.sparse = Some(structs);
                m.offset_data = self.pos;
                self.offset = m.offset_data + block(m.size)?;
                m.size = orig;
                Ok(m)
            }
            b'x' | b'g' | b'X' => {
                let buf = self.read(block(m.size)?).map_err(He::Raw)?;
                let mut local = self.pax.clone();
                let mut pos = 0usize;
                while buf.len() > pos && buf[pos] != 0 {
                    let digits = buf[pos..].iter().take_while(|c| c.is_ascii_digit()).count();
                    // ([0-9]{1,20}) then a space; 21 digits in a row never match
                    if digits == 0 || digits > 20 || buf.get(pos + digits) != Some(&b' ') {
                        return Err(He::Invalid("invalid header"));
                    }
                    let length: usize = std::str::from_utf8(&buf[pos..pos + digits]).unwrap().parse().unwrap_or(usize::MAX);
                    if length < 5 || pos.saturating_add(length) > buf.len() {
                        return Err(He::Invalid("invalid header"));
                    }
                    let end_off = pos + length - 1;
                    let kv_start = pos + digits + 1;
                    let kv: &[u8] = if kv_start <= end_off { &buf[kv_start..end_off] } else { &[] };
                    let eq = memchr::memchr(b'=', kv);
                    let (rk, rv) = match eq {
                        Some(i) => (&kv[..i], &kv[i + 1..]),
                        None => (kv, &kv[kv.len()..]),
                    };
                    if rk.is_empty() || eq.is_none() || buf[end_off] != 0x0A {
                        return Err(He::Invalid("invalid header"));
                    }
                    let k = String::from_utf8_lossy(rk).into_owned();
                    let v = String::from_utf8_lossy(rv).into_owned();
                    if m.typ == b'g' {
                        set(&mut self.pax, k, v);
                    } else {
                        set(&mut local, k, v);
                    }
                    pos += length;
                }
                let mut next = self.sub_header()?;
                if m.typ != b'g' {
                    apply_pax(&mut next, &local)?;
                    if get(&local, "size").is_some() {
                        let mut off = next.offset_data;
                        if next.isreg() || !next.supported() {
                            off += block(next.size)?;
                        }
                        self.offset = off;
                    }
                }
                Ok(next)
            }
            _ => {
                m.offset_data = self.pos;
                let mut off = m.offset_data;
                if m.isreg() || !m.supported() {
                    off += block(m.size)?;
                }
                self.offset = off;
                let pax = self.pax.clone();
                apply_pax(&mut m, &pax)?;
                if m.isdir() {
                    m.name = m.name.trim_end_matches('/').to_string();
                }
                Ok(m)
            }
        }
    }

    fn next(&mut self) -> PyResult<Option<Member>> {
        if self.offset != self.pos {
            if self.offset == 0 {
                return Ok(None);
            }
            self.seek(self.offset - 1)?;
            if self.read(1)?.is_empty() {
                return Err(read_error("unexpected end of data"));
            }
        }
        match self.fromtarfile() {
            Ok(m) => Ok(Some(m)),
            Err(He::EofHeader) => Ok(None),
            Err(He::Invalid(m)) => {
                if self.offset == 0 {
                    Err(read_error(m))
                } else {
                    Ok(None)
                }
            }
            Err(He::Empty) => {
                if self.offset == 0 {
                    Err(read_error("empty file"))
                } else {
                    Ok(None)
                }
            }
            Err(He::Truncated) => {
                if self.offset == 0 {
                    Err(read_error("truncated header"))
                } else {
                    Ok(None)
                }
            }
            Err(He::Subsequent(m)) => Err(read_error(m)),
            Err(He::Raw(e)) if e.cls == "error" => Err(read_error(format!("zlib error: {}", e.msg))),
            Err(He::Raw(e)) => Err(e),
        }
    }

    /// TarFile.open(..., "r:gz") then getmembers().
    pub fn members(gz: &'a Gz) -> PyResult<(Tar<'a>, Vec<Member>)> {
        let mut t = Tar { gz, pos: 0, offset: 0, pax: Vec::new() };
        let mut out = Vec::new();
        match t.next() {
            Ok(Some(m)) => out.push(m),
            Ok(None) => return Ok((t, out)),
            // gzopen: an OSError from the first member is "not a gzip file"
            Err(e) if e.cls == "BadGzipFile" => return Err(read_error("not a gzip file")),
            Err(e) => return Err(e),
        }
        while let Some(m) = t.next()? {
            out.push(m);
        }
        Ok((t, out))
    }

    /// One _FileInFile.read(n) at `position`.
    fn file_read(&mut self, m: &Member, map: &[(bool, i128, i128, i128)], mut position: i128, n: i128) -> PyResult<Vec<u8>> {
        let mut size = n.min(m.size - position);
        let mut buf = Vec::new();
        let mut idx = 0usize;
        while size > 0 {
            loop {
                let (_, start, stop, _) = map[idx];
                if start <= position && position < stop {
                    break;
                }
                idx = (idx + 1) % map.len();
            }
            let (data, start, stop, offset) = map[idx];
            let length = size.min(stop - position);
            if data {
                self.seek(offset + (position - start))?;
                let b = self.read(length)?;
                if b.len() as i128 != length {
                    return Err(read_error("unexpected end of data"));
                }
                buf.extend_from_slice(&b);
            } else {
                buf.resize(buf.len() + length as usize, 0);
            }
            size -= length;
            position += length;
        }
        Ok(buf)
    }

    /// shutil.copyfileobj(t.extractfile(m), out, 1 << 20)
    pub fn copy_out(&mut self, m: &Member, out: &mut dyn Write, dest: &Path) -> PyResult<()> {
        let blocks: Vec<(i128, i128)> = m.sparse.clone().unwrap_or_else(|| vec![(0, m.size)]);
        let mut map = Vec::new();
        let mut last = 0i128;
        let mut real = m.offset_data;
        for (off, sz) in blocks {
            if off > last {
                map.push((false, last, off, 0));
            }
            map.push((true, off, off + sz, real));
            real += sz;
            last = off + sz;
        }
        if last < m.size {
            map.push((false, last, m.size, 0));
        }
        let mut position = 0i128;
        loop {
            if position >= m.size {
                return Ok(());
            }
            let chunk = self.file_read(m, &map, position, 1 << 20)?;
            if chunk.is_empty() {
                return Ok(());
            }
            position += chunk.len() as i128;
            out.write_all(&chunk).map_err(|e| PyErr::io(&e, Some(dest)))?;
        }
    }
}
