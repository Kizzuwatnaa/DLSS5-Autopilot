//! zipfile.ZipFile for reading, the way CPython 3.13 reads one: the end
//! record searched in the last 64 KB, the central directory in order, names
//! decoded as UTF-8 (flag bit 11) or cp437, cut at a NUL, backslashes turned
//! into "/", the 0x7075 Unicode path field honoured, the last entry winning
//! a name lookup, and extractall's Windows name sanitising. Stored and
//! deflated members are read; bzip2 and LZMA members raise
//! NotImplementedError here (CPython reads them; no release this tool
//! fetches uses either).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::err::{PyErr, PyResult};

const SIZE_END: usize = 22;
const SIZE_END64_LOC: usize = 20;
const SIZE_END64: usize = 56;
const SIZE_CENTRAL: usize = 46;
const SIZE_FILE_HEADER: usize = 30;
const MAX_COMMENT: usize = 65535;

#[derive(Clone, Debug)]
pub struct Info {
    pub filename: String,
    pub orig_filename: String,
    pub flag_bits: u16,
    pub compress_type: u16,
    pub crc: u32,
    pub compress_size: u64,
    pub file_size: u64,
    pub header_offset: u64,
    pub external_attr: u32,
    pub end_offset: u64,
}

impl Info {
    /// repr(ZipInfo)
    pub fn repr(&self) -> String {
        let mut r = format!("<ZipInfo filename={}", super::repr::repr_str(&self.filename));
        if self.compress_type != 0 {
            let n = match self.compress_type {
                1 => "shrink".to_string(),
                2..=5 => "reduce".into(),
                6 | 10 => "implode".into(),
                7 => "tokenize".into(),
                8 => "deflate".into(),
                9 => "deflate64".into(),
                12 => "bzip2".into(),
                14 => "lzma".into(),
                18 => "terse".into(),
                19 => "lz77".into(),
                97 => "wavpack".into(),
                98 => "ppmd".into(),
                x => x.to_string(),
            };
            r.push_str(&format!(" compress_type={n}"));
        }
        let hi = self.external_attr >> 16;
        let lo = self.external_attr & 0xFFFF;
        if hi != 0 {
            r.push_str(&format!(" filemode={}", super::repr::repr_str(&filemode(hi))));
        }
        if lo != 0 {
            r.push_str(&format!(" external_attr={lo:#x}"));
        }
        let isdir = self.is_dir();
        if !isdir || self.file_size != 0 {
            r.push_str(&format!(" file_size={}", self.file_size));
        }
        if (!isdir || self.compress_size != 0) && (self.compress_type != 0 || self.file_size != self.compress_size) {
            r.push_str(&format!(" compress_size={}", self.compress_size));
        }
        r.push('>');
        r
    }

    pub fn is_dir(&self) -> bool {
        self.filename.ends_with('/') || self.filename.ends_with('\\')
    }
}

pub struct ZipFile {
    f: File,
    pub filelist: Vec<Info>,
}

