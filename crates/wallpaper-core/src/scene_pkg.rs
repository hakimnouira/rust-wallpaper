//! Pure-Rust Wallpaper Engine `scene.pkg` & `.tex` decoder and 4K WebGL2 Scene compiler.
//!
//! Decodes `PKGVxxxx` archives, `TEXV0001`-`TEXV0005` / `TEXB0001`-`TEXB0004` textures
//! (container PNG/JPG/WebP/GIF as well as raw RGBA8888, R8, RG88, DXT1, DXT3, DXT5 with optional
//! LZ4 block compression), extracts embedded fonts, normalizes `scene.json` object hierarchies,
//! effects, and SceneScript text scripts, and emits a self-contained 60fps WebGL2 player.

use image::imageops::FilterType;
use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use thiserror::Error;

const MAX_LZ4_DECOMP_BYTES: usize = 128 * 1024 * 1024;
const MAX_PKG_ENTRIES: usize = 16_384;
pub const MAX_TEX_DIM: u32 = 16_384;
pub const MAX_TEX_PIXELS: usize = 64 * 1024 * 1024;
pub const MAX_TEX_RGBA_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ScenePkgError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid scene.pkg archive: {0}")]
    InvalidPkg(String),
    #[error("Missing scene.json in scene.pkg")]
    MissingSceneJson,
    #[error("Invalid scene.json: {0}")]
    InvalidSceneJson(String),
    #[error("Invalid .tex texture '{0}': {1}")]
    InvalidTex(String, String),
    #[error("LZ4 decompression failed: {0}")]
    Lz4(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledScene {
    pub index_html: PathBuf,
    pub preview_thumb: PathBuf,
    pub width: u32,
    pub height: u32,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct PkgEntry<'a> {
    pub name: String,
    pub data: &'a [u8],
}

/// Returns `true` if `path` is a `scene.pkg` file or starts with `PKGV`.
pub fn is_scene_pkg_file(path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("scene.pkg"))
    {
        return true;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    bytes.len() >= 12 && &bytes[4..8] == b"PKGV"
}

fn read_u32_le(data: &[u8], off: &mut usize) -> Result<u32, ScenePkgError> {
    if *off + 4 > data.len() {
        return Err(ScenePkgError::InvalidPkg(
            "Unexpected EOF reading u32".into(),
        ));
    }
    let val = u32::from_le_bytes([data[*off], data[*off + 1], data[*off + 2], data[*off + 3]]);
    *off += 4;
    Ok(val)
}

fn read_i32_le(data: &[u8], off: &mut usize) -> Result<i32, ScenePkgError> {
    if *off + 4 > data.len() {
        return Err(ScenePkgError::InvalidPkg(
            "Unexpected EOF reading i32".into(),
        ));
    }
    let val = i32::from_le_bytes([data[*off], data[*off + 1], data[*off + 2], data[*off + 3]]);
    *off += 4;
    Ok(val)
}

fn read_fixed_cstr(data: &[u8], off: &mut usize, len: usize) -> Result<String, ScenePkgError> {
    if *off + len > data.len() {
        return Err(ScenePkgError::InvalidPkg(
            "Unexpected EOF reading magic header".into(),
        ));
    }
    let slice = &data[*off..*off + len];
    *off += len;
    let end = slice.iter().position(|&b| b == 0).unwrap_or(len);
    Ok(String::from_utf8_lossy(&slice[..end]).to_string())
}

/// Parses a Wallpaper Engine `PKGVxxxx` binary archive into named byte slices.
pub fn parse_pkg(data: &[u8]) -> Result<Vec<PkgEntry<'_>>, ScenePkgError> {
    let mut off = 0usize;
    let ver_len = read_u32_le(data, &mut off)? as usize;
    if ver_len == 0 || ver_len > 64 || off + ver_len > data.len() {
        return Err(ScenePkgError::InvalidPkg(
            "Invalid PKG version length".into(),
        ));
    }
    let ver = String::from_utf8_lossy(&data[off..off + ver_len]);
    if !ver.starts_with("PKGV") {
        return Err(ScenePkgError::InvalidPkg(format!(
            "Unexpected PKG magic: {ver}"
        )));
    }
    off += ver_len;

    let count = read_u32_le(data, &mut off)? as usize;
    if count > MAX_PKG_ENTRIES {
        return Err(ScenePkgError::InvalidPkg(format!(
            "Too many PKG entries: {count}"
        )));
    }

    struct RawMeta {
        name: String,
        offset: usize,
        length: usize,
    }

    let mut metas = Vec::with_capacity(count);
    for _ in 0..count {
        let name_len = read_u32_le(data, &mut off)? as usize;
        if name_len > 1024 || off + name_len > data.len() {
            return Err(ScenePkgError::InvalidPkg(
                "Invalid entry name length".into(),
            ));
        }
        let name = String::from_utf8_lossy(&data[off..off + name_len]).to_string();
        off += name_len;
        let entry_offset = read_u32_le(data, &mut off)? as usize;
        let entry_length = read_u32_le(data, &mut off)? as usize;
        metas.push(RawMeta {
            name,
            offset: entry_offset,
            length: entry_length,
        });
    }

    let data_start = off;
    let mut entries = Vec::with_capacity(metas.len());
    for m in metas {
        let start = data_start
            .checked_add(m.offset)
            .ok_or_else(|| ScenePkgError::InvalidPkg("Entry offset overflow".into()))?;
        let end = start
            .checked_add(m.length)
            .ok_or_else(|| ScenePkgError::InvalidPkg("Entry length overflow".into()))?;
        if end > data.len() {
            return Err(ScenePkgError::InvalidPkg(format!(
                "Entry '{}' exceeds archive bounds",
                m.name
            )));
        }
        entries.push(PkgEntry {
            name: m.name,
            data: &data[start..end],
        });
    }

    Ok(entries)
}

/// Decompresses a raw LZ4 block into `expected_len` bytes.
pub fn decompress_lz4_block(src: &[u8], expected_len: usize) -> Result<Vec<u8>, ScenePkgError> {
    if expected_len > MAX_LZ4_DECOMP_BYTES {
        return Err(ScenePkgError::Lz4(format!(
            "Decompressed size {expected_len} exceeds limit"
        )));
    }
    let mut dst = Vec::new();
    dst.try_reserve_exact(expected_len).map_err(|e| {
        ScenePkgError::Lz4(format!(
            "Failed to reserve {expected_len} bytes for LZ4 output: {e}"
        ))
    })?;
    let mut sp = 0usize;

    while sp < src.len() {
        let token = src[sp];
        sp += 1;

        let mut lit_len = (token >> 4) as usize;
        if lit_len == 15 {
            loop {
                if sp >= src.len() {
                    return Err(ScenePkgError::Lz4("Truncated literal length".into()));
                }
                let b = src[sp] as usize;
                sp += 1;
                lit_len = lit_len
                    .checked_add(b)
                    .ok_or_else(|| ScenePkgError::Lz4("Literal length overflow".into()))?;
                if lit_len > expected_len {
                    return Err(ScenePkgError::Lz4(
                        "Literal length exceeds expected output".into(),
                    ));
                }
                if b != 255 {
                    break;
                }
            }
        }

        if sp.checked_add(lit_len).is_none_or(|end| end > src.len()) {
            return Err(ScenePkgError::Lz4("Truncated literal payload".into()));
        }
        if dst
            .len()
            .checked_add(lit_len)
            .is_none_or(|n| n > expected_len)
        {
            return Err(ScenePkgError::Lz4("Output overflow on literals".into()));
        }
        dst.extend_from_slice(&src[sp..sp + lit_len]);
        sp += lit_len;

        if sp >= src.len() {
            break;
        }

        if sp + 2 > src.len() {
            return Err(ScenePkgError::Lz4("Truncated match offset".into()));
        }
        let offset = u16::from_le_bytes([src[sp], src[sp + 1]]) as usize;
        sp += 2;
        if offset == 0 || offset > dst.len() {
            return Err(ScenePkgError::Lz4(format!("Invalid match offset {offset}")));
        }

        let mut match_len = ((token & 0x0F) as usize) + 4;
        if (token & 0x0F) == 15 {
            loop {
                if sp >= src.len() {
                    return Err(ScenePkgError::Lz4("Truncated match length".into()));
                }
                let b = src[sp] as usize;
                sp += 1;
                match_len = match_len
                    .checked_add(b)
                    .ok_or_else(|| ScenePkgError::Lz4("Match length overflow".into()))?;
                if match_len > expected_len {
                    return Err(ScenePkgError::Lz4(
                        "Match length exceeds expected output".into(),
                    ));
                }
                if b != 255 {
                    break;
                }
            }
        }

        if dst
            .len()
            .checked_add(match_len)
            .is_none_or(|n| n > expected_len)
        {
            return Err(ScenePkgError::Lz4("Output overflow on match".into()));
        }
        for _ in 0..match_len {
            let b = dst[dst.len() - offset];
            dst.push(b);
        }
    }

    Ok(dst)
}

fn decode_rgb565(c: u16) -> [u8; 3] {
    let r = (((c >> 11) & 0x1F) * 255 / 31) as u8;
    let g = (((c >> 5) & 0x3F) * 255 / 63) as u8;
    let b = ((c & 0x1F) * 255 / 31) as u8;
    [r, g, b]
}

fn validate_tex_dims(name: &str, width: u32, height: u32) -> Result<(usize, usize), ScenePkgError> {
    if width == 0 || height == 0 {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Texture dimensions {width}x{height} must be non-zero"),
        ));
    }
    if width > MAX_TEX_DIM || height > MAX_TEX_DIM {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Texture dimensions {width}x{height} exceed maximum {MAX_TEX_DIM}"),
        ));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| {
            ScenePkgError::InvalidTex(
                name.into(),
                format!("Texture pixel count overflow for {width}x{height}"),
            )
        })?;
    if pixels > MAX_TEX_PIXELS {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Texture pixel count {pixels} exceeds maximum {MAX_TEX_PIXELS}"),
        ));
    }
    let rgba_bytes = pixels.checked_mul(4).ok_or_else(|| {
        ScenePkgError::InvalidTex(
            name.into(),
            format!("Texture RGBA byte size overflow for {width}x{height}"),
        )
    })?;
    if rgba_bytes > MAX_TEX_RGBA_BYTES {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Texture RGBA byte size {rgba_bytes} exceeds maximum {MAX_TEX_RGBA_BYTES}"),
        ));
    }
    Ok((pixels, rgba_bytes))
}

fn try_alloc_zeroed(name: &str, len: usize) -> Result<Vec<u8>, ScenePkgError> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|e| {
        ScenePkgError::InvalidTex(
            name.into(),
            format!("Failed to allocate {len} bytes for texture: {e}"),
        )
    })?;
    buf.resize(len, 0);
    Ok(buf)
}

fn try_alloc_cap(name: &str, len: usize) -> Result<Vec<u8>, ScenePkgError> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(len).map_err(|e| {
        ScenePkgError::InvalidTex(
            name.into(),
            format!("Failed to reserve {len} bytes for texture: {e}"),
        )
    })?;
    Ok(buf)
}

fn validate_dxt_payload_len(
    name: &str,
    src_len: usize,
    width: u32,
    height: u32,
    block_bytes: usize,
) -> Result<(), ScenePkgError> {
    let bw = (width as usize).div_ceil(4);
    let bh = (height as usize).div_ceil(4);
    let blocks = bw.checked_mul(bh).ok_or_else(|| {
        ScenePkgError::InvalidTex(
            name.into(),
            format!("DXT block count overflow for {width}x{height}"),
        )
    })?;
    let expected = blocks.checked_mul(block_bytes).ok_or_else(|| {
        ScenePkgError::InvalidTex(
            name.into(),
            format!("DXT payload size overflow for {width}x{height}"),
        )
    })?;
    if src_len != expected {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!(
                "DXT payload size {src_len} does not match expected {expected} for {width}x{height}"
            ),
        ));
    }
    Ok(())
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_TEX_DIM);
    limits.max_image_height = Some(MAX_TEX_DIM);
    limits.max_alloc = Some(MAX_TEX_RGBA_BYTES as u64);
    limits
}

fn inspect_image_dims(name: &str, payload: &[u8]) -> Result<(u32, u32), ScenePkgError> {
    let mut reader = ImageReader::new(Cursor::new(payload))
        .with_guessed_format()
        .map_err(|e| ScenePkgError::InvalidTex(name.into(), e.to_string()))?;
    reader.limits(image_limits());
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| ScenePkgError::InvalidTex(name.into(), e.to_string()))?;
    validate_tex_dims(name, w, h)?;
    Ok((w, h))
}

fn decode_image_with_limits(
    name: &str,
    payload: &[u8],
) -> Result<image::DynamicImage, ScenePkgError> {
    inspect_image_dims(name, payload)?;
    let mut reader = ImageReader::new(Cursor::new(payload))
        .with_guessed_format()
        .map_err(|e| ScenePkgError::InvalidTex(name.into(), e.to_string()))?;
    reader.limits(image_limits());
    reader
        .decode()
        .map_err(|e| ScenePkgError::InvalidTex(name.into(), e.to_string()))
}

