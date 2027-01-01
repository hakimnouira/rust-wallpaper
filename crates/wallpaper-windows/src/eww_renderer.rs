//! Studio-grade pure-Rust recursive flex-layout & CSS-style renderer for [`EwwPack`] dashboards.
//!
//! Renders full multi-panel scenes (`tokyo_dashboard`, `tokyo_rail`,
//! `axarva_topbar`, `adi_nord_dashboard`, `studio_glass`, ...) and any user-edited
//! layout JSON from `%LOCALAPPDATA%\RustWallpaper\custom_widgets\` directly into a
//! premultiplied BGRA [`PixelBuffer`] using `tiny-skia`, `resvg` SVG icons, soft
//! elevation shadows, specular rims, bundled Inter / Inter Display / JetBrains Mono
//! typography with real weights and letter-spacing, avatar / album-art images,
//! colored brand tiles, and wallpaper-sampled frosted card backdrops.
//! **Zero WebView2/GTK3/Electron overhead.**

use wallpaper_core::backdrop::BackdropTexture;
use wallpaper_core::eww_layout::{
    resolve_eww_metric, resolve_eww_text, EwwNode, EwwPack, EwwStyle,
};
use wallpaper_core::telemetry::SystemStats;
use wallpaper_core::widgets::WidgetBackdrop;

use crate::gfx_assets::{draw_brand_icon, draw_rgba_image, fill_backdrop_card, fill_tile_gradient};
use crate::studio_gfx::{
    draw_progress_bar_skia, draw_ring_arc_skia, draw_svg_icon, fill_leaf_card, fill_rounded_card,
    fill_soft_shadow, stroke_rounded_border, stroke_specular_rim, StudioIcon,
};
use crate::widget_overlay::{draw_text_styled, measure_text_tracked, OverlayFonts, PixelBuffer};

/// Runtime assets a pack may reference (`Image` nodes) or sample (frosted cards).
#[derive(Default)]
pub struct EwwAssets {
    /// User avatar as straight RGBA `(w, h, pixels)`.
    pub avatar: Option<(u32, u32, Vec<u8>)>,
    /// Current media thumbnail as straight RGBA.
    pub album_art: Option<(u32, u32, Vec<u8>)>,
    /// Pre-blurred wallpaper for Acrylic/Mica cards.
    pub backdrop: Option<BackdropTexture>,
    /// Widget origin on the monitor in physical px (for backdrop sampling).
    pub origin: (f32, f32),
}

/// A clickable rectangle (logical pack px) with its action string.
#[derive(Debug, Clone, PartialEq)]
pub struct HitRegion {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub action: String,
}

/// Rendered pack: pixels plus clickable regions.
pub struct RenderedPack {
    pub buf: PixelBuffer,
    pub hits: Vec<HitRegion>,
}

/// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA` into `[r, g, b, a]`.
pub fn parse_css_rgba(hex: &str, default: [u8; 4]) -> [u8; 4] {
    let s = hex.trim().trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    match s.len() {
        6 => match (byte(0), byte(2), byte(4)) {
            (Some(r), Some(g), Some(b)) => [r, g, b, 255],
            _ => default,
        },
        8 => match (byte(0), byte(2), byte(4), byte(6)) {
            (Some(r), Some(g), Some(b), Some(a)) => [r, g, b, a],
            _ => default,
        },
        _ => default,
    }
}

fn apply_alpha(mut c: [u8; 4], opacity: f32) -> [u8; 4] {
    c[3] = ((c[3] as f32) * opacity.clamp(0.0, 1.0)).round() as u8;
    c
}

fn color_of(style: &EwwStyle, default: [u8; 4]) -> [u8; 4] {
    style
        .color
        .as_deref()
        .map(|c| parse_css_rgba(c, default))
        .unwrap_or(default)
}

/// Shared per-render context.
struct Ctx<'a> {
    stats: &'a SystemStats,
    fonts: &'a OverlayFonts,
    assets: &'a EwwAssets,
    hits: Vec<HitRegion>,
    /// Pack scale (logical px -> physical px), used to report hits in logical px.
    scale: f32,
}

