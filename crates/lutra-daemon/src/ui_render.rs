//! Platform-independent anti-aliased 2D UI & mascot renderer for Lutra IME.
//!
//! Renders into a top-down 32-bit premultiplied BGRA pixel buffer suitable for
//! direct upload via Win32 `UpdateLayeredWindow` (zero extra copies, smooth
//! large rounded corners, soft drop shadows, and silky vector controls on both
//! Windows 10 and Windows 11).

/// Straight (non-premultiplied) RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let inv = 1.0 - t;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * t).round() as u8,
            g: (self.g as f32 * inv + other.g as f32 * t).round() as u8,
            b: (self.b as f32 * inv + other.b as f32 * t).round() as u8,
            a: (self.a as f32 * inv + other.a as f32 * t).round() as u8,
        }
    }
}

/// Dark warm-charcoal palette with soft tangerine-orange accents.
pub mod theme {
    use super::Rgba;

    // Card surface (deep dark charcoal with a subtle warm undertone, soft gradient top -> bottom)
    pub const CARD_BG_TOP: Rgba = Rgba::new(36, 32, 34, 246);      // #242022
    pub const CARD_BG_BOT: Rgba = Rgba::new(24, 21, 23, 248);      // #181517
    pub const CARD_BORDER_TOP: Rgba = Rgba::new(255, 196, 148, 62);
    pub const CARD_BORDER_BOT: Rgba = Rgba::new(218, 152, 108, 34);
    pub const SHADOW_COLOR: Rgba = Rgba::new(10, 8, 9, 255);

    // Subtle warm divider
    pub const DIVIDER: Rgba = Rgba::new(255, 196, 148, 28);

    // Warm tangerine / apricot-orange pills (high contrast with white text)
    pub const ACCENT_TOP: Rgba = Rgba::rgb(255, 148, 68);          // #FF9444
    pub const ACCENT_BOT: Rgba = Rgba::rgb(235, 108, 34);          // #EB6C22
    pub const ACCENT_HOVER_TOP: Rgba = Rgba::rgb(255, 166, 94);    // #FFA65E
    pub const ACCENT_HOVER_BOT: Rgba = Rgba::rgb(245, 124, 48);    // #F57C30
    pub const ACCENT_BORDER: Rgba = Rgba::new(255, 224, 192, 82);

    // Interactive hover surfaces
    pub const HOVER_PILL: Rgba = Rgba::new(255, 168, 102, 36);
    pub const HOVER_PILL_BORDER: Rgba = Rgba::new(255, 196, 146, 44);
    pub const CLOSE_HOVER_BG: Rgba = Rgba::new(255, 106, 106, 46);
    pub const CLOSE_HOVER_FG: Rgba = Rgba::rgb(255, 158, 152);

    // Mode pill (En inactive)
    pub const MODE_EN_BG: Rgba = Rgba::rgb(54, 47, 46);            // #362F2E
    pub const MODE_EN_BG_HOVER: Rgba = Rgba::rgb(68, 59, 57);      // #443B39
    pub const MODE_EN_BORDER: Rgba = Rgba::new(255, 192, 144, 42);
    pub const MODE_EN_TEXT: Rgba = Rgba::rgb(224, 206, 194);       // #E0CEC2
    pub const MODE_CN_TEXT: Rgba = Rgba::rgb(255, 255, 255);

    // Typography
    pub const PREEDIT_TEXT: Rgba = Rgba::rgb(255, 192, 134);       // #FFC086
    pub const BRAND_TEXT: Rgba = Rgba::rgb(252, 240, 232);         // #FCF0E8
    pub const IDX_ACTIVE: Rgba = Rgba::rgb(255, 232, 210);         // #FFE8D2
    pub const TEXT_ACTIVE: Rgba = Rgba::rgb(255, 255, 255);        // #FFFFFF
    pub const IDX_NORMAL: Rgba = Rgba::rgb(164, 148, 138);         // #A4948A
    pub const TEXT_NORMAL: Rgba = Rgba::rgb(244, 237, 232);        // #F4EDE8
    pub const ICON_NORMAL: Rgba = Rgba::rgb(186, 168, 156);        // #BAA89C
    pub const ICON_HOVER: Rgba = Rgba::rgb(255, 244, 236);         // #FFF4EC
    pub const ICON_DISABLED: Rgba = Rgba::new(164, 148, 138, 80);
}