fn decode_dxt1(name: &str, src: &[u8], width: u32, height: u32) -> Result<Vec<u8>, ScenePkgError> {
    let (_pixels, rgba_bytes) = validate_tex_dims(name, width, height)?;
    validate_dxt_payload_len(name, src.len(), width, height, 8)?;
    let bw = (width as usize).div_ceil(4);
    let bh = (height as usize).div_ceil(4);
    let mut out = try_alloc_zeroed(name, rgba_bytes)?;
    for by in 0..bh {
        for bx in 0..bw {
            let block_off = (by * bw + bx) * 8;
            if block_off + 8 > src.len() {
                continue;
            }
            let c0 = u16::from_le_bytes([src[block_off], src[block_off + 1]]);
            let c1 = u16::from_le_bytes([src[block_off + 2], src[block_off + 3]]);
            let bits = u32::from_le_bytes([
                src[block_off + 4],
                src[block_off + 5],
                src[block_off + 6],
                src[block_off + 7],
            ]);
            let p0 = decode_rgb565(c0);
            let p1 = decode_rgb565(c1);
            let palette: [[u8; 4]; 4] = if c0 > c1 {
                [
                    [p0[0], p0[1], p0[2], 255],
                    [p1[0], p1[1], p1[2], 255],
                    [
                        ((2 * p0[0] as u16 + p1[0] as u16) / 3) as u8,
                        ((2 * p0[1] as u16 + p1[1] as u16) / 3) as u8,
                        ((2 * p0[2] as u16 + p1[2] as u16) / 3) as u8,
                        255,
                    ],
                    [
                        ((p0[0] as u16 + 2 * p1[0] as u16) / 3) as u8,
                        ((p0[1] as u16 + 2 * p1[1] as u16) / 3) as u8,
                        ((p0[2] as u16 + 2 * p1[2] as u16) / 3) as u8,
                        255,
                    ],
                ]
            } else {
                [
                    [p0[0], p0[1], p0[2], 255],
                    [p1[0], p1[1], p1[2], 255],
                    [
                        ((p0[0] as u16 + p1[0] as u16) / 2) as u8,
                        ((p0[1] as u16 + p1[1] as u16) / 2) as u8,
                        ((p0[2] as u16 + p1[2] as u16) / 2) as u8,
                        255,
                    ],
                    [0, 0, 0, 0],
                ]
            };

            for py in 0..4 {
                let y = by * 4 + py;
                if y >= height as usize {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= width as usize {
                        continue;
                    }
                    let idx = ((bits >> ((py * 4 + px) * 2)) & 0x03) as usize;
                    let dst_off = (y * width as usize + x) * 4;
                    out[dst_off..dst_off + 4].copy_from_slice(&palette[idx]);
                }
            }
        }
    }
    Ok(out)
}

fn decode_dxt3(name: &str, src: &[u8], width: u32, height: u32) -> Result<Vec<u8>, ScenePkgError> {
    let (_pixels, rgba_bytes) = validate_tex_dims(name, width, height)?;
    validate_dxt_payload_len(name, src.len(), width, height, 16)?;
    let bw = (width as usize).div_ceil(4);
    let bh = (height as usize).div_ceil(4);
    let mut out = try_alloc_zeroed(name, rgba_bytes)?;
    for by in 0..bh {
        for bx in 0..bw {
            let block_off = (by * bw + bx) * 16;
            if block_off + 16 > src.len() {
                continue;
            }
            let alpha_bits = u64::from_le_bytes(src[block_off..block_off + 8].try_into().unwrap());
            let c0 = u16::from_le_bytes([src[block_off + 8], src[block_off + 9]]);
            let c1 = u16::from_le_bytes([src[block_off + 10], src[block_off + 11]]);
            let bits = u32::from_le_bytes(src[block_off + 12..block_off + 16].try_into().unwrap());
            let p0 = decode_rgb565(c0);
            let p1 = decode_rgb565(c1);
            let palette = [
                p0,
                p1,
                [
                    ((2 * p0[0] as u16 + p1[0] as u16) / 3) as u8,
                    ((2 * p0[1] as u16 + p1[1] as u16) / 3) as u8,
                    ((2 * p0[2] as u16 + p1[2] as u16) / 3) as u8,
                ],
                [
                    ((p0[0] as u16 + 2 * p1[0] as u16) / 3) as u8,
                    ((p0[1] as u16 + 2 * p1[1] as u16) / 3) as u8,
                    ((p0[2] as u16 + 2 * p1[2] as u16) / 3) as u8,
                ],
            ];
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= height as usize {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= width as usize {
                        continue;
                    }
                    let i = py * 4 + px;
                    let c_idx = ((bits >> (i * 2)) & 0x03) as usize;
                    let a4 = ((alpha_bits >> (i * 4)) & 0x0F) as u8;
                    let dst_off = (y * width as usize + x) * 4;
                    out[dst_off..dst_off + 3].copy_from_slice(&palette[c_idx]);
                    out[dst_off + 3] = (a4 << 4) | a4;
                }
            }
        }
    }
    Ok(out)
}

fn decode_dxt5(name: &str, src: &[u8], width: u32, height: u32) -> Result<Vec<u8>, ScenePkgError> {
    let (_pixels, rgba_bytes) = validate_tex_dims(name, width, height)?;
    validate_dxt_payload_len(name, src.len(), width, height, 16)?;
    let bw = (width as usize).div_ceil(4);
    let bh = (height as usize).div_ceil(4);
    let mut out = try_alloc_zeroed(name, rgba_bytes)?;
    for by in 0..bh {
        for bx in 0..bw {
            let block_off = (by * bw + bx) * 16;
            if block_off + 16 > src.len() {
                continue;
            }
            let a0 = src[block_off];
            let a1 = src[block_off + 1];
            let mut a_lut = [0u8; 8];
            a_lut[0] = a0;
            a_lut[1] = a1;
            if a0 > a1 {
                for j in 1..=6 {
                    a_lut[j + 1] = (((7 - j) as u16 * a0 as u16 + j as u16 * a1 as u16) / 7) as u8;
                }
            } else {
                for j in 1..=4 {
                    a_lut[j + 1] = (((5 - j) as u16 * a0 as u16 + j as u16 * a1 as u16) / 5) as u8;
                }
                a_lut[6] = 0;
                a_lut[7] = 255;
            }

            let mut abits = 0u64;
            for b in (0..6).rev() {
                abits = (abits << 8) | (src[block_off + 2 + b] as u64);
            }

            let c0 = u16::from_le_bytes([src[block_off + 8], src[block_off + 9]]);
            let c1 = u16::from_le_bytes([src[block_off + 10], src[block_off + 11]]);
            let bits = u32::from_le_bytes(src[block_off + 12..block_off + 16].try_into().unwrap());
            let p0 = decode_rgb565(c0);
            let p1 = decode_rgb565(c1);
            let palette = [
                p0,
                p1,
                [
                    ((2 * p0[0] as u16 + p1[0] as u16) / 3) as u8,
                    ((2 * p0[1] as u16 + p1[1] as u16) / 3) as u8,
                    ((2 * p0[2] as u16 + p1[2] as u16) / 3) as u8,
                ],
                [
                    ((p0[0] as u16 + 2 * p1[0] as u16) / 3) as u8,
                    ((p0[1] as u16 + 2 * p1[1] as u16) / 3) as u8,
                    ((p0[2] as u16 + 2 * p1[2] as u16) / 3) as u8,
                ],
            ];
            for py in 0..4 {
                let y = by * 4 + py;
                if y >= height as usize {
                    continue;
                }
                for px in 0..4 {
                    let x = bx * 4 + px;
                    if x >= width as usize {
                        continue;
                    }
                    let i = py * 4 + px;
                    let c_idx = ((bits >> (i * 2)) & 0x03) as usize;
                    let a_idx = ((abits >> (i * 3)) & 0x07) as usize;
                    let dst_off = (y * width as usize + x) * 4;
                    out[dst_off..dst_off + 3].copy_from_slice(&palette[c_idx]);
                    out[dst_off + 3] = a_lut[a_idx];
                }
            }
        }
    }
    Ok(out)
}

fn encode_rgba_cropped_png(
    rgba: &[u8],
    buf_w: u32,
    buf_h: u32,
    crop_w: u32,
    crop_h: u32,
) -> Result<Vec<u8>, ScenePkgError> {
    let w = crop_w.min(buf_w).max(1);
    let h = crop_h.min(buf_h).max(1);
    let (_pixels, rgba_bytes) = validate_tex_dims("png_encode", w, h)?;
    let mut raw = try_alloc_zeroed("png_encode", rgba_bytes)?;
    for y in 0..h {
        for x in 0..w {
            let src_idx = ((y as usize) * (buf_w as usize) + (x as usize)) * 4;
            let dst_idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
            if src_idx + 4 <= rgba.len() {
                raw[dst_idx..dst_idx + 4].copy_from_slice(&rgba[src_idx..src_idx + 4]);
            }
        }
    }
    let img = RgbaImage::from_raw(w, h, raw).ok_or_else(|| {
        ScenePkgError::InvalidTex("png_encode".into(), "Invalid RGBA buffer size".into())
    })?;
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)
        .map_err(|e| ScenePkgError::InvalidTex("png_encode".into(), e.to_string()))?;
    Ok(out.into_inner())
}

/// Decodes a Wallpaper Engine `.tex` asset (`TEXV0001`-`TEXV0005`) into PNG bytes.
pub fn decode_tex_to_png(name: &str, data: &[u8]) -> Result<(Vec<u8>, u32, u32), ScenePkgError> {
    let mut off = 0usize;
    let texv = read_fixed_cstr(data, &mut off, 9)?;
    if !texv.starts_with("TEXV") {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Unexpected header '{texv}'"),
        ));
    }
    let texi = read_fixed_cstr(data, &mut off, 9)?;
    if !texi.starts_with("TEXI") {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Expected TEXI, got '{texi}'"),
        ));
    }

    let fmt = read_i32_le(data, &mut off)?;
    let _flags = read_i32_le(data, &mut off)?;
    let tex_w = read_u32_le(data, &mut off)?;
    let tex_h = read_u32_le(data, &mut off)?;
    let raw_img_w = read_u32_le(data, &mut off)?;
    let raw_img_h = read_u32_le(data, &mut off)?;
    let img_w = raw_img_w.max(1);
    let img_h = raw_img_h.max(1);
    let _unk = read_u32_le(data, &mut off)?;

    validate_tex_dims(name, img_w, img_h)?;
    if tex_w > 0 && tex_h > 0 {
        validate_tex_dims(name, tex_w, tex_h)?;
    } else if tex_w > MAX_TEX_DIM || tex_h > MAX_TEX_DIM {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Texture dimensions {tex_w}x{tex_h} exceed maximum {MAX_TEX_DIM}"),
        ));
    }

    let texb = read_fixed_cstr(data, &mut off, 9)?;
    if !texb.starts_with("TEXB") {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            format!("Expected TEXB, got '{texb}'"),
        ));
    }
    let texb_ver: u32 = texb
        .strip_prefix("TEXB")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);

    let _img_count = read_i32_le(data, &mut off)?;
    let free_img_fmt = if texb_ver >= 3 {
        read_i32_le(data, &mut off)?
    } else {
        -1
    };
    let _is_video = if texb_ver >= 4 {
        read_i32_le(data, &mut off)?
    } else {
        0
    };
    let _mip_count = read_i32_le(data, &mut off)?;

    let mip_w = read_u32_le(data, &mut off)?.max(1);
    let mip_h = read_u32_le(data, &mut off)?.max(1);
    let (mip_pixels, mip_rgba_bytes) = validate_tex_dims(name, mip_w, mip_h)?;

    let (is_lz4, decomp_len) = if texb_ver >= 2 {
        (
            read_i32_le(data, &mut off)?,
            read_u32_le(data, &mut off)? as usize,
        )
    } else {
        (0, 0)
    };
    let payload_len = read_u32_le(data, &mut off)? as usize;
    if off
        .checked_add(payload_len)
        .is_none_or(|end| end > data.len())
    {
        return Err(ScenePkgError::InvalidTex(
            name.into(),
            "Mipmap payload exceeds bounds".into(),
        ));
    }
    let raw_payload = &data[off..off + payload_len];
    let payload_owned: Vec<u8>;
    let payload: &[u8] = if is_lz4 != 0 {
        payload_owned = decompress_lz4_block(raw_payload, decomp_len)?;
        &payload_owned
    } else {
        raw_payload
    };

    let looks_like_image = free_img_fmt >= 0
        || payload.starts_with(b"\x89PNG\r\n\x1a\n")
        || payload.starts_with(b"\xFF\xD8\xFF")
        || (payload.len() >= 12 && &payload[0..4] == b"RIFF" && &payload[8..12] == b"WEBP");

    if looks_like_image {
        if payload.starts_with(b"\x89PNG\r\n\x1a\n") && img_w == tex_w && img_h == tex_h {
            let (dec_w, dec_h) = inspect_image_dims(name, payload)?;
            if dec_w == img_w && dec_h == img_h {
                let mut out = try_alloc_cap(name, payload.len())?;
                out.extend_from_slice(payload);
                return Ok((out, img_w, img_h));
            }
        }
        let decoded = decode_image_with_limits(name, payload)?;
        let rgba = decoded.to_rgba8();
        let out =
            encode_rgba_cropped_png(rgba.as_raw(), rgba.width(), rgba.height(), img_w, img_h)?;
        return Ok((out, img_w, img_h));
    }

    let rgba = match fmt {
        0 => {
            if payload.len() != mip_rgba_bytes {
                return Err(ScenePkgError::InvalidTex(
                    name.into(),
                    format!(
                        "RGBA8888 payload size {} does not match expected {mip_rgba_bytes} for {mip_w}x{mip_h}",
                        payload.len()
                    ),
                ));
            }
            let mut out = try_alloc_cap(name, mip_rgba_bytes)?;
            out.extend_from_slice(payload);
            out
        }
        9 => {
            // R8 -> RGBA grayscale mask
            if payload.len() != mip_pixels {
                return Err(ScenePkgError::InvalidTex(
                    name.into(),
                    format!(
                        "R8 payload size {} does not match expected {mip_pixels} for {mip_w}x{mip_h}",
                        payload.len()
                    ),
                ));
            }
            let mut out = try_alloc_cap(name, mip_rgba_bytes)?;
            for &r in payload {
                out.extend_from_slice(&[r, r, r, 255]);
            }
            out
        }
        8 => {
            // RG88
            let expected = mip_pixels.checked_mul(2).ok_or_else(|| {
                ScenePkgError::InvalidTex(name.into(), "RG88 byte size overflow".into())
            })?;
            if payload.len() != expected {
                return Err(ScenePkgError::InvalidTex(
                    name.into(),
                    format!(
                        "RG88 payload size {} does not match expected {expected} for {mip_w}x{mip_h}",
                        payload.len()
                    ),
                ));
            }
            let mut out = try_alloc_cap(name, mip_rgba_bytes)?;
            for pair in payload.as_chunks::<2>().0 {
                out.extend_from_slice(&[pair[0], pair[0], pair[0], pair[1]]);
            }
            out
        }
        7 => decode_dxt1(name, payload, mip_w, mip_h)?,
        6 => decode_dxt3(name, payload, mip_w, mip_h)?,
        4 => decode_dxt5(name, payload, mip_w, mip_h)?,
        other => {
            return Err(ScenePkgError::InvalidTex(
                name.into(),
                format!("Unsupported raw TEX format {other}"),
            ))
        }
    };

    let png = encode_rgba_cropped_png(&rgba, mip_w, mip_h, img_w, img_h)?;
    Ok((png, img_w, img_h))
}