fn bad(m: impl Into<String>) -> PyErr {
    PyErr::new("BadZipFile", m)
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u64le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

const CP437: [char; 128] = [
    '\u{c7}', '\u{fc}', '\u{e9}', '\u{e2}', '\u{e4}', '\u{e0}', '\u{e5}', '\u{e7}', '\u{ea}', '\u{eb}',
    '\u{e8}', '\u{ef}', '\u{ee}', '\u{ec}', '\u{c4}', '\u{c5}', '\u{c9}', '\u{e6}', '\u{c6}', '\u{f4}',
    '\u{f6}', '\u{f2}', '\u{fb}', '\u{f9}', '\u{ff}', '\u{d6}', '\u{dc}', '\u{a2}', '\u{a3}', '\u{a5}',
    '\u{20a7}', '\u{192}', '\u{e1}', '\u{ed}', '\u{f3}', '\u{fa}', '\u{f1}', '\u{d1}', '\u{aa}', '\u{ba}',
    '\u{bf}', '\u{2310}', '\u{ac}', '\u{bd}', '\u{bc}', '\u{a1}', '\u{ab}', '\u{bb}', '\u{2591}', '\u{2592}',
    '\u{2593}', '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}', '\u{2555}', '\u{2563}', '\u{2551}',
    '\u{2557}', '\u{255d}', '\u{255c}', '\u{255b}', '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}', '\u{251c}',
    '\u{2500}', '\u{253c}', '\u{255e}', '\u{255f}', '\u{255a}', '\u{2554}', '\u{2569}', '\u{2566}', '\u{2560}',
    '\u{2550}', '\u{256c}', '\u{2567}', '\u{2568}', '\u{2564}', '\u{2565}', '\u{2559}', '\u{2558}', '\u{2552}',
    '\u{2553}', '\u{256b}', '\u{256a}', '\u{2518}', '\u{250c}', '\u{2588}', '\u{2584}', '\u{258c}', '\u{2590}',
    '\u{2580}', '\u{3b1}', '\u{df}', '\u{393}', '\u{3c0}', '\u{3a3}', '\u{3c3}', '\u{b5}', '\u{3c4}', '\u{3a6}',
    '\u{398}', '\u{3a9}', '\u{3b4}', '\u{221e}', '\u{3c6}', '\u{3b5}', '\u{2229}', '\u{2261}', '\u{b1}',
    '\u{2265}', '\u{2264}', '\u{2320}', '\u{2321}', '\u{f7}', '\u{2248}', '\u{b0}', '\u{2219}', '\u{b7}',
    '\u{221a}', '\u{207f}', '\u{b2}', '\u{25a0}', '\u{a0}',
];

fn cp437(b: &[u8]) -> String {
    b.iter().map(|&c| if c < 0x80 { c as char } else { CP437[(c - 0x80) as usize] }).collect()
}

fn decode_name(b: &[u8], utf8: bool) -> PyResult<String> {
    if utf8 {
        super::text::decode_utf8(b)
    } else {
        Ok(cp437(b))
    }
}

fn sanitize_filename(s: &str) -> String {
    let s = match s.find('\0') {
        Some(i) => &s[..i],
        None => s,
    };
    s.replace('\\', "/")
}

fn io(e: std::io::Error, p: &Path) -> PyErr {
    PyErr::io(&e, Some(p))
}

/// _EndRecData: (signature64?, entries total, cd size, cd offset, location)
fn end_rec(f: &mut File) -> std::io::Result<Option<(bool, u64, u64, u64)>> {
    let filesize = f.seek(SeekFrom::End(0))?;
    if filesize < SIZE_END as u64 {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(filesize - SIZE_END as u64))?;
    let mut data = vec![0u8; SIZE_END];
    f.read_exact(&mut data)?;
    if &data[0..4] == b"PK\x05\x06" && data[20..22] == [0, 0] {
        return end64(f, filesize, filesize - SIZE_END as u64, &data);
    }
    let start_at = filesize.saturating_sub((MAX_COMMENT + SIZE_END) as u64);
    f.seek(SeekFrom::Start(start_at))?;
    let mut data = Vec::new();
    f.take((MAX_COMMENT + SIZE_END) as u64).read_to_end(&mut data)?;
    if let Some(start) = data.windows(4).rposition(|w| w == b"PK\x05\x06") {
        if data.len() - start < SIZE_END {
            return Ok(None);
        }
        let rec = data[start..start + SIZE_END].to_vec();
        return end64(f, filesize, start_at + start as u64, &rec);
    }
    Ok(None)
}

fn end64(f: &mut File, filesize: u64, loc: u64, rec: &[u8]) -> std::io::Result<Option<(bool, u64, u64, u64)>> {
    let size = u32le(rec, 12) as u64;
    let offset = u32le(rec, 16) as u64;
    let plain = Ok(Some((false, size, offset, loc)));
    // offset of the end record from the end of file, negative
    let off_from_end = filesize - loc;
    if off_from_end + (SIZE_END64_LOC as u64) > filesize {
        return plain;
    }
    f.seek(SeekFrom::Start(loc - SIZE_END64_LOC as u64))?;
    let mut d = vec![0u8; SIZE_END64_LOC];
    if f.read_exact(&mut d).is_err() || &d[0..4] != b"PK\x06\x07" {
        return plain;
    }
    let diskno = u32le(&d, 4);
    let disks = u32le(&d, 16);
    if diskno != 0 || disks > 1 {
        return Err(std::io::Error::other("__multidisk__"));
    }
    if loc < (SIZE_END64_LOC + SIZE_END64) as u64 {
        // CPython's seek fails here, outside the try: "not a zip file"
        return Err(std::io::Error::other("seek"));
    }
    f.seek(SeekFrom::Start(loc - (SIZE_END64_LOC + SIZE_END64) as u64))?;
    let mut d = vec![0u8; SIZE_END64];
    if f.read_exact(&mut d).is_err() || &d[0..4] != b"PK\x06\x06" {
        return plain;
    }
    Ok(Some((true, u64le(&d, 40), u64le(&d, 48), loc)))
}

/// zipfile.is_zipfile(path)
pub fn is_zipfile(p: &Path) -> PyResult<bool> {
    match File::open(p) {
        Ok(mut f) => match end_rec(&mut f) {
            Ok(r) => Ok(r.is_some()),
            Err(e) if e.to_string() == "__multidisk__" => {
                Err(bad("zipfiles that span multiple disks are not supported"))
            }
            Err(_) => Ok(false),
        },
        Err(_) => Ok(false),
    }
}

impl ZipFile {
    pub fn open(p: &Path) -> PyResult<ZipFile> {
        // zipfile opens with open(p, "rb"): the CRT's words ("[Errno 2] No
        // such file or directory: 'x'"), and a folder is refused
        let ps = p.to_string_lossy();
        if std::fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false) {
            return Err(super::fs::crt_err(&std::io::Error::from_raw_os_error(5), &ps));
        }
        let mut f = File::open(p).map_err(|e| super::fs::crt_err(&e, &ps))?;
        let rec = match end_rec(&mut f) {
            Ok(Some(r)) => r,
            Ok(None) => return Err(bad("File is not a zip file")),
            Err(e) if e.to_string() == "__multidisk__" => {
                return Err(bad("zipfiles that span multiple disks are not supported"))
            }
            Err(_) => return Err(bad("File is not a zip file")),
        };
        let (is64, size_cd, offset_cd, location) = rec;
        let mut concat = location as i128 - size_cd as i128 - offset_cd as i128;
        if is64 {
            concat -= (SIZE_END64 + SIZE_END64_LOC) as i128;
        }
        let start_dir = offset_cd as i128 + concat;
        if start_dir < 0 {
            return Err(bad("Bad offset for central directory"));
        }
        f.seek(SeekFrom::Start(start_dir as u64)).map_err(|e| io(e, p))?;
        let mut data = Vec::new();
        (&mut f).take(size_cd).read_to_end(&mut data).map_err(|e| io(e, p))?;
        let mut pos = 0usize;
        let mut total = 0u64;
        let mut list = Vec::new();
        let rd = |pos: &mut usize, n: usize| -> Vec<u8> {
            let a = (*pos).min(data.len());
            let z = (*pos + n).min(data.len());
            *pos += n;
            data[a..z].to_vec()
        };
        while total < size_cd {
            let cd = rd(&mut pos, SIZE_CENTRAL);
            if cd.len() != SIZE_CENTRAL {
                return Err(bad("Truncated central directory"));
            }
            if &cd[0..4] != b"PK\x01\x02" {
                return Err(bad("Bad magic number for central directory"));
            }
            let flags = u16le(&cd, 8);
            let fn_len = u16le(&cd, 28) as usize;
            let ex_len = u16le(&cd, 30) as usize;
            let cm_len = u16le(&cd, 32) as usize;
            let raw_name = rd(&mut pos, fn_len);
            let name_crc = crc32fast::hash(&raw_name);
            let orig = decode_name(&raw_name, flags & 0x800 != 0)?;
            let extra = rd(&mut pos, ex_len);
            let _comment = rd(&mut pos, cm_len);
            let extract_version = cd[6];
            if extract_version > 63 {
                return Err(PyErr::new(
                    "NotImplementedError",
                    format!("zip file version {}", super::repr::float_repr(extract_version as f64 / 10.0)),
                ));
            }
            let mut x = Info {
                filename: sanitize_filename(&orig),
                orig_filename: orig,
                flag_bits: flags,
                compress_type: u16le(&cd, 10),
                crc: u32le(&cd, 16),
                compress_size: u32le(&cd, 20) as u64,
                file_size: u32le(&cd, 24) as u64,
                header_offset: u32le(&cd, 42) as u64,
                external_attr: u32le(&cd, 38),
                end_offset: 0,
            };
            decode_extra(&mut x, &extra, name_crc)?;
            x.header_offset = (x.header_offset as i128 + concat) as u64;
            list.push(x);
            total += (SIZE_CENTRAL + fn_len + ex_len + cm_len) as u64;
        }
        let mut order: Vec<usize> = (0..list.len()).collect();
        order.sort_by_key(|&i| list[i].header_offset);
        let mut end_offset = start_dir as u64;
        for &i in order.iter().rev() {
            list[i].end_offset = end_offset;
            end_offset = list[i].header_offset;
        }
        Ok(ZipFile { f, filelist: list })
    }

    pub fn namelist(&self) -> Vec<String> {
        self.filelist.iter().map(|i| i.filename.clone()).collect()
    }

    /// getinfo(name): the LAST entry of that name, as NameToInfo keeps it.
    pub fn getinfo(&self, name: &str) -> PyResult<Info> {
        self.filelist
            .iter()
            .rev()
            .find(|i| i.filename == name)
            .cloned()
            .ok_or_else(|| {
                let m = format!("There is no item named {} in the archive", super::repr::repr_str(name));
                PyErr::new("KeyError", super::repr::repr_str(&m))
            })
    }

    /// z.open(name): every check CPython makes before the first byte, and
    /// the member's compressed bytes.
    pub fn open_member(&mut self, info: &Info, name_for_errors: &str) -> PyResult<Vec<u8>> {
        let f = &mut self.f;
        let ioe = |e: std::io::Error| PyErr::io(&e, None);
        f.seek(SeekFrom::Start(info.header_offset)).map_err(ioe)?;
        let mut fh = Vec::new();
        f.take(SIZE_FILE_HEADER as u64).read_to_end(&mut fh).map_err(ioe)?;
        if fh.len() != SIZE_FILE_HEADER {
            return Err(bad("Truncated file header"));
        }
        if &fh[0..4] != b"PK\x03\x04" {
            return Err(bad("Bad magic number for file header"));
        }
        let fn_len = u16le(&fh, 26) as usize;
        let ex_len = u16le(&fh, 28) as usize;
        let mut fname = Vec::new();
        f.take(fn_len as u64).read_to_end(&mut fname).map_err(ioe)?;
        if ex_len > 0 {
            f.seek(SeekFrom::Current(ex_len as i64)).map_err(ioe)?;
        }
        if info.flag_bits & 0x20 != 0 {
            return Err(PyErr::new("NotImplementedError", "compressed patched data (flag bit 5)"));
        }
        if info.flag_bits & 0x40 != 0 {
            return Err(PyErr::new("NotImplementedError", "strong encryption (flag bit 6)"));
        }
        let fname_str = decode_name(&fname, u16le(&fh, 6) & 0x800 != 0)?;
        if fname_str != info.orig_filename {
            return Err(bad(format!(
                "File name in directory {} and header {} differ.",
                super::repr::repr_str(&info.orig_filename),
                super::repr::repr_bytes(&fname)
            )));
        }
        let here = f.stream_position().map_err(ioe)?;
        if here + info.compress_size > info.end_offset && info.end_offset != info.header_offset {
            return Err(bad(format!(
                "Overlapped entries: {} (possible zip bomb)",
                super::repr::repr_str(&info.orig_filename)
            )));
        }
        if info.flag_bits & 0x1 != 0 {
            return Err(PyErr::new(
                "RuntimeError",
                format!("File {name_for_errors} is encrypted, password required for extraction"),
            ));
        }
        match info.compress_type {
            0 | 8 => {}
            12 | 14 => {
                return Err(PyErr::new("NotImplementedError", "bzip2/LZMA members are not read by the port"))
            }
            _ => return Err(PyErr::new("NotImplementedError", "That compression method is not supported")),
        }
        let mut raw = Vec::new();
        f.take(info.compress_size).read_to_end(&mut raw).map_err(ioe)?;
        Ok(raw)
    }

    /// shutil.copyfileobj(z.open(...), out): inflate, CRC check.
    pub fn inflate(info: &Info, raw: &[u8], out: &mut dyn Write) -> PyResult<()> {
        // copyfileobj reads 1 MB at a time and a read that meets a bad CRC
        // or a short member raises with its data unwritten: hold the last
        // (partial) megabyte back until the member has checked out.
        const MB: usize = 1 << 20;
        let ioe = |e: std::io::Error| PyErr::io(&e, None);
        let mut held: Vec<u8> = Vec::new();
        let push = |data: &[u8], held: &mut Vec<u8>, out: &mut dyn Write| -> PyResult<()> {
            held.extend_from_slice(data);
            while held.len() > MB {
                out.write_all(&held[..MB]).map_err(ioe)?;
                held.drain(..MB);
            }
            Ok(())
        };
        let mut crc = crc32fast::Hasher::new();
        let crc_err = || bad(format!("Bad CRC-32 for file {}", super::repr::repr_str(&info.filename)));
        if info.compress_type == 0 {
            let take = (info.file_size as usize).min(raw.len());
            push(&raw[..take], &mut held, out)?;
            if (raw.len() as u64) < info.compress_size.min(info.file_size) {
                return Err(PyErr::new("EOFError", ""));
            }
            crc.update(&raw[..take]);
            if crc.finalize() != info.crc {
                return Err(crc_err());
            }
            return out.write_all(&held).map_err(ioe);
        }
        let mut d = flate2::Decompress::new(false);
        let mut buf = vec![0u8; 1 << 16];
        let mut left = info.file_size;
        let mut inp = 0usize;
        loop {
            let before_in = d.total_in();
            let before_out = d.total_out();
            let st = d
                .decompress(&raw[inp..], &mut buf, flate2::FlushDecompress::None)
                .map_err(|_| PyErr::new("error", "Error -3 while decompressing data"))?;
            inp += (d.total_in() - before_in) as usize;
            let got = (d.total_out() - before_out) as usize;
            let keep = (got as u64).min(left) as usize;
            crc.update(&buf[..keep]);
            push(&buf[..keep], &mut held, out)?;
            left -= keep as u64;
            let eof = st == flate2::Status::StreamEnd;
            if left == 0 || eof {
                break;
            }
            if got == 0 && inp >= raw.len() {
                if (raw.len() as u64) < info.compress_size {
                    return Err(PyErr::new("EOFError", ""));
                }
                break;
            }
        }
        if crc.finalize() != info.crc {
            return Err(crc_err());
        }
        out.write_all(&held).map_err(ioe)
    }

    pub fn read(&mut self, name: &str) -> PyResult<Vec<u8>> {
        let info = self.getinfo(name)?;
        let raw = self.open_member(&info, &super::repr::repr_str(name))?;
        let mut v = Vec::new();
        Self::inflate(&info, &raw, &mut v)?;
        Ok(v)
    }

    /// extractall(dest)
    pub fn extractall(&mut self, dest: &Path) -> PyResult<()> {
        for name in self.namelist() {
            let info = self.getinfo(&name)?;
            let arc = extract_name(&info.filename);
            if arc.is_empty() && !info.is_dir() {
                return Err(PyErr::new("ValueError", "Empty filename."));
            }
            let target = super::path::normpath(&super::path::join(&dest.to_string_lossy(), &arc));
            let (upper, _) = super::path::split(&target);
            if !upper.is_empty() && !Path::new(&upper).exists() {
                std::fs::create_dir_all(&upper).map_err(|e| PyErr::io(&e, Some(Path::new(&upper))))?;
            }
            let tp = PathBuf::from(&target);
            if info.is_dir() {
                if !tp.is_dir() {
                    if let Err(e) = std::fs::create_dir(&tp) {
                        if !tp.is_dir() {
                            return Err(PyErr::io(&e, Some(&tp)));
                        }
                    }
                }
                continue;
            }
            let raw = self.open_member(&info, &info.repr())?;
            let mut out = File::create(&tp).map_err(|e| PyErr::io(&e, Some(&tp)))?;
            Self::inflate(&info, &raw, &mut out)?;
        }
        Ok(())
    }
}

