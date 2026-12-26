//! A tiny ZIP writer for the DOCX and ePub exports: stored (uncompressed)
//! entries with CRC-32, the same container Word, Pages and every e-book
//! reader open. Notes are small, so compression buys nothing here and the
//! writer stays dependency-free.

/// CRC-32 (polynomial 0xEDB88320, reflected), bitwise.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

struct CentralEntry {
    name: String,
    crc: u32,
    size: u32,
    offset: u32,
}

pub struct ZipWriter {
    buf: Vec<u8>,
    entries: Vec<CentralEntry>,
}

impl Default for ZipWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ZipWriter {
    pub fn new() -> Self {
        Self {
            buf: Vec::new(),
            entries: Vec::new(),
        }
    }

    /// Add one file, stored uncompressed. The first entry added is the first
    /// entry in the archive — callers put `mimetype` first for ePub.
    pub fn add(&mut self, name: &str, data: &[u8]) {
        let offset = self.buf.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;

        // Local file header.
        self.buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        self.put_u16(20); // version needed
        self.put_u16(0x0800); // flags: UTF-8 names
        self.put_u16(0); // method: stored
        self.put_u16(0); // time
        self.put_u16(0x21); // date: 1980-01-01 (readers don't care)
        self.buf.extend_from_slice(&crc.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes());
        self.put_u16(name.len() as u16);
        self.put_u16(0); // extra len
        self.buf.extend_from_slice(name.as_bytes());
        self.buf.extend_from_slice(data);

        self.entries.push(CentralEntry {
            name: name.to_string(),
            crc,
            size,
            offset,
        });
    }

    /// Finish the archive and return its bytes.
    pub fn finish(mut self) -> Vec<u8> {
        let cd_start = self.buf.len() as u32;
        let entries = std::mem::take(&mut self.entries);
        for entry in &entries {
            self.buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            self.put_u16(20); // version made by
            self.put_u16(20); // version needed
            self.put_u16(0x0800);
            self.put_u16(0);
            self.put_u16(0); // time
            self.put_u16(0x21); // date
            self.buf.extend_from_slice(&entry.crc.to_le_bytes());
            self.buf.extend_from_slice(&entry.size.to_le_bytes());
            self.buf.extend_from_slice(&entry.size.to_le_bytes());
            self.put_u16(entry.name.len() as u16);
            self.put_u16(0); // extra
            self.put_u16(0); // comment
            self.put_u16(0); // disk start
            self.put_u16(0); // internal attrs
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            self.buf.extend_from_slice(&entry.offset.to_le_bytes());
            self.buf.extend_from_slice(entry.name.as_bytes());
        }
        let cd_size = self.buf.len() as u32 - cd_start;
        let count = entries.len() as u16;

        // End of central directory.
        self.buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.put_u16(0); // this disk
        self.put_u16(0); // cd start disk
        self.put_u16(count);
        self.put_u16(count);
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_start.to_le_bytes());
        self.put_u16(0); // comment len
        self.buf
    }

    fn put_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stored ZIP's local header, checked field by field against the spec.
    #[test]
    fn zip_writes_stored_local_headers() {
        let mut zip = ZipWriter::new();
        zip.add("mimetype", b"application/epub+zip");
        zip.add("a/b.txt", b"hello");
        let out = zip.finish();

        assert_eq!(&out[0..4], &0x0403_4b50u32.to_le_bytes());
        // name length then the name itself, then the data.
        let name_len = u16::from_le_bytes([out[26], out[27]]) as usize;
        assert_eq!(name_len, 8);
        assert_eq!(&out[30..38], b"mimetype");
        assert_eq!(&out[38..58], b"application/epub+zip");

        // Second entry follows with its own signature.
        let second = 30 + name_len + 20; // header + name + payload
        assert_eq!(&out[second..second + 4], &0x0403_4b50u32.to_le_bytes());
        // Ends with the 22-byte end-of-central-directory record: signature
        // at len-22, then counts, sizes, offset and a zero comment length.
        let n = out.len();
        assert_eq!(&out[n - 22..n - 18], &0x0605_4b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([out[n - 2], out[n - 1]]), 0);
        let entry_count = u16::from_le_bytes([out[n - 12], out[n - 11]]);
        assert_eq!(entry_count, 2);
    }

    /// CRC-32 of the classic check string "123456789".
    #[test]
    fn crc32_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
