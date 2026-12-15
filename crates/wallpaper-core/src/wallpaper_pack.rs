//! Shareable wallpaper packs (`.rwpack.zip`) bundling media, preview, settings, and metadata.

use crate::scene_pkg::SceneUserSettings;
use crate::{PlaybackConfig, Wallpaper, WallpaperKind};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const WALLPAPER_PACK_SCHEMA_VERSION: u32 = 1;
pub const PACK_MANIFEST_FILENAME: &str = "rwpack.json";
const MAX_PACK_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TOTAL_PACK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// Metadata manifest stored inside a shareable `.rwpack.zip`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallpaperPackManifest {
    pub schema_version: u32,
    pub title: String,
    pub kind: WallpaperKind,
    pub entry_file: String,
    #[serde(default)]
    pub preview_file: Option<String>,
    #[serde(default)]
    pub config: PlaybackConfig,
    #[serde(default)]
    pub scene_settings: Option<SceneUserSettings>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub collection: Option<String>,
    #[serde(default)]
    pub sha256_entries: BTreeMap<String, String>,
}

struct Crc32 {
    state: u32,
}

impl Crc32 {
    fn new() -> Self {
        Self { state: 0xFFFF_FFFF }
    }

    fn update(&mut self, data: &[u8]) {
        let mut crc = self.state;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        self.state = crc;
    }

    fn finalize(self) -> u32 {
        !self.state
    }
}

/// Minimal pure-Rust streaming SHA-256 hasher (FIPS 180-4).
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bits: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_bits: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (slot, chunk) in w.iter_mut().take(16).zip(block.chunks_exact(4)) {
            *slot = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (&k_i, &w_i) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k_i)
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, data: &[u8]) {
        self.total_bits = self
            .total_bits
            .wrapping_add((data.len() as u64).wrapping_mul(8));
        let mut offset = 0;
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            offset += take;
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while offset + 64 <= data.len() {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[offset..offset + 64]);
            Self::compress(&mut self.state, &block);
            offset += 64;
        }
        if offset < data.len() {
            let rem = data.len() - offset;
            self.buf[..rem].copy_from_slice(&data[offset..]);
            self.buf_len = rem;
        }
    }

    fn finalize_hex(mut self) -> String {
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            Self::compress(&mut self.state, &block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&self.total_bits.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.state, &block);

        let mut hex = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{word:08x}");
        }
        hex
    }
}

pub(crate) struct StreamingZipWriter {
    out: File,
    central_dir: Vec<u8>,
    entry_count: u16,
    total_uncompressed: u64,
}