fn decode_extra(x: &mut Info, extra: &[u8], name_crc: u32) -> PyResult<()> {
    let mut e = extra;
    while e.len() >= 4 {
        let tp = u16le(e, 0);
        let ln = u16le(e, 2) as usize;
        if ln + 4 > e.len() {
            return Err(bad(format!("Corrupt extra field {tp:04x} (size={ln})")));
        }
        let data = &e[4..ln + 4];
        if tp == 0x0001 {
            let mut d = data;
            let mut field = "";
            let mut take = |d: &mut &[u8], what: &'static str| -> PyResult<u64> {
                field = what;
                if d.len() < 8 {
                    return Err(bad(format!("Corrupt zip64 extra field. {field} not found.")));
                }
                let v = u64le(d, 0);
                *d = &d[8..];
                Ok(v)
            };
            if x.file_size == 0xFFFF_FFFF || x.file_size == u64::MAX {
                x.file_size = take(&mut d, "File size")?;
            }
            if x.compress_size == 0xFFFF_FFFF {
                x.compress_size = take(&mut d, "Compress size")?;
            }
            if x.header_offset == 0xFFFF_FFFF {
                x.header_offset = take(&mut d, "Header offset")?;
            }
        } else if tp == 0x7075 {
            if data.len() < 5 {
                return Err(bad("Corrupt unicode path extra field (0x7075)"));
            }
            let ver = data[0];
            let crc = u32le(data, 1);
            if ver == 1 && crc == name_crc {
                match std::str::from_utf8(&data[5..]) {
                    Ok(s) if !s.is_empty() => x.filename = sanitize_filename(s),
                    Ok(_) => {}
                    Err(_) => return Err(bad("Corrupt unicode path extra field (0x7075): invalid utf-8 bytes")),
                }
            }
        }
        e = &e[ln + 4..];
    }
    Ok(())
}

