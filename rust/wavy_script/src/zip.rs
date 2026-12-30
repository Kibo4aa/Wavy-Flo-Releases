//! Zip packages (a .wfext is one), as Qt's QZipReader and QZipWriter read
//! and write them: stored or deflated entries, no Zip64.

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec;

fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    for (n, entry) in table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *entry = c;
    }
    table
}

pub fn crc32(data: &[u8]) -> u32 {
    let table = crc_table();
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = table[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// An entry of a package.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Its name, with forward slashes.
    pub name: String,
    pub is_dir: bool,
    method: u16,
    offset: usize,
    compressed: usize,
    size: usize,
}

/// A package read whole.
pub struct Reader {
    bytes: Vec<u8>,
    pub entries: Vec<Entry>,
}

impl Reader {
    pub fn open(path: &str) -> Option<Reader> {
        Reader::from_bytes(std::fs::read(path).ok()?)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Option<Reader> {
        // The end of its central directory, looked for from the end.
        let low = bytes.len().saturating_sub(22 + 65535);
        let end = (low..=bytes.len().checked_sub(22)?).rev().find(|&i| u32_at(&bytes, i) == Some(0x0605_4b50))?;
        let count = usize::from(u16_at(&bytes, end + 10)?);
        let mut at = u32_at(&bytes, end + 16)? as usize;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            if u32_at(&bytes, at)? != 0x0201_4b50 {
                return None;
            }
            let method = u16_at(&bytes, at + 10)?;
            let compressed = u32_at(&bytes, at + 20)? as usize;
            let size = u32_at(&bytes, at + 24)? as usize;
            let name_length = usize::from(u16_at(&bytes, at + 28)?);
            let extra = usize::from(u16_at(&bytes, at + 30)?);
            let comment = usize::from(u16_at(&bytes, at + 32)?);
            let local = u32_at(&bytes, at + 42)? as usize;
            let name = String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_length)?).replace('\\', "/");
            at += 46 + name_length + extra + comment;
            if u32_at(&bytes, local)? != 0x0403_4b50 {
                return None;
            }
            let data = local + 30 + usize::from(u16_at(&bytes, local + 26)?) + usize::from(u16_at(&bytes, local + 28)?);
            entries.push(Entry { is_dir: name.ends_with('/'), name, method, offset: data, compressed, size });
        }
        Some(Reader { bytes, entries })
    }

    /// An entry's bytes, unpacked.
    pub fn data(&self, e: &Entry) -> Option<Vec<u8>> {
        let raw = self.bytes.get(e.offset..e.offset + e.compressed)?;
        match e.method {
            0 => Some(raw.to_vec()),
            8 => decompress_to_vec(raw).ok().filter(|d| d.len() == e.size),
            _ => None,
        }
    }

    pub fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.entries.iter().find(|e| !e.is_dir && e.name == name).and_then(|e| self.data(e))
    }
}

/// A package being written.
#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

impl Writer {
    /// A file added, deflated where that makes it smaller.
    pub fn add(&mut self, name: &str, data: &[u8]) {
        let crc = crc32(data);
        let packed = compress_to_vec(data, 6);
        let (method, body): (u16, &[u8]) = if packed.len() < data.len() { (8, &packed) } else { (0, data) };
        let offset = self.out.len() as u32;
        let name = name.as_bytes();
        // 1980-01-01 00:00, as a time nobody reads.
        let (time, date) = (0u16, 0x21u16);
        let mut local = Vec::with_capacity(30 + name.len());
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0x0800u16.to_le_bytes());
        local.extend_from_slice(&method.to_le_bytes());
        local.extend_from_slice(&time.to_le_bytes());
        local.extend_from_slice(&date.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&(body.len() as u32).to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name);
        self.out.extend_from_slice(&local);
        self.out.extend_from_slice(body);
        let c = &mut self.central;
        c.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&0x0800u16.to_le_bytes());
        c.extend_from_slice(&method.to_le_bytes());
        c.extend_from_slice(&time.to_le_bytes());
        c.extend_from_slice(&date.to_le_bytes());
        c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&(body.len() as u32).to_le_bytes());
        c.extend_from_slice(&(data.len() as u32).to_le_bytes());
        c.extend_from_slice(&(name.len() as u16).to_le_bytes());
        c.extend_from_slice(&[0; 12]);
        c.extend_from_slice(&offset.to_le_bytes());
        c.extend_from_slice(name);
        self.count += 1;
    }

    /// The package's bytes, its central directory at the end.
    pub fn finish(mut self) -> Vec<u8> {
        let start = self.out.len() as u32;
        let size = self.central.len() as u32;
        self.out.extend_from_slice(&self.central);
        self.out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.out.extend_from_slice(&[0; 4]);
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&self.count.to_le_bytes());
        self.out.extend_from_slice(&size.to_le_bytes());
        self.out.extend_from_slice(&start.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_and_read_back() {
        let mut w = Writer::default();
        w.add("a/one.txt", b"hello hello hello hello hello");
        w.add("a/two.bin", &[1, 2, 3]);
        let r = Reader::from_bytes(w.finish()).expect("a package");
        assert_eq!(r.entries.len(), 2);
        assert_eq!(r.file("a/one.txt").as_deref(), Some(&b"hello hello hello hello hello"[..]));
        assert_eq!(r.file("a/two.bin").as_deref(), Some(&[1u8, 2, 3][..]));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