impl StreamingZipWriter {
    pub(crate) fn create(dest_zip: &Path) -> Result<Self, String> {
        if let Some(parent) = dest_zip.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create export folder: {e}"))?;
        }
        let out = File::create(dest_zip).map_err(|e| format!("Failed to create pack: {e}"))?;
        Ok(Self {
            out,
            central_dir: Vec::new(),
            entry_count: 0,
            total_uncompressed: 0,
        })
    }

    pub(crate) fn write_deflated_entry<R: Read>(
        &mut self,
        name: &str,
        mut reader: R,
    ) -> Result<String, String> {
        let name_bytes = name.as_bytes();
        let name_len =
            u16::try_from(name_bytes.len()).map_err(|_| format!("Entry name too long: {name}"))?;
        let local_offset_u64 = self.out.stream_position().map_err(|e| e.to_string())?;
        let local_offset = u32::try_from(local_offset_u64)
            .map_err(|_| "Pack exceeds 4 GiB ZIP limit".to_string())?;

        // Local file header (30 bytes + name); crc & sizes patched after streaming.
        self.out
            .write_all(&0x0403_4B50u32.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&20u16.to_le_bytes())
            .map_err(|e| e.to_string())?; // version needed
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?; // flags
        self.out
            .write_all(&8u16.to_le_bytes())
            .map_err(|e| e.to_string())?; // method: deflate
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?; // mod time
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?; // mod date
        self.out
            .write_all(&0u32.to_le_bytes())
            .map_err(|e| e.to_string())?; // crc placeholder
        self.out
            .write_all(&0u32.to_le_bytes())
            .map_err(|e| e.to_string())?; // comp size placeholder
        self.out
            .write_all(&0u32.to_le_bytes())
            .map_err(|e| e.to_string())?; // uncomp size placeholder
        self.out
            .write_all(&name_len.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?; // extra len
        self.out.write_all(name_bytes).map_err(|e| e.to_string())?;

        let data_start = self.out.stream_position().map_err(|e| e.to_string())?;
        let mut encoder = DeflateEncoder::new(&mut self.out, Compression::default());
        let mut crc = Crc32::new();
        let mut sha = Sha256::new();
        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        let mut entry_uncompressed: u64 = 0;

        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            entry_uncompressed = entry_uncompressed
                .checked_add(n as u64)
                .ok_or_else(|| "Pack entry size overflow".to_string())?;
            if entry_uncompressed > MAX_PACK_ENTRY_BYTES {
                return Err(format!(
                    "Pack entry '{name}' exceeds maximum allowed size of 512 MiB"
                ));
            }
            self.total_uncompressed = self
                .total_uncompressed
                .checked_add(n as u64)
                .ok_or_else(|| "Pack total size overflow".to_string())?;
            if self.total_uncompressed > MAX_TOTAL_PACK_BYTES {
                return Err("Pack total uncompressed size exceeds 2 GiB limit".to_string());
            }

            crc.update(&buf[..n]);
            sha.update(&buf[..n]);
            encoder.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }

        let out_ref = encoder.finish().map_err(|e| e.to_string())?;
        let data_end = out_ref.stream_position().map_err(|e| e.to_string())?;
        let comp_size = u32::try_from(data_end - data_start)
            .map_err(|_| "Compressed entry exceeds 4 GiB".to_string())?;
        let uncomp_size = u32::try_from(entry_uncompressed)
            .map_err(|_| "Uncompressed entry exceeds 4 GiB".to_string())?;
        let crc_val = crc.finalize();

        out_ref
            .seek(SeekFrom::Start(local_offset_u64 + 14))
            .map_err(|e| e.to_string())?;
        out_ref
            .write_all(&crc_val.to_le_bytes())
            .map_err(|e| e.to_string())?;
        out_ref
            .write_all(&comp_size.to_le_bytes())
            .map_err(|e| e.to_string())?;
        out_ref
            .write_all(&uncomp_size.to_le_bytes())
            .map_err(|e| e.to_string())?;
        out_ref
            .seek(SeekFrom::Start(data_end))
            .map_err(|e| e.to_string())?;

        // Central directory header (46 bytes + name)
        self.central_dir
            .extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        self.central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        self.central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        self.central_dir.extend_from_slice(&8u16.to_le_bytes()); // method: deflate
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod date
        self.central_dir.extend_from_slice(&crc_val.to_le_bytes());
        self.central_dir.extend_from_slice(&comp_size.to_le_bytes());
        self.central_dir
            .extend_from_slice(&uncomp_size.to_le_bytes());
        self.central_dir.extend_from_slice(&name_len.to_le_bytes());
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk start
        self.central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        self.central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        self.central_dir
            .extend_from_slice(&local_offset.to_le_bytes());
        self.central_dir.extend_from_slice(name_bytes);

        self.entry_count = self
            .entry_count
            .checked_add(1)
            .ok_or_else(|| "Too many entries in pack".to_string())?;

        Ok(sha.finalize_hex())
    }

    pub(crate) fn finish(mut self) -> Result<u64, String> {
        let cd_offset_u64 = self.out.stream_position().map_err(|e| e.to_string())?;
        let cd_offset =
            u32::try_from(cd_offset_u64).map_err(|_| "Pack exceeds 4 GiB ZIP limit".to_string())?;
        let cd_size = u32::try_from(self.central_dir.len())
            .map_err(|_| "Central directory exceeds 4 GiB".to_string())?;

        self.out
            .write_all(&self.central_dir)
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&0x0605_4B50u32.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&self.entry_count.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&self.entry_count.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&cd_size.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&cd_offset.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out
            .write_all(&0u16.to_le_bytes())
            .map_err(|e| e.to_string())?;
        self.out.flush().map_err(|e| e.to_string())?;

        let total_len = self.out.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(total_len)
    }
}