/// The relative path extractall writes a member to on Windows.
pub fn extract_name(filename: &str) -> String {
    let arc = filename.replace('/', "\\");
    let (d, _, _) = super::path::splitroot(&arc);
    let arc = &arc[d.len()..];
    let arc: Vec<&str> = arc.split('\\').filter(|x| !x.is_empty() && *x != "." && *x != "..").collect();
    let arc = arc.join("\\");
    let arc: String = arc.chars().map(|c| if ":<>|\"?*".contains(c) { '_' } else { c }).collect();
    let parts: Vec<String> = arc
        .split('\\')
        .map(|x| x.trim_end_matches([' ', '.']).to_string())
        .filter(|x| !x.is_empty())
        .collect();
    parts.join("\\")
}

/// stat.filemode, the C one: an unknown file type is '?'.
pub fn filemode(mode: u32) -> String {
    let t = match mode & 0o170000 {
        0o100000 => '-',
        0o040000 => 'd',
        0o020000 => 'c',
        0o060000 => 'b',
        0o010000 => 'p',
        0o120000 => 'l',
        0o140000 => 's',
        _ => '?',
    };
    let bit = |b: u32, c: char| if mode & b != 0 { c } else { '-' };
    let exe = |special: u32, x: u32, on: char, off: char| match (mode & special != 0, mode & x != 0) {
        (true, true) => on,
        (true, false) => off,
        (false, true) => 'x',
        _ => '-',
    };
    [
        t,
        bit(0o400, 'r'),
        bit(0o200, 'w'),
        exe(0o4000, 0o100, 's', 'S'),
        bit(0o040, 'r'),
        bit(0o020, 'w'),
        exe(0o2000, 0o010, 's', 'S'),
        bit(0o004, 'r'),
        bit(0o002, 'w'),
        exe(0o1000, 0o001, 't', 'T'),
    ]
    .iter()
    .collect()
}

