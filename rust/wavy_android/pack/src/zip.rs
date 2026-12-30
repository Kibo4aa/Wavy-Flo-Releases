//! The zip an APK is, and its signature.
//!
//! The signature ("v2", which Android 7 and later go by) is of the whole file as it lies,
//! and stands between the files and the zip's list of them, where no other program looks.
//! It is made with a key of whoever builds the program: the system takes a new version
//! over an old one only from the same key. `openssl` makes it and signs with it.

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut sum = wavy_core::sha256::Sha256::new();
    sum.update(data);
    sum.finish()
}

pub enum How {
    /// Made smaller.
    Packed,
    /// As it is, beginning at a multiple of this many bytes.
    Plain(usize),
}

/// The files so far, as they will lie, and the list of them.
#[derive(Default)]
pub struct Zip {
    files: Vec<u8>,
    list: Vec<u8>,
    count: u16,
}

fn p16(out: &mut Vec<u8>, n: u16) {
    out.extend_from_slice(&n.to_le_bytes());
}

fn p32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_le_bytes());
}

impl Zip {
    pub fn add(&mut self, name: &str, data: &[u8], how: How) {
        const HEADER: usize = 30;
        let packed;
        let (method, body, border) = match how {
            How::Packed => {
                packed = miniz_oxide::deflate::compress_to_vec(data, 9);
                (8, packed.as_slice(), 1)
            }
            How::Plain(border) => (0, data, border),
        };
        // What is left before the border is filled by a field that says so (0xd935, as
        // Google's own signer has it): number, length, border, nothing.
        let begins = self.files.len();
        let mut extra = Vec::new();
        if border > 1 {
            const FIELD: usize = 6;
            let nothing = (border - (begins + HEADER + name.len() + FIELD) % border) % border;
            p16(&mut extra, 0xd935);
            p16(&mut extra, (2 + nothing) as u16);
            p16(&mut extra, border as u16);
            extra.resize(FIELD + nothing, 0);
        }
        let mut about = Vec::new();
        p16(&mut about, 20);
        p16(&mut about, 0);
        p16(&mut about, method);
        // (No time of its own, so that the same makes the same: the first of 1981.)
        p16(&mut about, 0);
        p16(&mut about, 0x0221);
        p32(&mut about, crc32fast::hash(data));
        p32(&mut about, body.len() as u32);
        p32(&mut about, data.len() as u32);
        p16(&mut about, name.len() as u16);
        p32(&mut self.files, 0x0403_4b50);
        self.files.extend_from_slice(&about);
        p16(&mut self.files, extra.len() as u16);
        self.files.extend_from_slice(name.as_bytes());
        self.files.extend_from_slice(&extra);
        debug_assert_eq!(self.files.len() % border, 0);
        self.files.extend_from_slice(body);

        p32(&mut self.list, 0x0201_4b50);
        p16(&mut self.list, 20);
        self.list.extend_from_slice(&about);
        for n in [0, 0, 0, 0] {
            p16(&mut self.list, n);
        }
        p32(&mut self.list, 0);
        p32(&mut self.list, begins as u32);
        self.list.extend_from_slice(name.as_bytes());
        self.count += 1;
    }

    /// The end of the zip, when its list begins at `at`.
    fn end(&self, at: usize) -> Vec<u8> {
        let mut out = Vec::new();
        p32(&mut out, 0x0605_4b50);
        for n in [0, 0, self.count, self.count] {
            p16(&mut out, n);
        }
        p32(&mut out, self.list.len() as u32);
        p32(&mut out, at as u32);
        p16(&mut out, 0);
        out
    }