impl Ctx<'_> {
    fn record_hit(&mut self, node_x: f32, node_y: f32, w: f32, h: f32, st: &EwwStyle) {
        if let Some(action) = st.action.as_deref().filter(|a| !a.is_empty()) {
            let s = self.scale;
            self.hits.push(HitRegion {
                x: node_x / s,
                y: node_y / s,
                w: w / s,
                h: h / s,
                action: action.to_string(),
            });
        }
    }

    fn font(&self, st: &EwwStyle) -> Option<&ab_glyph::FontArc> {
        let weight = st
            .font_weight
            .or(st.bold.map(|b| if b { 700 } else { 400 }));
        self.fonts.styled_font(st.font_family.as_deref(), weight)
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_box_chrome(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    st: &EwwStyle,
    scale: f32,
    op: f32,
    ctx: &Ctx<'_>,
) {
    let radius = st.border_radius.unwrap_or(0.0).max(0.0) * scale;

    // Colored tile (app launcher / power tile): gradient + sheen.
    if let Some(tile) = st.tile_bg.as_deref() {
        let top = apply_alpha(parse_css_rgba(tile, [0, 0, 0, 0]), op);
        let bottom = st
            .tile_bg2
            .as_deref()
            .map(|c| apply_alpha(parse_css_rgba(c, top), op));
        if top[3] > 0 {
            fill_tile_gradient(buf, x, y, w, h, radius.max(2.0 * scale), top, bottom);
        }
    }

    if let Some(bg_hex) = st.background.as_deref() {
        let bg = apply_alpha(parse_css_rgba(bg_hex, [0, 0, 0, 0]), op);
        if bg[3] > 0 {
            // Wallpaper-sampled frosted backdrop only behind actual card surfaces,
            // never behind tiny translucent icon/tab tint pills.
            if !st.leaf_corners && (bg[3] >= 140 || (w >= 80.0 * scale && h >= 48.0 * scale)) {
                if let Some(tex) = ctx.assets.backdrop.as_ref() {
                    let ox = ctx.assets.origin.0;
                    let oy = ctx.assets.origin.1;
                    // Acrylic (Studio Glass): frosted, see-through. Dark
                    // (Tokyo/Axarva/Nord): reference cards are near-solid, the
                    // backdrop only shows a faint hint of the wallpaper.
                    let strength = match tex.settings.opacity {
                        o if o >= 0.66 => 0.85,
                        _ => 0.4,
                    };
                    fill_backdrop_card(buf, tex, (ox, oy), x, y, w, h, radius, strength);
                }
            }
            let fill_alpha = match ctx.assets.backdrop.as_ref().map(|t| t.settings.opacity) {
                Some(o) if o >= 0.66 => (bg[3] as f32 * 0.82) as u8,
                // Preserve intentional translucent badge/pill tints (`alpha < 140`).
                Some(_) if bg[3] >= 140 => (bg[3] as f32 * 0.82).max(238.0) as u8,
                _ => bg[3],
            };
            let bg = [bg[0], bg[1], bg[2], fill_alpha];
            if st.leaf_corners {
                let big_r = radius.max(18.0 * scale);
                let small_r = (4.0 * scale).min(w * 0.1).min(h * 0.1);
                fill_leaf_card(buf, x, y, w, h, big_r, small_r, bg);
            } else {
                if w >= 48.0 * scale && h >= 36.0 * scale && bg[3] >= 160 {
                    fill_soft_shadow(
                        buf,
                        x,
                        y,
                        w,
                        h,
                        radius,
                        5.5 * scale,
                        2.5 * scale,
                        apply_alpha([0, 0, 0, 56], op)[3],
                    );
                }
                let is_light = (bg[0] as u16 + bg[1] as u16 + bg[2] as u16) > 480;
                fill_rounded_card(
                    buf,
                    x,
                    y,
                    w,
                    h,
                    radius,
                    bg,
                    if is_light {
                        WidgetBackdrop::Off
                    } else {
                        WidgetBackdrop::Acrylic
                    },
                    None,
                    is_light,
                );
                if !is_light && w >= 40.0 * scale && h >= 30.0 * scale && bg[3] >= 160 {
                    stroke_specular_rim(
                        buf,
                        x,
                        y,
                        w,
                        h,
                        radius,
                        (0.9 * scale).max(0.7),
                        false,
                        op * 0.72,
                    );
                }
            }
        }
    }
    let bw = st.border_width.unwrap_or(0.0) * scale;
    if bw > 0.05 && !st.leaf_corners {
        let bc = st
            .border_color
            .as_deref()
            .map(|h| parse_css_rgba(h, [255, 255, 255, 80]))
            .unwrap_or([255, 255, 255, 80]);
        stroke_rounded_border(buf, x, y, w, h, radius, bw, apply_alpha(bc, op));
    }
}

fn intrinsic_size(node: &EwwNode) -> (Option<f32>, Option<f32>) {
    match node {
        EwwNode::Row { style, .. }
        | EwwNode::Column { style, .. }
        | EwwNode::Bar { style, .. }
        | EwwNode::Ring { style, .. }
        | EwwNode::Badge { style, .. }
        | EwwNode::Icon { style, .. }
        | EwwNode::Image { style, .. } => (style.width, style.height),
        EwwNode::Label { style, .. } => (
            style.width,
            style
                .height
                .or_else(|| Some((style.font_size.unwrap_or(12.0) * 1.32).ceil())),
        ),
        EwwNode::Spacer { size } => (*size, *size),
    }
}

/// Main-axis placement of `fixed + flex` children along `total` length.
/// Returns the starting offset and the gap between children.
fn justify_offset(justify: Option<&str>, total: f32, used: f32, count: usize) -> (f32, f32, f32) {
    let slack = (total - used).max(0.0);
    let base_gap = 0.0f32;
    match justify.unwrap_or("start") {
        "center" => (slack * 0.5, base_gap, slack * 0.5),
        "end" | "right" => (slack, base_gap, 0.0),
        "space_between" if count > 1 => (0.0, slack / (count - 1) as f32, 0.0),
        "space_around" if count > 0 => {
            let g = slack / count as f32;
            (g * 0.5, g, g * 0.5)
        }
        _ => (0.0, base_gap, slack),
    }
}

fn cross_offset(align: Option<&str>, avail: f32, size: f32) -> f32 {
    let slack = (avail - size).max(0.0);
    match align.unwrap_or("start") {
        "center" => slack * 0.5,
        "end" => slack,
        _ => 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_label(
    buf: &mut PixelBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text: &str,
    st: &EwwStyle,
    scale: f32,
    op: f32,
    ctx: &Ctx<'_>,
) {
    let resolved = resolve_eww_text(text, ctx.stats);
    let fsize = st.font_size.unwrap_or(12.0) * scale;
    let font = ctx.font(st);
    let tracking = st.tracking.unwrap_or(0.0);
    let color = color_of(st, [240, 244, 248, 255]);
    let tw = measure_text_tracked(font, &resolved, fsize, tracking);
    let tx = match st.align.as_deref() {
        Some("center") => x + (w - tw) * 0.5,
        Some("right") => x + w - tw,
        _ => x,
    };
    let shadow = st.text_shadow.unwrap_or(false);
    draw_text_styled(
        buf,
        font,
        &resolved,
        tx,
        y + h * 0.5,
        fsize,
        tracking,
        apply_alpha(color, op),
        shadow,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_icon_node(
    buf: &mut PixelBuffer,
    cx: f32,
    cy: f32,
    size: f32,
    name: &str,
    color: Option<&str>,
    op: f32,
    default_color: [u8; 4],
) {
    let alpha = apply_alpha(default_color, op)[3];
    let tint = color.map(|c| {
        let rgba = parse_css_rgba(c, default_color);
        [rgba[0], rgba[1], rgba[2]]
    });
    if draw_brand_icon(buf, name, cx, cy, size, tint, alpha) {
        return;
    }
    if let Some(svg_icon) = StudioIcon::from_name(name) {
        let rgba = apply_alpha(tint.map_or(default_color, |t| [t[0], t[1], t[2], 255]), op);
        draw_svg_icon(buf, svg_icon, cx, cy, size, rgba);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_node(
    buf: &mut PixelBuffer,
    node: &EwwNode,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    opacity: f32,
    ctx: &mut Ctx<'_>,
) {
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    match node {
        EwwNode::Row { style, children } | EwwNode::Column { style, children } => {
            let is_row = matches!(node, EwwNode::Row { .. });
            let op = opacity * style.opacity_mul();
            paint_box_chrome(buf, x, y, w, h, style, scale, op, ctx);
            ctx.record_hit(x, y, w, h, style);
            let pad = style.padding.unwrap_or(0.0) * scale;
            let gap = style.spacing.unwrap_or(0.0) * scale;
            let inner_x = x + pad;
            let inner_y = y + pad;
            let inner_w = (w - pad * 2.0).max(0.0);
            let inner_h = (h - pad * 2.0).max(0.0);
            if children.is_empty() {
                return;
            }
            let main_avail = if is_row { inner_w } else { inner_h };
            let mut fixed_sum = 0.0f32;
            let mut flex_count = 0usize;
            for c in children {
                let m = if is_row {
                    intrinsic_size(c).0
                } else {
                    intrinsic_size(c).1
                };
                match m {
                    Some(v) => fixed_sum += v * scale,
                    None => flex_count += 1,
                }
            }
            let total_gap = gap * (children.len().saturating_sub(1) as f32);
            let slack = (main_avail - fixed_sum - total_gap).max(0.0);
            let (start, extra_gap, _) = justify_offset(
                style.justify.as_deref(),
                main_avail,
                fixed_sum + total_gap,
                children.len(),
            );
            let flex = if flex_count > 0 {
                slack / flex_count as f32
            } else {
                0.0
            };
            let mut cursor = if is_row {
                inner_x + start
            } else {
                inner_y + start
            };
            for c in children {
                let m = if is_row {
                    intrinsic_size(c).0
                } else {
                    intrinsic_size(c).1
                };
                let len = m.map(|v| v * scale).unwrap_or(flex);
                if is_row {
                    let ch = intrinsic_size(c).1.map(|v| v * scale).unwrap_or(inner_h);
                    let cy = inner_y + cross_offset(style.align_items.as_deref(), inner_h, ch);
                    paint_node(buf, c, cursor, cy, len, ch, scale, op, ctx);
                } else {
                    let cw = intrinsic_size(c).0.map(|v| v * scale).unwrap_or(inner_w);
                    let cx = inner_x + cross_offset(style.align_items.as_deref(), inner_w, cw);
                    paint_node(buf, c, cx, cursor, cw, len, scale, op, ctx);
                }
                cursor += len + gap + extra_gap;
            }
        }
        EwwNode::Label { text, style } => {
            let op = opacity * style.opacity_mul();
            paint_box_chrome(buf, x, y, w, h, style, scale, op, ctx);
            ctx.record_hit(x, y, w, h, style);
            paint_label(buf, x, y, w, h, text, style, scale, op, ctx);
        }
        EwwNode::Badge { text, icon, style } => {
            let op = opacity * style.opacity_mul();
            paint_box_chrome(buf, x, y, w, h, style, scale, op, ctx);
            ctx.record_hit(x, y, w, h, style);
            let color = color_of(style, [240, 244, 248, 255]);
            let resolved = resolve_eww_text(text, ctx.stats);
            let fsize = style.font_size.unwrap_or(11.0) * scale;
            let font = ctx.font(style);
            let has_text = !resolved.trim().is_empty();
            let cx = x + w * 0.5;
            if let Some(ic_name) = icon.as_deref() {
                let isz = if has_text {
                    (w.min(h) * 0.34).clamp(14.0 * scale, 30.0 * scale)
                } else {
                    (w.min(h) * 0.5).clamp(11.0 * scale, 34.0 * scale)
                };
                let cy = if has_text { y + h * 0.40 } else { y + h * 0.5 };
                paint_icon_node(buf, cx, cy, isz, ic_name, style.color.as_deref(), op, color);
            }
            if has_text {
                let ty = if icon.is_some() {
                    y + h * 0.80
                } else {
                    y + h * 0.5
                };
                let tw =
                    measure_text_tracked(font, &resolved, fsize, style.tracking.unwrap_or(0.0));
                draw_text_styled(
                    buf,
                    font,
                    &resolved,
                    cx - tw * 0.5,
                    ty,
                    fsize,
                    style.tracking.unwrap_or(0.0),
                    apply_alpha(color, op),
                    style.text_shadow.unwrap_or(false),
                );
            }
        }
        EwwNode::Icon { name, size, style } => {
            let op = opacity * style.opacity_mul();
            paint_box_chrome(buf, x, y, w, h, style, scale, op, ctx);
            ctx.record_hit(x, y, w, h, style);
            let isz = size
                .map(|sz| sz * scale)
                .unwrap_or_else(|| (w.min(h) * 0.62).clamp(10.0 * scale, 56.0 * scale));
            paint_icon_node(
                buf,
                x + w * 0.5,
                y + h * 0.5,
                isz,
                name,
                style.color.as_deref(),
                op,
                [240, 244, 248, 255],
            );
        }
        EwwNode::Image { src, style } => {
            let op = opacity * style.opacity_mul();
            ctx.record_hit(x, y, w, h, style);
            let radius = style.border_radius.unwrap_or(w.min(h) * 0.5) * scale;
            let fallback = color_of(style, [70, 78, 100, 255]);
            let image = match src.trim() {
                "avatar" => ctx.assets.avatar.as_ref(),
                "album_art" => ctx.assets.album_art.as_ref(),
                path => {
                    let expanded = expand_path(path);
                    match wallpaper_core::user_assets::load_image_file(&expanded) {
                        Some(img) => {
                            let rgba = img.to_rgba8();
                            // Bounded cache: paths are rare in packs; just render directly.
                            draw_rgba_image(
                                buf,
                                &(rgba.width(), rgba.height(), rgba.into_raw()),
                                x,
                                y,
                                w,
                                h,
                                radius,
                                op,
                                fallback,
                            );
                            let bw = style.border_width.unwrap_or(0.0) * scale;
                            if bw > 0.05 {
                                let bc = apply_alpha(color_of(style, [255, 255, 255, 90]), op);
                                stroke_rounded_border(buf, x, y, w, h, radius, bw, bc);
                            }
                            return;
                        }
                        None => None,
                    }
                }
            };
            if let Some(img) = image {
                draw_rgba_image(buf, img, x, y, w, h, radius, op, fallback);
            } else {
                // Placeholder keeps layout shape (avatar disc / album art tile).
                let disc = w.min(h) * 0.5;
                crate::gfx_assets::fill_tile_gradient(
                    buf,
                    x + (w - disc * 2.0) * 0.5,
                    y + (h - disc * 2.0) * 0.5,
                    disc * 2.0,
                    disc * 2.0,
                    radius,
                    apply_alpha(fallback, op),
                    Some(apply_alpha(
                        [
                            fallback[0] / 2,
                            fallback[1] / 2,
                            fallback[2] / 2,
                            fallback[3],
                        ],
                        op,
                    )),
                );
                let icon_name = if src.trim() == "album_art" {
                    "music"
                } else {
                    "user"
                };
                if let Some(ic) = StudioIcon::from_name(icon_name) {
                    draw_svg_icon(
                        buf,
                        ic,
                        x + w * 0.5,
                        y + h * 0.5,
                        (disc * 0.85).clamp(12.0, 56.0),
                        apply_alpha([214, 222, 238, 225], op),
                    );
                }
            }
            let bw = style.border_width.unwrap_or(0.0) * scale;
            if bw > 0.05 {
                let bc = apply_alpha(color_of(style, [255, 255, 255, 90]), op);
                stroke_rounded_border(buf, x, y, w, h, radius, bw, bc);
            }
        }
        EwwNode::Bar { metric, style } => {
            let op = opacity * style.opacity_mul();
            ctx.record_hit(x, y, w, h, style);
            let pct = resolve_eww_metric(metric, ctx.stats) * 100.0;
            let track = style
                .track_color
                .as_deref()
                .map(|c| parse_css_rgba(c, [46, 52, 64, 230]))
                .unwrap_or([46, 52, 64, 230]);
            let fill = color_of(style, [122, 162, 247, 255]);
            let bh = style.height.unwrap_or(h / scale).max(3.0) * scale;
            let by = y + (h - bh).max(0.0) * 0.5;
            draw_progress_bar_skia(
                buf,
                x,
                by,
                w,
                bh,
                pct,
                apply_alpha(track, op),
                apply_alpha(fill, op),
            );
            let bw = style.border_width.unwrap_or(0.0) * scale;
            if bw > 0.05 {
                let bc = color_of(style, [240, 244, 248, 200]);
                let radius = style.border_radius.unwrap_or(bh * 0.5).max(0.0) * scale;
                stroke_rounded_border(buf, x, by, w, bh, radius, bw, apply_alpha(bc, op));
            }
        }
        EwwNode::Ring {
            metric,
            label,
            icon,
            thickness,
            style,
        } => {
            let op = opacity * style.opacity_mul();
            paint_box_chrome(buf, x, y, w, h, style, scale, op, ctx);
            ctx.record_hit(x, y, w, h, style);
            let pct = resolve_eww_metric(metric, ctx.stats);
            let track = style
                .track_color
                .as_deref()
                .map(|c| parse_css_rgba(c, [30, 32, 46, 255]))
                .unwrap_or([30, 32, 46, 255]);
            let fill = color_of(style, [122, 162, 247, 255]);
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let t = (*thickness * scale).max(2.0);
            let r = (w.min(h) * 0.36 - t * 0.25).max(8.0);
            draw_ring_arc_skia(
                buf,
                cx,
                cy,
                r,
                t,
                pct,
                apply_alpha(track, op),
                apply_alpha(fill, op),
            );
            let resolved = resolve_eww_text(label, ctx.stats);
            if !resolved.trim().is_empty() {
                let fsize = style.font_size.unwrap_or(10.0) * scale;
                let font = ctx.font(style).or(ctx.fonts.bold.as_ref());
                let tw = measure_text_tracked(font, &resolved, fsize, 0.0);
                draw_text_styled(
                    buf,
                    font,
                    &resolved,
                    cx - tw * 0.5,
                    cy,
                    fsize,
                    0.0,
                    apply_alpha([235, 240, 248, 255], op),
                    false,
                );
            } else if let Some(ic_name) = icon.as_deref() {
                let isz = (r * 0.85).clamp(12.0 * scale, 28.0 * scale);
                let rgba = apply_alpha(fill, op);
                if let Some(svg_icon) = StudioIcon::from_name(ic_name) {
                    draw_svg_icon(buf, svg_icon, cx, cy, isz, rgba);
                }
            }
        }
        EwwNode::Spacer { .. } => {}
    }
}

fn expand_path(path: &str) -> std::path::PathBuf {
    let mut p = path.trim().to_string();
    if let Some(rest) = p.strip_prefix('~') {
        let home = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        p = format!("{}{}", home.display(), rest);
    }
    std::path::PathBuf::from(p)
}

/// Renders an [`EwwPack`] into a premultiplied BGRA [`PixelBuffer`] plus clickable regions.
pub fn render_eww_pack_assets(
    pack: &EwwPack,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    scale: f32,
    opacity: f32,
    assets: &EwwAssets,
) -> RenderedPack {
    let s = scale.clamp(0.4, 2.5);
    let w = (pack.width as f32 * s).round().max(64.0) as u32;
    let h = (pack.height as f32 * s).round().max(64.0) as u32;
    let mut buf = PixelBuffer::new(w, h);
    let mut ctx = Ctx {
        stats,
        fonts,
        assets,
        hits: Vec::new(),
        scale: s,
    };
    paint_node(
        &mut buf,
        &pack.root,
        0.0,
        0.0,
        w as f32,
        h as f32,
        s,
        opacity.clamp(0.0, 1.0),
        &mut ctx,
    );
    RenderedPack {
        buf,
        hits: ctx.hits,
    }
}

/// Convenience wrapper without assets (legacy call sites & tests).
pub fn render_eww_pack(
    pack: &EwwPack,
    stats: &SystemStats,
    fonts: &OverlayFonts,
    scale: f32,
    opacity: f32,
) -> PixelBuffer {
    render_eww_pack_assets(pack, stats, fonts, scale, opacity, &EwwAssets::default()).buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallpaper_core::eww_layout::{
        builtin_adi_nord_dashboard, builtin_axarva_sidebar, builtin_eww_pack,
        builtin_tokyo_dashboard,
    };

    fn sample_stats() -> SystemStats {
        SystemStats {
            cpu_usage_pct: 32.0,
            ram_pct: 58.0,
            ram_used_gb: 9.3,
            disk_pct: 44.0,
            disk_total_gb: 512.0,
            disk_used_gb: 225.0,
            volume_pct: Some(72),
            brightness_pct: Some(80),
            battery_pct: Some(88),
            uptime_secs: 4 * 3600 + 18 * 60,
            ..Default::default()
        }
    }

    #[test]
    fn renders_all_three_full_dashboards() {
        let fonts = OverlayFonts::none();
        let stats = sample_stats();
        for pack in [
            builtin_tokyo_dashboard(),
            builtin_axarva_sidebar(),
            builtin_adi_nord_dashboard(),
        ] {
            let buf = render_eww_pack(&pack, &stats, &fonts, 1.0, 1.0);
            assert_eq!(buf.width, pack.width);
            assert_eq!(buf.height, pack.height);
            assert!(
                buf.data.iter().any(|&b| b > 0),
                "{} rendered blank",
                pack.id
            );
        }
    }

    #[test]
    fn every_pack_renders_with_assets_and_reports_action_hits() {
        let fonts = OverlayFonts::load_system();
        assert!(fonts.styled.is_some(), "bundled fonts must load");
        let stats = sample_stats();
        let assets = EwwAssets {
            avatar: Some((2, 2, vec![200; 16])),
            album_art: Some((2, 2, [120u8, 60, 200, 255].repeat(4))),
            backdrop: Some(
                BackdropTexture::from_small_rgba(
                    8,
                    5,
                    vec![90; 160],
                    (1920, 1080),
                    wallpaper_core::backdrop::BackdropSettings::ACRYLIC,
                )
                .unwrap(),
            ),
            origin: (40.0, 30.0),
        };
        for id in wallpaper_core::eww_layout::builtin_eww_pack_ids() {
            let pack = builtin_eww_pack(id).expect("pack");
            let out = render_eww_pack_assets(&pack, &stats, &fonts, 0.75, 1.0, &assets);
            assert!(out.buf.data.iter().any(|&b| b > 0), "{id} blank");
            if !id.starts_with("deskglaze") {
                assert!(!out.hits.is_empty(), "{id} has no hit regions");
                for hit in &out.hits {
                    assert!(hit.x >= -1.0 && hit.y >= -1.0, "{id} hit off-canvas");
                    assert!(hit.w > 0.0 && hit.h > 0.0);
                }
            }
        }
    }

    #[test]
    fn styled_text_uses_bundled_weights() {
        let fonts = OverlayFonts::load_system();
        let light = fonts.styled_font(Some("inter-display"), Some(300));
        let bold = fonts.styled_font(Some("inter"), Some(700));
        let mono = fonts.styled_font(Some("mono"), Some(400));
        assert!(light.is_some() && bold.is_some() && mono.is_some());
        let wl = measure_text_tracked(light, "18:28", 52.0, -0.02);
        assert!(wl > 80.0 && wl < 200.0, "width {wl}");
        // Tracking widens the run.
        let tracked = measure_text_tracked(light, "18:28", 52.0, 0.2);
        assert!(tracked > wl + 40.0);
    }
}