/// Top-down 32-bit premultiplied BGRA pixel canvas.
pub struct Canvas<'a> {
    pub width: i32,
    pub height: i32,
    pub data: &'a mut [u8],
}

impl<'a> Canvas<'a> {
    pub fn new(width: i32, height: i32, data: &'a mut [u8]) -> Self {
        debug_assert!(width >= 0 && height >= 0);
        debug_assert!(data.len() >= (width * height * 4) as usize);
        Self {
            width,
            height,
            data,
        }
    }

    /// Composite a straight RGBA color with additional anti-aliasing coverage `cov` in `[0, 1]`.
    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, c: Rgba, cov: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let sa = (c.a as f32 / 255.0) * cov.clamp(0.0, 1.0);
        if sa <= 0.0005 {
            return;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        let inv = 1.0 - sa;
        let db = self.data[idx] as f32;
        let dg = self.data[idx + 1] as f32;
        let dr = self.data[idx + 2] as f32;
        let da = self.data[idx + 3] as f32;

        let out_b = (c.b as f32 * sa + db * inv).round().clamp(0.0, 255.0) as u8;
        let out_g = (c.g as f32 * sa + dg * inv).round().clamp(0.0, 255.0) as u8;
        let out_r = (c.r as f32 * sa + dr * inv).round().clamp(0.0, 255.0) as u8;
        let out_a = (255.0 * sa + da * inv).round().clamp(0.0, 255.0) as u8;

        self.data[idx] = out_b;
        self.data[idx + 1] = out_g;
        self.data[idx + 2] = out_r;
        self.data[idx + 3] = out_a;
    }

    /// Composite a grayscale alpha mask (e.g. GDI `ANTIALIASED_QUALITY` white-on-black text)
    /// inside `(x0, y0)..(x1, y1)` using `color`.
    pub fn composite_text_mask(
        &mut self,
        mask_bgra: &[u8],
        mask_stride_px: i32,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        color: Rgba,
    ) {
        let sx0 = x0.max(0);
        let sy0 = y0.max(0);
        let sx1 = x1.min(self.width);
        let sy1 = y1.min(self.height);
        for y in sy0..sy1 {
            for x in sx0..sx1 {
                let midx = ((y * mask_stride_px + x) * 4) as usize;
                let b = mask_bgra[midx];
                let g = mask_bgra[midx + 1];
                let r = mask_bgra[midx + 2];
                let cov_u8 = r.max(g).max(b);
                if cov_u8 > 0 {
                    // Slight contrast lift on dark backgrounds keeps CJK glyphs crisp.
                    let cov = (cov_u8 as f32 / 255.0).powf(0.88);
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    /// Soft ambient drop shadow for a rounded rectangle.
    pub fn fill_round_rect_shadow(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        offset_y: f32,
        spread: f32,
        blur: f32,
        color: Rgba,
        max_alpha: f32,
    ) {
        let sy0 = y0 + offset_y;
        let sy1 = y1 + offset_y;
        let pad = (blur + spread).ceil() as i32 + 1;
        let min_x = (x0.floor() as i32 - pad).max(0);
        let min_y = (sy0.floor() as i32 - pad).max(0);
        let max_x = (x1.ceil() as i32 + pad).min(self.width);
        let max_y = (sy1.ceil() as i32 + pad).min(self.height);

        let inv_blur = 1.0 / blur.max(1.0);
        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let d = sdf_round_rect(px, py, x0 - spread, sy0 - spread, x1 + spread, sy1 + spread, radius + spread);
                if d >= blur {
                    continue;
                }
                let a = if d <= 0.0 {
                    max_alpha
                } else {
                    let t = d * inv_blur;
                    max_alpha * (-t * t * 3.2).exp() * (1.0 - t).max(0.0)
                };
                if a > 0.002 {
                    self.blend_pixel(x, y, color, a);
                }
            }
        }
    }

    /// Fill an anti-aliased rounded rectangle with a vertical gradient.
    pub fn fill_round_rect_vgrad(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        top: Rgba,
        bot: Rgba,
    ) {
        let min_x = (x0.floor() as i32 - 1).max(0);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_x = (x1.ceil() as i32 + 1).min(self.width);
        let max_y = (y1.ceil() as i32 + 1).min(self.height);
        let inv_h = 1.0 / (y1 - y0).max(1.0);

        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            let t = ((py - y0) * inv_h).clamp(0.0, 1.0);
            let col = top.lerp(bot, t);
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let d = sdf_round_rect(px, py, x0, y0, x1, y1, radius);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }
    }

    pub fn fill_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, color: Rgba) {
        self.fill_round_rect_vgrad(x0, y0, x1, y1, radius, color, color);
    }

