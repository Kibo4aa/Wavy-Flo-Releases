//! The program Setup installs rides at the end of its own file: every file of
//! the program folder, compressed with Windows' own LZMS, then a footer saying
//! where they start. The same bytes as the C++ Setup writes and reads.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use windows::Win32::Storage::Compression::{
    CloseCompressor, CloseDecompressor, Compress, CreateCompressor, CreateDecompressor, Decompress, COMPRESSOR_HANDLE, COMPRESS_ALGORITHM_LZMS, DECOMPRESSOR_HANDLE,
};

const MAGIC: &[u8; 8] = b"WAVYSETP";
/// u64 payload offset, u64 size once unpacked, u32 count, the version (32
/// bytes, NUL-ended), the magic.
const FOOTER: usize = 8 + 8 + 4 + 32 + 8;

/// One file Setup carries.
pub struct Entry {
    /// Relative, with backslashes.
    pub path: String,
    pub raw: u64,
    pub packed: u64,
    /// Of the packed bytes in the exe.
    pub offset: u64,
}

pub struct Payload {
    /// Where the files start in the exe.
    pub offset: u64,
    /// Their size once unpacked.
    pub total_raw: u64,
    pub version: String,
    pub entries: Vec<Entry>,
}

// ---- A digital signature -----------------------------------------------------
// A signed exe carries its signature at its very end, recorded in its PE
// header's security directory. The files Setup carries end just before it.
struct PeSecurity {
    entry_at: usize,
    offset: u32,
    size: u32,
}

fn pe_security(bytes: &[u8]) -> PeSecurity {
    let mut found = PeSecurity { entry_at: 0, offset: 0, size: 0 };
    let u16_at = |at: usize| bytes.get(at..at + 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])));
    let u32_at = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u16_at(0) != 0x5A4D {
        return found; // "MZ"
    }
    let pe = u32_at(0x3C) as usize;
    if u32_at(pe) != 0x0000_4550 {
        return found; // "PE\0\0"
    }
    let optional = pe + 24;
    let directories = optional + if u16_at(optional) == 0x20B { 112 } else { 96 }; // PE32+ or PE32
    found.entry_at = directories + 4 * 8; // IMAGE_DIRECTORY_ENTRY_SECURITY
    found.offset = u32_at(found.entry_at);
    found.size = u32_at(found.entry_at + 4);
    found
}

/// Where an exe's own bytes end: before its signature, when it has one.
pub fn content_end(exe: &Path) -> u64 {
    let Ok(mut file) = File::open(exe) else { return 0 };
    let size = file.metadata().map_or(0, |m| m.len());
    let mut head = vec![0u8; size.min(4096) as usize];
    if file.read_exact(&mut head).is_err() {
        return size;
    }
    let security = pe_security(&head);
    if security.offset != 0 && security.size != 0 && u64::from(security.offset) + u64::from(security.size) == size {
        return u64::from(security.offset);
    }
    size
}

/// The bare exe cut from a signed one has no signature of its own: the
/// header must not point at one that is no longer there.
pub fn drop_signature(bytes: &mut [u8]) {
    let security = pe_security(bytes);
    if security.entry_at != 0 && security.entry_at + 8 <= bytes.len() {
        bytes[security.entry_at..security.entry_at + 8].fill(0);
    }
}

// ---- The payload -----------------------------------------------------------
fn read_u32(r: &mut impl Read) -> Option<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_u64(r: &mut impl Read) -> Option<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