/// Exports `wallpaper` (media or scene folder), its thumbnail, settings, and metadata to a `.rwpack.zip`.
pub fn export_wallpaper_pack(
    wallpaper: &Wallpaper,
    scene_settings: Option<&SceneUserSettings>,
    dest_zip: &Path,
) -> Result<u64, String> {
    let source_path = Path::new(wallpaper.source());
    if !source_path.is_file() {
        return Err(format!("Source file missing: {}", source_path.display()));
    }

    let entry_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wallpaper.bin")
        .to_string();

    let mut file_entries: Vec<(String, PathBuf)> = Vec::new();
    if wallpaper.kind == WallpaperKind::Scene {
        if let Some(dir) = source_path.parent() {
            for item in fs::read_dir(dir).map_err(|e| e.to_string())? {
                let item = item.map_err(|e| e.to_string())?;
                let p = item.path();
                if p.is_file() {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        file_entries.push((name.to_string(), p));
                    }
                }
            }
        }
    } else {
        file_entries.push((entry_name.clone(), source_path.to_path_buf()));
    }

    let mut preview_file: Option<String> = None;
    if let Some(ref thumb_str) = wallpaper.metadata.thumbnail_path {
        let thumb_p = Path::new(thumb_str);
        if thumb_p.is_file() {
            let thumb_name = "preview_thumb.jpg".to_string();
            if !file_entries.iter().any(|(n, _)| n == &thumb_name) {
                file_entries.push((thumb_name.clone(), thumb_p.to_path_buf()));
            }
            preview_file = Some(thumb_name);
        }
    }

    let mut writer = StreamingZipWriter::create(dest_zip)?;
    let mut sha256_entries = BTreeMap::new();
    for (name, path) in &file_entries {
        let file =
            File::open(path).map_err(|e| format!("Failed to open '{}': {e}", path.display()))?;
        let digest = writer.write_deflated_entry(name, file)?;
        sha256_entries.insert(name.clone(), digest);
    }

    let manifest = WallpaperPackManifest {
        schema_version: WALLPAPER_PACK_SCHEMA_VERSION,
        title: wallpaper.title().to_string(),
        kind: wallpaper.kind,
        entry_file: entry_name,
        preview_file,
        config: wallpaper.config.clone(),
        scene_settings: scene_settings.cloned(),
        tags: wallpaper.metadata.tags.clone(),
        collection: wallpaper.metadata.collection.clone(),
        sha256_entries,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Failed to serialize pack manifest: {e}"))?;
    writer.write_deflated_entry(PACK_MANIFEST_FILENAME, manifest_bytes.as_slice())?;

    writer.finish()
}

/// Reads `rwpack.json` from a ZIP file without extracting the archive.
pub fn read_pack_manifest_from_zip(zip_path: &Path) -> Option<WallpaperPackManifest> {
    let mut file = File::open(zip_path).ok()?;
    let len = file.metadata().ok()?.len();
    let tail_len = len.min(65_536) as usize;
    let mut tail = vec![0u8; tail_len];
    file.seek(SeekFrom::Start(len - tail_len as u64)).ok()?;
    file.read_exact(&mut tail).ok()?;

    let eocd_rel = tail
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])?;
    if eocd_rel + 22 > tail.len() {
        return None;
    }
    let cd_size = u32::from_le_bytes(tail[eocd_rel + 12..eocd_rel + 16].try_into().ok()?) as u64;
    let cd_offset = u32::from_le_bytes(tail[eocd_rel + 16..eocd_rel + 20].try_into().ok()?) as u64;
    if cd_offset + cd_size > len || cd_size > 4 * 1024 * 1024 {
        return None;
    }

    let mut cd = vec![0u8; cd_size as usize];
    file.seek(SeekFrom::Start(cd_offset)).ok()?;
    file.read_exact(&mut cd).ok()?;

    let mut pos = 0usize;
    while pos + 46 <= cd.len() {
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes(cd[pos + 10..pos + 12].try_into().ok()?);
        let comp_size = u32::from_le_bytes(cd[pos + 20..pos + 24].try_into().ok()?) as usize;
        let uncomp_size = u32::from_le_bytes(cd[pos + 24..pos + 28].try_into().ok()?) as usize;
        let name_len = u16::from_le_bytes(cd[pos + 28..pos + 30].try_into().ok()?) as usize;
        let extra_len = u16::from_le_bytes(cd[pos + 30..pos + 32].try_into().ok()?) as usize;
        let comment_len = u16::from_le_bytes(cd[pos + 32..pos + 34].try_into().ok()?) as usize;
        let local_offset = u32::from_le_bytes(cd[pos + 42..pos + 46].try_into().ok()?) as u64;
        let name_end = pos + 46 + name_len;
        if name_end > cd.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd[pos + 46..name_end]);
        if name == PACK_MANIFEST_FILENAME && uncomp_size <= 1024 * 1024 {
            let mut lh = [0u8; 30];
            file.seek(SeekFrom::Start(local_offset)).ok()?;
            file.read_exact(&mut lh).ok()?;
            let lh_name_len = u16::from_le_bytes(lh[26..28].try_into().ok()?) as u64;
            let lh_extra_len = u16::from_le_bytes(lh[28..30].try_into().ok()?) as u64;
            file.seek(SeekFrom::Start(
                local_offset + 30 + lh_name_len + lh_extra_len,
            ))
            .ok()?;
            let mut raw = vec![0u8; comp_size.min(MAX_PACK_ENTRY_BYTES as usize)];
            file.read_exact(&mut raw).ok()?;
            let json_bytes = if method == 0 {
                raw
            } else if method == 8 {
                let mut dec = DeflateDecoder::new(&raw[..]);
                let mut out = Vec::new();
                dec.by_ref().take(1024 * 1024).read_to_end(&mut out).ok()?;
                out
            } else {
                return None;
            };
            return serde_json::from_slice::<WallpaperPackManifest>(&json_bytes).ok();
        }
        pos = name_end + extra_len + comment_len;
    }
    None
}