    /// Stroke an anti-aliased rounded rectangle outline (inset inside `[x0..x1, y0..y1]`).
    pub fn stroke_round_rect_vgrad(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        thickness: f32,
        top: Rgba,
        bot: Rgba,
    ) {
        let min_x = (x0.floor() as i32 - 1).max(0);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_x = (x1.ceil() as i32 + 1).min(self.width);
        let max_y = (y1.ceil() as i32 + 1).min(self.height);
        let inv_h = 1.0 / (y1 - y0).max(1.0);
        let half_t = thickness * 0.5;

        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            let t = ((py - y0) * inv_h).clamp(0.0, 1.0);
            let col = top.lerp(bot, t);
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let d = sdf_round_rect(px, py, x0 + half_t, y0 + half_t, x1 - half_t, y1 - half_t, (radius - half_t).max(0.0));
                let ring_d = d.abs() - half_t;
                let cov = (0.5 - ring_d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }
    }

    /// Draw a soft subtle top highlight rim inside a rounded card to enhance roundness.
    pub fn draw_card_shell(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, scale: f32) {
        // Layered ambient shadow (soft wide halo + closer contact shadow)
        self.fill_round_rect_shadow(
            x0,
            y0,
            x1,
            y1,
            radius,
            3.5 * scale,
            0.0,
            9.0 * scale,
            theme::SHADOW_COLOR,
            0.34,
        );
        self.fill_round_rect_shadow(
            x0,
            y0,
            x1,
            y1,
            radius,
            1.2 * scale,
            0.0,
            3.0 * scale,
            theme::SHADOW_COLOR,
            0.26,
        );

        // Main deep midnight-indigo rounded surface with subtle top-rim sheen
        let min_x = (x0.floor() as i32 - 1).max(0);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_x = (x1.ceil() as i32 + 1).min(self.width);
        let max_y = (y1.ceil() as i32 + 1).min(self.height);
        let inv_h = 1.0 / (y1 - y0).max(1.0);
        let sheen_h = (22.0 * scale).max(1.0);

        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            let t = ((py - y0) * inv_h).clamp(0.0, 1.0);
            let base = theme::CARD_BG_TOP.lerp(theme::CARD_BG_BOT, t);
            let sheen_t = (1.0 - ((py - y0) / sheen_h).clamp(0.0, 1.0)).powi(2);
            let col = Rgba::new(
                (base.r as f32 + sheen_t * 20.0).min(255.0) as u8,
                (base.g as f32 + sheen_t * 15.0).min(255.0) as u8,
                (base.b as f32 + sheen_t * 12.0).min(255.0) as u8,
                base.a,
            );
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let d = sdf_round_rect(px, py, x0, y0, x1, y1, radius);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }

