// SPDX-License-Identifier: GPL-3.0-only
//! Lightweight anti-aliased text rendering into `PixelSurface` via `sex-font`.

use quil_engine_api::PixelSurface;
use sex_font::gamma::blend_humanized;
use sex_font::raster::{scratch_len, FX};
use sex_font::{Font, Render, Synthetic, GEIST_SANS, GEIST_SANS_BOLD};

/// Draws `text` at `(x, y)` (top-left of line box) at `px_size` pixels into `surface`,
/// clipped to `[clip_x0, clip_x1) x [clip_y0, clip_y1)`. Returns the horizontal advance in pixels.
#[allow(clippy::too_many_arguments)]
pub fn draw_text_clipped(
    surface: &mut PixelSurface<'_>,
    text: &str,
    x: i32,
    y: i32,
    px_size: f32,
    rgb: u32,
    bold: bool,
    clip_x0: i32,
    clip_y0: i32,
    clip_x1: i32,
    clip_y1: i32,
) -> i32 {
    let font_bytes = if bold { GEIST_SANS_BOLD } else { GEIST_SANS };
    let Some(font) = Font::new(font_bytes) else {
        return 0;
    };
    let size_64 = ((px_size.max(6.0)) * 64.0) as u32;
    let asc = (font.ascender(size_64) + FX / 2) / FX;
    let desc = (-font.descender(size_64) + FX / 2) / FX;
    let glyph_h = (asc + desc + 4).max(8) as usize;
    let max_glyph_w = ((px_size * 1.6) as usize).max(12);

    let mut acc = vec![0i32; scratch_len(max_glyph_w, glyph_h)];
    let mut cov = vec![0u8; max_glyph_w * glyph_h];

    let render = Render::ui_for(rgb);
    let mut pen_fx: i32 = x * FX;
    let mut prev_glyph = None;

    let x0 = clip_x0.max(0).min(surface.width as i32);
    let y0 = clip_y0.max(0).min(surface.height as i32);
    let x1 = clip_x1.max(0).min(surface.width as i32);
    let y1 = clip_y1.max(0).min(surface.height as i32);

    for ch in text.chars() {
        if ch == '\n' || ch == '\r' {
            continue;
        }
        let Some(gid) = font.glyph(ch as u32) else {
            pen_fx += ((px_size * 0.5) as i32) * FX;
            prev_glyph = None;
            continue;
        };
        if let Some(prev) = prev_glyph {
            pen_fx += font.kerning(prev, gid, size_64);
        }
        let adv = font.advance(gid, size_64);
        let pen_px = pen_fx >> 8;
        if pen_px >= x1 {
            break;
        }
        let sub_x = pen_fx - (pen_px << 8);
        let gw = (((adv + FX - 1) / FX) + 4).clamp(4, max_glyph_w as i32) as usize;
        if pen_px + (gw as i32) > x0 {
            cov[..gw * glyph_h].fill(0);
            let baseline_fx = (asc + 1) * FX;
            if font.draw_rendered(
                gid,
                size_64,
                sub_x + FX,
                baseline_fx,
                gw,
                glyph_h,
                &mut acc,
                &mut cov,
                Synthetic::NONE,
                render,
            ) {
                let stride = surface.stride as usize;
                for gy in 0..glyph_h {
                    let sy = y + gy as i32 - 1;
                    if sy < y0 || sy >= y1 {
                        continue;
                    }
                    let row_off = (sy as usize) * stride;
                    let cov_row = gy * gw;
                    for gx in 0..gw {
                        let c = cov[cov_row + gx];
                        if c == 0 {
                            continue;
                        }
                        let sx = pen_px + gx as i32 - 1;
                        if sx < x0 || sx >= x1 {
                            continue;
                        }
                        let idx = row_off + sx as usize;
                        if idx < surface.pixels.len() {
                            surface.pixels[idx] =
                                blend_humanized(rgb, surface.pixels[idx], c) & 0x00FF_FFFF;
                        }
                    }
                }
            }
        }
        pen_fx += adv;
        prev_glyph = Some(gid);
    }

    (pen_fx >> 8) - x
}