// ------------------------------------------------------------------ writing

/// A zipfile.ZipFile(p, "w", ZIP_DEFLATED) that only writestr()s.
pub struct ZipOut {
    f: std::fs::File,
    at: u64,
    central: Vec<u8>,
    count: u16,
    dos: (u16, u16),
}

impl ZipOut {
    pub fn create(p: &Path) -> std::io::Result<ZipOut> {
        let f = super::fs::open_wb(p)?;
        let dos = match super::time::fromtimestamp(super::time::time().floor()) {
            Ok((y, mo, d, h, mi, s, _)) => (
                (((h as u16) << 11) | ((mi as u16) << 5) | ((s as u16) / 2)),
                ((((y - 1980).max(0) as u16) << 9) | ((mo as u16) << 5) | d as u16),
            ),
            Err(_) => (0, 0x21),
        };
        Ok(ZipOut { f, at: 0, central: Vec::new(), count: 0, dos })
    }

    pub fn writestr(&mut self, name: &str, data: &[u8]) -> std::io::Result<()> {
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
        enc.write_all(data)?;
        let comp = enc.finish()?;
        let crc = crc32fast::hash(data);
        let nb = name.as_bytes();
        let flags: u16 = if name.is_ascii() { 0 } else { 0x800 };
        let mut h = Vec::new();
        h.extend_from_slice(&0x04034b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes());
        h.extend_from_slice(&flags.to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&self.dos.0.to_le_bytes());
        h.extend_from_slice(&self.dos.1.to_le_bytes());
        h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        h.extend_from_slice(&(data.len() as u32).to_le_bytes());
        h.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(nb);
        self.f.write_all(&h)?;
        self.f.write_all(&comp)?;
        let mut c = Vec::new();
        c.extend_from_slice(&0x02014b50u32.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&flags.to_le_bytes());
        c.extend_from_slice(&8u16.to_le_bytes());
        c.extend_from_slice(&self.dos.0.to_le_bytes());
        c.extend_from_slice(&self.dos.1.to_le_bytes());
        c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        c.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        c.extend_from_slice(&(0o600u32 << 16).to_le_bytes());
        c.extend_from_slice(&(self.at as u32).to_le_bytes());
        c.extend_from_slice(nb);
        self.central.extend_from_slice(&c);
        self.at += (h.len() + comp.len()) as u64;
        self.count += 1;
        Ok(())
    }

    pub fn close(mut self) -> std::io::Result<()> {
        let mut e = Vec::new();
        e.extend_from_slice(&0x06054b50u32.to_le_bytes());
        e.extend_from_slice(&[0, 0, 0, 0]);
        e.extend_from_slice(&self.count.to_le_bytes());
        e.extend_from_slice(&self.count.to_le_bytes());
        e.extend_from_slice(&(self.central.len() as u32).to_le_bytes());
        e.extend_from_slice(&(self.at as u32).to_le_bytes());
        e.extend_from_slice(&0u16.to_le_bytes());
        let central = std::mem::take(&mut self.central);
        self.f.write_all(&central)?;
        self.f.write_all(&e)
    }
}