fn verify_pack_checksums(
    zip_path: &Path,
    expected: &BTreeMap<String, String>,
) -> Result<(), String> {
    if expected.is_empty() {
        return Ok(());
    }

    let mut file = File::open(zip_path).map_err(|e| format!("Failed to open pack: {e}"))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let tail_len = len.min(65_536) as usize;
    let mut tail = vec![0u8; tail_len];
    file.seek(SeekFrom::Start(len - tail_len as u64))
        .map_err(|e| e.to_string())?;
    file.read_exact(&mut tail).map_err(|e| e.to_string())?;

    let eocd_rel = tail
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(|| "Invalid ZIP archive: missing EOCD".to_string())?;
    if eocd_rel + 22 > tail.len() {
        return Err("Invalid ZIP archive: truncated EOCD".to_string());
    }
    let cd_size = u32::from_le_bytes(
        tail[eocd_rel + 12..eocd_rel + 16]
            .try_into()
            .map_err(|_| "Invalid EOCD".to_string())?,
    ) as u64;
    let cd_offset = u32::from_le_bytes(
        tail[eocd_rel + 16..eocd_rel + 20]
            .try_into()
            .map_err(|_| "Invalid EOCD".to_string())?,
    ) as u64;
    if cd_offset + cd_size > len || cd_size > 32 * 1024 * 1024 {
        return Err("Invalid ZIP archive: central directory out of bounds".to_string());
    }

    let mut cd = vec![0u8; cd_size as usize];
    file.seek(SeekFrom::Start(cd_offset))
        .map_err(|e| e.to_string())?;
    file.read_exact(&mut cd).map_err(|e| e.to_string())?;

    struct EntryInfo {
        method: u16,
        comp_size: u64,
        uncomp_size: u64,
        local_offset: u64,
    }
    let mut entries_map: BTreeMap<String, EntryInfo> = BTreeMap::new();
    let mut pos = 0usize;
    while pos + 46 <= cd.len() {
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes(cd[pos + 10..pos + 12].try_into().unwrap());
        let comp_size = u32::from_le_bytes(cd[pos + 20..pos + 24].try_into().unwrap()) as u64;
        let uncomp_size = u32::from_le_bytes(cd[pos + 24..pos + 28].try_into().unwrap()) as u64;
        let name_len = u16::from_le_bytes(cd[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(cd[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(cd[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let local_offset = u32::from_le_bytes(cd[pos + 42..pos + 46].try_into().unwrap()) as u64;
        let name_end = pos + 46 + name_len;
        if name_end > cd.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd[pos + 46..name_end]).to_string();
        entries_map.insert(
            name,
            EntryInfo {
                method,
                comp_size,
                uncomp_size,
                local_offset,
            },
        );
        pos = name_end + extra_len + comment_len;
    }

    let mut total_verified: u64 = 0;
    let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
    for (name, expected_hex) in expected {
        let info = entries_map
            .get(name)
            .ok_or_else(|| format!("Pack missing expected entry '{name}'"))?;
        if info.uncomp_size > MAX_PACK_ENTRY_BYTES {
            return Err(format!(
                "Pack entry '{name}' exceeds maximum allowed size of 512 MiB"
            ));
        }

        let mut lh = [0u8; 30];
        file.seek(SeekFrom::Start(info.local_offset))
            .map_err(|e| e.to_string())?;
        file.read_exact(&mut lh).map_err(|e| e.to_string())?;
        let lh_name_len = u16::from_le_bytes(lh[26..28].try_into().unwrap()) as u64;
        let lh_extra_len = u16::from_le_bytes(lh[28..30].try_into().unwrap()) as u64;
        file.seek(SeekFrom::Start(
            info.local_offset + 30 + lh_name_len + lh_extra_len,
        ))
        .map_err(|e| e.to_string())?;

        let mut sha = Sha256::new();
        let mut entry_bytes: u64 = 0;
        let bounded = (&file).take(info.comp_size);
        match info.method {
            0 => {
                let mut reader = bounded;
                loop {
                    let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    entry_bytes += n as u64;
                    total_verified += n as u64;
                    if entry_bytes > MAX_PACK_ENTRY_BYTES || total_verified > MAX_TOTAL_PACK_BYTES {
                        return Err("Pack exceeds maximum allowed size".to_string());
                    }
                    sha.update(&buf[..n]);
                }
            }
            8 => {
                let mut dec = DeflateDecoder::new(bounded);
                loop {
                    let n = dec
                        .read(&mut buf)
                        .map_err(|e| format!("Failed to decompress '{name}': {e}"))?;
                    if n == 0 {
                        break;
                    }
                    entry_bytes += n as u64;
                    total_verified += n as u64;
                    if entry_bytes > MAX_PACK_ENTRY_BYTES || total_verified > MAX_TOTAL_PACK_BYTES {
                        return Err("Pack exceeds maximum allowed size".to_string());
                    }
                    sha.update(&buf[..n]);
                }
            }
            other => {
                return Err(format!(
                    "Unsupported compression method {other} for '{name}'"
                ));
            }
        }

        let actual_hex = sha.finalize_hex();
        if !actual_hex.eq_ignore_ascii_case(expected_hex) {
            return Err(format!(
                "SHA-256 checksum mismatch for pack entry '{name}': expected {expected_hex}, got {actual_hex}"
            ));
        }
    }

    Ok(())
}

/// Extracts a `.rwpack.zip` safely into `dest_dir` and returns `(entry_path, manifest)`.
pub fn extract_wallpaper_pack(
    zip_path: &Path,
    dest_dir: &Path,
) -> Result<(PathBuf, WallpaperPackManifest), String> {
    let manifest = read_pack_manifest_from_zip(zip_path)
        .ok_or_else(|| "Archive does not contain a valid rwpack.json manifest".to_string())?;
    verify_pack_checksums(zip_path, &manifest.sha256_entries)?;

    let extracted =
        crate::zip_wallpaper::extract_wallpaper_from_zip(zip_path, dest_dir, Some(&manifest.title))
            .map_err(|e| format!("Failed to extract pack: {e}"))?;

    // Prefer manifest.entry_file if present inside dest_dir and safe.
    if let Some(rel) = Path::new(&manifest.entry_file).file_name() {
        let candidate = dest_dir.join(rel);
        if candidate.is_file() {
            return Ok((candidate, manifest));
        }
    }
    Ok((extracted.media_path, manifest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_standard_test_vectors() {
        assert_eq!(
            Sha256::new().finalize_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut h = Sha256::new();
        h.update(b"abc");
        assert_eq!(
            h.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn pack_export_and_manifest_read_round_trip() {
        let root = std::env::temp_dir().join(format!("rw_pack_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let src = root.join("sample.mp4");
        fs::write(&src, b"fake-mp4-payload").unwrap();

        let mut wp = Wallpaper::new("Sample Pack", src.to_str().unwrap(), WallpaperKind::Video);
        wp.metadata.tags = vec!["ambient".into(), "4k".into()];
        wp.metadata.collection = Some("Chill".into());
        wp.config.volume = 42;
        wp.config.mute = false;
        wp.config.mute_on_battery = true;

        let pack_zip = root.join("sample.rwpack.zip");
        let bytes = export_wallpaper_pack(&wp, None, &pack_zip).unwrap();
        assert!(bytes > 0);

        let manifest = read_pack_manifest_from_zip(&pack_zip).unwrap();
        assert_eq!(manifest.title, "Sample Pack");
        assert_eq!(manifest.tags, vec!["ambient", "4k"]);
        assert_eq!(manifest.collection.as_deref(), Some("Chill"));
        assert_eq!(manifest.config.volume, 42);
        assert!(manifest.config.mute_on_battery);
        assert!(manifest.sha256_entries.contains_key("sample.mp4"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pack_deflate_compression_and_round_trip_extraction() {
        let root = std::env::temp_dir().join(format!("rw_pack_deflate_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let src = root.join("compressible.mp4");
        let payload = vec![b'A'; 128 * 1024];
        fs::write(&src, &payload).unwrap();

        let wp = Wallpaper::new("Deflate Pack", src.to_str().unwrap(), WallpaperKind::Video);
        let pack_zip = root.join("deflate.rwpack.zip");
        let zip_size = export_wallpaper_pack(&wp, None, &pack_zip).unwrap();
        // Deflate should compress 128 KiB of 'A' down to a tiny fraction.
        assert!(
            zip_size < 16 * 1024,
            "expected compressed zip < 16 KiB, got {zip_size}"
        );

        let extract_dir = root.join("extracted");
        let (media_path, manifest) = extract_wallpaper_pack(&pack_zip, &extract_dir).unwrap();
        assert_eq!(manifest.title, "Deflate Pack");
        assert_eq!(fs::read(&media_path).unwrap(), payload);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pack_rejects_tampered_entry_hash() {
        let root = std::env::temp_dir().join(format!("rw_pack_tamper_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let src = root.join("video.mp4");
        fs::write(&src, b"original-clean-payload-0123456789").unwrap();

        let wp = Wallpaper::new("Tamper Test", src.to_str().unwrap(), WallpaperKind::Video);
        let pack_zip = root.join("tamper.rwpack.zip");
        export_wallpaper_pack(&wp, None, &pack_zip).unwrap();

        // Corrupt a byte inside the deflated payload or manifest? Let's re-write a pack with a
        // mismatched sha256_entries hash in rwpack.json by tampering the source and keeping old hash,
        // or simpler: create a valid ZIP where the manifest records a wrong sha256.
        let mut manifest = read_pack_manifest_from_zip(&pack_zip).unwrap();
        manifest.sha256_entries.insert(
            "video.mp4".to_string(),
            "0000000000000000000000000000000000000000000000000000000000000000".to_string(),
        );
        let tampered_zip = root.join("tampered.rwpack.zip");
        let mut writer = StreamingZipWriter::create(&tampered_zip).unwrap();
        writer
            .write_deflated_entry("video.mp4", File::open(&src).unwrap())
            .unwrap();
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        writer
            .write_deflated_entry(PACK_MANIFEST_FILENAME, manifest_bytes.as_slice())
            .unwrap();
        writer.finish().unwrap();

        let extract_dir = root.join("extracted");
        let err = extract_wallpaper_pack(&tampered_zip, &extract_dir).unwrap_err();
        assert!(
            err.contains("checksum mismatch"),
            "expected checksum mismatch error, got: {err}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pack_backwards_compatible_when_sha256_entries_empty() {
        let root = std::env::temp_dir().join(format!("rw_pack_compat_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let src = root.join("legacy.mp4");
        fs::write(&src, b"legacy-payload").unwrap();

        let legacy_manifest = WallpaperPackManifest {
            schema_version: WALLPAPER_PACK_SCHEMA_VERSION,
            title: "Legacy Pack".into(),
            kind: WallpaperKind::Video,
            entry_file: "legacy.mp4".into(),
            preview_file: None,
            config: PlaybackConfig::default(),
            scene_settings: None,
            tags: Vec::new(),
            collection: None,
            sha256_entries: BTreeMap::new(),
        };
        let legacy_zip = root.join("legacy.rwpack.zip");
        let mut writer = StreamingZipWriter::create(&legacy_zip).unwrap();
        writer
            .write_deflated_entry("legacy.mp4", File::open(&src).unwrap())
            .unwrap();
        let manifest_bytes = serde_json::to_vec_pretty(&legacy_manifest).unwrap();
        writer
            .write_deflated_entry(PACK_MANIFEST_FILENAME, manifest_bytes.as_slice())
            .unwrap();
        writer.finish().unwrap();

        let extract_dir = root.join("extracted");
        let (media_path, manifest) = extract_wallpaper_pack(&legacy_zip, &extract_dir).unwrap();
        assert!(manifest.sha256_entries.is_empty());
        assert_eq!(fs::read(&media_path).unwrap(), b"legacy-payload");

        let _ = fs::remove_dir_all(&root);
    }
}
