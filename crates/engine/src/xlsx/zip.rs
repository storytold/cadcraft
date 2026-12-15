//! Minimal, pure-Rust, bounded ZIP reader and writer for OOXML (`.xlsx`/`.xlsm`) archives.
//!
//! Enforces strict caps on entry count, per-entry uncompressed size, and cumulative decompressed
//! bytes so crafted zip bombs cannot exhaust memory.

use std::io::Write;

/// Most ZIP entries accepted in a workbook archive.
const MAX_ZIP_ENTRIES: usize = 512;
/// Largest single decompressed entry accepted (16 MiB).
const MAX_ENTRY_UNCOMPRESSED: usize = 16 << 20;
/// Largest cumulative decompressed payload across a workbook read (32 MiB).
pub(super) const MAX_TOTAL_UNCOMPRESSED: usize = 32 << 20;

const SIG_LOCAL: u32 = 0x0403_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_EOCD: u32 = 0x0605_4b50;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

/// Standard IEEE 802.3 CRC-32 lookup table.
const CRC32_TABLE: [u32; 256] = make_crc32_table();

const fn make_crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

/// Compute standard IEEE CRC-32 of `data`.
pub(super) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        let idx = ((crc ^ u32::from(b)) & 0xff) as usize;
        crc = (crc >> 8) ^ CRC32_TABLE[idx];
    }
    !crc
}

fn read_u16(b: &[u8], off: usize) -> Option<u16> {
    let slice = b.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(b: &[u8], off: usize) -> Option<u32> {
    let slice = b.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Validate a ZIP entry path against traversal and NUL bytes.
fn valid_entry_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 1024 || name.starts_with('/') || name.starts_with('\\') || name.contains('\0') {
        return false;
    }
    !name.split(['/', '\\']).any(|seg| seg == "..")
}

/// Parsed Central Directory entry metadata.
#[derive(Clone, Debug)]
pub(super) struct ZipEntryInfo {
    pub name: String,
    pub method: u16,
    pub crc32: u32,
    pub compressed_size: u32,
    pub uncompressed_size: u32,
    pub local_offset: u32,
}

/// Read-only view over an in-memory ZIP archive.
pub(super) struct ZipArchive<'a> {
    bytes: &'a [u8],
    entries: Vec<ZipEntryInfo>,
}