    /// The whole file, signed.
    pub fn signed(mut self, key: &Key) -> Result<Vec<u8>, String> {
        // (The signature lies on a border of a page of its own.)
        self.files.resize(self.files.len().next_multiple_of(4096), 0);
        let from = self.files.len();
        // Every million bytes has a sum, and these have one. The end says where the list
        // would be if there were no signature: the signature is not in what it signs.
        let end = self.end(from);
        let mut sums = Vec::new();
        for part in [&self.files, &self.list, &end] {
            for some in part.chunks(1 << 20) {
                let mut sum = wavy_core::sha256::Sha256::new();
                sum.update(&[0xa5]);
                sum.update(&(some.len() as u32).to_le_bytes());
                sum.update(some);
                sums.push(sum.finish());
            }
        }
        let mut all = vec![0x5a];
        p32(&mut all, sums.len() as u32);
        sums.iter().for_each(|s| all.extend_from_slice(s));
        /// RSA (PKCS #1 v1.5) over SHA-256.
        const HOW: u32 = 0x0103;
        let marked = |what: &[u8]| {
            let mut out = Vec::new();
            p32(&mut out, HOW);
            out.extend(long(what));
            long(&long(&out))
        };
        let mut said = marked(&sha256(&all));
        said.extend(long(&long(&key.certificate)));
        said.extend(long(&[]));
        let signature = key.sign(&said)?;
        let mut signer = long(&said);
        signer.extend(marked(&signature));
        signer.extend(long(&key.public));
        let signers = long(&long(&signer));

        let mut block = Vec::new();
        let mut pair = |id: u32, what: &[u8]| {
            block.extend_from_slice(&(what.len() as u64 + 4).to_le_bytes());
            p32(&mut block, id);
            block.extend_from_slice(what);
        };
        pair(0x7109_871a, &signers);
        // Filled up to a page, as Google's signer does.
        let filled = 12 + signers.len() + 12 + 32;
        pair(0x4272_6577, &vec![0; filled.next_multiple_of(4096) - filled]);
        let size = (block.len() as u64 + 24).to_le_bytes();
        let mut out = self.files.clone();
        out.extend_from_slice(&size);
        out.extend_from_slice(&block);
        out.extend_from_slice(&size);
        out.extend_from_slice(b"APK Sig Block 42");
        let at = out.len();
        out.extend_from_slice(&self.list);
        out.extend(self.end(at));
        Ok(out)
    }
}

/// With its length before it.
fn long(what: &[u8]) -> Vec<u8> {
    let mut out = (what.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(what);
    out
}

/// Who signs: a key, and what says whose it is.
pub struct Key {
    secret: PathBuf,
    certificate: Vec<u8>,
    public: Vec<u8>,
}

fn openssl(words: &[&std::ffi::OsStr]) -> Result<(), String> {
    // (On Windows it comes with Git.)
    let with_git = Path::new(r"C:\Program Files\Git\usr\bin\openssl.exe");
    let program = if cfg!(windows) && with_git.exists() { with_git.as_os_str() } else { "openssl".as_ref() };
    let out = Command::new(program).args(words).output().map_err(|e| format!("openssl: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("openssl {}: {}", words[0].to_string_lossy(), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

macro_rules! words {
    ($($word:expr),* $(,)?) => { &[$(AsRef::<std::ffi::OsStr>::as_ref($word)),*] };
}

impl Key {
    /// The one in a folder; where there is none one is made, for programs that are tried
    /// out: it says nothing of who made them.
    pub fn in_folder(folder: &Path) -> Result<Key, String> {
        let [secret, certificate, public] = ["key.pem", "certificate.der", "public.der"].map(|n| folder.join(n));
        if !secret.exists() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            openssl(words!["genrsa", "-out", &secret, "2048"])?;
        }
        if !certificate.exists() {
            openssl(words!["req", "-x509", "-new", "-sha256", "-key", &secret, "-days", "10950", "-subj", "/CN=Wavy-Flo, to be tried out", "-outform", "DER", "-out", &certificate])?;
        }
        if !public.exists() {
            openssl(words!["rsa", "-in", &secret, "-pubout", "-outform", "DER", "-out", &public])?;
        }
        let read = |file: &Path| std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()));
        Ok(Key { certificate: read(&certificate)?, public: read(&public)?, secret })
    }

    fn sign(&self, what: &[u8]) -> Result<Vec<u8>, String> {
        let folder = std::env::temp_dir().join(format!("wavy-pack-{}", std::process::id()));
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let (from, to) = (folder.join("said"), folder.join("signature"));
        let signed = std::fs::write(&from, what)
            .map_err(|e| e.to_string())
            .and_then(|()| openssl(words!["dgst", "-sha256", "-sign", &self.secret, "-out", &to, &from]))
            .and_then(|()| std::fs::read(&to).map_err(|e| e.to_string()));
        let _ = std::fs::remove_dir_all(&folder);
        signed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_mapped_begins_on_its_border() {
        let mut zip = Zip::default();
        zip.add("a", b"some text, some text, some text", How::Packed);
        for (name, border) in [("resources.arsc", 4), ("lib/x.so", 16384), ("b", 4)] {
            let before = zip.files.len();
            zip.add(name, b"0123456789", How::Plain(border));
            let at = before + zip.files[before..].windows(10).position(|w| w == b"0123456789").unwrap();
            assert_eq!(at % border, 0, "{name}");
        }
        assert_eq!(zip.count, 4);
    }
}