impl Payload {
    /// What `exe` carries, or None where it carries nothing (or what it
    /// carries is damaged or would land outside the folder).
    pub fn read(exe: &Path) -> Option<Payload> {
        let mut file = File::open(exe).ok()?;
        // The footer ends where the exe's own bytes do: before a signature.
        // A signature starts on an eight-byte boundary: up to seven bytes of
        // padding may lie between the footer and it.
        let end = content_end(exe);
        let mut footer = [0u8; FOOTER];
        let mut size = 0u64;
        for pad in 0..8u64 {
            if end < FOOTER as u64 + pad {
                break;
            }
            file.seek(SeekFrom::Start(end - pad - FOOTER as u64)).ok()?;
            if file.read_exact(&mut footer).is_ok() && &footer[FOOTER - 8..] == MAGIC {
                size = end - pad;
                break;
            }
        }
        let number = |at: usize| u64::from_le_bytes(footer[at..at + 8].try_into().expect("eight bytes"));
        let offset = number(0);
        if size == 0 || offset >= size {
            return None;
        }
        let total_raw = number(8);
        let count = u32::from_le_bytes(footer[16..20].try_into().expect("four bytes"));
        let version = &footer[20..52];
        let version = String::from_utf8_lossy(&version[..version.iter().position(|&b| b == 0).unwrap_or(32)]).into_owned();
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut entries = Vec::new();
        for _ in 0..count {
            let length = read_u32(&mut file)?;
            if length > 4096 {
                return None;
            }
            let mut path = vec![0u8; length as usize];
            file.read_exact(&mut path).ok()?;
            let raw = read_u64(&mut file)?;
            let packed = read_u64(&mut file)?;
            let path = String::from_utf8_lossy(&path).into_owned();
            // Nothing that would land outside the folder it is unpacked into.
            if unsafe_path(&path) {
                return None;
            }
            let at = file.stream_position().ok()?;
            file.seek(SeekFrom::Current(i64::try_from(packed).ok()?)).ok()?;
            entries.push(Entry { path, raw, packed, offset: at });
        }
        Some(Payload { offset, total_raw, version, entries })
    }
}

/// A relative path that could leave the folder it is under.
pub fn unsafe_path(path: &str) -> bool {
    path.contains("..") || path.contains(':') || path.starts_with('\\') || path.starts_with('/')
}

/// A file's packed bytes unpacked, or None where they are damaged.
pub struct Unpacker(DECOMPRESSOR_HANDLE);

impl Unpacker {
    pub fn new() -> Option<Unpacker> {
        let mut handle = DECOMPRESSOR_HANDLE::default();
        // SAFETY: a handle to fill.
        unsafe { CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut handle) }.ok()?;
        Some(Unpacker(handle))
    }

    pub fn unpack(&self, packed: &[u8], raw: u64) -> Option<Vec<u8>> {
        let mut out = vec![0u8; usize::try_from(raw).ok()?];
        if raw == 0 {
            return Some(out);
        }
        let mut got = 0usize;
        // SAFETY: both buffers with their lengths.
        unsafe { Decompress(self.0, Some(packed.as_ptr().cast()), packed.len(), Some(out.as_mut_ptr().cast()), out.len(), Some(&mut got)) }.ok()?;
        (got as u64 == raw).then_some(out)
    }
}

impl Drop for Unpacker {
    fn drop(&mut self) {
        // SAFETY: the handle made in new().
        let _ = unsafe { CloseDecompressor(self.0) };
    }
}

fn compress(compressor: COMPRESSOR_HANDLE, raw: &[u8]) -> Option<Vec<u8>> {
    if raw.is_empty() {
        return Some(Vec::new());
    }
    let mut needed = 0usize;
    // SAFETY: the first call only asks how much room is needed.
    let _ = unsafe { Compress(compressor, Some(raw.as_ptr().cast()), raw.len(), None, 0, &mut needed) };
    let mut packed = vec![0u8; needed];
    let mut written = 0usize;
    // SAFETY: both buffers with their lengths.
    unsafe { Compress(compressor, Some(raw.as_ptr().cast()), raw.len(), Some(packed.as_mut_ptr().cast()), packed.len(), &mut written) }.ok()?;
    packed.truncate(written);
    Some(packed)
}

/// Every file under `folder`, relative to it, with backslashes.
fn list_files(folder: &Path, relative: &str, out: &mut Vec<String>) {
    let here = if relative.is_empty() { folder.to_path_buf() } else { folder.join(relative) };
    let Ok(entries) = std::fs::read_dir(here) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if relative.is_empty() { name } else { format!("{relative}\\{name}") };
        if entry.path().is_dir() {
            list_files(folder, &rel, out);
        } else {
            out.push(rel);
        }
    }
}