impl<'a> ZipArchive<'a> {
    /// Parse Central Directory entries from `bytes` with strict bounds checks.
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let eocd = find_eocd(bytes).ok_or_else(|| "invalid .xlsx archive: missing ZIP end-of-central-directory".to_string())?;
        let disk = read_u16(bytes, eocd + 4).unwrap_or(0);
        let cd_disk = read_u16(bytes, eocd + 6).unwrap_or(0);
        if disk != 0 || cd_disk != 0 {
            return Err("invalid .xlsx archive: multi-disk ZIP archives are not supported".into());
        }
        let count = usize::from(read_u16(bytes, eocd + 10).ok_or_else(|| "invalid .xlsx archive: truncated EOCD".to_string())?);
        let cd_size = read_u32(bytes, eocd + 12).ok_or_else(|| "invalid .xlsx archive: truncated EOCD".to_string())? as usize;
        let cd_off = read_u32(bytes, eocd + 16).ok_or_else(|| "invalid .xlsx archive: truncated EOCD".to_string())? as usize;
        if count == 0xffff || cd_size == 0xffff_ffff || cd_off == 0xffff_ffff {
            return Err("invalid .xlsx archive: ZIP64 archives are not supported".into());
        }
        if count > MAX_ZIP_ENTRIES {
            return Err(format!("invalid .xlsx archive: too many entries ({count} > {MAX_ZIP_ENTRIES})"));
        }
        let cd_end = cd_off.checked_add(cd_size).ok_or_else(|| "invalid .xlsx archive: central directory overflow".to_string())?;
        if cd_end > eocd || cd_end > bytes.len() {
            return Err("invalid .xlsx archive: central directory out of bounds".into());
        }
        let entries = parse_central_directory(bytes, cd_off, cd_end, count)?;
        Ok(ZipArchive { bytes, entries })
    }

    pub(super) fn entries(&self) -> &[ZipEntryInfo] {
        &self.entries
    }

    fn find_entry(&self, name: &str) -> Option<&ZipEntryInfo> {
        let norm = name.trim_start_matches('/');
        self.entries.iter().find(|e| e.name == norm).or_else(|| self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(norm)))
    }

    pub(super) fn contains(&self, name: &str) -> bool {
        self.find_entry(name).is_some()
    }

    /// Return the raw compressed byte slice for `entry`, validating its local file header.
    pub(super) fn raw_slice(&self, entry: &ZipEntryInfo) -> Result<&'a [u8], String> {
        let off = entry.local_offset as usize;
        if read_u32(self.bytes, off) != Some(SIG_LOCAL) {
            return Err(format!("invalid .xlsx archive: bad local header for {}", entry.name));
        }
        let name_len = usize::from(read_u16(self.bytes, off + 26).ok_or_else(|| "truncated ZIP local header".to_string())?);
        let extra_len = usize::from(read_u16(self.bytes, off + 28).ok_or_else(|| "truncated ZIP local header".to_string())?);
        let data_start = off
            .checked_add(30)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| "ZIP local header overflow".to_string())?;
        let data_end = data_start.checked_add(entry.compressed_size as usize).ok_or_else(|| "ZIP entry data overflow".to_string())?;
        self.bytes.get(data_start..data_end).ok_or_else(|| format!("invalid .xlsx archive: truncated data for {}", entry.name))
    }

    /// Decompress and verify `name`, enforcing per-entry and cumulative byte caps.
    pub(super) fn read_entry(&self, name: &str, total_budget: &mut usize) -> Result<Vec<u8>, String> {
        let entry = self.find_entry(name).ok_or_else(|| format!("missing .xlsx entry: {name}"))?;
        let uncomp_len = entry.uncompressed_size as usize;
        if uncomp_len > MAX_ENTRY_UNCOMPRESSED {
            return Err(format!("entry {} exceeds size limit ({uncomp_len} > {MAX_ENTRY_UNCOMPRESSED})", entry.name));
        }
        let remaining = MAX_TOTAL_UNCOMPRESSED.saturating_sub(*total_budget);
        if uncomp_len > remaining {
            return Err(format!("workbook exceeds total decompressed size limit ({MAX_TOTAL_UNCOMPRESSED} bytes)"));
        }
        let raw = self.raw_slice(entry)?;
        let out = match entry.method {
            METHOD_STORED => raw.to_vec(),
            METHOD_DEFLATE => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, remaining.min(MAX_ENTRY_UNCOMPRESSED))
                .map_err(|e| format!("failed to inflate {}: {e:?}", entry.name))?,
            m => return Err(format!("unsupported ZIP compression method {m} for {}", entry.name)),
        };
        if out.len() != uncomp_len {
            return Err(format!("size mismatch in {}: expected {uncomp_len}, got {}", entry.name, out.len()));
        }
        if crc32(&out) != entry.crc32 {
            return Err(format!("CRC-32 mismatch in {}", entry.name));
        }
        *total_budget = total_budget.saturating_add(out.len());
        Ok(out)
    }

    /// Read a UTF-8 XML entry.
    pub(super) fn read_entry_str(&self, name: &str, total_budget: &mut usize) -> Result<String, String> {
        let bytes = self.read_entry(name, total_budget)?;
        String::from_utf8(bytes).map_err(|_| format!("non-UTF-8 XML entry in .xlsx: {name}"))
    }
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let min_pos = bytes.len().saturating_sub(22 + 0xffff);
    let mut pos = bytes.len() - 22;
    loop {
        if read_u32(bytes, pos) == Some(SIG_EOCD) {
            let comment_len = usize::from(read_u16(bytes, pos + 20)?);
            if pos + 22 + comment_len == bytes.len() {
                return Some(pos);
            }
        }
        if pos == min_pos {
            return None;
        }
        pos -= 1;
    }
}

