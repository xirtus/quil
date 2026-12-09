// SPDX-License-Identifier: GPL-3.0-only
//! Allocation-conscious PDF page rasterizer built on `hayro` 0.9.0 with an LRU
//! page cache that recycles `0x00RRGGBB` pixel buffers.

use hayro::hayro_interpret::{InterpreterSettings, TransformExt};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{render_into, RenderCache, RenderSettings};

const MAX_CACHED_PAGES: usize = 8;

/// A rasterized PDF page stored as `0x00RRGGBB` pixels.
pub struct RenderedPage {
    pub pixels: Vec<u32>,
    pub w: usize,
    pub h: usize,
    pub page: usize,
    pub scale: f32,
}

impl RenderedPage {
    fn matches(&self, page: usize, scale: f32) -> bool {
        self.page == page && (self.scale - scale).abs() < 1e-4
    }
}

/// Reusable rasterizer state and LRU page cache.
pub struct RenderPool {
    ctx: Option<RenderContext>,
    resources: Resources,
    pixmap: Option<Pixmap>,
    lru: Vec<RenderedPage>,
    interpreter_settings: InterpreterSettings,
    render_settings: RenderSettings,
}

impl Default for RenderPool {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderPool {
    pub fn new() -> Self {
        Self {
            ctx: None,
            resources: Resources::default(),
            pixmap: None,
            lru: Vec::with_capacity(MAX_CACHED_PAGES),
            interpreter_settings: InterpreterSettings::default(),
            render_settings: RenderSettings::default(),
        }
    }

    pub fn invalidate(&mut self) {
        self.lru.clear();
    }

    /// Renders `page_index` at `scale`, returning a cached bitmap when available.
    pub fn render_cached(&mut self, pdf: &Pdf, page_index: usize, scale: f32) -> Option<&RenderedPage> {
        if let Some(pos) = self.lru.iter().position(|r| r.matches(page_index, scale)) {
            if pos + 1 != self.lru.len() {
                let item = self.lru.remove(pos);
                self.lru.push(item);
            }
            return self.lru.last();
        }

        let mut pixels = if self.lru.len() >= MAX_CACHED_PAGES {
            self.lru.remove(0).pixels
        } else {
            Vec::new()
        };

        let (w, h) = self.render_into_vec(pdf, page_index, scale, &mut pixels)?;
        self.lru.push(RenderedPage {
            pixels,
            w,
            h,
            page: page_index,
            scale,
        });
        self.lru.last()
    }

    fn render_into_vec(
        &mut self,
        pdf: &Pdf,
        page_index: usize,
        scale: f32,
        out: &mut Vec<u32>,
    ) -> Option<(usize, usize)> {
        let pages = pdf.pages();
        let page = pages.get(page_index)?;
        let (pw, ph) = page.render_dimensions();
        let w_u16 = ((pw * scale).round() as u32).clamp(1, u16::MAX as u32) as u16;
        let h_u16 = ((ph * scale).round() as u32).clamp(1, u16::MAX as u32) as u16;

        let ctx = match self.ctx.as_mut() {
            Some(c) if c.width() == w_u16 && c.height() == h_u16 => {
                c.reset();
                c
            }
            _ => {
                self.ctx = Some(RenderContext::new(w_u16, h_u16));
                self.ctx.as_mut().unwrap()
            }
        };

        let cache = RenderCache::new();
        let transform = Affine::scale_non_uniform(scale as f64, scale as f64)
            * page.initial_transform(true).to_kurbo();
        render_into(
            page,
            &cache,
            &self.interpreter_settings,
            &self.render_settings,
            ctx,
            transform,
        );
        ctx.flush();

        let pixmap = match self.pixmap.as_mut() {
            Some(p) if p.width() == w_u16 && p.height() == h_u16 => p,
            _ => {
                self.pixmap = Some(Pixmap::new(w_u16, h_u16));
                self.pixmap.as_mut().unwrap()
            }
        };

        ctx.render_with(
            &mut *pixmap,
            &mut self.resources,
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );

        let (w, h) = (w_u16 as usize, h_u16 as usize);
        out.clear();
        out.reserve(w * h);
        for px in pixmap.data_as_u8_slice().chunks_exact(4) {
            let rgb = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32);
            out.push(rgb);
        }
        Some((w, h))
    }
}