/// `--pack <folder> <out.exe> <version>`: this Setup (cut back to itself when
/// it already carries files) with the folder's files packed onto it. The exit
/// code, and what happened said on the console.
pub fn pack(own_exe: &Path, folder: &Path, out: &Path, version: &str) -> i32 {
    let Ok(mut own) = std::fs::read(own_exe) else { return 2 };
    // Only the bare installer: an installer that already carries files is cut back to itself.
    match Payload::read(own_exe) {
        Some(carried) => own.truncate(carried.offset as usize),
        None => own.truncate(content_end(own_exe) as usize),
    }
    drop_signature(&mut own); // signed again, if at all, once packed
    let mut files = Vec::new();
    list_files(folder, "", &mut files);
    files.sort_by_cached_key(|f| f.encode_utf16().collect::<Vec<_>>());
    if files.is_empty() {
        eprintln!("Nothing to pack in {}", folder.display());
        return 3;
    }
    let Ok(file) = File::create(out) else { return 4 };
    let mut o = BufWriter::new(file);
    if o.write_all(&own).is_err() {
        return 8;
    }
    let mut compressor = COMPRESSOR_HANDLE::default();
    // SAFETY: a handle to fill.
    if unsafe { CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut compressor) }.is_err() {
        return 5;
    }
    let done = (|| -> Result<(u32, u64), i32> {
        let (mut count, mut total) = (0u32, 0u64);
        for rel in &files {
            let Ok(raw) = std::fs::read(folder.join(rel)) else {
                eprintln!("Cannot read {rel}");
                return Err(6);
            };
            let packed = compress(compressor, &raw).ok_or(7)?;
            let mut record = Vec::with_capacity(rel.len() + 20);
            record.extend_from_slice(&(rel.len() as u32).to_le_bytes());
            record.extend_from_slice(rel.as_bytes());
            record.extend_from_slice(&(raw.len() as u64).to_le_bytes());
            record.extend_from_slice(&(packed.len() as u64).to_le_bytes());
            o.write_all(&record).and_then(|()| o.write_all(&packed)).map_err(|_| 8)?;
            total += raw.len() as u64;
            count += 1;
        }
        Ok((count, total))
    })();
    // SAFETY: the handle made above.
    let _ = unsafe { CloseCompressor(compressor) };
    let (count, total) = match done {
        Ok(d) => d,
        Err(code) => return code,
    };
    let mut footer = [0u8; FOOTER];
    footer[0..8].copy_from_slice(&(own.len() as u64).to_le_bytes());
    footer[8..16].copy_from_slice(&total.to_le_bytes());
    footer[16..20].copy_from_slice(&count.to_le_bytes());
    let version = version.as_bytes();
    let n = version.len().min(31);
    footer[20..20 + n].copy_from_slice(&version[..n]);
    footer[52..].copy_from_slice(MAGIC);
    if o.write_all(&footer).and_then(|()| o.flush()).is_err() {
        return 8;
    }
    println!("Packed {count} files ({:.1} MB) into {}", total as f64 / 1_048_576.0, out.display());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("wavy-setup-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("a folder for the test");
        p
    }

    #[test]
    fn packed_and_unpacked_again() {
        let folder = place("folder");
        std::fs::create_dir_all(folder.join("effects")).unwrap();
        std::fs::write(folder.join("Wavy-Flo.exe"), vec![7u8; 100_000]).unwrap();
        std::fs::write(folder.join("effects\\a.wfx"), b"pack").unwrap();
        std::fs::write(folder.join("empty.txt"), b"").unwrap();
        let own = place("own").join("setup.exe");
        std::fs::write(&own, b"MZ a bare setup").unwrap();
        let out = place("out").join("out.exe");
        assert_eq!(pack(&own, &folder, &out, "9.8.7"), 0);
        let payload = Payload::read(&out).expect("carried");
        assert_eq!(payload.version, "9.8.7");
        assert_eq!(payload.offset, 15);
        assert_eq!(payload.total_raw, 100_004);
        let names: Vec<&str> = payload.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(names, ["Wavy-Flo.exe", "effects\\a.wfx", "empty.txt"]);
        let bytes = std::fs::read(&out).unwrap();
        let unpacker = Unpacker::new().expect("LZMS");
        for e in &payload.entries {
            let packed = &bytes[e.offset as usize..(e.offset + e.packed) as usize];
            assert_eq!(unpacker.unpack(packed, e.raw).expect("whole"), std::fs::read(folder.join(&e.path)).unwrap());
        }
        // Packing from a packed one carries only the new files.
        let again = place("again").join("again.exe");
        std::fs::remove_file(folder.join("empty.txt")).unwrap();
        assert_eq!(pack(&out, &folder, &again, "1.0"), 0);
        let second = Payload::read(&again).expect("carried");
        assert_eq!((second.offset, second.entries.len()), (15, 2));
        assert_eq!(pack(&own, &place("nothing"), &out, "1.0"), 3);
    }

    #[test]
    fn what_would_leave_the_folder_is_refused() {
        for bad in ["..\\up", "a\\..\\b", "C:\\x", "\\x", "/x"] {
            assert!(unsafe_path(bad), "{bad}");
        }
        assert!(!unsafe_path("effects\\Wavy-Key.wfx"));
    }
}