fn parse_central_directory(bytes: &[u8], cd_off: usize, cd_end: usize, count: usize) -> Result<Vec<ZipEntryInfo>, String> {
    let mut entries = Vec::with_capacity(count);
    let mut pos = cd_off;
    let mut total_declared = 0usize;
    for _ in 0..count {
        if pos + 46 > cd_end || read_u32(bytes, pos) != Some(SIG_CENTRAL) {
            return Err("invalid .xlsx archive: malformed central directory entry".into());
        }
        let method = read_u16(bytes, pos + 10).ok_or_else(|| "truncated central directory".to_string())?;
        let crc = read_u32(bytes, pos + 16).ok_or_else(|| "truncated central directory".to_string())?;
        let comp = read_u32(bytes, pos + 20).ok_or_else(|| "truncated central directory".to_string())?;
        let uncomp = read_u32(bytes, pos + 24).ok_or_else(|| "truncated central directory".to_string())?;
        let name_len = usize::from(read_u16(bytes, pos + 28).ok_or_else(|| "truncated central directory".to_string())?);
        let extra_len = usize::from(read_u16(bytes, pos + 30).ok_or_else(|| "truncated central directory".to_string())?);
        let comment_len = usize::from(read_u16(bytes, pos + 32).ok_or_else(|| "truncated central directory".to_string())?);
        let local_offset = read_u32(bytes, pos + 42).ok_or_else(|| "truncated central directory".to_string())?;
        if comp == 0xffff_ffff || uncomp == 0xffff_ffff || local_offset == 0xffff_ffff {
            return Err("invalid .xlsx archive: ZIP64 entries are not supported".into());
        }
        let name_end = pos + 46 + name_len;
        let next =
            name_end.checked_add(extra_len).and_then(|v| v.checked_add(comment_len)).ok_or_else(|| "central directory overflow".to_string())?;
        if next > cd_end {
            return Err("invalid .xlsx archive: central directory entry exceeds bounds".into());
        }
        let name_bytes = bytes.get(pos + 46..name_end).ok_or_else(|| "truncated entry name".to_string())?;
        let name = std::str::from_utf8(name_bytes).map_err(|_| "invalid UTF-8 ZIP entry name".to_string())?.to_string();
        if !valid_entry_name(&name) {
            return Err(format!("invalid .xlsx entry path: {name}"));
        }
        if (uncomp as usize) > MAX_ENTRY_UNCOMPRESSED {
            return Err(format!("entry {name} exceeds size limit"));
        }
        total_declared = total_declared.saturating_add(uncomp as usize);
        if total_declared > MAX_TOTAL_UNCOMPRESSED {
            return Err("workbook declared uncompressed size exceeds limit".into());
        }
        entries.push(ZipEntryInfo { name, method, crc32: crc, compressed_size: comp, uncompressed_size: uncomp, local_offset });
        pos = next;
    }
    Ok(entries)
}

/// Minimal in-memory ZIP writer.
#[derive(Default)]
pub(super) struct ZipWriter {
    buf: Vec<u8>,
    records: Vec<ZipEntryInfo>,
    total_uncompressed: usize,
}

impl ZipWriter {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Add an entry, deflating it when compression reduces size.
    pub(super) fn add_entry(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        self.add_entry_inner(name, data, true)
    }

    #[cfg(test)]
    pub(super) fn add_entry_unchecked(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        self.add_entry_inner(name, data, false)
    }

    fn add_entry_inner(&mut self, name: &str, data: &[u8], check_limits: bool) -> Result<(), String> {
        if check_limits {
            if data.len() > MAX_ENTRY_UNCOMPRESSED {
                return Err(format!("ZIP entry {name} exceeds {MAX_ENTRY_UNCOMPRESSED} bytes"));
            }
            if self.total_uncompressed.saturating_add(data.len()) > MAX_TOTAL_UNCOMPRESSED {
                return Err(format!("ZIP total uncompressed size exceeds {MAX_TOTAL_UNCOMPRESSED} bytes"));
            }
        }
        let crc = crc32(data);
        let uncomp = u32::try_from(data.len()).map_err(|_| "entry too large for ZIP".to_string())?;
        let deflated = miniz_oxide::deflate::compress_to_vec(data, 6);
        if deflated.len() < data.len() {
            self.add_raw_inner(name, &deflated, METHOD_DEFLATE, crc, uncomp, check_limits)
        } else {
            self.add_raw_inner(name, data, METHOD_STORED, crc, uncomp, check_limits)
        }
    }

    /// Add an already-compressed (or stored) entry verbatim.
    pub(super) fn add_raw(&mut self, name: &str, compressed: &[u8], method: u16, crc: u32, uncompressed_size: u32) -> Result<(), String> {
        self.add_raw_inner(name, compressed, method, crc, uncompressed_size, true)
    }