        // Crisp translucent cool-indigo rim
        self.stroke_round_rect_vgrad(
            x0,
            y0,
            x1,
            y1,
            radius,
            1.0 * scale.max(1.0),
            theme::CARD_BORDER_TOP,
            theme::CARD_BORDER_BOT,
        );
    }

    /// Draw an anti-aliased rounded line segment (capsule).
    pub fn fill_capsule_segment(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        half_w: f32,
        color: Rgba,
    ) {
        let pad = half_w.ceil() as i32 + 2;
        let min_x = (x0.min(x1).floor() as i32 - pad).max(0);
        let min_y = (y0.min(y1).floor() as i32 - pad).max(0);
        let max_x = (x0.max(x1).ceil() as i32 + pad).min(self.width);
        let max_y = (y0.max(y1).ceil() as i32 + pad).min(self.height);

        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;

        for y in min_y..max_y {
            let py = y as f32 + 0.5;
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let t = if len_sq > 1e-6 {
                    (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cx = x0 + dx * t;
                let cy = y0 + dy * t;
                let d = ((px - cx).hypot(py - cy)) - half_w;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    /// Draw a clean horizontal hairline divider with soft faded ends.
    pub fn draw_h_divider(&mut self, x0: f32, x1: f32, y: f32, color: Rgba) {
        let iy = y.round() as i32;
        if iy < 0 || iy >= self.height {
            return;
        }
        let sx0 = (x0.floor() as i32).max(0);
        let sx1 = (x1.ceil() as i32).min(self.width);
        let len = (x1 - x0).max(1.0);
        let fade = (len * 0.08).min(14.0).max(1.0);
        for x in sx0..sx1 {
            let px = x as f32 + 0.5;
            let edge = ((px - x0).min(x1 - px) / fade).clamp(0.0, 1.0);
            self.blend_pixel(x, iy, color, edge);
        }
    }

    /// Draw a clean vertical hairline divider with soft faded ends.
    pub fn draw_v_divider(&mut self, x: f32, y0: f32, y1: f32, color: Rgba) {
        let ix = x.round() as i32;
        if ix < 0 || ix >= self.width {
            return;
        }
        let sy0 = (y0.floor() as i32).max(0);
        let sy1 = (y1.ceil() as i32).min(self.height);
        let len = (y1 - y0).max(1.0);
        let fade = (len * 0.18).min(5.0).max(1.0);
        for y in sy0..sy1 {
            let py = y as f32 + 0.5;
            let edge = ((py - y0).min(y1 - py) / fade).clamp(0.0, 1.0);
            self.blend_pixel(ix, y, color, edge);
        }
    }

    /// Draw a vector chevron icon centered at `(cx, cy)`.
    pub fn draw_chevron(&mut self, cx: f32, cy: f32, size: f32, dir: ChevronDir, color: Rgba) {
        let s = size * 0.5;
        let hw = (size * 0.12).clamp(0.65, 1.35);
        match dir {
            ChevronDir::Left => {
                self.fill_capsule_segment(cx + s * 0.45, cy - s * 0.85, cx - s * 0.45, cy, hw, color);
                self.fill_capsule_segment(cx - s * 0.45, cy, cx + s * 0.45, cy + s * 0.85, hw, color);
            }
            ChevronDir::Right => {
                self.fill_capsule_segment(cx - s * 0.45, cy - s * 0.85, cx + s * 0.45, cy, hw, color);
                self.fill_capsule_segment(cx + s * 0.45, cy, cx - s * 0.45, cy + s * 0.85, hw, color);
            }
            ChevronDir::Down => {
                self.fill_capsule_segment(cx - s * 0.85, cy - s * 0.35, cx, cy + s * 0.45, hw, color);
                self.fill_capsule_segment(cx, cy + s * 0.45, cx + s * 0.85, cy - s * 0.35, hw, color);
            }
            ChevronDir::Up => {
                self.fill_capsule_segment(cx - s * 0.85, cy + s * 0.4, cx, cy - s * 0.4, hw, color);
                self.fill_capsule_segment(cx, cy - s * 0.4, cx + s * 0.85, cy + s * 0.4, hw, color);
            }
        }
    }

    /// Draw a crisp rounded minimize/collapse `—` icon centered at `(cx, cy)`.
    pub fn draw_minimize_icon(&mut self, cx: f32, cy: f32, size: f32, color: Rgba) {
        let s = size * 0.48;
        let hw = (size * 0.11).clamp(0.65, 1.3);
        self.fill_capsule_segment(cx - s, cy, cx + s, cy, hw, color);
    }

    /// Draw a crisp rounded close `×` icon centered at `(cx, cy)`.
    pub fn draw_close_icon(&mut self, cx: f32, cy: f32, size: f32, color: Rgba) {
        let s = size * 0.44;
        let hw = (size * 0.11).clamp(0.65, 1.3);
        self.fill_capsule_segment(cx - s, cy - s, cx + s, cy + s, hw, color);
        self.fill_capsule_segment(cx + s, cy - s, cx - s, cy + s, hw, color);
    }

    /// Draw a taskbar tray icon: plump otter badge plus a bottom-right status dot
    /// (warm orange for Chinese mode, cool charcoal with silver rim for English mode).
    pub fn draw_tray_otter_icon(&mut self, chinese_mode: bool) {
        let size = self.width.min(self.height) as f32;
        self.draw_tada_otter_badge(size * 0.47, size * 0.47, size * 0.45);

        let dot_cx = size * 0.78;
        let dot_cy = size * 0.78;
        let outer_r = size * 0.21;
        let inner_r = size * 0.155;
        let rim = Rgba::rgb(26, 22, 24);
        let fill = if chinese_mode {
            theme::ACCENT_TOP
        } else {
            Rgba::rgb(138, 130, 126)
        };
        let min_x = ((dot_cx - outer_r - 1.5).floor() as i32).max(0);
        let min_y = ((dot_cy - outer_r - 1.5).floor() as i32).max(0);
        let max_x = ((dot_cx + outer_r + 1.5).ceil() as i32).min(self.width);
        let max_y = ((dot_cy + outer_r + 1.5).ceil() as i32).min(self.height);
        for y in min_y..max_y {
            for x in min_x..max_x {
                let d = ((x as f32 + 0.5 - dot_cx).hypot(y as f32 + 0.5 - dot_cy)) - outer_r;
                let cov_outer = (0.5 - d).clamp(0.0, 1.0);
                if cov_outer > 0.0 {
                    self.blend_pixel(x, y, rim, cov_outer);
                }
                let d_in = ((x as f32 + 0.5 - dot_cx).hypot(y as f32 + 0.5 - dot_cy)) - inner_r;
                let cov_in = (0.5 - d_in).clamp(0.0, 1.0);
                if cov_in > 0.0 {
                    self.blend_pixel(x, y, fill, cov_in);
                }
            }
        }
    }

    /// Draw the tada-inspired "小水獭" (Lutra) otter mascot badge!
    ///
    /// Features:
    /// - Soft periwinkle-lavender circular badge glow
    /// - Plump pure-white rounded dome otter head with smooth chubby cheeks
    /// - Sleek tiny low-set side ears (zero bear-ear silhouette!)
    /// - Cozy centered glossy dark-navy oval eyes + cute rounded otter nose + subtle blush
    /// - Signature periwinkle-blue shoulders and playful raised waving paw on the bottom-right
    ///
    /// Uses 4×4 supersampling inside the badge bounding box for silky-smooth curves at all DPIs.
    pub fn draw_tada_otter_badge(&mut self, cx: f32, cy: f32, radius: f32) {
        let pad = 2;
        let min_x = ((cx - radius).floor() as i32 - pad).max(0);
        let min_y = ((cy - radius).floor() as i32 - pad).max(0);
        let max_x = ((cx + radius).ceil() as i32 + pad).min(self.width);
        let max_y = ((cy + radius).ceil() as i32 + pad).min(self.height);

        let inv_r = 1.0 / radius.max(1.0);
        let show_eye_glint = radius >= 9.0;

        // 4×4 stratified subpixel grid
        const OFFSETS: [f32; 4] = [0.125, 0.375, 0.625, 0.875];

        for py_i in min_y..max_y {
            for px_i in min_x..max_x {
                let mut acc_r = 0.0f32;
                let mut acc_g = 0.0f32;
                let mut acc_b = 0.0f32;
                let mut acc_a = 0.0f32;

                for &oy in &OFFSETS {
                    let ny = (py_i as f32 + oy - cy) * inv_r;
                    for &ox in &OFFSETS {
                        let nx = (px_i as f32 + ox - cx) * inv_r;
                        let (sr, sg, sb, sa) = sample_tada_otter(nx, ny, show_eye_glint);
                        acc_r += sr * sa;
                        acc_g += sg * sa;
                        acc_b += sb * sa;
                        acc_a += sa;
                    }
                }

                let a = acc_a * (1.0 / 16.0);
                if a <= 0.002 {
                    continue;
                }
                let r = (acc_r / acc_a).round().clamp(0.0, 255.0) as u8;
                let g = (acc_g / acc_a).round().clamp(0.0, 255.0) as u8;
                let b = (acc_b / acc_a).round().clamp(0.0, 255.0) as u8;
                self.blend_pixel(px_i, py_i, Rgba::rgb(r, g, b), a);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChevronDir {
    Left,
    Right,
    Up,
    Down,
}

/// Exact SDF of a rounded rectangle `[x0..x1, y0..y1]` with corner radius `r`.
#[inline]
pub fn sdf_round_rect(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = ((x1 - x0) * 0.5).max(0.0);
    let hy = ((y1 - y0) * 0.5).max(0.0);
    let rr = r.min(hx).min(hy).max(0.0);
    let qx = (px - cx).abs() - (hx - rr);
    let qy = (py - cy).abs() - (hy - rr);
    let out = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    out + inside - rr
}

/// Polynomial smooth minimum for organic plump shapes (head + cheeks + tiny side ears).
#[inline]
fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

/// Approximate SDF of an axis-aligned ellipse centered at `(cx, cy)` with radii `(rx, ry)`.
#[inline]
fn sdf_ellipse(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (x - cx) / rx;
    let dy = (y - cy) / ry;
    let k0 = dx.hypot(dy);
    if k0 < 1e-6 {
        return -rx.min(ry);
    }
    let k1 = (dx / rx).hypot(dy / ry);
    k0 * (k0 - 1.0) / k1
}

/// Approximate SDF of a rotated ellipse centered at `(cx, cy)`.
#[inline]
fn sdf_rot_ellipse(
    x: f32,
    y: f32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    cos_a: f32,
    sin_a: f32,
) -> f32 {
    let tx = x - cx;
    let ty = y - cy;
    let lx = tx * cos_a + ty * sin_a;
    let ly = -tx * sin_a + ty * cos_a;
    sdf_ellipse(lx, ly, 0.0, 0.0, rx, ry)
}

/// Blend `(sr, sg, sb)` with alpha `sa` onto an opaque `(r, g, b)` surface.
#[inline]
fn over_rgb(dst: (f32, f32, f32), src: (f32, f32, f32), sa: f32) -> (f32, f32, f32) {
    let a = sa.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    (
        dst.0 * inv + src.0 * a,
        dst.1 * inv + src.1 * a,
        dst.2 * inv + src.2 * a,
    )
}

/// Evaluate the tada-inspired otter mascot at normalized badge coordinates `(x, y)` in `[-1, 1]`.
/// Returns straight `(r, g, b, alpha)` where RGB are in `0..=255` and alpha in `0..=1`.
fn sample_tada_otter(x: f32, y: f32, show_eye_glint: bool) -> (f32, f32, f32, f32) {
    let dist_badge = x.hypot(y);
    if dist_badge > 1.02 {
        return (0.0, 0.0, 0.0, 0.0);
    }

    // 1. Soft creamy peach-apricot circular badge backdrop (bright & cozy so tangerine paw pops!)
    let grad_t = ((x * 0.30 + y * 0.85) * 0.5 + 0.5).clamp(0.0, 1.0);
    let mut col = (
        255.0 * (1.0 - grad_t) + 255.0 * grad_t, // R: warm cream-peach -> soft apricot
        228.0 * (1.0 - grad_t) + 188.0 * grad_t, // G
        196.0 * (1.0 - grad_t) + 138.0 * grad_t, // B
    );

    // Subtle dreamy warm-coral glow in lower-left corner
    let glow_d = ((x + 0.55).hypot(y - 0.50) / 1.10).clamp(0.0, 1.0);
    let glow_a = (1.0 - glow_d) * (1.0 - glow_d) * 0.36;
    col = over_rgb(col, (255.0, 174.0, 152.0), glow_a);

    // 2. Warm tangerine-orange lower body/shoulders peeking at bottom
    let d_body = sdf_ellipse(x, y, -0.04, 0.94, 0.72, 0.50);
    if d_body < 0.02 {
        let body_shade = ((y - 0.45) * 0.9 + (x + 0.1) * 0.25).clamp(0.0, 1.0);
        let body_col = (
            245.0 * (1.0 - body_shade) + 210.0 * body_shade,
            130.0 * (1.0 - body_shade) + 88.0 * body_shade,
            50.0 * (1.0 - body_shade) + 28.0 * body_shade,
        );
        col = over_rgb(col, body_col, 1.0);
    }

    // 3. Plump snow-white otter head + smooth cheeks + tiny low-set side ears (NOT bear ears!)
    // Head sits slightly up-left to balance the cute raised orange paw on bottom-right.
    let d_dome = sdf_ellipse(x, y, -0.07, -0.15, 0.56, 0.51);
    let d_cheeks = sdf_ellipse(x, y, -0.05, 0.24, 0.67, 0.53);
    let mut d_head = smin(d_dome, d_cheeks, 0.25);

    // Tiny sleek low-set side nub ears (~30% down the head, tucked gently against the temples)
    let d_ear_l = sdf_rot_ellipse(x, y, -0.57, -0.25, 0.125, 0.085, 0.90, -0.44);
    let d_ear_r = sdf_rot_ellipse(x, y, 0.43, -0.25, 0.125, 0.085, 0.90, 0.44);
    d_head = smin(d_head, d_ear_l, 0.09);
    d_head = smin(d_head, d_ear_r, 0.09);

    // White belly/chest blending down smoothly
    let d_chest = sdf_ellipse(x, y, -0.15, 0.78, 0.46, 0.44);
    let d_white_silhouette = smin(d_head, d_chest, 0.16);

    if d_white_silhouette < 0.0 {
        // Soft 3D-lite spherical shading on the white otter fur (bright snow-white top-left,
        // soft warm ivory-peach shading toward lower-right edge)
        let shade = (((x + 0.28) * 0.40 + (y + 0.30) * 0.50) * 0.70).clamp(0.0, 1.0);
        let rim = (-d_white_silhouette * 4.5).clamp(0.0, 1.0);
        let edge_warm = (1.0 - rim) * 0.32;
        let t = (shade * 0.62 + edge_warm).clamp(0.0, 1.0);
        let fur = (
            255.0 * (1.0 - t) + 246.0 * t,
            253.0 * (1.0 - t) + 230.0 * t,
            250.0 * (1.0 - t) + 216.0 * t,
        );
        col = fur;

        // Subtle warm inner ear dimple on left & right low-set ears
        let d_ear_in_l = sdf_ellipse(x, y, -0.57, -0.25, 0.052, 0.036);
        let d_ear_in_r = sdf_ellipse(x, y, 0.43, -0.25, 0.052, 0.036);
        if d_ear_in_l < 0.0 || d_ear_in_r < 0.0 {
            col = over_rgb(col, (244.0, 198.0, 168.0), 0.48);
        }

        // Soft warm-pastel cheek blush for extra cuteness & roundness
        let blush_l = ((x + 0.36).hypot((y - 0.12) * 1.25) / 0.22).clamp(0.0, 1.0);
        let blush_r = ((x - 0.24).hypot((y - 0.12) * 1.25) / 0.22).clamp(0.0, 1.0);
        let blush_a = ((1.0 - blush_l).powi(2) + (1.0 - blush_r).powi(2)) * 0.24;
        if blush_a > 0.005 {
            col = over_rgb(col, (255.0, 152.0, 128.0), blush_a);
        }

        // Cozy soft muzzle pill highlight right around nose (very subtle otter snout plumpness)
        let d_muzzle = sdf_ellipse(x, y, -0.06, 0.11, 0.19, 0.12);
        if d_muzzle < 0.0 {
            col = over_rgb(col, (255.0, 255.0, 255.0), 0.35);
        }
    }

    // 4. Tada-style close-set glossy dark eyes + cute rounded otter nose
    let eye_col = (40.0, 28.0, 26.0);
    let d_eye_l = sdf_ellipse(x, y, -0.23, -0.07, 0.086, 0.118);
    let d_eye_r = sdf_ellipse(x, y, 0.11, -0.07, 0.086, 0.118);
    if d_eye_l < 0.0 || d_eye_r < 0.0 {
        col = eye_col;
        if show_eye_glint {
            let gl_l = (x + 0.255).hypot(y + 0.11);
            let gl_r = (x - 0.085).hypot(y + 0.11);
            if gl_l < 0.035 || gl_r < 0.035 {
                col = (255.0, 255.0, 255.0);
            }
        }
    }

    // Cute rounded-bean / soft-triangle dark otter nose nestled right between eyes
    let d_nose_top = sdf_ellipse(x, y, -0.06, 0.042, 0.095, 0.060);
    let d_nose_tip = sdf_ellipse(x, y, -0.06, 0.078, 0.056, 0.046);
    let d_nose = smin(d_nose_top, d_nose_tip, 0.042);
    if d_nose < 0.0 {
        col = (48.0, 32.0, 28.0);
        if show_eye_glint {
            let ng = ((x + 0.082) / 0.040).hypot((y - 0.024) / 0.022);
            if ng < 1.0 {
                col = over_rgb(col, (255.0, 206.0, 174.0), 0.45);
            }
        }
    }

    // 5. Playful tangerine-orange waving paw on lower-right!
    // Soft cast shadow on the white cheek right behind the paw
    let d_paw_shadow = sdf_rot_ellipse(x, y, 0.42, 0.50, 0.22, 0.36, 0.80, 0.60);
    if d_white_silhouette < 0.0 && d_paw_shadow < 0.10 {
        let sa = ((0.10 - d_paw_shadow) / 0.14).clamp(0.0, 1.0) * 0.20;
        col = over_rgb(col, (176.0, 74.0, 22.0), sa);
    }

    // Main waving tangerine flipper-paw (angled playfully up-right)
    let d_paw_main = sdf_rot_ellipse(x, y, 0.48, 0.52, 0.21, 0.39, 0.78, 0.62);
    // Cute rounded thumb-nub on the inner-left side of the waving paw
    let d_paw_thumb = sdf_rot_ellipse(x, y, 0.29, 0.45, 0.11, 0.14, 0.90, -0.44);
    let d_paw = smin(d_paw_main, d_paw_thumb, 0.08);
    if d_paw < 0.0 {
        let pt = (((x - 0.32) * 0.55 + (y - 0.20) * 0.75) * 1.05).clamp(0.0, 1.0);
        let paw_col = (
            255.0 * (1.0 - pt) + 220.0 * pt,
            148.0 * (1.0 - pt) + 92.0 * pt,
            66.0 * (1.0 - pt) + 28.0 * pt,
        );
        col = paw_col;
        // Soft glossy highlight rim on upper edge of the orange paw (smoothly faded)
        let rim_paw = (-d_paw * 6.0).clamp(0.0, 1.0);
        let y_fade = ((0.55 - y) / 0.25).clamp(0.0, 1.0);
        if rim_paw < 0.35 && y_fade > 0.0 {
            col = over_rgb(col, (255.0, 206.0, 158.0), (0.35 - rim_paw) * 0.85 * y_fade);
        }
    }

    // 6. Soft outer circular badge rim + anti-aliased edge
    if dist_badge > 0.91 && dist_badge <= 1.0 {
        let rim_t = ((dist_badge - 0.91) / 0.09).clamp(0.0, 1.0);
        col = over_rgb(col, (255.0, 236.0, 218.0), rim_t * 0.42);
    }

    let badge_a = if dist_badge <= 1.0 { 1.0 } else { 0.0 };
    (col.0, col.1, col.2, badge_a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_tada_otter_badge_with_white_face_and_orange_paw() {
        let mut buf = vec![0u8; 64 * 64 * 4];
        let mut canvas = Canvas::new(64, 64, &mut buf);
        canvas.draw_tada_otter_badge(32.0, 32.0, 28.0);

        // Center-upper forehead should be bright white-ish
        let fh_idx = ((22 * 64 + 30) * 4) as usize;
        assert!(buf[fh_idx + 3] > 250, "forehead alpha should be opaque");
        assert!(buf[fh_idx + 2] > 235 && buf[fh_idx + 1] > 225 && buf[fh_idx] > 210);

        // Lower-right paw area should be distinctly warm orange (R > B)
        let paw_idx = ((44 * 64 + 45) * 4) as usize;
        assert!(buf[paw_idx + 3] > 250, "paw alpha should be opaque");
        assert!(
            buf[paw_idx + 2] > buf[paw_idx] + 80,
            "paw should be warm orange, got BGRA={:?}",
            &buf[paw_idx..paw_idx + 4]
        );

        // Outside the badge circle should be fully transparent
        let out_idx = ((2 * 64 + 2) * 4) as usize;
        assert_eq!(buf[out_idx + 3], 0);
    }

    #[test]
    fn card_shell_has_transparent_corners_and_opaque_center() {
        let mut buf = vec![0u8; 160 * 80 * 4];
        let mut canvas = Canvas::new(160, 80, &mut buf);
        canvas.draw_card_shell(12.0, 10.0, 148.0, 68.0, 14.0, 1.0);

        // Far corner outside shadow should remain transparent
        assert_eq!(buf[3], 0);

        // Center should be deep warm dark charcoal (R >= B, dark)
        let mid = ((40 * 160 + 80) * 4) as usize;
        assert!(buf[mid + 3] > 235);
        assert!(buf[mid + 2] >= buf[mid], "card should have subtle warm dark tint");
    }

    #[test]
    fn tray_icon_reflects_chinese_vs_english_mode() {
        let mut cn = vec![0u8; 32 * 32 * 4];
        Canvas::new(32, 32, &mut cn).draw_tray_otter_icon(true);

        let mut en = vec![0u8; 32 * 32 * 4];
        Canvas::new(32, 32, &mut en).draw_tray_otter_icon(false);

        // Status dot center at (25, 25): CN should be vivid warm orange (R >> B), EN neutral gray.
        let dot = (25 * 32 + 25) * 4;
        assert!(cn[dot + 3] > 240);
        assert!(en[dot + 3] > 240);
        assert!(cn[dot + 2] > cn[dot] + 120, "CN dot should be warm orange");
        assert!((en[dot + 2] as i32 - en[dot] as i32).abs() < 30, "EN dot should be neutral");
    }
}