fn parse_vec(s: Option<&str>, count: usize, default: f32) -> Vec<f32> {
    let mut vals: Vec<f32> = s
        .unwrap_or("")
        .split_whitespace()
        .filter_map(|p| p.parse::<f32>().ok())
        .collect();
    while vals.len() < count {
        vals.push(default);
    }
    vals.truncate(count);
    vals
}

fn find_entry<'a>(entries: &'a [PkgEntry<'a>], candidate: &str) -> Option<&'a PkgEntry<'a>> {
    let norm = candidate.replace('\\', "/");
    entries
        .iter()
        .find(|e| e.name.replace('\\', "/").eq_ignore_ascii_case(&norm))
}

fn find_tex_entry<'a>(entries: &'a [PkgEntry<'a>], tex_ref: &str) -> Option<&'a PkgEntry<'a>> {
    let clean = tex_ref.trim().replace('\\', "/");
    let with_ext = if clean.to_ascii_lowercase().ends_with(".tex") {
        clean.clone()
    } else {
        format!("{clean}.tex")
    };
    let mut candidates = vec![with_ext.clone()];
    if !with_ext.to_ascii_lowercase().starts_with("materials/") {
        candidates.push(format!("materials/{with_ext}"));
    }
    for cand in candidates {
        if let Some(hit) = find_entry(entries, &cand) {
            return Some(hit);
        }
    }
    None
}

/// Per-wallpaper playback mode for HTML/WebGL web wallpapers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebRenderMode {
    /// Play the original interactive HTML/WebGL wallpaper in Chromium kiosk (no conversion).
    #[default]
    Browser,
    /// Convert DesktopHut-style 2.5D WebGL bundles into a native OpenGL 3.3 scene
    /// (including detected live clock/date overlays with zero Chromium RAM overhead).
    NativeScene,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneUserSettings {
    pub use_browser_fallback: bool,
    pub web_render_mode: WebRenderMode,
    pub hour_format_12h: bool,
    pub effect_speed: f32,
    pub effect_intensity: f32,
    pub parallax_enabled: bool,
    pub fps_cap: Option<u32>,
    pub render_scale: f32,
    pub preset_name: String,
    pub color_tint: [f32; 3],
    pub brightness: f32,
    pub saturation: f32,
    pub contrast: f32,
    pub bloom_intensity: f32,
}

impl Default for SceneUserSettings {
    fn default() -> Self {
        Self {
            use_browser_fallback: false,
            web_render_mode: WebRenderMode::Browser,
            hour_format_12h: false,
            effect_speed: 1.0,
            effect_intensity: 1.0,
            parallax_enabled: true,
            fps_cap: None,
            render_scale: 1.0,
            preset_name: "Original".to_string(),
            color_tint: [1.0, 1.0, 1.0],
            brightness: 1.0,
            saturation: 1.0,
            contrast: 1.0,
            bloom_intensity: 0.0,
        }
    }
}

impl SceneUserSettings {
    pub const PRESETS: [&'static str; 5] = [
        "Original",
        "Cinematic Warm",
        "Cyberpunk Neon",
        "Calm Night",
        "High Contrast",
    ];

    pub fn apply_preset(&mut self, name: &str) {
        self.preset_name = name.to_string();
        match name {
            "Cinematic Warm" => {
                self.color_tint = [1.08, 0.98, 0.88];
                self.brightness = 1.02;
                self.saturation = 1.12;
                self.contrast = 1.08;
                self.bloom_intensity = 0.20;
                self.effect_speed = 0.90;
                self.effect_intensity = 1.05;
            }
            "Cyberpunk Neon" => {
                self.color_tint = [0.95, 0.90, 1.15];
                self.brightness = 1.04;
                self.saturation = 1.35;
                self.contrast = 1.16;
                self.bloom_intensity = 0.55;
                self.effect_speed = 1.25;
                self.effect_intensity = 1.30;
            }
            "Calm Night" => {
                self.color_tint = [0.85, 0.92, 1.08];
                self.brightness = 0.82;
                self.saturation = 0.85;
                self.contrast = 0.98;
                self.bloom_intensity = 0.10;
                self.effect_speed = 0.65;
                self.effect_intensity = 0.75;
            }
            "High Contrast" => {
                self.color_tint = [1.0, 1.0, 1.0];
                self.brightness = 1.02;
                self.saturation = 1.15;
                self.contrast = 1.28;
                self.bloom_intensity = 0.15;
                self.effect_speed = 1.0;
                self.effect_intensity = 1.15;
            }
            _ => {
                self.preset_name = "Original".to_string();
                self.color_tint = [1.0, 1.0, 1.0];
                self.brightness = 1.0;
                self.saturation = 1.0;
                self.contrast = 1.0;
                self.bloom_intensity = 0.0;
                self.effect_speed = 1.0;
                self.effect_intensity = 1.0;
            }
        }
    }

    pub fn settings_path(scene_dir: &Path) -> PathBuf {
        scene_dir.join("scene_settings.json")
    }

    pub fn load_from_scene_dir(scene_dir: &Path) -> Self {
        let Ok(bytes) = fs::read(Self::settings_path(scene_dir)) else {
            return Self::default();
        };
        let mut s: Self = serde_json::from_slice(&bytes).unwrap_or_default();
        s.effect_speed = s.effect_speed.clamp(0.1, 3.0);
        s.effect_intensity = s.effect_intensity.clamp(0.0, 2.5);
        s.render_scale = s.render_scale.clamp(0.5, 1.0);
        s.color_tint = [
            s.color_tint[0].clamp(0.4, 1.6),
            s.color_tint[1].clamp(0.4, 1.6),
            s.color_tint[2].clamp(0.4, 1.6),
        ];
        s.brightness = s.brightness.clamp(0.4, 1.6);
        s.saturation = s.saturation.clamp(0.0, 2.0);
        s.contrast = s.contrast.clamp(0.5, 1.8);
        s.bloom_intensity = s.bloom_intensity.clamp(0.0, 1.5);
        s
    }