    fn add_raw_inner(
        &mut self,
        name: &str,
        compressed: &[u8],
        method: u16,
        crc: u32,
        uncompressed_size: u32,
        check_limits: bool,
    ) -> Result<(), String> {
        if !valid_entry_name(name) {
            return Err(format!("invalid ZIP entry name: {name}"));
        }
        if check_limits {
            if uncompressed_size as usize > MAX_ENTRY_UNCOMPRESSED {
                return Err(format!("ZIP entry {name} exceeds {MAX_ENTRY_UNCOMPRESSED} bytes"));
            }
            if self.total_uncompressed.saturating_add(uncompressed_size as usize) > MAX_TOTAL_UNCOMPRESSED {
                return Err(format!("ZIP total uncompressed size exceeds {MAX_TOTAL_UNCOMPRESSED} bytes"));
            }
        }
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).map_err(|_| "ZIP entry name too long".to_string())?;
        let comp_len = u32::try_from(compressed.len()).map_err(|_| "ZIP entry too large".to_string())?;
        let local_offset = u32::try_from(self.buf.len()).map_err(|_| "ZIP archive too large".to_string())?;
        self.total_uncompressed = self.total_uncompressed.saturating_add(uncompressed_size as usize);

        let _ = self.buf.write_all(&SIG_LOCAL.to_le_bytes());
        let _ = self.buf.write_all(&20u16.to_le_bytes());
        let _ = self.buf.write_all(&0x0800u16.to_le_bytes());
        let _ = self.buf.write_all(&method.to_le_bytes());
        let _ = self.buf.write_all(&0u16.to_le_bytes());
        let _ = self.buf.write_all(&0x0021u16.to_le_bytes());
        let _ = self.buf.write_all(&crc.to_le_bytes());
        let _ = self.buf.write_all(&comp_len.to_le_bytes());
        let _ = self.buf.write_all(&uncompressed_size.to_le_bytes());
        let _ = self.buf.write_all(&name_len.to_le_bytes());
        let _ = self.buf.write_all(&0u16.to_le_bytes());
        let _ = self.buf.write_all(name_bytes);
        let _ = self.buf.write_all(compressed);

        self.records.push(ZipEntryInfo { name: name.to_string(), method, crc32: crc, compressed_size: comp_len, uncompressed_size, local_offset });
        Ok(())
    }

    /// Finalize the ZIP central directory and end-of-central-directory record.
    pub(super) fn finish(mut self) -> Result<Vec<u8>, String> {
        let cd_offset = u32::try_from(self.buf.len()).map_err(|_| "ZIP archive too large".to_string())?;
        let count = u16::try_from(self.records.len()).map_err(|_| "too many ZIP entries".to_string())?;
        for rec in &self.records {
            let name_bytes = rec.name.as_bytes();
            let name_len = u16::try_from(name_bytes.len()).map_err(|_| "ZIP entry name too long".to_string())?;
            let _ = self.buf.write_all(&SIG_CENTRAL.to_le_bytes());
            let _ = self.buf.write_all(&20u16.to_le_bytes());
            let _ = self.buf.write_all(&20u16.to_le_bytes());
            let _ = self.buf.write_all(&0x0800u16.to_le_bytes());
            let _ = self.buf.write_all(&rec.method.to_le_bytes());
            let _ = self.buf.write_all(&0u16.to_le_bytes());
            let _ = self.buf.write_all(&0x0021u16.to_le_bytes());
            let _ = self.buf.write_all(&rec.crc32.to_le_bytes());
            let _ = self.buf.write_all(&rec.compressed_size.to_le_bytes());
            let _ = self.buf.write_all(&rec.uncompressed_size.to_le_bytes());
            let _ = self.buf.write_all(&name_len.to_le_bytes());
            let _ = self.buf.write_all(&0u16.to_le_bytes());
            let _ = self.buf.write_all(&0u16.to_le_bytes());
            let _ = self.buf.write_all(&0u16.to_le_bytes());
            let _ = self.buf.write_all(&0u16.to_le_bytes());
            let _ = self.buf.write_all(&0u32.to_le_bytes());
            let _ = self.buf.write_all(&rec.local_offset.to_le_bytes());
            let _ = self.buf.write_all(name_bytes);
        }
        let cd_size = u32::try_from(self.buf.len().saturating_sub(cd_offset as usize)).map_err(|_| "ZIP central directory too large".to_string())?;
        let _ = self.buf.write_all(&SIG_EOCD.to_le_bytes());
        let _ = self.buf.write_all(&0u16.to_le_bytes());
        let _ = self.buf.write_all(&0u16.to_le_bytes());
        let _ = self.buf.write_all(&count.to_le_bytes());
        let _ = self.buf.write_all(&count.to_le_bytes());
        let _ = self.buf.write_all(&cd_size.to_le_bytes());
        let _ = self.buf.write_all(&cd_offset.to_le_bytes());
        let _ = self.buf.write_all(&0u16.to_le_bytes());
        Ok(self.buf)
    }
}