    pub fn save_to_scene_dir(&self, scene_dir: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(Self::settings_path(scene_dir), json)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledFont {
    pub family: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledEffect {
    pub kind: String,
    pub textures: Vec<Option<String>>,
    pub params: HashMap<String, Value>,
    pub combos: HashMap<String, i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledParticle {
    pub name: String,
    pub texture: Option<String>,
    pub texture_size: Option<[u32; 2]>,
    pub rate: f32,
    pub lifetime: f32,
    pub speed_min: f32,
    pub speed_max: f32,
    pub gravity: [f32; 2],
    pub size_min: f32,
    pub size_max: f32,
    pub alpha: f32,
    pub color: [f32; 3],
    pub blending: String,
    pub emitter_origin: [f32; 2],
    pub emitter_size: [f32; 2],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledAudio {
    pub url: String,
    pub volume: f32,
    pub loop_audio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledObject {
    pub id: i64,
    pub parent: Option<i64>,
    pub kind: String,
    pub name: String,
    pub visible: bool,
    pub origin: [f32; 3],
    pub size: Option<[f32; 2]>,
    pub scale: [f32; 3],
    pub angles: [f32; 3],
    pub alpha: f32,
    pub color: [f32; 3],
    pub blending: String,
    pub texture: Option<String>,
    pub texture_size: Option<[u32; 2]>,
    pub font_family: Option<String>,
    pub pointsize: f32,
    pub horizontalalign: String,
    pub verticalalign: String,
    pub padding: [f32; 2],
    pub spacing: [f32; 2],
    pub text_value: Option<String>,
    pub text_script: Option<String>,
    pub text_script_props: Value,
    #[serde(default)]
    pub text_binding: Option<String>,
    pub effects: Vec<CompiledEffect>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledSceneBundle {
    pub width: u32,
    pub height: u32,
    pub clear_color: [f32; 3],
    pub parallax: bool,
    pub parallax_amount: f32,
    #[serde(default)]
    pub has_clock: bool,
    pub fonts: Vec<CompiledFont>,
    pub objects: Vec<CompiledObject>,
    #[serde(default)]
    pub particles: Vec<CompiledParticle>,
    #[serde(default)]
    pub audio: Vec<CompiledAudio>,
}

pub fn classify_text_binding(
    text_script: Option<&str>,
    text_value: Option<&str>,
    name: &str,
) -> Option<String> {
    let script = text_script.unwrap_or("").to_ascii_lowercase();
    let val = text_value.unwrap_or("").to_ascii_lowercase();
    let nm = name.to_ascii_lowercase();
    if script.is_empty() && !nm.contains("clock") && !nm.contains("time") && !nm.contains("date") {
        return None;
    }
    let has_h = script.contains("gethours") || nm == "hour" || nm == "hours" || nm.contains("hour");
    let has_m =
        script.contains("getminutes") || nm == "minute" || nm == "minutes" || nm.contains("minute");
    let has_s =
        script.contains("getseconds") || nm == "second" || nm == "seconds" || nm.contains("second");
    if has_h && has_m && has_s {
        return Some("time_hhmmss".into());
    }
    if (has_h && has_m) || script.contains("tolocaletimestring") {
        return Some("time_hhmm".into());
    }
    if has_h {
        return Some("time_hh".into());
    }
    if has_m {
        return Some("time_mm".into());
    }
    if has_s {
        return Some("time_ss".into());
    }
    if script.contains("getday")
        || script.contains("weekday")
        || nm.contains("weekday")
        || nm == "day"
    {
        return Some("weekday".into());
    }
    if script.contains("getdate")
        || script.contains("getmonth")
        || script.contains("getfullyear")
        || script.contains("tolocaledatestring")
        || nm.contains("date")
    {
        return Some("date".into());
    }
    if script.contains("ampm") || script.contains("am/pm") || script.contains(">= 12") {
        return Some("ampm".into());
    }
    if !script.is_empty() && (nm.contains("clock") || nm.contains("time") || val.contains(':')) {
        return Some("time_hhmm".into());
    }
    None
}

fn classify_effect(file: &str, name_hint: &str, params: &HashMap<String, Value>) -> String {
    let f = file.to_ascii_lowercase();
    let n = name_hint.to_ascii_lowercase();
    if f.contains("waterripple") || n.contains("waterripple") {
        return "waterripple".into();
    }
    if f.contains("lightshafts") || n.contains("lightshafts") {
        return "lightshafts".into();
    }
    if f.contains("gradient_fade")
        || n.contains("gradient fade")
        || (params.contains_key("fadeStart") && params.contains_key("startAlpha"))
    {
        return "gradient_fade".into();
    }
    if params.contains_key("起始颜色")
        || params.contains_key("结束颜色")
        || params.contains_key("colorstart")
        || (params.contains_key("渐变角度") && params.contains_key("效果不透明度"))
    {
        return "color_gradient".into();
    }
    if f.contains("waterwaves") || n.contains("waterwaves") {
        return "waterwaves".into();
    }
    if f.contains("scroll") {
        return "scroll".into();
    }
    if f.contains("shake") || f.contains("foliage") {
        return "shake".into();
    }
    if f.contains("pulse") {
        return "pulse".into();
    }
    "unknown".into()
}

/// Compiles a Wallpaper Engine `scene.pkg` binary into a self-contained 4K WebGL2 player bundle.
pub fn compile_scene_pkg(
    pkg_bytes: &[u8],
    output_dir: &Path,
    title_hint: Option<&str>,
    preview_image_bytes: Option<&[u8]>,
) -> Result<CompiledScene, ScenePkgError> {
    let entries = parse_pkg(pkg_bytes)?;
    let scene_entry = find_entry(&entries, "scene.json").ok_or(ScenePkgError::MissingSceneJson)?;
    let scene_val: Value = serde_json::from_slice(scene_entry.data)
        .map_err(|e| ScenePkgError::InvalidSceneJson(e.to_string()))?;

    let assets_dir = output_dir.join("assets");
    fs::create_dir_all(&assets_dir)?;

    let mut width = scene_val
        .pointer("/general/orthogonalprojection/width")
        .and_then(Value::as_u64)
        .unwrap_or(3840) as u32;
    let mut height = scene_val
        .pointer("/general/orthogonalprojection/height")
        .and_then(Value::as_u64)
        .unwrap_or(2160) as u32;
    if width == 0 || height == 0 {
        width = 3840;
        height = 2160;
    }

    let clear_vec = parse_vec(
        scene_val
            .pointer("/general/clearcolor")
            .and_then(Value::as_str),
        3,
        0.05,
    );
    let parallax = scene_val
        .pointer("/general/cameraparallax")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let parallax_amount = scene_val
        .pointer("/general/cameraparallaxamount")
        .and_then(Value::as_f64)
        .unwrap_or(0.5) as f32;

    let mut tex_cache: HashMap<String, (String, [u32; 2])> = HashMap::new();
    let mut tex_counter = 0usize;
    let mut font_cache: HashMap<String, CompiledFont> = HashMap::new();
    let mut font_counter = 0usize;
    let mut first_bg_png: Option<Vec<u8>> = None;

    let mut decode_and_save_tex = |tex_ref: &str| -> Option<(String, [u32; 2])> {
        let key = tex_ref.trim().replace('\\', "/").to_ascii_lowercase();
        if let Some(cached) = tex_cache.get(&key) {
            return Some(cached.clone());
        }
        let entry = find_tex_entry(&entries, tex_ref)?;
        let (png_bytes, w, h) = decode_tex_to_png(&entry.name, entry.data).ok()?;
        if first_bg_png.is_none() && w >= 1280 {
            first_bg_png = Some(png_bytes.clone());
        }
        let rel = format!("assets/tex_{tex_counter}.png");
        tex_counter += 1;
        fs::write(output_dir.join(&rel), &png_bytes).ok()?;
        let val = (rel, [w, h]);
        tex_cache.insert(key, val.clone());
        Some(val)
    };

    let raw_objects = scene_val
        .get("objects")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut compiled_objects = Vec::with_capacity(raw_objects.len());
    let mut compiled_particles: Vec<CompiledParticle> = Vec::new();
    let mut compiled_audio: Vec<CompiledAudio> = Vec::new();
    let mut audio_counter = 0usize;

    for obj in raw_objects {
        let visible = obj.get("visible").and_then(Value::as_bool).unwrap_or(true);
        let id = obj.get("id").and_then(Value::as_i64).unwrap_or(0);
        let parent = obj.get("parent").and_then(Value::as_i64);
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let origin_v = parse_vec(obj.get("origin").and_then(Value::as_str), 3, 0.0);
        let scale_v = parse_vec(obj.get("scale").and_then(Value::as_str), 3, 1.0);
        let angles_v = parse_vec(obj.get("angles").and_then(Value::as_str), 3, 0.0);
        let color_v = parse_vec(obj.get("color").and_then(Value::as_str), 3, 1.0);
        let alpha = obj.get("alpha").and_then(Value::as_f64).unwrap_or(1.0) as f32;

        let size = obj.get("size").and_then(Value::as_str).map(|s| {
            let v = parse_vec(Some(s), 2, 0.0);
            [v[0], v[1]]
        });

        let mut blending = "translucent".to_string();
        let mut texture: Option<String> = None;
        let mut texture_size: Option<[u32; 2]> = None;

        if let Some(model_path) = obj.get("image").and_then(Value::as_str) {
            if let Some(model_entry) = find_entry(&entries, model_path) {
                if let Ok(model_json) = serde_json::from_slice::<Value>(model_entry.data) {
                    if let Some(mat_path) = model_json.get("material").and_then(Value::as_str) {
                        if let Some(mat_entry) = find_entry(&entries, mat_path) {
                            if let Ok(mat_json) = serde_json::from_slice::<Value>(mat_entry.data) {
                                if let Some(pass) = mat_json
                                    .get("passes")
                                    .and_then(Value::as_array)
                                    .and_then(|a| a.first())
                                {
                                    if let Some(b) = pass.get("blending").and_then(Value::as_str) {
                                        blending = b.to_string();
                                    }
                                    if let Some(tex_name) = pass
                                        .get("textures")
                                        .and_then(Value::as_array)
                                        .and_then(|a| a.first())
                                        .and_then(Value::as_str)
                                    {
                                        if let Some((rel, dims)) = decode_and_save_tex(tex_name) {
                                            texture = Some(rel);
                                            texture_size = Some(dims);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut font_family: Option<String> = None;
        if let Some(font_path) = obj.get("font").and_then(Value::as_str) {
            let key = font_path.replace('\\', "/").to_ascii_lowercase();
            if let Some(existing) = font_cache.get(&key) {
                font_family = Some(existing.family.clone());
            } else if let Some(font_entry) = find_entry(&entries, font_path) {
                let ext = Path::new(&font_entry.name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("otf");
                let rel = format!("assets/font_{font_counter}.{ext}");
                let fam = format!("RWSceneFont_{font_counter}");
                font_counter += 1;
                if fs::write(output_dir.join(&rel), font_entry.data).is_ok() {
                    font_cache.insert(
                        key,
                        CompiledFont {
                            family: fam.clone(),
                            url: rel,
                        },
                    );
                    font_family = Some(fam);
                }
            }
        }

        let text_obj = obj.get("text");
        let text_value = text_obj
            .and_then(|t| t.get("value"))
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| text_obj.and_then(Value::as_str).map(ToString::to_string));
        let text_script = text_obj
            .and_then(|t| t.get("script"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let text_script_props = text_obj
            .and_then(|t| t.get("scriptproperties"))
            .cloned()
            .unwrap_or_else(|| Value::Object(Default::default()));

        let pointsize = obj.get("pointsize").and_then(Value::as_f64).unwrap_or(32.0) as f32;
        let horizontalalign = obj
            .get("horizontalalign")
            .and_then(Value::as_str)
            .unwrap_or("center")
            .to_string();
        let verticalalign = obj
            .get("verticalalign")
            .and_then(Value::as_str)
            .unwrap_or("center")
            .to_string();
        let padding_v = parse_vec(obj.get("padding").and_then(Value::as_str), 2, 0.0);
        let spacing_v = parse_vec(obj.get("spacing").and_then(Value::as_str), 2, 0.0);

        let mut compiled_effects = Vec::new();
        if let Some(effects_arr) = obj.get("effects").and_then(Value::as_array) {
            for eff in effects_arr {
                if eff.get("visible").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                let eff_file = eff.get("file").and_then(Value::as_str).unwrap_or("");
                let eff_name = eff.get("name").and_then(Value::as_str).unwrap_or("");
                let mut json_name = eff_name.to_string();
                if let Some(eff_entry) = find_entry(&entries, eff_file) {
                    if let Ok(ej) = serde_json::from_slice::<Value>(eff_entry.data) {
                        if let Some(n) = ej.get("name").and_then(Value::as_str) {
                            json_name = n.to_string();
                        }
                    }
                }

                let pass = eff
                    .get("passes")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first());
                let mut params: HashMap<String, Value> = HashMap::new();
                if let Some(csv) = pass
                    .and_then(|p| p.get("constantshadervalues"))
                    .and_then(Value::as_object)
                {
                    for (k, v) in csv {
                        params.insert(k.clone(), v.clone());
                    }
                }
                let mut combos: HashMap<String, i64> = HashMap::new();
                if let Some(cmb) = pass
                    .and_then(|p| p.get("combos"))
                    .and_then(Value::as_object)
                {
                    for (k, v) in cmb {
                        if let Some(n) = v.as_i64() {
                            combos.insert(k.clone(), n);
                        }
                    }
                }
                let mut textures: Vec<Option<String>> = Vec::new();
                if let Some(tex_arr) = pass
                    .and_then(|p| p.get("textures"))
                    .and_then(Value::as_array)
                {
                    for item in tex_arr {
                        if let Some(tex_ref) = item.as_str() {
                            textures.push(decode_and_save_tex(tex_ref).map(|(rel, _)| rel));
                        } else {
                            textures.push(None);
                        }
                    }
                }

                let kind = classify_effect(eff_file, &json_name, &params);
                compiled_effects.push(CompiledEffect {
                    kind,
                    textures,
                    params,
                    combos,
                });
            }
        }

        let kind = if texture.is_some() {
            "image"
        } else if text_value.is_some() || text_script.is_some() {
            "text"
        } else if !compiled_effects.is_empty() {
            "effect_quad"
        } else {
            "group"
        };

        let text_binding =
            classify_text_binding(text_script.as_deref(), text_value.as_deref(), &name);

        // Parse particle emitters if referenced by this object
        if visible {
            if let Some(particle_path) = obj.get("particle").and_then(Value::as_str) {
                if let Some(p_entry) = find_entry(&entries, particle_path) {
                    if let Ok(pj) = serde_json::from_slice::<Value>(p_entry.data) {
                        let mat_path = pj.get("material").and_then(Value::as_str).unwrap_or("");
                        let mut p_tex: Option<String> = None;
                        let mut p_tex_size: Option<[u32; 2]> = None;
                        let mut p_blend = "additive".to_string();
                        if !mat_path.is_empty() {
                            if let Some(me) = find_entry(&entries, mat_path) {
                                if let Ok(mj) = serde_json::from_slice::<Value>(me.data) {
                                    if let Some(pass) = mj
                                        .get("passes")
                                        .and_then(Value::as_array)
                                        .and_then(|a| a.first())
                                    {
                                        if let Some(b) =
                                            pass.get("blending").and_then(Value::as_str)
                                        {
                                            p_blend = b.to_string();
                                        }
                                        if let Some(tn) = pass
                                            .get("textures")
                                            .and_then(Value::as_array)
                                            .and_then(|a| a.first())
                                            .and_then(Value::as_str)
                                        {
                                            if let Some((rel, dims)) = decode_and_save_tex(tn) {
                                                p_tex = Some(rel);
                                                p_tex_size = Some(dims);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let rate = pj
                            .pointer("/emitter/0/rate")
                            .and_then(Value::as_f64)
                            .unwrap_or(18.0) as f32;
                        let lifetime = pj
                            .pointer("/initializer/0/max")
                            .and_then(Value::as_f64)
                            .unwrap_or(4.5) as f32;
                        let size_min = pj
                            .pointer("/initializer/1/min")
                            .and_then(Value::as_f64)
                            .unwrap_or(8.0) as f32;
                        let size_max = pj
                            .pointer("/initializer/1/max")
                            .and_then(Value::as_f64)
                            .unwrap_or(24.0) as f32;
                        let grav_v = parse_vec(
                            pj.pointer("/operator/0/gravity").and_then(Value::as_str),
                            2,
                            -45.0,
                        );
                        let clamped_rate = if rate.is_finite() {
                            rate.clamp(1.0, 120.0)
                        } else {
                            18.0
                        };
                        let clamped_lifetime = if lifetime.is_finite() {
                            lifetime.clamp(0.5, 20.0)
                        } else {
                            4.5
                        };
                        let clamped_size_min = if size_min.is_finite() {
                            size_min.clamp(2.0, 160.0)
                        } else {
                            8.0
                        };
                        let clamped_size_max = if size_max.is_finite() {
                            size_max.clamp(clamped_size_min, 220.0)
                        } else {
                            clamped_size_min.max(24.0)
                        };
                        let clamped_alpha = if alpha.is_finite() {
                            alpha.clamp(0.05, 1.0)
                        } else {
                            1.0
                        };
                        compiled_particles.push(CompiledParticle {
                            name: name.clone(),
                            texture: p_tex,
                            texture_size: p_tex_size,
                            rate: clamped_rate,
                            lifetime: clamped_lifetime,
                            speed_min: 18.0,
                            speed_max: 72.0,
                            gravity: [grav_v[0], grav_v[1]],
                            size_min: clamped_size_min,
                            size_max: clamped_size_max,
                            alpha: clamped_alpha,
                            color: [color_v[0], color_v[1], color_v[2]],
                            blending: p_blend,
                            emitter_origin: [origin_v[0], origin_v[1]],
                            emitter_size: size.unwrap_or([width as f32, height as f32]),
                        });
                    }
                }
            }
        }

        // Extract embedded audio tracks if referenced by this object
        if visible {
            let mut sound_refs: Vec<String> = Vec::new();
            if let Some(s) = obj.get("sound").and_then(Value::as_str) {
                sound_refs.push(s.to_string());
            } else if let Some(arr) = obj.get("sound").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        sound_refs.push(s.to_string());
                    }
                }
            }
            if let Some(arr) = obj.get("sounds").and_then(Value::as_array) {
                for item in arr {
                    if let Some(s) = item.as_str() {
                        sound_refs.push(s.to_string());
                    }
                }
            }
            for sref in sound_refs {
                if let Some(ae) = find_entry(&entries, &sref) {
                    let ext = Path::new(&ae.name)
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("mp3");
                    let rel = format!("assets/audio_{audio_counter}.{ext}");
                    audio_counter += 1;
                    if fs::write(output_dir.join(&rel), ae.data).is_ok() {
                        compiled_audio.push(CompiledAudio {
                            url: rel,
                            volume: obj.get("volume").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                            loop_audio: true,
                        });
                    }
                }
            }
        }

        compiled_objects.push(CompiledObject {
            id,
            parent,
            kind: kind.to_string(),
            name,
            visible,
            origin: [origin_v[0], origin_v[1], origin_v[2]],
            size,
            scale: [scale_v[0], scale_v[1], scale_v[2]],
            angles: [angles_v[0], angles_v[1], angles_v[2]],
            alpha,
            color: [color_v[0], color_v[1], color_v[2]],
            blending,
            texture,
            texture_size,
            font_family,
            pointsize,
            horizontalalign,
            verticalalign,
            padding: [padding_v[0], padding_v[1]],
            spacing: [spacing_v[0], spacing_v[1]],
            text_value,
            text_script,
            text_script_props,
            text_binding,
            effects: compiled_effects,
        });
    }

    let has_clock = compiled_objects.iter().any(|o| {
        o.visible
            && o.text_binding
                .as_deref()
                .is_some_and(|b| b.starts_with("time_"))
    });

    let bundle = CompiledSceneBundle {
        width,
        height,
        clear_color: [clear_vec[0], clear_vec[1], clear_vec[2]],
        parallax,
        parallax_amount,
        has_clock,
        fonts: font_cache.into_values().collect(),
        objects: compiled_objects,
        particles: compiled_particles,
        audio: compiled_audio,
    };

    let bundle_json = serde_json::to_string(&bundle)
        .map_err(|e| ScenePkgError::InvalidSceneJson(e.to_string()))?;
    fs::write(output_dir.join("scene_bundle.json"), bundle_json)?;

    // Write preview thumbnail (480x270 JPEG)
    let preview_thumb = output_dir.join("preview_thumb.jpg");
    let preview_source = preview_image_bytes.or(first_bg_png.as_deref());
    if let Some(raw_img) = preview_source {
        if let Ok(decoded) = decode_image_with_limits("preview_thumb", raw_img) {
            let thumb = decoded.resize_to_fill(480, 270, FilterType::Triangle);
            let _ = thumb.save_with_format(&preview_thumb, ImageFormat::Jpeg);
        }
    }

    let title = title_hint
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("4K Live Scene")
        .to_string();

    let meta = serde_json::json!({
        "kind": "scene",
        "width": width,
        "height": height,
        "title": title,
        "has_clock": has_clock,
        "preview": "preview_thumb.jpg"
    });
    fs::write(
        output_dir.join("scene_meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    )?;

    let index_html = write_scene_html_wrapper(output_dir)?;

    Ok(CompiledScene {
        index_html,
        preview_thumb,
        width,
        height,
        title,
    })
}

/// Writes the `index.html` and `scene_player.js` runtime wrapper into a scene directory.
pub fn write_scene_html_wrapper(output_dir: &Path) -> std::io::Result<PathBuf> {
    let index_html = output_dir.join("index.html");
    fs::write(&index_html, SCENE_INDEX_HTML)?;
    fs::write(output_dir.join("scene_player.js"), SCENE_PLAYER_JS)?;
    Ok(index_html)
}

const SCENE_INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src 'none'; object-src 'none';">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>RustWallpaper 4K Scene</title>
  <style>
    * { box-sizing: border-box; margin: 0; padding: 0; }
    html, body {
      width: 100%;
      height: 100%;
      overflow: hidden;
      background: #0A0B0E;
      user-select: none;
    }
    canvas#scene-canvas {
      display: block;
      width: 100vw;
      height: 100vh;
    }
  </style>
</head>
<body>
  <canvas id="scene-canvas"></canvas>
  <script src="scene_player.js"></script>
</body>
</html>
"#;

const SCENE_PLAYER_JS: &str = r##"(() => {
  "use strict";

  // --- Wallpaper Engine SceneScript Shim ---
  class Vec2 {
    constructor(x = 0, y = 0) { this.x = Number(x) || 0; this.y = Number(y) || 0; }
    copy() { return new Vec2(this.x, this.y); }
    add(v) { return new Vec2(this.x + v.x, this.y + v.y); }
    subtract(v) { return new Vec2(this.x - v.x, this.y - v.y); }
    multiply(s) { return typeof s === "number" ? new Vec2(this.x * s, this.y * s) : new Vec2(this.x * s.x, this.y * s.y); }
    length() { return Math.hypot(this.x, this.y); }
    normalize() { const l = this.length() || 1; return new Vec2(this.x / l, this.y / l); }
  }
  class Vec3 {
    constructor(x = 0, y = 0, z = 0) { this.x = Number(x) || 0; this.y = Number(y) || 0; this.z = Number(z) || 0; }
    copy() { return new Vec3(this.x, this.y, this.z); }
    add(v) { return new Vec3(this.x + v.x, this.y + v.y, this.z + v.z); }
    subtract(v) { return new Vec3(this.x - v.x, this.y - v.y, this.z - v.z); }
    multiply(s) { return typeof s === "number" ? new Vec3(this.x * s, this.y * s, this.z * s) : new Vec3(this.x * s.x, this.y * s.y, this.z * s.z); }
    length() { return Math.hypot(this.x, this.y, this.z); }
    normalize() { const l = this.length() || 1; return new Vec3(this.x / l, this.y / l, this.z / l); }
  }

  function evaluateTextBinding(obj) {
    const now = new Date();
    const pad2 = (n) => String(n).padStart(2, "0");
    const h24 = now.getHours();
    const m = now.getMinutes();
    const s = now.getSeconds();
    switch (obj.text_binding) {
      case "time_hhmmss":
        return `${pad2(h24)}:${pad2(m)}:${pad2(s)}`;
      case "time_hhmm":
        return `${pad2(h24)}:${pad2(m)}`;
      case "time_hh":
        return pad2(h24);
      case "time_mm":
        return pad2(m);
      case "time_ss":
        return pad2(s);
      case "weekday":
        return now.toLocaleDateString(undefined, { weekday: "long" });
      case "date":
        return now.toLocaleDateString();
      case "ampm":
        return h24 >= 12 ? "PM" : "AM";
      default:
        return obj.text_value || "";
    }
  }

  // --- WebGL2 Shader Library ---
  const BASE_VERT = `#version 300 es
    precision highp float;
    layout(location = 0) in vec2 a_pos;
    layout(location = 1) in vec2 a_uv;
    uniform vec4 u_rect;      // x, y (bottom-left px), w, h in scene coords
    uniform vec2 u_scene;     // scene width, height
    uniform vec2 u_cover;     // cover scale x, y
    uniform float u_angle;    // Z rotation radians
    uniform vec2 u_parallax;  // parallax offset
    out vec2 v_uv;
    void main() {
      vec2 centered = (a_pos - 0.5) * u_rect.zw;
      float c = cos(u_angle);
      float s = sin(u_angle);
      vec2 rot = vec2(centered.x * c - centered.y * s, centered.x * s + centered.y * c);
      vec2 world = u_rect.xy + u_rect.zw * 0.5 + rot + u_parallax;
      vec2 ndc = (world / u_scene) * 2.0 - 1.0;
      ndc *= u_cover;
      gl_Position = vec4(ndc, 0.0, 1.0);
      v_uv = a_uv;
    }
  `;

  const QUAD_FRAG = `#version 300 es
    precision highp float;
    in vec2 v_uv;
    uniform sampler2D u_tex0;
    uniform vec3 u_color;
    uniform float u_alpha;
    out vec4 outColor;
    void main() {
      vec4 c = texture(u_tex0, v_uv);
      outColor = vec4(c.rgb * u_color, c.a * u_alpha);
    }
  `;

  const WATERRIPPLE_FRAG = `#version 300 es
    precision highp float;
    in vec2 v_uv;
    uniform sampler2D u_tex0;
    uniform sampler2D u_mask;
    uniform sampler2D u_normal;
    uniform float u_hasMask;
    uniform float u_time;
    uniform float u_speed;
    uniform float u_scale;
    uniform float u_strength;
    uniform float u_ratio;
    uniform float u_scrollSpeed;
    uniform float u_direction;
    uniform vec2 u_res0;
    uniform vec3 u_color;
    uniform float u_alpha;
    out vec4 outColor;

    vec2 rot2(vec2 v, float a) {
      float c = cos(a), s = sin(a);
      return vec2(v.x * c - v.y * s, v.x * s + v.y * c);
    }

    void main() {
      float mask = u_hasMask > 0.5 ? texture(u_mask, v_uv).r : 1.0;
      vec2 scroll = rot2(vec2(0.0, 1.0), u_direction) * u_scrollSpeed * u_scrollSpeed * u_time;
      vec2 uv1 = v_uv + u_time * u_speed * u_speed + scroll;
      vec2 uv2 = v_uv * 1.333 - u_time * u_speed * u_speed + scroll;
      float aspect = u_res0.x / max(1.0, u_res0.y);
      uv1 = vec2(uv1.x * aspect * u_scale, uv1.y * u_scale * u_ratio);
      uv2 = vec2(uv2.x * aspect * u_scale, uv2.y * u_scale * u_ratio);
      vec3 n1 = texture(u_normal, uv1).xyz * 2.0 - 1.0;
      vec3 n2 = texture(u_normal, uv2).xyz * 2.0 - 1.0;
      vec2 normalXY = normalize(vec3(n1.xy + n2.xy, max(0.01, n1.z))).xy;
      vec2 dispUV = clamp(v_uv + normalXY * u_strength * u_strength * mask, 0.001, 0.999);
      vec4 c = texture(u_tex0, dispUV);
      outColor = vec4(c.rgb * u_color, c.a * u_alpha);
    }
  `;

  const TEXT_FX_FRAG = `#version 300 es
    precision highp float;
    in vec2 v_uv;
    uniform sampler2D u_tex0;
    uniform vec3 u_color;
    uniform float u_alpha;
    // Color gradient params
    uniform float u_hasGrad;
    uniform vec3 u_gradStart;
    uniform vec3 u_gradEnd;
    uniform float u_gradAngle;
    uniform float u_gradScale;
    uniform float u_gradOffset;
    uniform float u_gradOpacity;
    // Gradient alpha fade params
    uniform float u_hasFade;
    uniform float u_fadeAngle;
    uniform float u_fadeStart;
    uniform float u_fadeEnd;
    uniform float u_startAlpha;
    uniform float u_endAlpha;
    out vec4 outColor;
    void main() {
      vec4 c = texture(u_tex0, v_uv);
      c.rgb *= u_color;
      c.a *= u_alpha;
      if (u_hasGrad > 0.5) {
        float rad = u_gradAngle * 0.0174532925;
        vec2 dir = vec2(cos(rad), sin(rad));
        float t = clamp(dot(v_uv - vec2(0.5), dir) / max(0.05, u_gradScale) + u_gradOffset, 0.0, 1.0);
        vec3 gcol = mix(u_gradStart, u_gradEnd, t);
        c.rgb = mix(c.rgb, gcol, u_gradOpacity);
      }
      if (u_hasFade > 0.5) {
        float rad = u_fadeAngle * 0.0174532925;
        vec2 dir = vec2(cos(rad), sin(rad));
        float proj = dot(v_uv - vec2(0.5), dir) + 0.5;
        float t = smoothstep(min(u_fadeStart, u_fadeEnd), max(u_fadeStart, u_fadeEnd), proj);
        if (u_fadeStart > u_fadeEnd) t = 1.0 - t;
        c.a *= mix(u_startAlpha, u_endAlpha, t);
      }
      outColor = c;
    }
  `;

  const LIGHTSHAFTS_FRAG = `#version 300 es
    precision highp float;
    in vec2 v_uv;
    uniform float u_time;
    uniform int u_rayMode;
    uniform vec2 u_center;
    uniform vec2 u_scale;
    uniform vec2 u_feather;
    uniform float u_radius;
    uniform float u_smoothness;
    uniform float u_speed;
    uniform float u_intensity;
    uniform float u_exponent;
    uniform vec3 u_colorStart;
    uniform vec3 u_colorEnd;
    uniform float u_startAngle;
    uniform float u_endAngle;
    out vec4 outColor;

    float hash21(vec2 p) {
      p = fract(p * vec2(123.34, 456.21));
      p += dot(p, p + 45.32);
      return fract(p.x * p.y);
    }
    float vnoise(vec2 p) {
      vec2 i = floor(p);
      vec2 f = fract(p);
      f = f * f * (3.0 - 2.0 * f);
      float a = hash21(i);
      float b = hash21(i + vec2(1.0, 0.0));
      float c = hash21(i + vec2(0.0, 1.0));
      float d = hash21(i + vec2(1.0, 1.0));
      return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    }

    void main() {
      vec2 fx = v_uv;
      float mask = 1.0;
      vec2 shapeScale = u_scale;
      float refY = fx.y;

      if (u_rayMode == 1) {
        vec2 d = fx - u_center;
        fx.x = atan(d.y, d.x) / 6.2831853 + 0.5;
        fx.y = smoothstep(u_radius, 1.0, length(d) * 2.0);
        refY = fx.y;
        shapeScale.x *= 4.0;
        mask *= smoothstep(-0.0001 + u_startAngle, u_startAngle + max(0.001, u_feather.x), fx.x);
        mask *= smoothstep(u_endAngle + 0.0001, u_endAngle - max(0.001, u_feather.x), fx.x);
        mask *= smoothstep(0.5001, 0.5 - max(0.001, u_feather.y), abs(fx.y - 0.5));
      } else {
        mask *= smoothstep(0.5001, 0.5 - max(0.001, u_feather.x), abs(fx.x - 0.5));
        mask *= smoothstep(0.5001, 0.5 - max(0.001, u_feather.y), abs(fx.y - 0.5));
      }

      float grad = 1.0 - refY;
      mask *= grad;

      vec2 uv1 = fx * vec2(8.0 * shapeScale.x, 1.2 * shapeScale.y) + u_time * u_speed * vec2(0.18, 0.02);
      vec2 uv2 = fx * vec2(11.0 * shapeScale.x, 2.0 * shapeScale.y) - u_time * u_speed * vec2(0.26, 0.04);
      float n = vnoise(uv1) * vnoise(uv2);
      n = pow(max(0.0, n), max(0.1, u_exponent));
      n = smoothstep((1.0 - u_smoothness) * 0.25, 0.28 + u_smoothness * 0.65, n);
      vec3 col = mix(u_colorStart, u_colorEnd, refY) * u_intensity;
      float a = clamp(n * mask * 0.45, 0.0, 0.85);
      outColor = vec4(col * a, a);
    }
  `;

  function compileShader(gl, type, src) {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
      console.error("Shader compile error:", gl.getShaderInfoLog(s));
    }
    return s;
  }

  function createProgram(gl, vertSrc, fragSrc) {
    const p = gl.createProgram();
    gl.attachShader(p, compileShader(gl, gl.VERTEX_SHADER, vertSrc));
    gl.attachShader(p, compileShader(gl, gl.FRAGMENT_SHADER, fragSrc));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
      console.error("Program link error:", gl.getProgramInfoLog(p));
    }
    return p;
  }

  function parseColorVec(val, fallback = [1, 1, 1]) {
    if (typeof val !== "string") return fallback;
    const parts = val.trim().split(/\s+/).map(Number);
    if (parts.length >= 3 && parts.every(Number.isFinite)) {
      return [parts[0], parts[1], parts[2]];
    }
    return fallback;
  }

  function loadImage(url) {
    return new Promise((resolve, reject) => {
      const img = new Image();
      img.onload = () => resolve(img);
      img.onerror = reject;
      img.src = url;
    });
  }

  function createTexture(gl, source, repeat = false) {
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, repeat ? gl.REPEAT : gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, repeat ? gl.REPEAT : gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    return tex;
  }

  function computeWorldTransforms(objects) {
    const byId = new Map();
    for (const obj of objects) byId.set(obj.id, obj);
    const cache = new Map();

    function resolve(obj) {
      if (cache.has(obj.id)) return cache.get(obj.id);
      const ox = obj.origin[0], oy = obj.origin[1];
      const sx = obj.scale[0], sy = obj.scale[1];
      const ang = (obj.angles[2] || 0) * Math.PI / 180;
      if (obj.parent != null && byId.has(obj.parent)) {
        const p = resolve(byId.get(obj.parent));
        const c = Math.cos(p.angle), s = Math.sin(p.angle);
        const rx = (ox * p.sx) * c - (oy * p.sy) * s;
        const ry = (ox * p.sx) * s + (oy * p.sy) * c;
        const res = {
          x: p.x + rx,
          y: p.y + ry,
          sx: p.sx * sx,
          sy: p.sy * sy,
          angle: p.angle + ang,
        };
        cache.set(obj.id, res);
        return res;
      }
      const res = { x: ox, y: oy, sx, sy, angle: ang };
      cache.set(obj.id, res);
      return res;
    }

    for (const obj of objects) resolve(obj);
    return cache;
  }

  function renderTextToCanvas(obj, state) {
    const baseW = Math.max(64, Math.ceil((obj.size && obj.size[0]) || 600));
    const baseH = Math.max(64, Math.ceil((obj.size && obj.size[1]) || 300));
    const ss = 2; // 2x supersampling for ultra-sharp 4K italic fonts
    if (!state.canvas) {
      state.canvas = document.createElement("canvas");
      state.ctx = state.canvas.getContext("2d");
    }
    const canvas = state.canvas;
    const ctx = state.ctx;
    if (canvas.width !== baseW * ss || canvas.height !== baseH * ss) {
      canvas.width = baseW * ss;
      canvas.height = baseH * ss;
    }
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.save();
    ctx.scale(ss, ss);

    const fontPx = Math.max(12, (obj.pointsize || 32) * 3.85);
    const family = obj.font_family ? `"${obj.font_family}", sans-serif` : "sans-serif";
    ctx.font = `900 italic ${fontPx}px ${family}`;
    ctx.fillStyle = "#ffffff";
    ctx.textBaseline = "middle";
    ctx.textAlign = obj.horizontalalign === "left" ? "left" : obj.horizontalalign === "right" ? "right" : "center";

    const tx = obj.horizontalalign === "left" ? 8 : obj.horizontalalign === "right" ? baseW - 8 : baseW * 0.5;
    const ty = baseH * 0.5;
    ctx.fillText(state.currentText || "", tx, ty);
    ctx.restore();
    return { canvas, baseW, baseH };
  }

  async function main() {
    const resp = await fetch("scene_bundle.json", { cache: "no-store" });
    const scene = await resp.json();

    // Load @font-face rules
    if (Array.isArray(scene.fonts) && scene.fonts.length > 0) {
      const style = document.createElement("style");
      style.textContent = scene.fonts
        .map((f) => `@font-face { font-family: "${f.family}"; src: url("${f.url}"); font-display: swap; }`)
        .join("\n");
      document.head.appendChild(style);
      await Promise.allSettled(
        scene.fonts.map((f) => new FontFace(f.family, `url("${f.url}")`).load().then((ff) => document.fonts.add(ff)))
      );
      await document.fonts.ready;
    }

    const canvas = document.getElementById("scene-canvas");
    const gl = canvas.getContext("webgl2", { alpha: false, antialias: true, powerPreference: "high-performance" });
    if (!gl) return;

    // Unit quad VAO
    const quadVao = gl.createVertexArray();
    gl.bindVertexArray(quadVao);
    const vbo = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
    gl.bufferData(
      gl.ARRAY_BUFFER,
      new Float32Array([
        0, 0, 0, 0,
        1, 0, 1, 0,
        0, 1, 0, 1,
        1, 1, 1, 1,
      ]),
      gl.STATIC_DRAW
    );
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 16, 0);
    gl.enableVertexAttribArray(1);
    gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 16, 8);

    const progQuad = createProgram(gl, BASE_VERT, QUAD_FRAG);
    const progRipple = createProgram(gl, BASE_VERT, WATERRIPPLE_FRAG);
    const progTextFx = createProgram(gl, BASE_VERT, TEXT_FX_FRAG);
    const progLightshafts = createProgram(gl, BASE_VERT, LIGHTSHAFTS_FRAG);

    // Load textures for images & effects
    const texUrls = new Set();
    for (const obj of scene.objects) {
      if (obj.texture) texUrls.add(obj.texture);
      for (const eff of obj.effects || []) {
        for (const t of eff.textures || []) {
          if (t) texUrls.add(t);
        }
      }
    }
    const glTextures = new Map();
    await Promise.all(
      Array.from(texUrls).map(async (url) => {
        try {
          const img = await loadImage(url);
          const isNormal = url.toLowerCase().includes("tex_2") || url.toLowerCase().includes("normal");
          glTextures.set(url, { tex: createTexture(gl, img, true), w: img.width, h: img.height });
          void isNormal;
        } catch (_) {}
      })
    );

    const worldTransforms = computeWorldTransforms(scene.objects);
    const textStates = new Map();
    for (const obj of scene.objects) {
      if (obj.kind === "text") {
        const initial = evaluateTextBinding(obj);
        const st = { currentText: initial, lastText: null, tex: null, canvas: null, ctx: null };
        textStates.set(obj.id, st);
      }
    }

    let mouseX = 0.5, mouseY = 0.5;
    if (scene.parallax) {
      window.addEventListener("mousemove", (e) => {
        mouseX = e.clientX / Math.max(1, window.innerWidth);
        mouseY = e.clientY / Math.max(1, window.innerHeight);
      });
    }

    function resize() {
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      const w = Math.max(1, Math.floor(window.innerWidth * dpr));
      const h = Math.max(1, Math.floor(window.innerHeight * dpr));
      if (canvas.width !== w || canvas.height !== h) {
        canvas.width = w;
        canvas.height = h;
      }
    }
    window.addEventListener("resize", resize);
    resize();

    let lastScriptTick = 0;
    const startTime = performance.now();

    function setCommonUniforms(prog, rect, angle, cover, pxOffset) {
      gl.uniform4f(gl.getUniformLocation(prog, "u_rect"), rect[0], rect[1], rect[2], rect[3]);
      gl.uniform2f(gl.getUniformLocation(prog, "u_scene"), scene.width, scene.height);
      gl.uniform2f(gl.getUniformLocation(prog, "u_cover"), cover[0], cover[1]);
      gl.uniform1f(gl.getUniformLocation(prog, "u_angle"), angle);
      gl.uniform2f(gl.getUniformLocation(prog, "u_parallax"), pxOffset[0], pxOffset[1]);
    }

    function frame(now) {
      resize();
      const elapsed = (now - startTime) * 0.001;

      // Update live SceneScripts every 250ms
      if (now - lastScriptTick >= 250) {
        lastScriptTick = now;
        for (const obj of scene.objects) {
          if (obj.kind !== "text") continue;
          const st = textStates.get(obj.id);
          if (!st) continue;
          if (obj.text_binding) {
            st.currentText = evaluateTextBinding(obj);
          }
          if (st.currentText !== st.lastText || !st.tex) {
            st.lastText = st.currentText;
            const { canvas: tc } = renderTextToCanvas(obj, st);
            if (!st.tex) {
              st.tex = createTexture(gl, tc, false);
            } else {
              gl.bindTexture(gl.TEXTURE_2D, st.tex);
              gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
              gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, tc);
            }
          }
        }
      }

      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.clearColor(scene.clear_color[0], scene.clear_color[1], scene.clear_color[2], 1.0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND);
      gl.bindVertexArray(quadVao);

      const sceneAspect = scene.width / Math.max(1, scene.height);
      const viewAspect = canvas.width / Math.max(1, canvas.height);
      const cover = viewAspect > sceneAspect
        ? [1.0, viewAspect / sceneAspect]
        : [sceneAspect / viewAspect, 1.0];

      const pxOffset = scene.parallax
        ? [(0.5 - mouseX) * 40 * scene.parallax_amount, (mouseY - 0.5) * 40 * scene.parallax_amount]
        : [0, 0];

      for (const obj of scene.objects) {
        if (!obj.visible) continue;
        const wt = worldTransforms.get(obj.id);
        if (!wt) continue;

        if (obj.kind === "image" && obj.texture) {
          const texInfo = glTextures.get(obj.texture);
          if (!texInfo) continue;

          const baseW = (obj.size && obj.size[0]) || texInfo.w;
          const baseH = (obj.size && obj.size[1]) || texInfo.h;
          const w = baseW * wt.sx;
          const h = baseH * wt.sy;
          const rect = [wt.x - w * 0.5, wt.y - h * 0.5, w, h];

          gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);

          const ripple = (obj.effects || []).find((e) => e.kind === "waterripple");
          if (ripple) {
            gl.useProgram(progRipple);
            setCommonUniforms(progRipple, rect, wt.angle, cover, pxOffset);
            gl.activeTexture(gl.TEXTURE0);
            gl.bindTexture(gl.TEXTURE_2D, texInfo.tex);
            gl.uniform1i(gl.getUniformLocation(progRipple, "u_tex0"), 0);

            const maskUrl = ripple.textures && ripple.textures[1];
            const maskInfo = maskUrl ? glTextures.get(maskUrl) : null;
            if (maskInfo) {
              gl.activeTexture(gl.TEXTURE1);
              gl.bindTexture(gl.TEXTURE_2D, maskInfo.tex);
              gl.uniform1i(gl.getUniformLocation(progRipple, "u_mask"), 1);
              gl.uniform1f(gl.getUniformLocation(progRipple, "u_hasMask"), 1.0);
            } else {
              gl.uniform1f(gl.getUniformLocation(progRipple, "u_hasMask"), 0.0);
            }

            const normUrl = ripple.textures && ripple.textures[2];
            const normInfo = normUrl ? glTextures.get(normUrl) : null;
            gl.activeTexture(gl.TEXTURE2);
            gl.bindTexture(gl.TEXTURE_2D, normInfo ? normInfo.tex : texInfo.tex);
            gl.uniform1i(gl.getUniformLocation(progRipple, "u_normal"), 2);

            const p = ripple.params || {};
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_time"), elapsed);
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_speed"), Number(p.animationspeed ?? 0.15));
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_scale"), Number(p.scale ?? 1.0));
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_strength"), Number(p.ripplestrength ?? 0.1));
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_ratio"), Number(p.ratio ?? 1.0));
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_scrollSpeed"), Number(p.scrollspeed ?? 0.0));
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_direction"), Number(p.scrolldirection ?? 0.0));
            gl.uniform2f(gl.getUniformLocation(progRipple, "u_res0"), texInfo.w, texInfo.h);
            gl.uniform3f(gl.getUniformLocation(progRipple, "u_color"), obj.color[0], obj.color[1], obj.color[2]);
            gl.uniform1f(gl.getUniformLocation(progRipple, "u_alpha"), obj.alpha);
            gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
          } else {
            gl.useProgram(progQuad);
            setCommonUniforms(progQuad, rect, wt.angle, cover, pxOffset);
            gl.activeTexture(gl.TEXTURE0);
            gl.bindTexture(gl.TEXTURE_2D, texInfo.tex);
            gl.uniform1i(gl.getUniformLocation(progQuad, "u_tex0"), 0);
            gl.uniform3f(gl.getUniformLocation(progQuad, "u_color"), obj.color[0], obj.color[1], obj.color[2]);
            gl.uniform1f(gl.getUniformLocation(progQuad, "u_alpha"), obj.alpha);
            gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
          }
        } else if (obj.kind === "text") {
          const st = textStates.get(obj.id);
          if (!st || !st.tex) continue;

          const baseW = (obj.size && obj.size[0]) || 600;
          const baseH = (obj.size && obj.size[1]) || 300;
          const w = baseW * wt.sx;
          const h = baseH * wt.sy;
          const rect = [wt.x - w * 0.5, wt.y - h * 0.5, w, h];

          gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
          gl.useProgram(progTextFx);
          setCommonUniforms(progTextFx, rect, wt.angle, cover, pxOffset);
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, st.tex);
          gl.uniform1i(gl.getUniformLocation(progTextFx, "u_tex0"), 0);
          gl.uniform3f(gl.getUniformLocation(progTextFx, "u_color"), obj.color[0], obj.color[1], obj.color[2]);
          gl.uniform1f(gl.getUniformLocation(progTextFx, "u_alpha"), obj.alpha);

          const grad = (obj.effects || []).find((e) => e.kind === "color_gradient");
          if (grad) {
            const p = grad.params || {};
            const cStart = parseColorVec(p["起始颜色"] ?? p.colorstart, [0.04, 0.79, 0.85]);
            const cEnd = parseColorVec(p["结束颜色"] ?? p.colorend, [0.98, 0.96, 0.91]);
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_hasGrad"), 1.0);
            gl.uniform3f(gl.getUniformLocation(progTextFx, "u_gradStart"), cStart[0], cStart[1], cStart[2]);
            gl.uniform3f(gl.getUniformLocation(progTextFx, "u_gradEnd"), cEnd[0], cEnd[1], cEnd[2]);
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_gradAngle"), Number(p["渐变角度"] ?? p.angle ?? 90));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_gradScale"), Number(p["渐变缩放"] ?? p.scale ?? 1));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_gradOffset"), Number(p["中心偏移"] ?? p.offset ?? 0.5));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_gradOpacity"), Number(p["效果不透明度"] ?? p.opacity ?? 1));
          } else {
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_hasGrad"), 0.0);
          }

          const fade = (obj.effects || []).find((e) => e.kind === "gradient_fade");
          if (fade) {
            const p = fade.params || {};
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_hasFade"), 1.0);
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_fadeAngle"), Number(p.angle ?? 90));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_fadeStart"), Number(p.fadeStart ?? 0));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_fadeEnd"), Number(p.fadeEnd ?? 1));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_startAlpha"), Number(p.startAlpha ?? 1));
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_endAlpha"), Number(p.endAlpha ?? 0));
          } else {
            gl.uniform1f(gl.getUniformLocation(progTextFx, "u_hasFade"), 0.0);
          }

          gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
        } else if (obj.kind === "effect_quad") {
          const ls = (obj.effects || []).find((e) => e.kind === "lightshafts");
          if (ls) {
            const w = ((obj.size && obj.size[0]) || scene.width) * (wt.sx < 0.35 ? 1.0 : wt.sx);
            const h = ((obj.size && obj.size[1]) || scene.height) * (wt.sy < 0.35 ? 1.0 : wt.sy);
            const rect = [wt.x - w * 0.5, wt.y - h * 0.5, w, h];

            gl.blendFunc(gl.ONE, gl.ONE);
            gl.useProgram(progLightshafts);
            setCommonUniforms(progLightshafts, rect, wt.angle, cover, pxOffset);
            const p = ls.params || {};
            const cStart = parseColorVec(p.colorastart, [1, 1, 1]);
            const cEnd = parseColorVec(p.colorend, [0.44, 0.89, 1.0]);
            const sc = parseColorVec(p.rayscale, [0.66, 1.01, 0]).slice(0, 2);
            const ft = parseColorVec(p.rayfeather, [0.01, 0.07, 0]).slice(0, 2);
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_time"), elapsed);
            gl.uniform1i(gl.getUniformLocation(progLightshafts, "u_rayMode"), (ls.combos && ls.combos.RAYMODE) ?? 1);
            gl.uniform2f(gl.getUniformLocation(progLightshafts, "u_center"), 0.5, 0.5);
            gl.uniform2f(gl.getUniformLocation(progLightshafts, "u_scale"), sc[0], sc[1]);
            gl.uniform2f(gl.getUniformLocation(progLightshafts, "u_feather"), ft[0], ft[1]);
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_radius"), Number(p.rayradius ?? 0.14));
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_smoothness"), Number(p.raysmoothness ?? 0.6));
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_speed"), Number(p.rayspeed ?? 0.39));
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_intensity"), Number(p.colorwintensity ?? 1.0));
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_exponent"), Number(p.colorwexponent ?? 1.12));
            gl.uniform3f(gl.getUniformLocation(progLightshafts, "u_colorStart"), cStart[0], cStart[1], cStart[2]);
            gl.uniform3f(gl.getUniformLocation(progLightshafts, "u_colorEnd"), cEnd[0], cEnd[1], cEnd[2]);
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_startAngle"), Number(p.rayzstartangle ?? 0.0));
            gl.uniform1f(gl.getUniformLocation(progLightshafts, "u_endAngle"), Number(p.rayzzendangle ?? 1.0));
            gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
          }
        }
      }

      if (!document.hidden) {
        requestAnimationFrame(frame);
      }
    }

    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) {
        requestAnimationFrame(frame);
      }
    });

    if (!document.hidden) {
      requestAnimationFrame(frame);
    }
  }

  void main();
})();
"##;

/// Returns `true` if `dir` looks like a DesktopHut-style 2.5D WebGL bundle
/// (`data.js` + `engine.js` + `wallpaper.js`) that can be converted to a native
/// OpenGL 3.3 `NativeScenePlayer` scene bundle with zero Chromium RAM overhead.
pub fn is_desktophut_web_bundle(dir: &Path) -> bool {
    dir.join("data.js").is_file()
        && dir.join("engine.js").is_file()
        && dir.join("wallpaper.js").is_file()
}

/// Features detected inside a DesktopHut-style web bundle that can be rendered
/// natively by `NativeScenePlayer` (without running Chromium).
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedSceneFeatures {
    pub has_clock: bool,
    pub has_date: bool,
    pub has_seconds: bool,
    pub clock_pos: String,
    pub clock_size: f32,
}

impl Default for DetectedSceneFeatures {
    fn default() -> Self {
        Self {
            has_clock: false,
            has_date: false,
            has_seconds: false,
            clock_pos: "top".to_string(),
            clock_size: 1.0,
        }
    }
}

/// Scans `wallpaper.js`, `engine.js`, and `index.html` for built-in clock/date options
/// so `NativeScenePlayer` can recreate them natively across any DesktopHut-style scene.
pub fn detect_desktophut_features(dir: &Path) -> DetectedSceneFeatures {
    let wp_js = fs::read_to_string(dir.join("wallpaper.js")).unwrap_or_default();
    let eng_js = fs::read_to_string(dir.join("engine.js")).unwrap_or_default();
    let html = fs::read_to_string(dir.join("index.html")).unwrap_or_default();
    let combined = format!("{wp_js}\n{eng_js}\n{html}");
    let mut out = DetectedSceneFeatures::default();

    let clock_disabled = wp_js.contains("\"clock\": false")
        || wp_js.contains("\"clock\":false")
        || wp_js.contains("clock: false");
    if !clock_disabled
        && (combined.contains("clockPos")
            || combined.contains("drawClock")
            || combined.contains("clock: true")
            || combined.contains("\"clock\": true")
            || combined.contains("getHours()"))
    {
        out.has_clock = true;
    }

    let date_disabled = wp_js.contains("\"date\": false")
        || wp_js.contains("\"date\":false")
        || wp_js.contains("date: false");
    if out.has_clock
        && !date_disabled
        && (combined.contains("dateFmt")
            || combined.contains("\"date\"")
            || combined.contains("date: true")
            || combined.contains("DateTimeFormat"))
    {
        out.has_date = true;
    }

    if wp_js.contains("\"seconds\": true")
        || wp_js.contains("\"seconds\":true")
        || wp_js.contains("seconds: true")
    {
        out.has_seconds = true;
    }

    // Prefer scene-specific overrides in `wallpaper.js`, falling back to `engine.js` defaults.
    for src in [&wp_js, &eng_js] {
        if let Some(idx) = src.find("clockPos") {
            let slice = &src[idx..(idx + 40).min(src.len())];
            let mut matched = false;
            for pos in ["topleft", "center", "left", "right", "top"] {
                if slice.contains(&format!("\"{pos}\"")) || slice.contains(&format!("'{pos}'")) {
                    out.clock_pos = pos.to_string();
                    matched = true;
                    break;
                }
            }
            if matched {
                break;
            }
        }
    }

    for src in [&wp_js, &eng_js] {
        if let Some(idx) = src.find("clockSize") {
            let slice = &src[idx..(idx + 32).min(src.len())];
            if let Some(colon) = slice.find(':') {
                let num_str: String = slice[colon + 1..]
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(parsed) = num_str.parse::<f32>() {
                    if parsed.is_finite() {
                        out.clock_size = parsed.clamp(0.4, 1.5);
                        break;
                    }
                }
            }
        }
    }

    out
}

/// Converts a DesktopHut-style WebGL bundle into a native `scene_bundle.json` + extracted
/// full-resolution artwork texture inside `dir` so `NativeScenePlayer` can render it
/// directly in OpenGL 3.3 (including detected live clock/date layers with zero Chromium).
pub fn convert_desktophut_to_native_scene(dir: &Path) -> Result<PathBuf, ScenePkgError> {
    let meta_path = dir.join("scene_bundle.json");
    let features = detect_desktophut_features(dir);
    let data_js = fs::read_to_string(dir.join("data.js"))?;
    let marker = "data:image/";
    let Some(start) = data_js.find(marker) else {
        return Err(ScenePkgError::InvalidSceneJson(
            "data.js does not contain an embedded data:image/ photo".into(),
        ));
    };
    let rest = &data_js[start + marker.len()..];
    let Some(b64_marker) = rest.find(";base64,") else {
        return Err(ScenePkgError::InvalidSceneJson(
            "data.js embedded photo is not base64-encoded".into(),
        ));
    };
    let mime = &rest[..b64_marker].to_ascii_lowercase();
    let ext = match mime.as_str() {
        "png" => "png",
        "webp" => "webp",
        _ => "jpg",
    };
    let b64_start = &rest[b64_marker + ";base64,".len()..];
    let b64_end = b64_start
        .find(['"', '\'', '}', ','])
        .unwrap_or(b64_start.len());
    let raw_bytes = decode_base64_simple(&b64_start[..b64_end])
        .map_err(|e| ScenePkgError::InvalidSceneJson(format!("base64 decode failed: {e}")))?;

    let tex_name = format!("rw_native_photo.{ext}");
    let tex_path = dir.join(&tex_name);
    if !tex_path.is_file() {
        fs::write(&tex_path, &raw_bytes)?;
    }

    let (w, h) = image::image_dimensions(&tex_path).unwrap_or((1920, 1080));
    let mut objects = vec![CompiledObject {
        id: 1,
        parent: None,
        kind: "image".to_string(),
        name: "DesktopHut Artwork".to_string(),
        visible: true,
        origin: [w as f32 * 0.5, h as f32 * 0.5, 0.0],
        size: Some([w as f32, h as f32]),
        scale: [1.0, 1.0, 1.0],
        angles: [0.0, 0.0, 0.0],
        alpha: 1.0,
        color: [1.0, 1.0, 1.0],
        blending: "normal".to_string(),
        texture: Some(tex_name),
        texture_size: Some([w, h]),
        font_family: None,
        pointsize: 0.0,
        horizontalalign: "center".to_string(),
        verticalalign: "center".to_string(),
        padding: [0.0, 0.0],
        spacing: [0.0, 0.0],
        text_value: None,
        text_script: None,
        text_script_props: Value::Object(serde_json::Map::new()),
        text_binding: None,
        effects: Vec::new(),
    }];

    // Recreate detected DesktopHut built-in clock & date natively in OpenGL 3.3,
    // matching engine.js's exact layout (origin is box CENTER in NativeScenePlayer).
    if features.has_clock {
        let wf = w as f32;
        let hf = h as f32;
        let box_w = wf * 0.45;
        let ts = wf.mul_add(0.0, (hf * 0.20).min(wf * 0.13)) * features.clock_size;
        let ds = ts * 0.17;
        // NativeScenePlayer scales pointsize by 1.45 when rasterizing text bitmaps.
        let time_pt = (ts / 1.45).clamp(40.0, 200.0);
        let date_pt = (ds / 1.45).clamp(14.0, 42.0);

        let (cx, time_y, date_y, halign) = match features.clock_pos.as_str() {
            "topleft" => {
                let date_y = hf * 0.89;
                let time_y = date_y - ts * 0.56;
                (wf * 0.06 + box_w * 0.5, time_y, date_y, "left")
            }
            "left" => {
                let time_y = hf * 0.16;
                let date_y = time_y + ts * 0.56;
                (wf * 0.06 + box_w * 0.5, time_y, date_y, "left")
            }
            "right" => {
                let time_y = hf * 0.16;
                let date_y = time_y + ts * 0.56;
                (wf * 0.94 - box_w * 0.5, time_y, date_y, "right")
            }
            "center" => {
                let time_y = hf * 0.48;
                let date_y = time_y + ts * 0.56;
                (wf * 0.50, time_y, date_y, "center")
            }
            _ => {
                let date_y = hf * 0.89;
                let time_y = date_y - ts * 0.56;
                (wf * 0.50, time_y, date_y, "center")
            }
        };
        let binding = if features.has_seconds {
            "time_hhmmss"
        } else {
            "time_hhmm"
        };
        if features.has_date {
            objects.push(CompiledObject {
                id: 2,
                parent: None,
                kind: "text".to_string(),
                name: "Native Date".to_string(),
                visible: true,
                origin: [cx, date_y, 0.0],
                size: Some([box_w, ds * 1.9]),
                scale: [1.0, 1.0, 1.0],
                angles: [0.0, 0.0, 0.0],
                alpha: 0.86,
                color: [0.95, 0.96, 1.0],
                blending: "normal".to_string(),
                texture: None,
                texture_size: None,
                font_family: Some("__clock_date__".to_string()),
                pointsize: date_pt,
                horizontalalign: halign.to_string(),
                verticalalign: "center".to_string(),
                padding: [0.0, 0.0],
                spacing: [0.0, 0.0],
                text_value: Some("DATE".to_string()),
                text_script: None,
                text_script_props: Value::Object(serde_json::Map::new()),
                text_binding: Some("date_long".to_string()),
                effects: Vec::new(),
            });
        }
        objects.push(CompiledObject {
            id: 3,
            parent: None,
            kind: "text".to_string(),
            name: "Native Clock".to_string(),
            visible: true,
            origin: [cx, time_y, 0.0],
            size: Some([box_w, ts * 1.35]),
            scale: [1.0, 1.0, 1.0],
            angles: [0.0, 0.0, 0.0],
            alpha: 0.97,
            color: [0.99, 0.99, 1.0],
            blending: "normal".to_string(),
            texture: None,
            texture_size: None,
            font_family: Some("__clock_bold__".to_string()),
            pointsize: time_pt,
            horizontalalign: halign.to_string(),
            verticalalign: "center".to_string(),
            padding: [0.0, 0.0],
            spacing: [0.0, 0.0],
            text_value: Some("00:00".to_string()),
            text_script: None,
            text_script_props: Value::Object(serde_json::Map::new()),
            text_binding: Some(binding.to_string()),
            effects: Vec::new(),
        });
    }

    let bundle = CompiledSceneBundle {
        width: w,
        height: h,
        clear_color: [0.0, 0.0, 0.0],
        parallax: true,
        parallax_amount: 0.35,
        has_clock: features.has_clock,
        fonts: Vec::new(),
        objects,
        particles: Vec::new(),
        audio: Vec::new(),
    };
    let json = serde_json::to_string_pretty(&bundle)
        .map_err(|e| ScenePkgError::InvalidSceneJson(e.to_string()))?;
    fs::write(&meta_path, json)?;
    Ok(meta_path)
}

fn decode_base64_simple(input: &str) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;

    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                pad += 1;
                0
            }
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err("invalid base64 character"),
        };
        buf[count] = val;
        count += 1;
        if count == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if pad < 2 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if pad == 0 {
                out.push((buf[2] << 6) | buf[3]);
            }
            count = 0;
            pad = 0;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_pkg(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut hdr = Vec::new();
        let ver = b"PKGV0024";
        hdr.extend_from_slice(&(ver.len() as u32).to_le_bytes());
        hdr.extend_from_slice(ver);
        hdr.extend_from_slice(&(entries.len() as u32).to_le_bytes());

        let mut payload = Vec::new();
        for (name, bytes) in entries {
            let nb = name.as_bytes();
            hdr.extend_from_slice(&(nb.len() as u32).to_le_bytes());
            hdr.extend_from_slice(nb);
            hdr.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            hdr.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            payload.extend_from_slice(bytes);
        }
        hdr.extend_from_slice(&payload);
        hdr
    }

    fn build_tex_v5(fmt: i32, w: u32, h: u32, free_img_fmt: i32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"TEXV0005\0");
        out.extend_from_slice(b"TEXI0001\0");
        out.extend_from_slice(&fmt.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes()); // flags
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // unk
        out.extend_from_slice(b"TEXB0004\0");
        out.extend_from_slice(&1i32.to_le_bytes()); // img count
        out.extend_from_slice(&free_img_fmt.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes()); // is video
        out.extend_from_slice(&1i32.to_le_bytes()); // mip count
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes()); // is_lz4
        out.extend_from_slice(&0u32.to_le_bytes()); // decomp_len
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn lz4_decompresses_literals_and_overlapping_match() {
        // 3 literals "abc", offset=3, match_len = 4 + 2 = 6 -> "abcabcabc"
        let src = [0x32u8, b'a', b'b', b'c', 0x03, 0x00];
        let out = decompress_lz4_block(&src, 9).unwrap();
        assert_eq!(out, b"abcabcabc");
    }

    #[test]
    fn decodes_raw_r8_and_rgba8888_tex() {
        let r8_tex = build_tex_v5(9, 2, 2, -1, &[10, 20, 30, 40]);
        let (png, w, h) = decode_tex_to_png("mask.tex", &r8_tex).unwrap();
        assert_eq!((w, h), (2, 2));
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let rgba_tex = build_tex_v5(0, 1, 1, -1, &[255, 128, 64, 255]);
        let (png2, w2, h2) = decode_tex_to_png("solid.tex", &rgba_tex).unwrap();
        assert_eq!((w2, h2), (1, 1));
        assert!(png2.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn compiles_synthetic_4k_scene_pkg() {
        let root = std::env::temp_dir().join(format!(
            "rw-scene-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();

        let scene_json = br#"{
            "general": {
                "clearcolor": "0.1 0.2 0.3",
                "orthogonalprojection": { "width": 3840, "height": 2160 }
            },
            "objects": [
                {
                    "id": 1,
                    "name": "bg",
                    "image": "models/bg.json",
                    "origin": "1920 1080 0",
                    "size": "3840 2160"
                },
                {
                    "id": 2,
                    "name": "clock",
                    "origin": "1920 1080 0",
                    "size": "400 200",
                    "pointsize": 55,
                    "text": {
                        "script": "export function update(v){ return '12'; }",
                        "value": "12"
                    }
                }
            ]
        }"#;
        let bg_model = br#"{"material":"materials/bg.json"}"#;
        let bg_mat = br#"{"passes":[{"blending":"translucent","textures":["bg"]}]}"#;
        let bg_tex = build_tex_v5(0, 1, 1, -1, &[12, 34, 56, 255]);

        let pkg = build_test_pkg(&[
            ("scene.json", scene_json),
            ("models/bg.json", bg_model),
            ("materials/bg.json", bg_mat),
            ("materials/bg.tex", &bg_tex),
        ]);

        let compiled = compile_scene_pkg(&pkg, &root, Some("Porsche 4K Scene"), None).unwrap();
        assert_eq!((compiled.width, compiled.height), (3840, 2160));
        assert!(compiled.index_html.is_file());
        assert!(root.join("scene_player.js").is_file());
        assert!(root.join("scene_bundle.json").is_file());
        assert!(root.join("scene_meta.json").is_file());
        assert!(root.join("assets").join("tex_0.png").is_file());

        let bundle_str = fs::read_to_string(root.join("scene_bundle.json")).unwrap();
        let bundle: CompiledSceneBundle = serde_json::from_str(&bundle_str).unwrap();
        assert!(bundle.has_clock);

        let mut settings = SceneUserSettings::load_from_scene_dir(&root);
        assert!(!settings.use_browser_fallback);
        settings.fps_cap = Some(30);
        settings.render_scale = 0.75;
        settings.save_to_scene_dir(&root).unwrap();
        let reloaded = SceneUserSettings::load_from_scene_dir(&root);
        assert_eq!(reloaded.fps_cap, Some(30));
        assert!((reloaded.render_scale - 0.75).abs() < 1e-4);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn classifies_clock_and_date_bindings() {
        assert_eq!(
            classify_text_binding(
                Some("return new Date().getHours() + ':' + new Date().getMinutes()"),
                None,
                "clock"
            ),
            Some("time_hhmm".into())
        );
        assert_eq!(
            classify_text_binding(Some("return new Date().getHours()"), None, "hours"),
            Some("time_hh".into())
        );
        assert_eq!(
            classify_text_binding(Some("return new Date().getDate()"), None, "date"),
            Some("date".into())
        );
        assert_eq!(
            classify_text_binding(None, Some("Static Title"), "label"),
            None
        );
    }

    #[test]
    fn rejects_huge_and_overflowing_texture_dimensions() {
        // Exceeds MAX_TEX_DIM and overflows 32-bit pixel multiplication
        let huge = build_tex_v5(0, 65_536, 65_536, -1, &[0, 0, 0, 255]);
        let err = decode_tex_to_png("huge.tex", &huge).unwrap_err();
        assert!(matches!(err, ScenePkgError::InvalidTex(..)));

        // Within MAX_TEX_DIM (16384), but 16384*16384 = 268M pixels > MAX_TEX_PIXELS (64M)
        let over_pixels = build_tex_v5(0, MAX_TEX_DIM, MAX_TEX_DIM, -1, &[0, 0, 0, 255]);
        let err = decode_tex_to_png("over_pixels.tex", &over_pixels).unwrap_err();
        assert!(matches!(err, ScenePkgError::InvalidTex(..)));

        // Exceeds MAX_TEX_DIM by 1
        let over_dim = build_tex_v5(0, MAX_TEX_DIM + 1, 1, -1, &[0, 0, 0, 255]);
        let err = decode_tex_to_png("over_dim.tex", &over_dim).unwrap_err();
        assert!(matches!(err, ScenePkgError::InvalidTex(..)));
    }

    #[test]
    fn rejects_mismatching_tex_payload_sizes() {
        // RGBA8888 4x4 expects 64 bytes
        let bad_rgba = build_tex_v5(0, 4, 4, -1, &[1, 2, 3, 4]);
        assert!(decode_tex_to_png("bad_rgba.tex", &bad_rgba).is_err());

        // R8 4x4 expects 16 bytes
        let bad_r8 = build_tex_v5(9, 4, 4, -1, &[1; 8]);
        assert!(decode_tex_to_png("bad_r8.tex", &bad_r8).is_err());

        // RG88 4x4 expects 32 bytes
        let bad_rg88 = build_tex_v5(8, 4, 4, -1, &[1; 16]);
        assert!(decode_tex_to_png("bad_rg88.tex", &bad_rg88).is_err());

        // DXT1 4x4 expects 8 bytes
        let bad_dxt1 = build_tex_v5(7, 4, 4, -1, &[0; 4]);
        assert!(decode_tex_to_png("bad_dxt1.tex", &bad_dxt1).is_err());

        // DXT3 4x4 expects 16 bytes
        let bad_dxt3 = build_tex_v5(6, 4, 4, -1, &[0; 8]);
        assert!(decode_tex_to_png("bad_dxt3.tex", &bad_dxt3).is_err());

        // DXT5 4x4 expects 16 bytes
        let bad_dxt5 = build_tex_v5(4, 4, 4, -1, &[0; 32]);
        assert!(decode_tex_to_png("bad_dxt5.tex", &bad_dxt5).is_err());
    }

    #[test]
    fn compile_scene_pkg_handles_huge_particle_sizes_and_cyrillic_missing_tex() {
        let root = std::env::temp_dir().join(format!("rw_pkg_fog_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();

        let scene_json = serde_json::json!({
            "general": { "orthogonalprojection": { "width": 1920, "height": 1080 } },
            "objects": [
                {
                    "id": 1,
                    "name": "Fog",
                    "visible": true,
                    "origin": "960 540 0",
                    "particle": "particles/fog1.json"
                }
            ]
        })
        .to_string();

        let particle_json = serde_json::json!({
            "material": "materials/fog1.json",
            "emitter": [{ "rate": 12.0 }],
            "initializer": [
                { "max": 8.0 },
                { "min": 350.0, "max": 600.0 }
            ],
            "operator": [{ "gravity": "0 -10" }]
        })
        .to_string();

        let mat_json = serde_json::json!({
            "passes": [{
                "blending": "additive",
                "textures": ["materials/workshop/3676150801/particle/размытая капля дождя 1.tex"]
            }]
        })
        .to_string();

        let pkg = build_test_pkg(&[
            ("scene.json", scene_json.as_bytes()),
            ("particles/fog1.json", particle_json.as_bytes()),
            ("materials/fog1.json", mat_json.as_bytes()),
        ]);
        let compiled = compile_scene_pkg(&pkg, &root, Some("Lost Landscape 3"), None)
            .expect("must not panic on large fog particle sizes or cyrillic missing tex");
        let bundle: CompiledSceneBundle =
            serde_json::from_str(&fs::read_to_string(root.join("scene_bundle.json")).unwrap())
                .unwrap();
        assert_eq!(bundle.particles.len(), 1);
        assert!(bundle.particles[0].size_min <= bundle.particles[0].size_max);
        assert!(bundle.particles[0].texture.is_none());
        assert!(compiled.index_html.is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_oversized_lz4_decompression() {
        let err = decompress_lz4_block(&[], MAX_LZ4_DECOMP_BYTES + 1).unwrap_err();
        assert!(matches!(err, ScenePkgError::Lz4(..)));

        // 4 literals "abcd", but expected_len is only 2
        let lit_overflow = [0x40u8, b'a', b'b', b'c', b'd'];
        let err = decompress_lz4_block(&lit_overflow, 2).unwrap_err();
        assert!(matches!(err, ScenePkgError::Lz4(..)));

        // 3 literals "abc" + 4-byte match = 7 bytes, but expected_len is 5
        let match_overflow = [0x30u8, b'a', b'b', b'c', 0x03, 0x00];
        let err = decompress_lz4_block(&match_overflow, 5).unwrap_err();
        assert!(matches!(err, ScenePkgError::Lz4(..)));
    }

    #[test]
    fn generated_scene_html_and_js_enforce_csp_and_no_dynamic_eval() {
        assert!(SCENE_INDEX_HTML.contains("Content-Security-Policy"));
        assert!(SCENE_INDEX_HTML.contains("default-src 'none'"));
        assert!(SCENE_INDEX_HTML.contains("script-src 'self'"));
        assert!(SCENE_INDEX_HTML.contains("frame-src 'none'"));
        assert!(SCENE_INDEX_HTML.contains("object-src 'none'"));

        assert!(!SCENE_PLAYER_JS.contains("new Function"));
        assert!(!SCENE_PLAYER_JS.contains("eval("));
        assert!(!SCENE_PLAYER_JS.contains("compileSceneScript"));
    }

    #[test]
    fn desktophut_bundle_converts_to_native_scene_meta() {
        let tmp = std::env::temp_dir().join(format!("rw_dh_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).expect("mkdir");
        fs::write(tmp.join("engine.js"), "function drawClock(){}").unwrap();
        fs::write(
            tmp.join("wallpaper.js"),
            "Wallpaper({defaults:{\"clockPos\":\"topleft\",\"clockSize\":0.75,\"date\":true}});",
        )
        .unwrap();
        // Minimal 1x1 PNG encoded as base64
        let tiny_png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        fs::write(
            tmp.join("data.js"),
            format!("window.WP_DATA={{photo:\"data:image/png;base64,{tiny_png_b64}\"}};"),
        )
        .unwrap();

        assert!(is_desktophut_web_bundle(&tmp));
        let feat = detect_desktophut_features(&tmp);
        assert!(feat.has_clock);
        assert!(feat.has_date);
        assert_eq!(feat.clock_pos, "topleft");
        let meta = convert_desktophut_to_native_scene(&tmp).expect("convert");
        assert!(meta.is_file());
        assert!(tmp.join("rw_native_photo.png").is_file());
        let parsed: CompiledSceneBundle =
            serde_json::from_str(&fs::read_to_string(&meta).unwrap()).expect("parse meta");
        assert_eq!((parsed.width, parsed.height), (1, 1));
        assert!(parsed.parallax);
        assert!(parsed.has_clock);
        assert_eq!(parsed.objects.len(), 3);
        assert_eq!(parsed.objects[1].text_binding.as_deref(), Some("date_long"));
        assert_eq!(parsed.objects[2].text_binding.as_deref(), Some("time_hhmm"));
        let _ = fs::remove_dir_all(&tmp);
    }
}
