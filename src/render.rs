use crate::pet::{PetPackage, CELL_H, CELL_W};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    GetDC, GetTextExtentPoint32W, ReleaseDC, SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, BI_RGB, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CALCRECT,
    DT_CENTER, DT_EDITCONTROL, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP, DT_WORDBREAK, FW_SEMIBOLD, TRANSPARENT, AC_SRC_ALPHA,
    AC_SRC_OVER,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    UpdateLayeredWindow, ULW_ALPHA,
};

pub const BUBBLE_ZONE_BASE: f32 = 250.0;
pub const FOOTER_BASE: f32 = 70.0;
pub const WIN_MIN_W_BASE: f32 = 388.0;
pub const SIDE_PILL_MAX_W_BASE: f32 = 222.0;
pub const SIDE_PILL_GAP_BASE: f32 = 4.0;
pub const SIDE_PILL_ARC_BASE: f32 = 14.0;
pub const SIDE_PILL_ZONE_BASE: f32 = 250.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideWing {
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub win_w: i32,
    pub win_h: i32,
    pub core_w: i32,
    pub core_x: i32,
    pub side: SideWing,
    pub cell_w: i32,
    pub cell_h: i32,
    pub cell_x: i32,
    pub cell_y: i32,
    pub bubble_zone: i32,
    pub ui: f32,
    pub render_scale: f32,
}

impl Layout {
    pub fn new(user_scale: f32, dpi_scale: f32) -> Self {
        Self::with_side(user_scale, dpi_scale, SideWing::None)
    }

    pub fn with_side(user_scale: f32, dpi_scale: f32, side: SideWing) -> Self {
        let ui = dpi_scale.max(0.5);
        let render_scale = (user_scale * dpi_scale).clamp(0.25, 4.0);
        let cell_w = (CELL_W as f32 * render_scale).round().max(48.0) as i32;
        let cell_h = (CELL_H as f32 * render_scale).round().max(52.0) as i32;
        let bubble_zone = (BUBBLE_ZONE_BASE * ui).round() as i32;
        let core_w = cell_w.max((WIN_MIN_W_BASE * ui).round() as i32);
        let margin = (core_w - cell_w) / 2;
        let pill_zone = (SIDE_PILL_ZONE_BASE * ui).round() as i32;
        let side_w = match side {
            SideWing::None => 0,
            SideWing::Left | SideWing::Right => (pill_zone - margin).max(0),
        };
        let win_w = core_w + side_w;
        let core_x = if side == SideWing::Left { side_w } else { 0 };
        let win_h = cell_h + bubble_zone + (FOOTER_BASE * ui).round() as i32;
        let cell_x = core_x + (core_w - cell_w) / 2;
        let cell_y = bubble_zone;
        Self { win_w, win_h, core_w, core_x, side, cell_w, cell_h, cell_x, cell_y, bubble_zone, ui, render_scale }
    }

    pub fn core_cx(&self) -> f32 {
        self.core_x as f32 + self.core_w as f32 / 2.0
    }
}

const ICON_CELL: u32 = 64;
static ICON_ATLAS_BYTES: &[u8] = include_bytes!("../assets/icons.webp");

fn icon_atlas() -> Option<&'static image::RgbaImage> {
    static ATLAS: std::sync::OnceLock<Option<image::RgbaImage>> = std::sync::OnceLock::new();
    ATLAS.get_or_init(|| image::load_from_memory(ICON_ATLAS_BYTES).ok().map(|im| im.to_rgba8())).as_ref()
}

fn icon_grid_cell(name: &str) -> (u32, u32) {
    match name {
        "edit" => (0, 0),
        "create" => (1, 0),
        "read" => (2, 0),
        "search" => (3, 0),
        "web" => (0, 1),
        "test" => (1, 1),
        "build" => (2, 1),
        "install" => (3, 1),
        "server" => (0, 2),
        "git" => (1, 2),
        "delegate" => (2, 2),
        "todo" => (3, 2),
        "shield" => (0, 3),
        "ok" => (1, 3),
        "error" => (2, 3),
        _ => (3, 3), // command
    }
}

/// Straight-alpha RGBA? No: premultiplied BGRA canvas ready for UpdateLayeredWindow.
pub struct Canvas {
    /// ultimo quadro do pet: (pet, linha, coluna, largura, altura), pixels
    frame: Option<((String, u32, u32, u32, u32), Vec<u8>)>,
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Self { frame: None, w, h, px: vec![0; w * h * 4] }
    }

    pub fn clear(&mut self) {
        self.px.fill(0);
    }

    pub fn alpha_at(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return 0;
        }
        self.px[((y as usize) * self.w + x as usize) * 4 + 3]
    }

    /// Blit one atlas cell (row/col) into the pet area of the canvas, premultiplied BGRA.
    pub fn blit_cell(&mut self, pet: &PetPackage, row: u32, col: u32, layout: &Layout) -> bool {
        let Some(sub) = pet.cell(row, col) else { return false };
        let tw = layout.cell_w as u32;
        let th = layout.cell_h as u32;
        // o mesmo quadro aparece em varios desenhos seguidos: guarda o ultimo ja redimensionado
        let key = (pet.id.clone(), row, col, tw, th);
        let cached = self.frame.take().filter(|f| f.0 == key).map(|f| f.1);
        let frame: Vec<u8> = match cached {
            Some(f) => f,
            None if tw == CELL_W && th == CELL_H => sub.into_raw(),
            None => image::imageops::resize(&sub, tw, th, image::imageops::FilterType::CatmullRom).into_raw(),
        };
        let ox = layout.cell_x as usize;
        let oy = layout.cell_y as usize;
        for y in 0..th as usize {
            let dy = oy + y;
            if dy >= self.h { break; }
            for x in 0..tw as usize {
                let dx = ox + x;
                if dx >= self.w { break; }
                let si = (y * tw as usize + x) * 4;
                let di = (dy * self.w + dx) * 4;
                let a = frame[si + 3] as u32;
                if a == 0 {
                    continue;
                }
                // premultiply straight RGBA -> BGRA
                let r = (frame[si] as u32 * a + 127) / 255;
                let g = (frame[si + 1] as u32 * a + 127) / 255;
                let b = (frame[si + 2] as u32 * a + 127) / 255;
                self.px[di] = b as u8;
                self.px[di + 1] = g as u8;
                self.px[di + 2] = r as u8;
                self.px[di + 3] = a as u8;
            }
        }
        self.frame = Some((key, frame));
        true
    }

    /// Motion bubble: pops in small with typing dots, grows smoothly while words
    /// rise/fade in with a staggered spring-like reveal.
    pub fn draw_bubble_anim(&mut self, layout: &Layout, plan: &MotionText, elapsed_ms: f32, remaining_ms: f32, dt_ms: f32, anim: &mut BubbleAnim, bottom_reserve: i32) -> bool {
        if elapsed_ms < 0.0 { return false; }
        let ui = layout.ui;
        let pad = (11.0 * ui).round() as i32;
        let min_w = 58.0 * ui;
        let min_h = 34.0 * ui;
        let max_w = (layout.core_w as f32 - 10.0 * ui).max(min_w);
        let line_h = plan.line_h as f32;

        let type_elapsed = elapsed_ms - BUBBLE_TYPE_DELAY_MS;
        let word_p = |start: f32| -> f32 {
            if type_elapsed <= start { 0.0 } else { ease_out_cubic(((type_elapsed - start) / BUBBLE_WORD_MS).clamp(0.0, 1.0)) }
        };

        // target bubble size follows the revealed words
        let mut target_w = min_w;
        let mut target_h = min_h;
        let mut any_started = false;
        for w in &plan.words {
            if word_p(w.start_ms) > 0.0 { any_started = true; }
            // o balao abre um pouco antes da letra chegar
            let p = word_p(w.start_ms - 150.0);
            if p <= 0.0 { continue; }
            let glyph_w = (w.w - 6) as f32;
            let right = (w.x + 3) as f32 + glyph_w * p;
            target_w = target_w.max((right + (pad * 2) as f32).min(max_w));
            let line_top = (w.y + 3) as f32;
            target_h = target_h.max(line_top + line_h * p + (pad * 2) as f32);
        }
        target_h = target_h.min((layout.bubble_zone - 8) as f32).max(min_h);

        if anim.cur_w <= 0.0 || anim.cur_h <= 0.0 {
            anim.cur_w = min_w * 0.96;
            anim.cur_h = min_h * 0.96;
        }
        let dt = dt_ms.clamp(0.0, 120.0);
        spring(&mut anim.cur_w, &mut anim.vel_w, target_w, dt, 21.0, 0.82);
        spring(&mut anim.cur_h, &mut anim.vel_h, target_h, dt, 17.0, 0.74);
        anim.cur_w = anim.cur_w.clamp(min_w * 0.9, max_w);
        anim.cur_h = anim.cur_h.clamp(min_h * 0.9, (layout.bubble_zone - 4) as f32);

        // pop-in / breathing / fade-out
        let p_out = ease_in_cubic(1.0 - remaining_ms / BUBBLE_EXIT_MS);
        let p_in = (elapsed_ms / BUBBLE_ENTER_MS).clamp(0.0, 1.0);
        let pop = 0.72 + 0.28 * ease_out_back(p_in);
        let alpha_in = (elapsed_ms / 120.0).clamp(0.0, 1.0);
        let settle = (elapsed_ms / 280.0).clamp(0.0, 1.0);
        let breathe = 1.0 + 0.007 * settle * (elapsed_ms / 2300.0 * std::f32::consts::TAU).sin();
        let s = pop * breathe * (1.0 - 0.22 * p_out);
        let alpha = alpha_in * (1.0 - p_out);
        if alpha <= 0.004 { return false; }
        let slide_y = (1.0 - ease_out_cubic(p_in)) * (7.0 * ui) + p_out * 5.0 * ui;

        let (hw, hh) = ((anim.cur_w * s).max(8.0) / 2.0, (anim.cur_h * s).max(8.0) / 2.0);
        let cx_f = layout.core_cx();
        let y2_f = (layout.bubble_zone - bottom_reserve) as f32 - 6.0 * ui + slide_y;
        let cy_f = y2_f - hh;
        let radius = (11.0 * ui * s).min(hh).max(4.0);
        const BG: (f32, f32, f32) = (252.0, 250.0, 246.0);
        const BORDER: (f32, f32, f32) = (70.0, 60.0, 52.0);
        self.shadow(cx_f, cy_f + 2.5 * ui, hw + ui, hh + ui, radius, 3.0 * ui, 0.15 * alpha);
        self.rrect(cx_f, cy_f, hw, hh, radius, BORDER, 0.965 * alpha);
        self.rrect(cx_f, cy_f, hw - 1.2 * ui, hh - 1.2 * ui, radius - 1.2 * ui, BG, alpha);

        if !any_started {
            let dot_t = elapsed_ms / 160.0;
            for i in 0..3 {
                let phase = dot_t - i as f32 * 0.55;
                let k = phase.sin().max(0.0) * 0.55 + 0.45;
                let dx = (i as f32 - 1.0) * 8.5 * ui;
                self.blend_circle(cx_f + dx, cy_f + 0.5 * ui, 2.6 * ui, 92.0, 86.0, 78.0, 0.85 * k * alpha);
            }
            return true;
        }

        // rabinho apontando para o pet
        for (r, dy) in [(4.2f32, 1.5f32), (2.4, 8.0)] {
            if bottom_reserve > 0 { break; }
            let y = y2_f + dy * ui - 1.0;
            self.blend_circle(cx_f + dy * 0.7 * ui, y, r * ui * s, BG.0, BG.1, BG.2, 0.965 * alpha);
        }

        const FG: (f32, f32, f32) = (36.0, 31.0, 28.0);
        let edge = 2.0 * ui;
        let clip = (cx_f - hw + edge, cy_f - hh + edge, cx_f + hw - edge, cy_f + hh - edge);
        // parado, encaixa no pixel para o texto ficar nitido
        let settled = anim.vel_w.abs() + anim.vel_h.abs() < 4.0;
        let snap = |v: f32| if settled { v.round() } else { v };
        self.letters(plan, snap(cx_f - hw + pad as f32), snap(cy_f - hh + pad as f32), type_elapsed, 0.96 * alpha, FG, clip);
        true
    }

    /// Letras surgindo uma a uma: aparecem, sobem e assentam (posicao com fracao de pixel).
    fn letters(&mut self, plan: &MotionText, left: f32, top: f32, elapsed_ms: f32, alpha: f32, col: (f32, f32, f32), clip: (f32, f32, f32, f32)) {
        for w in &plan.words {
            let t = ((elapsed_ms - w.start_ms) / BUBBLE_WORD_MS).clamp(0.0, 1.0);
            if t <= 0.0 { continue; }
            let a = ease_out_cubic(t) * alpha;
            let x = left + w.x as f32;
            let y = top + w.y as f32 + (1.0 - ease_out_back(t)) * plan.line_h as f32 * 0.42;
            let (ix, iy) = (x.floor(), y.floor());
            let (fx, fy) = (x - ix, y - iy);
            let at = |xx: i32, yy: i32| -> f32 {
                if xx < 0 || yy < 0 || xx >= w.w || yy >= w.h { 0.0 } else { w.mask[(yy * w.w + xx) as usize] as f32 / 255.0 }
            };
            for yy in 0..=w.h {
                let py = iy + yy as f32;
                if py < clip.1 || py + 1.0 > clip.3 { continue; }
                for xx in 0..=w.w {
                    let px = ix + xx as f32;
                    if px < clip.0 || px + 1.0 > clip.2 { continue; }
                    let c = (at(xx, yy) * (1.0 - fx) + at(xx - 1, yy) * fx) * (1.0 - fy) + (at(xx, yy - 1) * (1.0 - fx) + at(xx - 1, yy - 1) * fx) * fy;
                    if c > 0.004 { blend_px(self, px as i32, py as i32, col.0, col.1, col.2, c * a); }
                }
            }
        }
    }

    /// Retangulo arredondado com posicao e tamanho fracionarios (centro + metades).
    pub(crate) fn rrect(&mut self, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, col: (f32, f32, f32), a: f32) {
        self.rrect_clipped(cx, cy, hw, hh, r, col, a, (0, 0, self.w as i32, self.h as i32));
    }

    #[allow(clippy::too_many_arguments)]
    fn rrect_clipped(&mut self, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, col: (f32, f32, f32), a: f32, clip: (i32, i32, i32, i32)) {
        if hw <= 0.0 || hh <= 0.0 || a <= 0.003 { return; }
        let r = r.clamp(0.0, hw.min(hh));
        let solid = [col.2 as u8, col.1 as u8, col.0 as u8, 255];
        let x0 = ((cx - hw).floor() as i32).max(0).max(clip.0);
        let x1 = ((cx + hw).ceil() as i32).min(self.w as i32).min(clip.2);
        let y0 = ((cy - hh).floor() as i32).max(0).max(clip.1);
        let y1 = ((cy + hh).ceil() as i32).min(self.h as i32).min(clip.3);
        if x0 >= x1 || y0 >= y1 { return; }
        for y in y0..y1 {
            for x in x0..x1 {
                let qx = (x as f32 + 0.5 - cx).abs() - (hw - r);
                let qy = (y as f32 + 0.5 - cy).abs() - (hh - r);
                // miolo: sem conta de borda
                if qx < -1.0 && qy < -1.0 && r >= 1.0 {
                    if a >= 0.999 {
                        let di = (y as usize * self.w + x as usize) * 4;
                        self.px[di..di + 4].copy_from_slice(&solid);
                    } else {
                        blend_px(self, x, y, col.0, col.1, col.2, a);
                    }
                    continue;
                }
                let (ox, oy) = (qx.max(0.0), qy.max(0.0));
                let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 { blend_px(self, x, y, col.0, col.1, col.2, a * cov); }
            }
        }
    }

    pub(crate) fn shadow(&mut self, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, soft: f32, a: f32) {
        let m = soft * 4.0;
        for y in ((cy - hh - m) as i32).max(0)..((cy + hh + m) as i32).min(self.h as i32) {
            for x in ((cx - hw - m) as i32).max(0)..((cx + hw + m) as i32).min(self.w as i32) {
                let qx = (x as f32 + 0.5 - cx).abs() - (hw - r);
                let qy = (y as f32 + 0.5 - cy).abs() - (hh - r);
                // o miolo fica embaixo do cartao
                if qx < -soft && qy < -soft { continue; }
                let (ox, oy) = (qx.max(0.0), qy.max(0.0));
                let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
                let k = (-(d / soft).max(0.0)).exp() * a;
                if k > 0.004 { blend_px(self, x, y, 8.0, 8.0, 12.0, k); }
            }
        }
    }

    pub(crate) fn blend_circle(&mut self, cx: f32, cy: f32, r: f32, red: f32, green: f32, blue: f32, a: f32) {
        self.circle_clipped(cx, cy, r, (red, green, blue), a, (0, 0, self.w as i32, self.h as i32));
    }

    fn circle_clipped(&mut self, cx: f32, cy: f32, r: f32, col: Rgb, a: f32, clip: (i32, i32, i32, i32)) {
        if r <= 0.0 || a <= 0.003 { return; }
        let x1 = ((cx - r - 1.0).floor() as i32).max(0).max(clip.0);
        let x2 = ((cx + r + 1.0).ceil() as i32).min(self.w as i32 - 1).min(clip.2 - 1);
        let y1 = ((cy - r - 1.0).floor() as i32).max(0).max(clip.1);
        let y2 = ((cy + r + 1.0).ceil() as i32).min(self.h as i32 - 1).min(clip.3 - 1);
        if x1 > x2 || y1 > y2 { return; }
        for y in y1..=y2 {
            for x in x1..=x2 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                let cov = (r + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 { blend_px(self, x, y, col.0, col.1, col.2, a * cov); }
            }
        }
    }

    /// Pre-rendered activity card: grows smoothly, rows enter staggered (fade + slide).
    pub fn draw_activity(&mut self, layout: &Layout, plan: &ActivityPlan, elapsed_ms: f32, remaining_ms: f32, cur_w: f32, cur_h: f32, status_age_ms: f32) -> bool {
        if remaining_ms <= 0.0 { return false; }
        let ui = layout.ui;
        let p_in = (elapsed_ms / ACTIVITY_IN_MS).clamp(0.0, 1.0);
        // some na primeira metade; so depois o balao desce para o lugar dele
        let p_out = ease_in_cubic((1.0 - remaining_ms / ACTIVITY_OUT_MS) * 2.0);
        let alpha = (elapsed_ms / 110.0).clamp(0.0, 1.0) * (1.0 - p_out);
        if alpha <= 0.004 { return false; }
        let s = (0.7 + 0.3 * ease_out_back(p_in)) * (1.0 - 0.2 * p_out);
        let (hw, hh) = (cur_w.clamp(24.0, layout.core_w as f32 - 4.0) * s / 2.0, cur_h.max(14.0) * s / 2.0);
        let cx = layout.core_cx();
        let bottom = layout.bubble_zone as f32 - 8.0 * ui + p_out * 6.0 * ui;
        let cy = bottom - hh;
        let r = (12.0 * ui).min(hh);
        self.card(cx, cy, hw, hh, r, ui, alpha);
        let k = ease_out_cubic((status_age_ms / 240.0).clamp(0.0, 1.0));
        let (left, top) = (cx - hw, cy - hh);
        let e = 2.0 * ui;
        let clip = ((left + e) as i32, (top + e) as i32, (cx + hw - e) as i32, (bottom - e) as i32);
        // icone solto personalizado (sem caixa quadrada) + arco sutil girando quando ativo
        let half = plan.tile / 2.0;
        let (ix, iy) = (left + plan.pad + half, cy);
        if hw * 2.0 > plan.tile + plan.pad * 1.6 && hh > half * 0.8 {
            let pop = 0.76 + 0.24 * ease_out_back((status_age_ms / 340.0).clamp(0.0, 1.0));
            if plan.running {
                self.ring_spinner_clipped(ix, iy, half - 0.5 * ui, elapsed_ms, plan.accent, 0.72 * alpha, 1.6 * ui, clip);
            }
            self.sprite_icon_clipped(plan.icon, ix, iy, 23.0 * ui * pop, alpha, false, clip);
        }
        // o texto novo entra subindo
        let rise = (1.0 - k) * 6.0 * ui;
        let a = alpha * (0.25 + 0.75 * k);
        let x = (left + plan.pad + plan.tile + 10.0 * ui).round() as i32;
        let text_h = plan.title.h + plan.sub.as_ref().map_or(0, |t| t.h);
        let y = (cy - text_h as f32 / 2.0 + rise).round() as i32;
        self.blit_clipped(&plan.title, x, y, a, clip);
        if let Some(c) = &plan.count {
            let (chw, chh) = (c.w as f32 / 2.0 + 5.5 * ui, 8.5 * ui);
            let bump = 1.0 + 0.22 * (1.0 - ease_out_back((status_age_ms / 320.0).clamp(0.0, 1.0)));
            let (ccx, ccy) = ((x + plan.title.w) as f32 + 8.0 * ui + chw, y as f32 + plan.title.h as f32 / 2.0);
            if ccx + chw * bump < cx + hw - e {
                self.rrect(ccx, ccy, chw * bump, chh * bump, chh * bump, plan.accent, 0.14 * alpha);
                self.blit_clipped(c, (ccx - c.w as f32 / 2.0).round() as i32, (ccy - c.h as f32 / 2.0).round() as i32, alpha, clip);
            }
        }
        if let Some(t) = &plan.sub { self.blit_clipped(t, x, y + plan.title.h, a, clip); }
        true
    }

    /// Fundo padrao dos cartoes: sombra suave, contorno fino e papel claro.
    fn card(&mut self, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, ui: f32, alpha: f32) {
        self.shadow(cx, cy + 3.0 * ui, hw, hh, r, 3.2 * ui, 0.17 * alpha);
        self.rrect(cx, cy, hw, hh, r, OUTLINE, 0.965 * alpha);
        self.rrect(cx, cy, hw - 1.2 * ui, hh - 1.2 * ui, r - 1.2 * ui, PAPER, alpha);
    }

    /// Desenha um icone personalizado do atlas embutido (assets/icons.webp), sem quadrado em volta.
    /// `on_dark = true` adapta tons neutros grafite para prata claro sobre vidro escuro, preservando cores semanticas.
    #[allow(clippy::too_many_arguments)]
    fn sprite_icon_clipped(&mut self, name: &str, cx: f32, cy: f32, size: f32, alpha: f32, on_dark: bool, clip: (i32, i32, i32, i32)) {
        if size <= 0.5 || alpha <= 0.003 { return; }
        let Some(atlas) = icon_atlas() else { return };
        let (col, row) = icon_grid_cell(name);
        let ox = col * ICON_CELL;
        let oy = row * ICON_CELL;
        let half = size / 2.0;
        let x0 = ((cx - half).floor() as i32).max(0).max(clip.0);
        let x1 = ((cx + half).ceil() as i32).min(self.w as i32).min(clip.2);
        let y0 = ((cy - half).floor() as i32).max(0).max(clip.1);
        let y1 = ((cy + half).ceil() as i32).min(self.h as i32).min(clip.3);
        if x0 >= x1 || y0 >= y1 { return; }
        let inv = ICON_CELL as f32 / size;
        let max_c = (ICON_CELL - 1) as f32;
        // 2x2 supersampling para downscale super nitido em 14-26px
        const OFF: [f32; 2] = [0.25, 0.75];
        for y in y0..y1 {
            for x in x0..x1 {
                let (mut sr, mut sg, mut sb, mut sa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for &oy_s in &OFF {
                    let sy = ((y as f32 + oy_s - (cy - half)) * inv - 0.5).clamp(0.0, max_c);
                    let iy0 = sy.floor() as u32;
                    let iy1 = (iy0 + 1).min(ICON_CELL - 1);
                    let fy = sy - iy0 as f32;
                    for &ox_s in &OFF {
                        let sx = ((x as f32 + ox_s - (cx - half)) * inv - 0.5).clamp(0.0, max_c);
                        let ix0 = sx.floor() as u32;
                        let ix1 = (ix0 + 1).min(ICON_CELL - 1);
                        let fx = sx - ix0 as f32;
                        let p00 = atlas.get_pixel(ox + ix0, oy + iy0).0;
                        let p10 = atlas.get_pixel(ox + ix1, oy + iy0).0;
                        let p01 = atlas.get_pixel(ox + ix0, oy + iy1).0;
                        let p11 = atlas.get_pixel(ox + ix1, oy + iy1).0;
                        let w00 = (1.0 - fx) * (1.0 - fy);
                        let w10 = fx * (1.0 - fy);
                        let w01 = (1.0 - fx) * fy;
                        let w11 = fx * fy;
                        // interpola em premultiplied para evitar halo escuro nas bordas
                        let a00 = p00[3] as f32 / 255.0;
                        let a10 = p10[3] as f32 / 255.0;
                        let a01 = p01[3] as f32 / 255.0;
                        let a11 = p11[3] as f32 / 255.0;
                        sa += a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11;
                        sr += p00[0] as f32 * a00 * w00 + p10[0] as f32 * a10 * w10 + p01[0] as f32 * a01 * w01 + p11[0] as f32 * a11 * w11;
                        sg += p00[1] as f32 * a00 * w00 + p10[1] as f32 * a10 * w10 + p01[1] as f32 * a01 * w01 + p11[1] as f32 * a11 * w11;
                        sb += p00[2] as f32 * a00 * w00 + p10[2] as f32 * a10 * w10 + p01[2] as f32 * a01 * w01 + p11[2] as f32 * a11 * w11;
                    }
                }
                sa *= 0.25;
                if sa <= 0.004 { continue; }
                let mut fr = (sr * 0.25 / sa).clamp(0.0, 255.0);
                let mut fg = (sg * 0.25 / sa).clamp(0.0, 255.0);
                let mut fb = (sb * 0.25 / sa).clamp(0.0, 255.0);
                if on_dark {
                    let chroma = fr.max(fg).max(fb) - fr.min(fg).min(fb);
                    if chroma < 26.0 {
                        // neutros (grafite/ardosia): inverte luminancia para prata suave nitido no vidro escuro
                        let lum = 0.299 * fr + 0.587 * fg + 0.114 * fb;
                        let nl = (246.0 - lum * 0.72).clamp(96.0, 238.0);
                        fr = nl;
                        fg = nl;
                        fb = (nl + 6.0).min(244.0);
                    } else {
                        // cores semanticas (verde ok, vermelho erro, ambar escudo): realce suave
                        fr = (fr * 1.15 + 10.0).min(255.0);
                        fg = (fg * 1.15 + 10.0).min(255.0);
                        fb = (fb * 1.15 + 10.0).min(255.0);
                    }
                }
                blend_px(self, x, y, fr, fg, fb, sa * alpha);
            }
        }
    }

    /// Arco circular sutil que gira ao redor do icone enquanto a acao esta em andamento.
    #[allow(clippy::too_many_arguments)]
    fn ring_spinner_clipped(&mut self, cx: f32, cy: f32, radius: f32, ms: f32, col: Rgb, alpha: f32, weight: f32, clip: (i32, i32, i32, i32)) {
        use std::f32::consts::TAU;
        if radius <= 1.0 || alpha <= 0.003 { return; }
        let head = (ms / 1150.0).fract();
        let pad = weight / 2.0 + 1.5;
        let y0 = ((cy - radius - pad).floor() as i32).max(0).max(clip.1);
        let y1 = ((cy + radius + pad).ceil() as i32).min(self.h as i32 - 1).min(clip.3 - 1);
        let x0 = ((cx - radius - pad).floor() as i32).max(0).max(clip.0);
        let x1 = ((cx + radius + pad).ceil() as i32).min(self.w as i32 - 1).min(clip.2 - 1);
        if x0 > x1 || y0 > y1 { return; }
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d = (dx.hypot(dy) - radius).abs();
                let cov = (weight / 2.0 + 0.5 - d).clamp(0.0, 1.0);
                if cov <= 0.0 { continue; }
                let behind = (head - (dy.atan2(dx) / TAU + 0.5)).rem_euclid(1.0);
                let tail = (1.0 - behind / 0.38).max(0.0) * ((1.0 - behind) * 55.0).min(1.0);
                if tail > 0.0 { blend_px(self, x, y, col.0, col.1, col.2, cov * tail * alpha); }
            }
        }
    }

    /// Chips em orbita (Dark Glass): micro-chips escuros translucidos em arco suave ao lado do pet.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn draw_team(
        &mut self,
        layout: &Layout,
        plan: &TeamPlan,
        elapsed_ms: f32,
        remaining_ms: f32,
        _cur_w: f32,
        _cur_h: f32,
        pulse_age_ms: f32,
    ) -> bool {
        if remaining_ms <= 0.0 { return false; }
        let ui = layout.ui;
        let p_out = ease_in_cubic((1.0 - remaining_ms / ACTIVITY_OUT_MS) * 2.0);
        let base_alpha = (elapsed_ms / 110.0).clamp(0.0, 1.0) * (1.0 - p_out);
        if base_alpha <= 0.004 { return false; }

        let on_right = layout.side == SideWing::Right;
        let slide_sign = if on_right { -1.0 } else { 1.0 };
        let full_clip = (0, 0, self.w as i32, self.h as i32);

        for (idx, pill) in plan.pills.iter().enumerate() {
            let stagger = (idx as f32 * 36.0).min(170.0);
            let p_in = ((elapsed_ms - stagger) / ACTIVITY_IN_MS).clamp(0.0, 1.0);
            let k_in = ease_out_cubic(p_in);
            let a = (p_in * 1.4).clamp(0.0, 1.0) * base_alpha;
            if a <= 0.004 { continue; }

            let slide_x = ((1.0 - k_in) * 14.0 * ui + p_out * 10.0 * ui) * slide_sign;
            let (px_left, py_top) = pill.pos(layout, plan);
            let left = px_left + slide_x;
            let hw = pill.w / 2.0;
            let hh = pill.h / 2.0;
            let cx = left + hw;
            let cy = py_top + hh;
            let r = hh;

            // Vidro escuro translucido + borda sutil (neutra ou semantica por estado)
            let (edge_col, edge_a, tint) = match pill.kind {
                TeamPillKind::Summary => (GLASS_EDGE, 0.14, None),
                TeamPillKind::Row(TeamRowKind::Working) => {
                    if pill.hovered { (GLASS_EDGE, 0.28, Some((GLASS_EDGE, 0.05))) }
                    else { (GLASS_EDGE, 0.16, None) }
                }
                TeamPillKind::Row(TeamRowKind::Entering) => (GLASS_BLUE, 0.58, Some((GLASS_BLUE, 0.13))),
                TeamPillKind::Row(TeamRowKind::DoneOk) => (GLASS_GREEN, 0.56, Some((GLASS_GREEN, 0.14))),
                TeamPillKind::Row(TeamRowKind::DoneError) => (GLASS_RED, 0.62, Some((GLASS_RED, 0.15))),
                TeamPillKind::Row(TeamRowKind::Waiting) => (GLASS_AMBER, 0.65, Some((GLASS_AMBER, 0.15))),
            };

            self.shadow(cx, cy + 2.0 * ui, hw, hh, r, 2.6 * ui, 0.24 * a);
            self.rrect(cx, cy, hw, hh, r, GLASS_BG, 0.88 * a);
            if let Some((col, ta)) = tint {
                self.rrect(cx, cy, hw - 0.8 * ui, hh - 0.8 * ui, (r - 0.8 * ui).max(2.0), col, ta * a);
            }
            // Borda fina luminosa ao redor do vidro escuro
            self.rrect_ring(cx, cy, hw, hh, r, 1.0 * ui, edge_col, edge_a * a);

            let e = 2.0 * ui;
            let pclip = (
                (left + e).floor() as i32,
                (py_top + 1.0).floor() as i32,
                (left + pill.w - e).ceil() as i32,
                (py_top + pill.h - 1.0).ceil() as i32,
            );
            let clip = (
                pclip.0.max(full_clip.0),
                pclip.1.max(full_clip.1),
                pclip.2.min(full_clip.2),
                pclip.3.min(full_clip.3),
            );
            if clip.0 >= clip.2 || clip.1 >= clip.3 { continue; }

            let icon_cx = left + pill.pad_x + pill.icon_size / 2.0;
            let pop = match pill.kind {
                TeamPillKind::Row(TeamRowKind::Entering | TeamRowKind::DoneOk | TeamRowKind::DoneError) => {
                    0.86 + 0.14 * ease_out_back((pulse_age_ms / 280.0).clamp(0.0, 1.0))
                }
                _ => 1.0,
            };
            self.sprite_icon_clipped(&pill.icon, icon_cx, cy, pill.icon_size * pop, a, true, clip);

            let mut tx = (left + pill.pad_x + pill.icon_size + 5.5 * ui).round() as i32;
            self.blit_clipped(&pill.primary, tx, (cy - pill.primary.h as f32 / 2.0).round() as i32, a, clip);
            if let Some(sec) = &pill.secondary {
                tx += pill.primary.w + (4.5 * ui).round() as i32;
                self.blit_clipped(sec, tx, (cy - sec.h as f32 / 2.0).round() as i32, a, clip);
            }

            // Micro-dot de status a direita (como no Conceito C!)
            if pill.show_dot {
                let dot_cx = left + pill.w - pill.pad_x - 3.2 * ui;
                let dot_r = 3.0 * ui;
                match pill.kind {
                    TeamPillKind::Row(TeamRowKind::Working) => {
                        let p = 0.72 + 0.28 * ((elapsed_ms / 540.0 - idx as f32 * 0.55).sin() * 0.5 + 0.5);
                        self.circle_clipped(dot_cx, cy, dot_r * 1.65, GLASS_AMBER, 0.22 * p * a, clip);
                        self.circle_clipped(dot_cx, cy, dot_r, GLASS_AMBER, a * p, clip);
                    }
                    TeamPillKind::Row(TeamRowKind::Entering) => {
                        let p = 0.65 + 0.35 * ((elapsed_ms / 380.0).sin() * 0.5 + 0.5);
                        self.circle_clipped(dot_cx, cy, dot_r * 1.75, GLASS_BLUE, 0.28 * p * a, clip);
                        self.circle_clipped(dot_cx, cy, dot_r, GLASS_BLUE, a, clip);
                    }
                    TeamPillKind::Row(TeamRowKind::Waiting) => {
                        let p = 0.50 + 0.50 * ((elapsed_ms / 320.0).sin() * 0.5 + 0.5);
                        self.circle_clipped(dot_cx, cy, dot_r * 1.85, GLASS_RED, 0.32 * p * a, clip);
                        self.circle_clipped(dot_cx, cy, dot_r, GLASS_AMBER, a, clip);
                    }
                    TeamPillKind::Row(TeamRowKind::DoneOk) => {
                        self.circle_clipped(dot_cx, cy, dot_r, GLASS_GREEN, a, clip);
                    }
                    TeamPillKind::Row(TeamRowKind::DoneError) => {
                        self.circle_clipped(dot_cx, cy, dot_r, GLASS_RED, a, clip);
                    }
                    TeamPillKind::Summary => {}
                }
            }
        }
        true
    }

    /// Contorno fino arredondado (so o anel de borda, sem preencher o miolo).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rrect_ring(&mut self, cx: f32, cy: f32, hw: f32, hh: f32, r: f32, thickness: f32, col: Rgb, a: f32) {
        if hw <= 0.0 || hh <= 0.0 || a <= 0.003 { return; }
        let r = r.clamp(0.0, hw.min(hh));
        let half_t = thickness * 0.5;
        let x0 = ((cx - hw - 1.0).floor() as i32).max(0);
        let x1 = ((cx + hw + 1.0).ceil() as i32).min(self.w as i32);
        let y0 = ((cy - hh - 1.0).floor() as i32).max(0);
        let y1 = ((cy + hh + 1.0).ceil() as i32).min(self.h as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                let qx = (x as f32 + 0.5 - cx).abs() - (hw - r);
                let qy = (y as f32 + 0.5 - cy).abs() - (hh - r);
                if qx < -(thickness + 2.0) && qy < -(thickness + 2.0) { continue; }
                let (ox, oy) = (qx.max(0.0), qy.max(0.0));
                let d = (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r;
                let cov = (half_t + 0.5 - (d + half_t).abs()).clamp(0.0, 1.0);
                if cov > 0.0 { blend_px(self, x, y, col.0, col.1, col.2, a * cov); }
            }
        }
    }

    pub(crate) fn blit_clipped(&mut self, strip: &ChipStrip, dx: i32, dy: i32, alpha: f32, clip: (i32, i32, i32, i32)) {
        let am = alpha.clamp(0.0, 1.0);
        if am <= 0.002 { return; }
        for y in 0..strip.h {
            let ty = dy + y;
            if ty < clip.1 || ty >= clip.3 || ty < 0 || ty as usize >= self.h { continue; }
            for x in 0..strip.w {
                let tx = dx + x;
                if tx < clip.0 || tx >= clip.2 || tx < 0 || tx as usize >= self.w { continue; }
                let si = ((y * strip.w + x) * 4) as usize;
                let sa = strip.px[si + 3] as f32 / 255.0;
                if sa <= 0.003 { continue; }
                let a = sa * am;
                let di = (ty as usize * self.w + tx as usize) * 4;
                let db = self.px[di] as f32;
                let dg = self.px[di + 1] as f32;
                let dr = self.px[di + 2] as f32;
                let da = self.px[di + 3] as f32 / 255.0;
                let sb = strip.px[si] as f32 * am;
                let sg = strip.px[si + 1] as f32 * am;
                let sr = strip.px[si + 2] as f32 * am;
                let oa = a + da * (1.0 - a);
                self.px[di] = (sb + db * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
                self.px[di + 1] = (sg + dg * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
                self.px[di + 2] = (sr + dr * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
                self.px[di + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    /// Pre-renderiza o mini-avatar do pet em ChipStrip (BGRA premultiplicado) para cachear em menus/paineis.
    pub(crate) fn prerender_pet_avatar(pet: &PetPackage, size: f32) -> Option<ChipStrip> {
        if size <= 2.0 { return None; }
        let cell = pet.cell(0, 0)?;
        let n = size.round().max(8.0) as u32;
        let square = image::imageops::crop_imm(&cell, 10, 22, 172, 172).to_image();
        let small = image::imageops::resize(&square, n, n, image::imageops::FilterType::Lanczos3);
        let mut px = vec![0u8; (n * n * 4) as usize];
        for (y, row) in small.rows().enumerate() {
            for (x, p) in row.enumerate() {
                let a = p[3] as f32 / 255.0;
                let di = (y * n as usize + x) * 4;
                px[di] = (p[2] as f32 * a).round().clamp(0.0, 255.0) as u8;
                px[di + 1] = (p[1] as f32 * a).round().clamp(0.0, 255.0) as u8;
                px[di + 2] = (p[0] as f32 * a).round().clamp(0.0, 255.0) as u8;
                px[di + 3] = p[3];
            }
        }
        Some(ChipStrip { w: n as i32, h: n as i32, px })
    }
}

pub(crate) fn prerender_pet_avatar(pet: &PetPackage, size: f32) -> Option<ChipStrip> {
    Canvas::prerender_pet_avatar(pet, size)
}

pub(crate) type Rgb = (f32, f32, f32);

thread_local! {
    /// (peso, monoespacada) usados ao desenhar texto
    static FONT: std::cell::Cell<(i32, bool)> = const { std::cell::Cell::new((FW_SEMIBOLD as i32, false)) };
}

pub(crate) fn with_font<T>(weight: i32, mono: bool, f: impl FnOnce() -> T) -> T {
    let old = FONT.with(|c| c.replace((weight, mono)));
    let r = f();
    FONT.with(|c| c.set(old));
    r
}

// Visual dos cartoes: a mesma familia do balao de fala.
const PAPER: Rgb = (252.0, 250.0, 246.0);
const OUTLINE: Rgb = (70.0, 60.0, 52.0);
const INK: Rgb = (36.0, 31.0, 28.0);
const MUTED: Rgb = (122.0, 113.0, 105.0);
const BLUE: Rgb = (52.0, 116.0, 222.0);
const GREEN: Rgb = (30.0, 148.0, 92.0);
const RED: Rgb = (208.0, 62.0, 66.0);
const AMBER: Rgb = (204.0, 122.0, 18.0);
const VIOLET: Rgb = (122.0, 88.0, 214.0);
pub(crate) const GLASS_BG: Rgb = (24.0, 24.0, 31.0);
pub(crate) const GLASS_EDGE: Rgb = (255.0, 255.0, 255.0);
pub(crate) const GLASS_INK: Rgb = (244.0, 242.0, 248.0);
pub(crate) const GLASS_MUTED: Rgb = (160.0, 160.0, 174.0);
pub(crate) const GLASS_GREEN: Rgb = (82.0, 214.0, 148.0);
pub(crate) const GLASS_RED: Rgb = (242.0, 108.0, 110.0);
pub(crate) const GLASS_AMBER: Rgb = (246.0, 178.0, 72.0);
pub(crate) const GLASS_BLUE: Rgb = (112.0, 178.0, 255.0);
pub(crate) const GLASS_CRYSTAL: Rgb = (158.0, 128.0, 255.0);
pub(crate) const GLASS_CRYSTAL_INK: Rgb = (238.0, 232.0, 255.0);

/// Measure (mode None) or render coverage mask (mode Some((w,h))) of wrapped centered text
/// via GDI on a white 32-bit DIB: coverage = 255 - gray.
fn measure_or_draw_text(text: &str, render: Option<(i32, i32)>, max_w: i32, font_px: i32) -> Option<(i32, i32, Vec<u8>)> {
    // DrawTextW can read the first UTF-16 unit even with a count of zero.
    // An empty Vec<u16> has no backing storage (its pointer can be 0x2).
    if text.is_empty() { return None; }
    unsafe {
        let buf_w = match render { Some((w, _)) => w.max(16), None => max_w.max(16) };
        let buf_h = match render { Some((_, h)) => (h + 2).max(font_px * 2), None => (font_px * 8).max(96) };
        let screen = GetDC(ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: buf_w,
                biHeight: -buf_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [windows_sys::Win32::Graphics::Gdi::RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(dc);
            ReleaseDC(ptr::null_mut(), screen);
            return None;
        }
        let old_bmp = SelectObject(dc, bmp);
        let slice = std::slice::from_raw_parts_mut(bits as *mut u8, (buf_w * buf_h * 4) as usize);
        slice.fill(0xFF);

        let (weight, mono) = FONT.with(|f| f.get());
        let face: Vec<u16> = if mono { "Consolas" } else { "Segoe UI" }.encode_utf16().chain(std::iter::once(0)).collect();
        let font = CreateFontW(-font_px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
        let old_font = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0);
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let count = (wide.len() - 1) as i32;

        let result = if render.is_none() {
            let mut rect = RECT { left: 0, top: 0, right: buf_w, bottom: buf_h };
            let flags = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL | DT_CALCRECT;
            let h = DrawTextW(dc, wide.as_ptr(), count, &mut rect, flags);
            if h <= 0 { None } else { Some((rect.right - rect.left, rect.bottom - rect.top, Vec::new())) }
        } else {
            let mut rect = RECT { left: 0, top: 0, right: buf_w, bottom: buf_h };
            let flags = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
            let h = DrawTextW(dc, wide.as_ptr(), count, &mut rect, flags);
            if h <= 0 {
                None
            } else {
                let _ = GdiFlush();
                let th = h.min(buf_h);
                let mut cov = vec![0u8; (buf_w * th) as usize];
                for y in 0..th {
                    for x in 0..buf_w {
                        let i = ((y * buf_w + x) * 4) as usize;
                        let gray = (slice[i] as u32 + slice[i + 1] as u32 + slice[i + 2] as u32) / 3;
                        cov[(y * buf_w + x) as usize] = (255u32.saturating_sub(gray)) as u8;
                    }
                }
                Some((buf_w, th, cov))
            }
        };

        SelectObject(dc, old_font);
        DeleteObject(font);
        SelectObject(dc, old_bmp);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(ptr::null_mut(), screen);
        result
    }
}

/// Persistent layered-window surface backed by a 32bpp DIB + memory DC.
pub struct LayeredSurface {
    mem_dc: windows_sys::Win32::Graphics::Gdi::HDC,
    bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    old: windows_sys::Win32::Graphics::Gdi::HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

impl LayeredSurface {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        let mem_dc = unsafe { CreateCompatibleDC(GetDC(ptr::null_mut())) };
        if mem_dc.is_null() { return None; }
        let mut s = Self { mem_dc, bmp: ptr::null_mut(), old: ptr::null_mut(), bits: ptr::null_mut(), w: 0, h: 0 };
        if !s.ensure(w, h) { s.destroy(); return None; }
        Some(s)
    }

    pub fn ensure(&mut self, w: i32, h: i32) -> bool {
        if self.w == w && self.h == h && !self.bmp.is_null() { return true; }
        unsafe {
            if !self.bmp.is_null() {
                SelectObject(self.mem_dc, self.old);
                DeleteObject(self.bmp);
                self.bmp = ptr::null_mut();
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [windows_sys::Win32::Graphics::Gdi::RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bmp = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() { return false; }
            self.old = SelectObject(self.mem_dc, bmp);
            self.bmp = bmp;
            self.bits = bits as *mut u8;
            self.w = w;
            self.h = h;
            true
        }
    }

    pub fn present_at(&mut self, hwnd: HWND, canvas: &Canvas, pos: Option<(i32, i32)>) -> bool {
        if !self.ensure(canvas.w as i32, canvas.h as i32) { return false; }
        unsafe {
            let len = canvas.px.len().min((self.w * self.h * 4) as usize);
            ptr::copy_nonoverlapping(canvas.px.as_ptr(), self.bits, len);
            let screen = GetDC(ptr::null_mut());
            let size = SIZE { cx: self.w, cy: self.h };
            let src = POINT { x: 0, y: 0 };
            let dst_pt = pos.map(|(x, y)| POINT { x, y });
            let dst_ptr = dst_pt.as_ref().map_or(ptr::null(), |p| p as *const POINT);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let ok = UpdateLayeredWindow(hwnd, screen, dst_ptr, &size, self.mem_dc, &src, 0, &blend, ULW_ALPHA);
            ReleaseDC(ptr::null_mut(), screen);
            ok != 0
        }
    }

    pub fn destroy(&mut self) {
        unsafe {
            if !self.bmp.is_null() {
                SelectObject(self.mem_dc, self.old);
                DeleteObject(self.bmp);
                self.bmp = ptr::null_mut();
            }
            if !self.mem_dc.is_null() {
                DeleteDC(self.mem_dc);
                self.mem_dc = ptr::null_mut();
            }
        }
    }
}

// Bubble / activity animation helpers
pub const BUBBLE_ENTER_MS: f32 = 220.0;
pub const BUBBLE_TYPE_DELAY_MS: f32 = 150.0;
pub const BUBBLE_WORD_MS: f32 = 230.0;
pub const BUBBLE_HOLD_MS: f32 = 2600.0;
pub const BUBBLE_EXIT_MS: f32 = 280.0;
pub const ACTIVITY_IN_MS: f32 = 260.0;
pub const ACTIVITY_HOLD_MS: f32 = 1900.0;
pub const ACTIVITY_OUT_MS: f32 = 380.0;

#[derive(Clone, Copy, Default)]
pub struct BubbleAnim {
    pub cur_w: f32,
    pub cur_h: f32,
    pub vel_w: f32,
    pub vel_h: f32,
}

/// Mola amortecida: segue o alvo com fluidez, sem depender da taxa de quadros.
pub fn spring(x: &mut f32, v: &mut f32, target: f32, dt_ms: f32, freq: f32, damping: f32) {
    let steps = (dt_ms / 4.0).ceil().max(1.0);
    let h = dt_ms / 1000.0 / steps;
    for _ in 0..steps as i32 {
        *v += (freq * freq * (target - *x) - 2.0 * damping * freq * *v) * h;
        *x += *v * h;
    }
}

fn ease_in_cubic(t: f32) -> f32 { t.clamp(0.0, 1.0).powi(3) }

pub struct MotionWord {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub mask: Vec<u8>,
    pub start_ms: f32,
}

pub struct MotionText {
    pub words: Vec<MotionWord>,
    pub line_h: i32,
    pub reveal_ms: f32,
}

#[inline]
pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[inline]
pub(crate) fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.70158f32;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

pub fn plan_bubble(layout: &Layout, text: &str) -> Option<MotionText> {
    let ui = layout.ui;
    let pad = (11.0 * ui).round() as i32;
    let max_text_w = (layout.core_w - pad * 4 - (14.0 * ui) as i32).max(80);
    let font_px = (15.5 * ui).round().max(9.0) as i32;
    build_motion_text(text.trim(), max_text_w, font_px)
}

fn build_motion_text(text: &str, max_w: i32, font_px: i32) -> Option<MotionText> {
    if text.is_empty() { return None; }
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() { return None; }
    unsafe {
        let screen = GetDC(ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let (weight, mono) = FONT.with(|f| f.get());
        let face: Vec<u16> = if mono { "Consolas" } else { "Segoe UI" }.encode_utf16().chain(std::iter::once(0)).collect();
        let font = CreateFontW(-font_px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr());
        let old_font = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0);

        let measure = |s: &str| -> (i32, i32) {
            let w: Vec<u16> = s.encode_utf16().collect();
            let mut size = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut size);
            (size.cx, size.cy)
        };
        let (lh, _) = measure("Ág");
        let line_h = if lh <= 0 { (font_px as f32 * 1.32) as i32 } else { lh };
        let (aa, _) = measure("a a");
        let (a2, _) = measure("aa");
        let space_w = (aa - a2).max(3);

        // split tokens; break overly long tokens into chunks that fit
        let mut chunks: Vec<(String, bool)> = Vec::new();
        for (ti, tok) in tokens.iter().enumerate() {
            let (tw, _) = measure(tok);
            if tw <= max_w || tok.chars().count() <= 1 {
                chunks.push((tok.to_string(), ti > 0));
            } else {
                let mut cur = String::new();
                let mut first = ti > 0;
                for ch in tok.chars() {
                    let trial = format!("{cur}{ch}");
                    if !cur.is_empty() && measure(&trial).0 > max_w {
                        chunks.push((cur.clone(), first));
                        first = false;
                        cur.clear();
                    }
                    cur.push(ch);
                }
                if !cur.is_empty() { chunks.push((cur, first)); }
            }
        }
        let n = chunks.len();
        if n == 0 { SelectObject(dc, old_font); DeleteObject(font); DeleteDC(dc); ReleaseDC(ptr::null_mut(), screen); return None; }

        let letters: usize = chunks.iter().map(|(c, _)| c.chars().count()).sum();
        let stagger = (1500.0 / letters.max(1) as f32).clamp(11.0, 30.0);
        let mut words: Vec<MotionWord> = Vec::with_capacity(n);
        let mut pen_x = 0i32;
        let mut line = 0i32;
        let mut t_ms = 0.0f32;
        let mut last_start = 0.0f32;

        for (chunk, space_before) in chunks.iter() {
            let (gw, _) = measure(chunk);
            if *space_before && pen_x > 0 { pen_x += space_w; }
            if pen_x + gw > max_w && pen_x > 0 {
                line += 1;
                pen_x = 0;
            }
            let start_x = pen_x;
            // uma mascara por letra (emoji compostos ficam juntos)
            let mut glyphs: Vec<String> = Vec::new();
            for ch in chunk.chars() {
                let joins = matches!(ch, '\u{FE0F}' | '\u{200D}' | '\u{0300}'..='\u{036F}' | '\u{1F3FB}'..='\u{1F3FF}');
                match glyphs.last_mut() {
                    Some(g) if joins || g.ends_with('\u{200D}') => g.push(ch),
                    _ => glyphs.push(ch.to_string()),
                }
            }
            let mut prefix = String::new();
            for glyph in &glyphs {
            let x_off = measure(&prefix).0;
            prefix.push_str(glyph);
            let gw = measure(glyph).0;
            let mw = gw + 6;
            let mh = line_h + 6;
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: mw,
                    biHeight: -mh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [windows_sys::Win32::Graphics::Gdi::RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                SelectObject(dc, old_font);
                DeleteObject(font);
                DeleteDC(dc);
                ReleaseDC(ptr::null_mut(), screen);
                return None;
            }
            let old_bmp = SelectObject(dc, bmp);
            let slice = std::slice::from_raw_parts_mut(bits as *mut u8, (mw * mh * 4) as usize);
            slice.fill(0xFF);
            let wide: Vec<u16> = glyph.encode_utf16().collect();
            let mut rect = RECT { left: 3, top: 3, right: mw - 3, bottom: mh - 3 };
            DrawTextW(dc, wide.as_ptr(), wide.len() as i32, &mut rect, DT_LEFT | DT_TOP | DT_NOPREFIX | DT_SINGLELINE | DT_EDITCONTROL);
            let _ = GdiFlush();
            let mut mask = vec![0u8; (mw * mh) as usize];
            for i in 0..mask.len() {
                let p = i * 4;
                let gray = (slice[p] as u32 + slice[p + 1] as u32 + slice[p + 2] as u32) / 3;
                mask[i] = (255u32.saturating_sub(gray)) as u8;
            }
            SelectObject(dc, old_bmp);
            DeleteObject(bmp);

            last_start = t_ms;
            words.push(MotionWord { x: start_x + x_off - 3, y: line * line_h - 3, w: mw, h: mh, mask, start_ms: t_ms });
            t_ms += stagger;
            }
            pen_x = start_x + gw;
            if let Some(last) = chunk.trim_end().chars().last() {
                match last {
                    '.' | '!' | '?' | '…' => t_ms += 115.0,
                    ',' | ';' | ':' => t_ms += 55.0,
                    _ => {}
                }
            }
        }
        let reveal_ms = last_start + BUBBLE_WORD_MS;

        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        ReleaseDC(ptr::null_mut(), screen);
        Some(MotionText { words, line_h, reveal_ms })
    }
}

#[inline]
fn blend_px(canvas: &mut Canvas, x: i32, y: i32, r: f32, g: f32, b: f32, a: f32) {
    if a <= 0.0 || x < 0 || y < 0 || x as usize >= canvas.w || y as usize >= canvas.h { return; }
    let di = (y as usize * canvas.w + x as usize) * 4;
    let da = canvas.px[di + 3] as f32 / 255.0;
    let oa = a + da * (1.0 - a);
    if oa <= 0.0 { return; }
    let db = canvas.px[di] as f32;
    let dg = canvas.px[di + 1] as f32;
    let dr = canvas.px[di + 2] as f32;
    canvas.px[di] = (b * a + db * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    canvas.px[di + 1] = (g * a + dg * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    canvas.px[di + 2] = (r * a + dr * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    canvas.px[di + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
}


// Activity card planning: header + one animated row per file (badge + name)
pub struct ChipStrip {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

pub struct ActivityPlan {
    pub w: i32,
    pub h: i32,
    pad: f32,
    tile: f32,
    icon: &'static str,
    title: ChipStrip,
    count: Option<ChipStrip>,
    sub: Option<ChipStrip>,
    accent: Rgb,
    running: bool,
}

pub(crate) fn strip_text(text: &str, font_px: i32, color: (f32, f32, f32)) -> Option<ChipStrip> {
    let (lw, lh, _) = measure_or_draw_text(text, None, 4000, font_px)?;
    let (tw, th, cov) = measure_or_draw_text(text, Some((lw.max(8), lh + 4)), lw.max(8), font_px)?;
    let w = tw.max(1);
    let mut c = Canvas::new(w as usize, th.max(1) as usize);
    for y in 0..th {
        for x in 0..w {
            let cc = cov[(y * w + x) as usize] as f32 / 255.0;
            if cc > 0.004 { blend_px(&mut c, x, y, color.0, color.1, color.2, cc * 0.95); }
        }
    }
    Some(ChipStrip { w, h: th.max(1), px: c.px })
}

pub(crate) fn chip_fit_text(text: &str, max_w: i32, font_px: i32) -> String {
    let mut s = text.to_string();
    loop {
        if let Some((w, _, _)) = measure_or_draw_text(&s, None, 4000, font_px) {
            if w <= max_w || s.chars().count() <= 3 { return s; }
        } else { return s; }
        let cut = s.chars().count().saturating_sub(2);
        s = s.chars().take(cut).collect::<String>().trim_end().to_string() + "…";
    }
}

/// Cartao de atividade: "lendo ×5" e, embaixo, so o nome mais recente.
/// status: "running" (cor da acao), "ok" (verde) ou "error" (vermelho).
pub fn plan_activity(layout: &Layout, kind: &str, name: &str, count: usize, status: &str) -> Option<ActivityPlan> {
    let status = match status { "ok" | "error" => status, _ => "running" };
    let (run_v, ok_v, err_v) = match kind {
        "read" => ("lendo", "li", "não consegui ler"),
        "create" => ("criando", "criei", "erro ao criar"),
        "edit" => ("editando", "editei", "erro ao editar"),
        "search" => ("procurando", "procurei", "a busca falhou"),
        "web" => ("pesquisando na web", "pesquisei na web", "a pesquisa falhou"),
        "test" => ("rodando testes", "testes passaram", "testes falharam"),
        "build" => ("compilando", "build concluído", "build falhou"),
        "install" => ("instalando pacotes", "pacotes instalados", "a instalação falhou"),
        "server" => ("servidor no ar", "servidor encerrado", "o servidor caiu"),
        "git" => ("mexendo no git", "git ok", "o git deu erro"),
        "delegate" => ("ajudante trabalhando", "ajudante terminou", "o ajudante falhou"),
        "todo" => ("organizando as tarefas", "tarefas organizadas", "erro nas tarefas"),
        _ => ("executando", "executei", "deu erro"),
    };
    let verb = match status { "ok" => ok_v, "error" => err_v, _ => run_v };
    let accent = match status {
        "ok" => GREEN,
        "error" => RED,
        _ => match kind { "read" | "search" | "web" => BLUE, "server" => GREEN, "test" | "delegate" | "todo" => VIOLET, _ => AMBER },
    };
    let ui = layout.ui;
    let px = |v: f32| (v * ui).round() as i32;
    let max_text = layout.core_w - px(110.0);
    let mut verb: String = verb.to_string();
    if let Some(c) = verb.get(..1).map(str::to_uppercase) { verb.replace_range(..1, &c); }
    let title = strip_text(&chip_fit_text(&verb, max_text, px(13.5)), px(13.5), INK)?;
    let count = if count > 1 { with_font(700, false, || strip_text(&format!("×{count}"), px(11.0), accent)) } else { None };
    let sub = if name.is_empty() { None } else {
        with_font(400, false, || strip_text(&chip_fit_text(name.trim_start_matches("$ "), max_text, px(12.0)), px(12.0), MUTED))
    };
    let (pad, tile) = (8.0 * ui, 32.0 * ui);
    let line = title.w as f32 + count.as_ref().map_or(0.0, |c| c.w as f32 + 19.0 * ui);
    let text_w = line.max(sub.as_ref().map_or(0.0, |t| t.w as f32));
    let text_h = title.h + sub.as_ref().map_or(0, |t| t.h);
    Some(ActivityPlan {
        w: (pad + tile + 10.0 * ui + text_w + 14.0 * ui).ceil() as i32,
        h: ((text_h as f32).max(tile) + pad * 2.0).ceil() as i32,
        pad, tile,
        icon: match status { "ok" => "ok", "error" => "error", _ => match kind {
            "edit" => "edit", "create" => "create", "read" => "read", "search" => "search", "web" => "web", "test" => "test", "build" => "build",
            "install" => "install", "server" => "server", "git" => "git", "delegate" => "delegate", "todo" => "todo", _ => "command",
        } },
        title, count, sub, accent,
        running: status == "running",
    })
}

// Team side pills: floating pill per subagent alongside the pet (no outer box)

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamDot { Active, Ok, Error, Waiting }

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamRowKind { Entering, Working, Waiting, DoneOk, DoneError }

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRowSpec {
    pub name: String,
    pub detail: String,
    pub icon: String,
    pub kind: TeamRowKind,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamCardSpec {
    pub title: String,
    pub status: &'static str,
    pub dots: Vec<TeamDot>,
    pub done_count: usize,
    pub total_count: usize,
    pub rows: Vec<TeamRowSpec>,
    pub footer: String,
    pub hovered_row: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TeamPillKind {
    Row(TeamRowKind),
    Summary,
}

struct TeamPillItem {
    kind: TeamPillKind,
    row_index: Option<usize>,
    icon: String,
    icon_size: f32,
    pad_x: f32,
    w: f32,
    h: f32,
    y_rel: f32,
    arc_x: f32,
    show_dot: bool,
    hovered: bool,
    primary: ChipStrip,
    secondary: Option<ChipStrip>,
}

impl TeamPillItem {
    fn pos(&self, layout: &Layout, plan: &TeamPlan) -> (f32, f32) {
        let (_, stack_top) = plan.stack_bounds(layout);
        let ui = layout.ui;
        let left = if layout.side == SideWing::Right {
            (layout.cell_x + layout.cell_w) as f32 + SIDE_PILL_GAP_BASE * ui + self.arc_x
        } else {
            layout.cell_x as f32 - SIDE_PILL_GAP_BASE * ui - self.arc_x - self.w
        };
        (left.round(), (stack_top + self.y_rel).round())
    }
}

#[allow(dead_code)]
pub struct TeamPlan {
    pub w: i32,
    pub h: i32,
    pills: Vec<TeamPillItem>,
}

#[allow(dead_code)]
impl TeamPlan {
    fn stack_bounds(&self, layout: &Layout) -> (f32, f32) {
        let ui = layout.ui;
        let pet_top = layout.cell_y as f32 + 2.0 * ui;
        let pet_bottom = (layout.cell_y + layout.cell_h) as f32 - 4.0 * ui;
        let center_y = layout.cell_y as f32 + layout.cell_h as f32 * 0.54;
        let top = if self.h as f32 <= pet_bottom - pet_top {
            (center_y - self.h as f32 / 2.0).clamp(pet_top, pet_bottom - self.h as f32)
        } else {
            (pet_bottom - self.h as f32).max(8.0 * ui)
        };
        let left = if layout.side == SideWing::Right {
            (layout.cell_x + layout.cell_w) as f32 + SIDE_PILL_GAP_BASE * ui
        } else {
            layout.cell_x as f32 - SIDE_PILL_GAP_BASE * ui - self.w as f32
        };
        (left.round(), top.round())
    }

    pub fn contains(&self, layout: &Layout, x: i32, y: i32) -> bool {
        let (ox, oy) = self.stack_bounds(layout);
        let ui = layout.ui;
        let pad = 6.0 * ui;
        let arc_extra = SIDE_PILL_ARC_BASE * ui;
        let (x0, x1) = if layout.side == SideWing::Right {
            (ox - pad, ox + self.w as f32 + arc_extra + pad)
        } else {
            (ox - arc_extra - pad, ox + self.w as f32 + pad)
        };
        (x0..=x1).contains(&(x as f32)) && (oy - pad..=oy + self.h as f32 + pad).contains(&(y as f32))
    }

    pub fn hovered_index(&self, layout: &Layout, x: i32, y: i32) -> Option<usize> {
        let pad = 3.0 * layout.ui;
        for pill in &self.pills {
            let Some(ri) = pill.row_index else { continue };
            let (px, py) = pill.pos(layout, self);
            if (px - pad..=px + pill.w + pad).contains(&(x as f32))
                && (py - pad..=py + pill.h + pad).contains(&(y as f32))
            {
                return Some(ri);
            }
        }
        None
    }
}

/// Remove prefixo repetido entre varios agentes (ex.: "grupo-pesquisa-1" / "grupo-pesquisa-2" -> "pesquisa-1" ou "pesq-1")
/// preservando sempre o sufixo diferenciador no final (nunca vira 4 chips "grupo-pesq...").
fn common_segment_prefix(rows: &[TeamRowSpec]) -> String {
    if rows.len() < 2 { return String::new(); }
    let names: Vec<&str> = rows.iter().map(|r| r.name.trim()).filter(|s| !s.is_empty()).collect();
    if names.len() < 2 { return String::new(); }
    let first_segs: Vec<&str> = names[0].split(['-', '_', ' ']).filter(|s| !s.is_empty()).collect();
    if first_segs.len() < 2 { return String::new(); }
    let mut shared = 0usize;
    'outer: for idx in 0..first_segs.len().saturating_sub(1) {
        let seg = first_segs[idx].to_lowercase();
        for name in &names[1..] {
            let segs: Vec<&str> = name.split(['-', '_', ' ']).filter(|s| !s.is_empty()).collect();
            if segs.len() <= idx + 1 || segs[idx].to_lowercase() != seg {
                break 'outer;
            }
        }
        shared = idx + 1;
    }
    if shared == 0 { return String::new(); }
    // Se sobrar so digito (ex.: "1"), mantem o ultimo segmento antes do numero para continuar legivel
    let all_numeric_tail = names.iter().all(|n| {
        let segs: Vec<&str> = n.split(['-', '_', ' ']).filter(|s| !s.is_empty()).collect();
        segs.len() == shared + 1 && segs[shared].chars().all(|c| c.is_ascii_digit())
    });
    let drop = if all_numeric_tail { shared.saturating_sub(1) } else { shared };
    if drop == 0 { return String::new(); }
    let mut prefix = String::new();
    let mut rem = names[0];
    for _ in 0..drop {
        if let Some(pos) = rem.find(['-', '_', ' ']) {
            prefix.push_str(&rem[..=pos]);
            rem = &rem[pos + 1..];
        }
    }
    prefix
}

/// Encurta o nome para o chip em orbita preservando o sufixo numerico quando existir.
fn orbit_short_name(raw: &str, common_prefix: &str) -> String {
    let base = raw.trim();
    if base.is_empty() { return "agente".into(); }
    let stripped = if !common_prefix.is_empty() && base.len() > common_prefix.len() {
        let head = &base[..common_prefix.len()];
        if head.eq_ignore_ascii_case(common_prefix) {
            base[common_prefix.len()..].trim_start_matches(['-', '_', ' '])
        } else {
            base
        }
    } else {
        base
    };
    let s = if stripped.is_empty() { base } else { stripped };
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= 13 { return s.to_string(); }
    // Preserva sufixo curto tipo "-1", "-2", "_3" no final
    if let Some(sep) = s.rfind(['-', '_', ' ']) {
        let tail = &s[sep..];
        let tail_len = tail.chars().count();
        if (2..=4).contains(&tail_len) && tail[1..].chars().all(|c| c.is_ascii_alphanumeric()) {
            let keep = 11usize.saturating_sub(tail_len).max(4);
            let head: String = s.chars().take(keep).collect();
            return format!("{head}…{tail}");
        }
    }
    let head: String = chars.into_iter().take(12).collect();
    format!("{head}…")
}

#[allow(dead_code)]
pub fn plan_team(layout: &Layout, spec: &TeamCardSpec) -> Option<TeamPlan> {
    if spec.rows.is_empty() && spec.footer.trim().is_empty() && spec.dots.is_empty() && spec.total_count == 0 {
        return None;
    }
    let ui = layout.ui;
    let px = |v: f32| (v * ui).round() as i32;
    let max_hover_w = (SIDE_PILL_MAX_W_BASE * ui).round().max(150.0 * ui);
    let max_compact_w = (138.0 * ui).round();
    let pill_h = (25.0 * ui).round();
    let pill_gap = (6.0 * ui).round();
    let pad_x = (9.0 * ui).round();
    let icon_size = (14.5 * ui).round();
    let name_font = px(12.0).max(8);
    let detail_font = px(11.0).max(8);

    let prefix = common_segment_prefix(&spec.rows);
    let mut pills = Vec::new();
    let mut y = 0.0f32;
    let mut max_w = 0.0f32;

    for (idx, row) in spec.rows.iter().take(6).enumerate() {
        let hovered = spec.hovered_row == Some(idx);
        let icon = if !row.icon.trim().is_empty() {
            row.icon.trim().to_string()
        } else {
            match row.kind {
                TeamRowKind::DoneOk => "ok".into(),
                TeamRowKind::DoneError => "error".into(),
                TeamRowKind::Waiting => "shield".into(),
                TeamRowKind::Entering => "delegate".into(),
                TeamRowKind::Working => "command".into(),
            }
        };
        let name_col = match row.kind {
            TeamRowKind::DoneOk => GLASS_GREEN,
            TeamRowKind::DoneError => GLASS_RED,
            TeamRowKind::Entering => GLASS_BLUE,
            TeamRowKind::Waiting => GLASS_AMBER,
            TeamRowKind::Working => GLASS_INK,
        };
        let detail_col = match row.kind {
            TeamRowKind::DoneOk => GLASS_GREEN,
            TeamRowKind::DoneError => GLASS_RED,
            _ => GLASS_MUTED,
        };
        let dot_reserve = 11.0 * ui;
        let full_name = if row.name.trim().is_empty() { "Agente" } else { row.name.trim() };
        let short_name = orbit_short_name(full_name, &prefix);
        let detail_txt = row.detail.trim();

        let (primary, secondary, cap_w) = if hovered && !detail_txt.is_empty() {
            // Hover no chip: expande suavemente mostrando nome completo + acao real
            let inner_max = (max_hover_w - pad_x * 2.0 - icon_size - 5.5 * ui - dot_reserve).floor().max(64.0) as i32;
            let name_budget = (inner_max as f32 * 0.46).round() as i32;
            let p = with_font(FW_SEMIBOLD as i32, false, || {
                strip_text(&chip_fit_text(full_name, name_budget.max(40), name_font), name_font, name_col)
            })?;
            let rem = (inner_max - p.w - px(4.5)).max(24);
            let s = with_font(400, false, || {
                strip_text(&chip_fit_text(&format!("· {detail_txt}"), rem, detail_font), detail_font, detail_col)
            });
            (p, s, max_hover_w)
        } else {
            // Chip em orbita compacto: icone + nome curto + (tempo curto se concluiu) + micro-dot
            let inner_max = (max_compact_w - pad_x * 2.0 - icon_size - 5.5 * ui - dot_reserve).floor().max(48.0) as i32;
            let short_suffix = match row.kind {
                TeamRowKind::DoneOk => detail_txt.rsplit("· ").next().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 7),
                TeamRowKind::DoneError => Some("erro"),
                _ => None,
            };
            let p_budget = if short_suffix.is_some() { (inner_max as f32 * 0.68).round() as i32 } else { inner_max };
            let p = with_font(FW_SEMIBOLD as i32, false, || {
                strip_text(&chip_fit_text(&short_name, p_budget.max(36), name_font), name_font, name_col)
            })?;
            let s = short_suffix.and_then(|suf| {
                let rem = (inner_max - p.w - px(4.5)).max(16);
                with_font(400, false, || strip_text(&chip_fit_text(suf, rem, detail_font), detail_font, detail_col))
            });
            (p, s, max_compact_w)
        };

        let content_w = primary.w as f32 + secondary.as_ref().map_or(0.0, |s| 4.5 * ui + s.w as f32);
        let w = (pad_x * 2.0 + icon_size + 5.5 * ui + content_w + dot_reserve).clamp(74.0 * ui, cap_w).ceil();
        max_w = max_w.max(w);
        pills.push(TeamPillItem {
            kind: TeamPillKind::Row(row.kind),
            row_index: Some(idx),
            icon,
            icon_size,
            pad_x,
            w,
            h: pill_h,
            y_rel: y,
            arc_x: 0.0,
            show_dot: true,
            hovered,
            primary,
            secondary,
        });
        y += pill_h + pill_gap;
    }

    // Mini-chip de resumo/ticker na base da orbita
    let footer_txt = spec.footer.trim();
    if !footer_txt.is_empty() {
        let sum_h = (21.0 * ui).round();
        let sum_pad = (8.0 * ui).round();
        let sum_icon = (12.5 * ui).round();
        let (fcol, weight, icon) = if footer_txt.starts_with('✦') {
            (GLASS_BLUE, FW_SEMIBOLD as i32, "delegate")
        } else if footer_txt.starts_with('✓') {
            (GLASS_GREEN, FW_SEMIBOLD as i32, "ok")
        } else if footer_txt.starts_with('✗') {
            (GLASS_RED, FW_SEMIBOLD as i32, "error")
        } else {
            (GLASS_MUTED, 400, "delegate")
        };
        let clean = footer_txt.trim_start_matches(['✦', '✓', '✗', ' ']);
        let inner_max = (max_hover_w - sum_pad * 2.0 - sum_icon - 5.5 * ui).floor().max(48.0) as i32;
        let ffont = px(10.5).max(8);
        if let Some(primary) = with_font(weight, false, || {
            strip_text(&chip_fit_text(if clean.is_empty() { footer_txt } else { clean }, inner_max, ffont), ffont, fcol)
        }) {
            let w = (sum_pad * 2.0 + sum_icon + 5.5 * ui + primary.w as f32 + 2.0 * ui).clamp(64.0 * ui, max_hover_w).ceil();
            max_w = max_w.max(w);
            pills.push(TeamPillItem {
                kind: TeamPillKind::Summary,
                row_index: None,
                icon: icon.into(),
                icon_size: sum_icon,
                pad_x: sum_pad,
                w,
                h: sum_h,
                y_rel: y,
                arc_x: 0.0,
                show_dot: false,
                hovered: false,
                primary,
                secondary: None,
            });
            y += sum_h + pill_gap;
        }
    }

    if pills.is_empty() {
        return None;
    }

    // Curva organica em orbita: chips do meio projetam levemente para fora abracando a silhueta do pet
    let n = pills.len();
    for (i, pill) in pills.iter_mut().enumerate() {
        let t = if n <= 1 { 0.0 } else { (i as f32 / (n - 1) as f32) * 2.0 - 1.0 };
        pill.arc_x = ((1.0 - t * t) * SIDE_PILL_ARC_BASE * ui).round();
    }

    let total_h = (y - pill_gap).max(0.0).ceil() as i32;
    Some(TeamPlan { w: max_w.ceil() as i32, h: total_h, pills })
}

// Barrinha de status (embaixo do pet) e cartao de permissao (com botoes)

/// Barrinha de status: largura com mola, entra e sai suave.
pub struct Pill {
    pub key: String,
    text: ChipStrip,
    accent: Rgb,
    size: BubbleAnim,
    shown: f32,
    pub closing: bool,
}

impl Pill {
    pub fn text_strip(layout: &Layout, text: &str) -> Option<ChipStrip> {
        let px = |v: f32| (v * layout.ui).round() as i32;
        strip_text(&chip_fit_text(text, layout.core_w - px(40.0), px(12.0)), px(12.0), GLASS_INK)
    }

    pub fn new(key: String, text: ChipStrip, accent: Rgb) -> Self {
        Self { key, text, accent, size: BubbleAnim::default(), shown: 0.0, closing: false }
    }

    pub fn update(&mut self, key: String, text: ChipStrip, accent: Rgb) {
        self.key = key;
        self.text = text;
        self.accent = accent;
        self.closing = false;
    }

    fn target_w(&self, ui: f32) -> f32 { self.text.w as f32 + 30.0 * ui }

    pub fn moving(&self, ui: f32) -> bool {
        self.closing || self.shown < 1.0 || (self.size.cur_w - self.target_w(ui)).abs() > 0.3
    }
    pub fn gone(&self) -> bool { self.closing && self.shown <= 0.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskButton { Allow, Deny, Open }

struct AskButtonPlan { kind: AskButton, x: f32, y: f32, w: f32, h: f32, label: ChipStrip, fill: Rgb, edge: Rgb }

impl AskAnim {
    /// Botao reagindo ao mouse.
    pub fn moving(&self) -> bool { self.hover.iter().any(|h| h.vel_w.abs() > 0.05) }
}

pub struct AskPlan {
    w: f32,
    h: f32,
    pad: i32,
    title: MotionText,
    title_x: i32,
    title_y: i32,
    icon: &'static str,
    tile: f32,
    /// (tira, x, y): subtitulo, linhas do pedido e aviso, que entram uma a uma
    rows: Vec<(ChipStrip, i32, i32)>,
    /// caixa escura atras do pedido (y, altura)
    code: Option<(f32, f32)>,
    buttons: Vec<AskButtonPlan>,
}

/// Movimento do cartao de pedido.
#[derive(Default)]
pub struct AskAnim {
    size: BubbleAnim,
    hover: [BubbleAnim; 3],
}

const ASK_LINES: usize = 5;

/// Quebra em linhas que cabem em max_w; o bool diz se o texto inteiro coube.
fn wrap_lines(text: &str, max_w: i32, font_px: i32) -> (Vec<String>, bool) {
    let chars: Vec<char> = text.chars().collect();
    let fits = |a: usize, b: usize| -> bool {
        let s: String = chars[a..b].iter().collect();
        measure_or_draw_text(&s, None, 4000, font_px).is_none_or(|(w, _, _)| w <= max_w)
    };
    let (mut lines, mut at) = (Vec::new(), 0);
    while at < chars.len() && lines.len() < ASK_LINES {
        let (mut lo, mut hi) = (at + 1, chars.len().min(at + 120));
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if fits(at, mid) { lo = mid } else { hi = mid - 1 }
        }
        let mut end = lo;
        if end < chars.len() {
            if let Some(sp) = (at + 1..end).rev().find(|&i| chars[i] == ' ') { if sp > at + (end - at) / 2 { end = sp + 1; } }
        }
        lines.push(chars[at..end].iter().collect());
        at = end;
    }
    (lines, at >= chars.len())
}

/// Cartao de pedido. "Permitir" so aparece quando tudo o que sera permitido esta visivel.
/// Icone e nome legivel da permissao pedida.
fn ask_kind(action: &str) -> (&'static str, String) {
    let a = action.to_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| a.contains(k));
    if has(&["bash", "shell", "exec", "command"]) { ("command", "Comando no terminal".into()) }
    else if has(&["edit", "write", "patch"]) { ("edit", "Alterar arquivo".into()) }
    else if has(&["web", "fetch"]) { ("web", "Acesso à internet".into()) }
    else if has(&["external"]) { ("shield", "Fora da pasta do projeto".into()) }
    else if has(&["read"]) { ("read", "Ler arquivo".into()) }
    else { ("shield", action.to_string()) }
}

#[allow(clippy::too_many_arguments)]
pub fn plan_ask(layout: &Layout, title: &str, action: &str, detail: &str, can_reply: bool, more: usize, app: &str) -> Option<AskPlan> {
    plan_ask_with_worker(layout, title, action, detail, can_reply, more, app, "")
}

#[allow(dead_code, clippy::too_many_arguments)]
pub fn plan_ask_with_worker(layout: &Layout, title: &str, action: &str, detail: &str, can_reply: bool, more: usize, app: &str, worker: &str) -> Option<AskPlan> {
    let ui = layout.ui;
    let px = |v: f32| (v * ui).round() as i32;
    let w = layout.core_w - px(16.0);
    let (pad, font) = (px(13.0), px(12.5));
    let title = build_motion_text(title, w - pad * 2 - px(42.0), px(14.5))?;
    let title_h = title.words.iter().map(|l| l.y + 3).max().unwrap_or(0) + title.line_h;
    let mut rows = Vec::new();
    let head = px(42.0);
    let mut y = pad + title_h;
    let (icon, action) = ask_kind(action);
    let mut parts = Vec::new();
    let worker = worker.trim();
    if !worker.is_empty() { parts.push(worker.to_string()); }
    if !action.is_empty() { parts.push(action); }
    if more > 0 { parts.push(format!("mais {more} na fila")); }
    let sub = parts.join("  ·  ");
    if let Some(t) = Some(sub).filter(|t| !t.is_empty()).and_then(|t| with_font(400, false, || strip_text(&chip_fit_text(&t, w - pad * 2 - head, px(12.0)), px(12.0), MUTED))) {
        let h = t.h;
        rows.push((t, pad + head, y));
        y += h;
    }
    // titulo e subtitulo centralizados com o icone
    let tile = px(32.0);
    let shift = ((tile - (y - pad)) / 2).max(0);
    if let Some(r) = rows.first_mut() { r.2 += shift; }
    y = y.max(pad + tile) + px(9.0);
    let (lines, whole) = with_font(400, true, || wrap_lines(detail, w - pad * 2 - px(20.0), font));
    let strips: Vec<ChipStrip> = with_font(400, true, || lines.iter().filter_map(|l| strip_text(l, font, INK)).collect());
    // se uma linha nao pode ser desenhada, o pedido nao esta todo visivel
    let whole = whole && strips.len() == lines.iter().filter(|l| !l.trim().is_empty()).count();
    let line_h = strips.iter().map(|t| t.h).max().unwrap_or(0);
    let mut code = None;
    if !strips.is_empty() {
        let h = line_h * strips.len() as i32 + px(14.0);
        code = Some((y as f32, h as f32));
        for (i, t) in strips.into_iter().enumerate() { rows.push((t, pad + px(10.0), y + px(7.0) + line_h * i as i32)); }
        y += h;
    }
    if can_reply && !whole {
        if let Some(t) = strip_text(&format!("Não coube tudo aqui. Para permitir, leia no {app}."), px(11.5), AMBER) {
            let h = t.h;
            rows.push((t, pad, y + px(3.0)));
            y += h + px(3.0);
        }
    }
    y += px(10.0);
    let mut kinds = Vec::new();
    if can_reply && whole { kinds.push((AskButton::Allow, "Permitir", GREEN, GREEN, (255.0, 255.0, 255.0))); }
    if can_reply { kinds.push((AskButton::Deny, "Negar", (255.0, 255.0, 255.0), (222.0, 214.0, 206.0), RED)); }
    kinds.push((AskButton::Open, app, (255.0, 255.0, 255.0), (222.0, 214.0, 206.0), INK));
    let (gap, btn_h) = (px(7.0), px(30.0));
    let bw = (w - pad * 2 - gap * (kinds.len() as i32 - 1)) / kinds.len() as i32;
    let mut buttons = Vec::new();
    for (i, (kind, label, fill, edge, ink)) in kinds.into_iter().enumerate() {
        let label = strip_text(label, px(13.0), ink)?;
        buttons.push(AskButtonPlan { kind, x: (pad + (bw + gap) * i as i32) as f32, y: y as f32, w: bw as f32, h: btn_h as f32, label, fill, edge });
    }
    Some(AskPlan { w: w as f32, h: (y + btn_h + pad) as f32, pad, title, title_x: pad + head, title_y: pad + shift, icon, tile: tile as f32, rows, code, buttons })
}

impl AskPlan {
    fn origin(&self, layout: &Layout) -> (f32, f32) {
        ((layout.core_cx() - self.w / 2.0).round(), (layout.bubble_zone as f32 - 8.0 * layout.ui - self.h).round())
    }

    fn button_at(&self, layout: &Layout, x: i32, y: i32) -> Option<usize> {
        let (ox, oy) = self.origin(layout);
        let (x, y) = (x as f32 - ox, y as f32 - oy);
        self.buttons.iter().position(|b| x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h)
    }

    pub fn hit(&self, layout: &Layout, x: i32, y: i32) -> Option<AskButton> { self.button_at(layout, x, y).map(|i| self.buttons[i].kind) }

    pub fn contains(&self, layout: &Layout, x: i32, y: i32) -> bool {
        let (ox, oy) = self.origin(layout);
        (0.0..self.w).contains(&(x as f32 - ox)) && (0.0..self.h).contains(&(y as f32 - oy))
    }
}

pub const ASK_OUT_MS: f32 = 260.0;

impl Canvas {
    /// closing_ms: tempo desde que o pedido foi resolvido (None = aberto).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_ask(&mut self, layout: &Layout, plan: &AskPlan, anim: &mut AskAnim, elapsed_ms: f32, dt_ms: f32, cursor: (i32, i32), pressed: bool, closing_ms: Option<f32>) {
        let ui = layout.ui;
        let dt = dt_ms.clamp(0.0, 120.0);
        if anim.size.cur_w <= 0.0 { anim.size = BubbleAnim { cur_w: 54.0 * ui, cur_h: 30.0 * ui, ..Default::default() }; }
        // abre primeiro para o titulo e depois para o resto
        let title_h = plan.tile + plan.pad as f32 * 2.0;
        spring(&mut anim.size.cur_w, &mut anim.size.vel_w, plan.w, dt, 17.0, 0.76);
        spring(&mut anim.size.cur_h, &mut anim.size.vel_h, if elapsed_ms < 190.0 { title_h } else { plan.h }, dt, 16.0, 0.70);
        let p_out = ease_in_cubic(closing_ms.map_or(0.0, |t| t / ASK_OUT_MS));
        let alpha = (elapsed_ms / 120.0).clamp(0.0, 1.0) * (1.0 - p_out);
        if alpha <= 0.004 { return; }
        let s = 1.0 - 0.25 * p_out;
        let (hw, hh) = ((anim.size.cur_w * s).min(layout.core_w as f32 - 2.0) / 2.0, anim.size.cur_h.max(20.0) * s / 2.0);
        let cx = layout.core_cx();
        let bottom = layout.bubble_zone as f32 - 8.0 * ui + 8.0 * ui * p_out;
        let cy = bottom - hh;
        let r = (14.0 * ui).min(hh);
        self.card(cx, cy, hw, hh, r, ui, alpha);

        // conteudo preso ao canto superior esquerdo do cartao que cresce
        let (left, top) = ((cx - hw).round(), (cy - hh).round());
        let e = 2.0 * ui;
        let clip = (left + e, top + e, cx + hw - e, bottom - e);
        let iclip = (clip.0 as i32, clip.1 as i32, clip.2 as i32, clip.3 as i32);
        let half = plan.tile / 2.0;
        if hh > half + e {
            let pop = ease_out_back(((elapsed_ms - 40.0) / 360.0).clamp(0.0, 1.0));
            let (ix, iy) = (left + plan.pad as f32 + half, top + plan.pad as f32 + half);
            self.sprite_icon_clipped(plan.icon, ix, iy, 26.0 * ui * pop.max(0.05), alpha * pop.min(1.0), false, iclip);
        }
        self.letters(&plan.title, left + plan.title_x as f32, top + plan.title_y as f32, elapsed_ms - 90.0, alpha, INK, clip);
        if let Some((y, h)) = plan.code {
            let k = ease_out_cubic((elapsed_ms - 260.0) / 260.0);
            let half = (hw - plan.pad as f32) * (0.6 + 0.4 * k);
            let shown = (h * k).min(clip.3 - top - y);
            if k > 0.0 && shown > 2.0 { self.rrect(cx, top + y + shown / 2.0, half, shown / 2.0, 8.0 * ui, (241.0, 237.0, 230.0), k * alpha); }
        }
        for (i, (strip, x, y)) in plan.rows.iter().enumerate() {
            let k = ease_out_cubic((elapsed_ms - 230.0 - 65.0 * i as f32) / 260.0);
            let rise = ((1.0 - k) * 9.0 * ui).round() as i32;
            self.blit_clipped(strip, left as i32 + x, top as i32 + y + rise, alpha * k, iclip);
        }
        let over = if closing_ms.is_none() { plan.button_at(layout, cursor.0, cursor.1) } else { None };
        for (i, b) in plan.buttons.iter().enumerate() {
            let t = ((elapsed_ms - 400.0 - 80.0 * i as f32) / 330.0).clamp(0.0, 1.0);
            if t <= 0.0 { continue; }
            let hv = &mut anim.hover[i.min(2)];
            let want = if over == Some(i) { if pressed { -0.7 } else { 1.0 } } else { 0.0 };
            spring(&mut hv.cur_w, &mut hv.vel_w, want, dt, 24.0, 0.55);
            let h = hv.cur_w;
            let k = (0.55 + 0.45 * ease_out_back(t)) * s + 0.035 * h;
            // posicao final do botao, ancorada na base do cartao
            let bx = left + (b.x + b.w / 2.0) * (hw * 2.0 / plan.w);
            let by = bottom - (plan.h - b.y - b.h / 2.0) * s;
            let dim = 1.0 - 0.055 * h.max(0.0);
            let a = ease_out_cubic(t) * alpha;
            let (bhw, bhh) = (b.w / 2.0 * k * (hw * 2.0 / plan.w), b.h / 2.0 * k);
            let shade = |c: Rgb| (c.0 * dim, c.1 * dim, c.2 * dim);
            self.rrect(bx, by, bhw, bhh, 8.0 * ui, shade(b.edge), a);
            self.rrect(bx, by, bhw - ui, bhh - ui, 7.0 * ui, shade(b.fill), a);
            self.blit_clipped(&b.label, (bx - b.label.w as f32 / 2.0).round() as i32, (by - b.label.h as f32 / 2.0).round() as i32, a, iclip);
        }
    }

    pub fn draw_pill(&mut self, layout: &Layout, pill: &mut Pill, dt_ms: f32) {
        let ui = layout.ui;
        let dt = dt_ms.clamp(0.0, 120.0);
        pill.shown = (pill.shown + dt / if pill.closing { -200.0 } else { 260.0 }).clamp(0.0, 1.0);
        let target = if pill.closing { 24.0 * ui } else { pill.target_w(ui) };
        if pill.size.cur_w <= 0.0 { pill.size.cur_w = 24.0 * ui; }
        spring(&mut pill.size.cur_w, &mut pill.size.vel_w, target, dt, 17.0, 0.72);
        let k = ease_out_cubic(pill.shown);
        let zone = (layout.cell_y + layout.cell_h) as f32;
        let (cx, cy) = (layout.core_cx(), zone + 13.0 * ui + (1.0 - k) * 6.0 * ui);
        let hw = pill.size.cur_w.max(20.0) / 2.0;
        self.shadow(cx, cy + 1.4 * ui, hw, 10.5 * ui, 10.5 * ui, 2.0 * ui, 0.22 * k);
        self.rrect(cx, cy, hw, 11.0 * ui, 11.0 * ui, GLASS_BG, 0.88 * k);
        self.rrect_ring(cx, cy, hw, 11.0 * ui, 11.0 * ui, 1.0 * ui, GLASS_EDGE, 0.16 * k);
        self.blend_circle(cx - hw + 12.0 * ui, cy, 3.2 * ui, pill.accent.0, pill.accent.1, pill.accent.2, k);
        let clip = ((cx - hw + 17.0 * ui) as i32, 0, (cx + hw - 6.0 * ui) as i32, layout.win_h);
        self.blit_clipped(&pill.text, (cx - hw + 20.0 * ui).round() as i32, (cy - pill.text.h as f32 / 2.0).round() as i32, k, clip);
    }

    /// Segmento de linha anti-aliased (SDF) para desenhar icones vetoriais nitidos.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn line_seg(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, col: Rgb, a: f32) {
        if width <= 0.0 || a <= 0.003 { return; }
        let r = width / 2.0;
        let pad = r + 1.5;
        let min_x = (x0.min(x1) - pad).floor().max(0.0) as i32;
        let max_x = (x0.max(x1) + pad).ceil().min(self.w as f32 - 1.0) as i32;
        let min_y = (y0.min(y1) - pad).floor().max(0.0) as i32;
        let max_y = (y0.max(y1) + pad).ceil().min(self.h as f32 - 1.0) as i32;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len2 = dx * dx + dy * dy;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let (px, py) = (x as f32 + 0.5 - x0, y as f32 + 0.5 - y0);
                let t = if len2 > 1e-6 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let d = (px - dx * t).hypot(py - dy * t);
                let cov = (r + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 { blend_px(self, x, y, col.0, col.1, col.2, a * cov); }
            }
        }
    }

    /// Icone vetorial de microfone com barra diagonal quando mutado.
    pub(crate) fn draw_mic_icon(&mut self, cx: f32, cy: f32, ui: f32, col: Rgb, a: f32, muted: bool) {
        let s = ui;
        self.rrect(cx, cy - 2.3 * s, 2.3 * s, 3.8 * s, 2.2 * s, col, a);
        let arc_cx = cx;
        let arc_cy = cy - 0.8 * s;
        let arc_r = 4.6 * s;
        let stroke = 1.35 * s;
        let pad = arc_r + stroke + 1.5;
        let x0 = (arc_cx - pad).floor().max(0.0) as i32;
        let x1 = (arc_cx + pad).ceil().min(self.w as f32 - 1.0) as i32;
        let y0 = (arc_cy - 0.6 * s).floor().max(0.0) as i32;
        let y1 = (arc_cy + pad).ceil().min(self.h as f32 - 1.0) as i32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f32 + 0.5 - arc_cx, y as f32 + 0.5 - arc_cy);
                if dy < -0.2 * s { continue; }
                let d = (dx.hypot(dy) - arc_r).abs();
                let cov = (stroke / 2.0 + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 { blend_px(self, x, y, col.0, col.1, col.2, a * cov); }
            }
        }
        self.line_seg(cx, cy + 3.8 * s, cx, cy + 6.4 * s, 1.35 * s, col, a);
        self.line_seg(cx - 2.7 * s, cy + 6.5 * s, cx + 2.7 * s, cy + 6.5 * s, 1.35 * s, col, a);
        if muted {
            self.line_seg(cx - 5.6 * s, cy - 5.4 * s, cx + 5.6 * s, cy + 5.8 * s, 1.65 * s, GLASS_RED, a);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_voice_bar(
        &mut self,
        layout: &Layout,
        bar: &mut VoiceBar,
        elapsed_ms: f32,
        dt_ms: f32,
        cursor: (i32, i32),
        pressed: bool,
    ) {
        use std::f32::consts::TAU;
        let ui = layout.ui;
        let dt = dt_ms.clamp(0.0, 120.0);
        bar.shown = (bar.shown + dt / if bar.closing { -200.0 } else { 240.0 }).clamp(0.0, 1.0);
        let k = ease_out_cubic(bar.shown);
        if k <= 0.004 { return; }

        let over = if bar.closing { None } else { bar.hit(layout, cursor.0, cursor.1) };
        let want_mic = if over == Some(VoiceButton::Mic) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
        let want_pause = if over == Some(VoiceButton::Pause) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
        let want_end = if over == Some(VoiceButton::End) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
        spring(&mut bar.hover_mic.cur_w, &mut bar.hover_mic.vel_w, want_mic, dt, 24.0, 0.60);
        spring(&mut bar.hover_pause.cur_w, &mut bar.hover_pause.vel_w, want_pause, dt, 24.0, 0.60);
        spring(&mut bar.hover_end.cur_w, &mut bar.hover_end.vel_w, want_end, dt, 24.0, 0.60);

        let slide_y = (1.0 - k) * 7.0 * ui;
        let zone = (layout.cell_y + layout.cell_h) as f32;

        // --- Linha 1: indicador de status ("Trabalhando  você pode pedir mais" / estado da chamada) ---
        let row1_cy = zone + 12.0 * ui + slide_y;
        let sub_gap = bar.status_sub.as_ref().map_or(0.0, |s| 6.5 * ui + s.w as f32);
        let dots_w = 18.0 * ui;
        let row1_w = (12.0 * ui + dots_w + bar.status_main.w as f32 + sub_gap + 12.0 * ui).min(layout.core_w as f32 - 12.0 * ui);
        let r1_hw = row1_w / 2.0;
        let r1_hh = 10.5 * ui;
        let cx = layout.core_cx();
        self.shadow(cx, row1_cy + 1.4 * ui, r1_hw, r1_hh, r1_hh, 2.0 * ui, 0.20 * k);
        self.rrect(cx, row1_cy, r1_hw, r1_hh, r1_hh, GLASS_BG, 0.84 * k);
        self.rrect_ring(cx, row1_cy, r1_hw, r1_hh, r1_hh, 1.0 * ui, GLASS_EDGE, 0.14 * k);

        let d_cx = cx - r1_hw + 14.0 * ui;
        let t = elapsed_ms / 1000.0;
        if bar.working {
            const CORAL: Rgb = (224.0, 128.0, 88.0);
            for i in 0..3 {
                let ang = t * 2.4 + i as f32 * (TAU / 3.0);
                let px = d_cx + ang.cos() * 3.8 * ui;
                let py = row1_cy + ang.sin() * 2.8 * ui;
                let r = (1.5 + 0.7 * (t * 3.2 + i as f32 * 2.0).sin().abs()) * ui;
                self.blend_circle(px, py, r, CORAL.0, CORAL.1, CORAL.2, (0.55 + 0.45 * (ang.sin() * 0.5 + 0.5)) * k);
            }
        } else {
            let dot_col = voice_status_color(&bar.status);
            let pulse = if bar.status == "muted" { 1.0 } else { 0.72 + 0.28 * (t * 4.0).sin().abs() };
            self.blend_circle(d_cx, row1_cy, 3.0 * ui * (0.92 + 0.14 * bar.level), dot_col.0, dot_col.1, dot_col.2, pulse * k);
        }

        let r1_clip = ((cx - r1_hw + 6.0 * ui) as i32, 0, (cx + r1_hw - 6.0 * ui) as i32, layout.win_h);
        let main_x = (cx - r1_hw + 12.0 * ui + dots_w).round() as i32;
        self.blit_clipped(&bar.status_main, main_x, (row1_cy - bar.status_main.h as f32 / 2.0).round() as i32, k, r1_clip);
        if let Some(sub) = &bar.status_sub {
            let sub_x = main_x + bar.status_main.w + (6.5 * ui).round() as i32;
            self.blit_clipped(sub, sub_x, (row1_cy - sub.h as f32 / 2.0).round() as i32, 0.92 * k, r1_clip);
        }

        // --- Linha 2: Dock unificado elegante ---
        if bar.status == "paused" {
            let (dock_rect, res_rect, snz_rect, end_rect) = bar.paused_dock_rects(layout);
            let (dx, dy, dw, dh) = dock_rect;
            let dcx = dx + dw / 2.0;
            let dcy = dy + dh / 2.0 + slide_y;
            let dhw = dw / 2.0;
            let dhh = dh / 2.0;
            let dr = dhh;
            self.shadow(dcx, dcy + 2.2 * ui, dhw, dhh, dr, 3.0 * ui, 0.28 * k);
            self.rrect(dcx, dcy, dhw, dhh, dr, GLASS_BG, 0.92 * k);
            self.rrect_ring(dcx, dcy, dhw, dhh, dr, 1.0 * ui, GLASS_EDGE, 0.20 * k);

            let want_res = if over == Some(VoiceButton::Resume) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
            let want_snz = if over == Some(VoiceButton::Snooze) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
            spring(&mut bar.hover_resume.cur_w, &mut bar.hover_resume.vel_w, want_res, dt, 24.0, 0.60);
            spring(&mut bar.hover_snooze.cur_w, &mut bar.hover_snooze.vel_w, want_snz, dt, 24.0, 0.60);

            let (rx, ry, rw, rh) = res_rect;
            let rcx = rx + rw / 2.0;
            let rcy = ry + rh / 2.0 + slide_y;
            let rv = bar.hover_resume.cur_w.clamp(-0.6, 1.0);
            self.rrect(rcx, rcy, rw / 2.0, rh / 2.0, rh / 2.0, GLASS_CRYSTAL, (0.78 + 0.18 * rv.max(0.0)) * k);
            self.rrect_ring(rcx, rcy, rw / 2.0, rh / 2.0, rh / 2.0, 1.0 * ui, GLASS_CRYSTAL_INK, (0.30 + 0.30 * rv.max(0.0)) * k);
            let px0 = rx + 10.5 * ui;
            self.line_seg(px0, rcy - 3.6 * ui, px0, rcy + 3.6 * ui, 1.6 * ui, (255.0, 255.0, 255.0), k);
            self.line_seg(px0, rcy - 3.6 * ui, px0 + 5.6 * ui, rcy, 1.6 * ui, (255.0, 255.0, 255.0), k);
            self.line_seg(px0, rcy + 3.6 * ui, px0 + 5.6 * ui, rcy, 1.6 * ui, (255.0, 255.0, 255.0), k);
            let res_clip = ((rx + 18.0 * ui) as i32, 0, (rx + rw - 6.0 * ui) as i32, layout.win_h);
            self.blit_clipped(&bar.resume_label, (rx + 20.0 * ui).round() as i32, (rcy - bar.resume_label.h as f32 / 2.0).round() as i32, k, res_clip);

            let (sx, sy, sw, sh) = snz_rect;
            let scx = sx + sw / 2.0;
            let scy = sy + sh / 2.0 + slide_y;
            let sv = bar.hover_snooze.cur_w.clamp(-0.6, 1.0);
            self.rrect(scx, scy, sw / 2.0, sh / 2.0, sh / 2.0, GLASS_EDGE, (0.10 + 0.12 * sv.max(0.0)) * k);
            self.rrect_ring(scx, scy, sw / 2.0, sh / 2.0, sh / 2.0, 1.0 * ui, GLASS_EDGE, (0.18 + 0.24 * sv.max(0.0)) * k);
            let snz_clip = ((sx + 3.0 * ui) as i32, 0, (sx + sw - 3.0 * ui) as i32, layout.win_h);
            self.blit_clipped(&bar.snooze_label, (scx - bar.snooze_label.w as f32 / 2.0).round() as i32, (scy - bar.snooze_label.h as f32 / 2.0).round() as i32, k, snz_clip);

            let (ex, ey, ew, eh) = end_rect;
            let ecx = ex + ew / 2.0;
            let ecy = ey + eh / 2.0 + slide_y;
            let eh_v = bar.hover_end.cur_w.clamp(-0.6, 1.0);
            self.rrect(ecx, ecy, ew / 2.0, eh / 2.0, eh / 2.0, GLASS_RED, (0.20 + 0.50 * eh_v.max(0.0)) * k);
            self.rrect_ring(ecx, ecy, ew / 2.0, eh / 2.0, eh / 2.0, 1.0 * ui, GLASS_RED, (0.42 + 0.42 * eh_v.max(0.0)) * k);
            let x_r = 3.2 * ui;
            let x_col = if eh_v > 0.3 { (255.0, 255.0, 255.0) } else { (255.0, 198.0, 198.0) };
            self.line_seg(ecx - x_r, ecy - x_r, ecx + x_r, ecy + x_r, 1.55 * ui, x_col, k);
            self.line_seg(ecx + x_r, ecy - x_r, ecx - x_r, ecy + x_r, 1.55 * ui, x_col, k);
            return;
        }

        let (dock_rect, mic_rect, pause_rect, end_rect) = bar.active_dock_rects(layout);
        let (dx, dy, dw, dh) = dock_rect;
        let dcx = dx + dw / 2.0;
        let dcy = dy + dh / 2.0 + slide_y;
        let dhw = dw / 2.0;
        let dhh = dh / 2.0;
        let dr = dhh;
        self.shadow(dcx, dcy + 2.2 * ui, dhw, dhh, dr, 3.0 * ui, 0.28 * k);
        self.rrect(dcx, dcy, dhw, dhh, dr, GLASS_BG, 0.92 * k);
        self.rrect_ring(dcx, dcy, dhw, dhh, dr, 1.0 * ui, GLASS_EDGE, 0.20 * k);

        let (mx, my, mw, mh) = mic_rect;
        let mcx = mx + mw / 2.0;
        let mcy = my + mh / 2.0 + slide_y;
        let mhw = mw / 2.0;
        let mhh = mh / 2.0;
        let mr = mhh;
        let mh_v = bar.hover_mic.cur_w.clamp(-0.6, 1.0);
        let muted = bar.status == "muted";
        if muted {
            self.rrect(mcx, mcy, mhw, mhh, mr, GLASS_RED, (0.24 + 0.12 * mh_v.max(0.0)) * k);
            self.rrect_ring(mcx, mcy, mhw, mhh, mr, 1.0 * ui, GLASS_RED, (0.58 + 0.20 * mh_v.max(0.0)) * k);
        } else {
            let base_fill = 0.08 + 0.10 * mh_v.max(0.0);
            self.rrect(mcx, mcy, mhw, mhh, mr, GLASS_EDGE, base_fill * k);
            if bar.level > 0.08 {
                let glow_col = if bar.status == "speaking" { GLASS_CRYSTAL } else { GLASS_GREEN };
                self.rrect(mcx, mcy, mhw, mhh, mr, glow_col, (0.22 * bar.level) * k);
                self.rrect_ring(mcx, mcy, mhw, mhh, mr, 1.1 * ui, glow_col, (0.48 * bar.level + 0.18) * k);
            } else {
                self.rrect_ring(mcx, mcy, mhw, mhh, mr, 1.0 * ui, GLASS_EDGE, (0.16 + 0.20 * mh_v.max(0.0)) * k);
            }
        }
        let mic_ink = if muted { (252.0, 200.0, 200.0) } else { GLASS_INK };
        self.draw_mic_icon(mcx, mcy, ui, mic_ink, k, muted);

        let (px, py, pw, ph) = pause_rect;
        let pcx = px + pw / 2.0;
        let pcy = py + ph / 2.0 + slide_y;
        let ph_v = bar.hover_pause.cur_w.clamp(-0.6, 1.0);
        self.rrect(pcx, pcy, pw / 2.0, ph / 2.0, ph / 2.0, if ph_v > 0.1 { GLASS_CRYSTAL } else { GLASS_EDGE }, (0.08 + 0.18 * ph_v.max(0.0)) * k);
        self.rrect_ring(pcx, pcy, pw / 2.0, ph / 2.0, ph / 2.0, 1.0 * ui, if ph_v > 0.1 { GLASS_CRYSTAL } else { GLASS_EDGE }, (0.16 + 0.34 * ph_v.max(0.0)) * k);
        let p_ink = if ph_v > 0.1 { GLASS_CRYSTAL_INK } else { GLASS_MUTED };
        self.rrect(pcx - 2.4 * ui, pcy, 1.15 * ui, 4.4 * ui, 0.9 * ui, p_ink, k);
        self.rrect(pcx + 2.4 * ui, pcy, 1.15 * ui, 4.4 * ui, 0.9 * ui, p_ink, k);

        let wave_col = voice_wave_color(&bar.status);
        let eq_x0 = px + pw + 10.0 * ui;
        let active_amp = match bar.status.as_str() {
            "speaking" => (0.55 + bar.level * 0.85).clamp(0.55, 1.0),
            "listening" => (0.18 + bar.level * 1.15).clamp(0.18, 1.0),
            "thinking" | "connecting" | "reconnecting" => 0.45,
            _ => 0.0,
        };
        let speed = if bar.status == "speaking" { 9.2 } else { 5.0 };
        const EQ_WEIGHTS: [f32; 4] = [0.68, 1.0, 0.88, 0.62];
        for (i, &wgt) in EQ_WEIGHTS.iter().enumerate() {
            let phase = t * speed + i as f32 * 1.15;
            let wave = if active_amp > 0.01 { phase.sin() * 0.5 + 0.5 } else { 0.0 };
            let bar_h = if bar.status == "muted" {
                3.2 * ui
            } else {
                (3.4 + 9.2 * active_amp * wgt * (0.25 + 0.75 * wave)) * ui
            };
            let bx = eq_x0 + i as f32 * 5.2 * ui;
            let ba = if bar.status == "muted" { 0.35 } else { 0.68 + 0.32 * wave };
            self.rrect(bx, dcy, 1.45 * ui, bar_h / 2.0, 1.45 * ui, wave_col, ba * k);
        }

        let (ex, ey, ew, eh) = end_rect;
        let ecx = ex + ew / 2.0;
        let ecy = ey + eh / 2.0 + slide_y;
        let ehw = ew / 2.0;
        let ehh = eh / 2.0;
        let er = ehh;
        let eh_v = bar.hover_end.cur_w.clamp(-0.6, 1.0);
        let red_fill_a = 0.20 + 0.52 * eh_v.max(0.0);
        self.rrect(ecx, ecy, ehw, ehh, er, GLASS_RED, red_fill_a * k);
        self.rrect_ring(ecx, ecy, ehw, ehh, er, 1.0 * ui, GLASS_RED, (0.42 + 0.42 * eh_v.max(0.0)) * k);

        let x_cx = ex + 12.5 * ui;
        let x_r = 3.1 * ui;
        let x_col = if eh_v > 0.3 { (255.0, 255.0, 255.0) } else { (255.0, 198.0, 198.0) };
        self.line_seg(x_cx - x_r, ecy - x_r, x_cx + x_r, ecy + x_r, 1.55 * ui, x_col, k);
        self.line_seg(x_cx + x_r, ecy - x_r, x_cx - x_r, ecy + x_r, 1.55 * ui, x_col, k);

        let end_clip = ((ex + 20.0 * ui) as i32, 0, (ex + ew - 6.0 * ui) as i32, layout.win_h);
        let label_x = (ex + 22.0 * ui).round() as i32;
        self.blit_clipped(&bar.end_label, label_x, (ecy - bar.end_label.h as f32 / 2.0).round() as i32, k, end_clip);
    }

    /// Pede confirmação antes de transferir a chamada para outro chat.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_voice_switch(
        &mut self,
        layout: &Layout,
        card: &mut VoiceSwitchCard,
        dt_ms: f32,
        cursor: (i32, i32),
        pressed: bool,
    ) {
        let ui = layout.ui;
        let dt = dt_ms.clamp(0.0, 120.0);
        card.shown = (card.shown + dt / if card.closing { -200.0 } else { 240.0 }).clamp(0.0, 1.0);
        let k = ease_out_cubic(card.shown);
        if k <= 0.004 { return; }

        let (ox, oy, w, h) = card.card_rect(layout);
        let slide = (1.0 - k) * 9.0 * ui;
        let cx = ox + w / 2.0;
        let cy = oy + h / 2.0 + slide;
        let hw = w / 2.0;
        let hh = h / 2.0;
        let r = 14.0 * ui;

        self.shadow(cx, cy + 2.8 * ui, hw, hh, r, 3.6 * ui, 0.30 * k);
        self.rrect(cx, cy, hw, hh, r, GLASS_BG, 0.94 * k);
        self.rrect_ring(cx, cy, hw, hh, r, 1.0 * ui, GLASS_EDGE, 0.22 * k);

        let left = ox;
        let top = oy + slide;
        let pad = 12.0 * ui;
        let clip = ((left + 3.0 * ui) as i32, (top + 2.0 * ui) as i32, (left + w - 3.0 * ui) as i32, (top + h - 2.0 * ui) as i32);

        let head_y = top + pad + card.title.h as f32 / 2.0;
        self.blend_circle(left + pad + 4.0 * ui, head_y, 3.2 * ui, GLASS_CRYSTAL.0, GLASS_CRYSTAL.1, GLASS_CRYSTAL.2, k);
        self.blit_clipped(&card.title, (left + pad + 13.0 * ui).round() as i32, (top + pad).round() as i32, k, clip);

        let chip_y = top + pad + card.title.h as f32 + 7.0 * ui;
        let chip_h = (card.chat_label.h as f32 + 10.0 * ui).max(24.0 * ui);
        self.rrect(cx, chip_y + chip_h / 2.0, hw - pad, chip_h / 2.0, 8.0 * ui, (255.0, 255.0, 255.0), 0.06 * k);
        self.rrect_ring(cx, chip_y + chip_h / 2.0, hw - pad, chip_h / 2.0, 8.0 * ui, 1.0 * ui, GLASS_EDGE, 0.14 * k);
        self.blit_clipped(
            &card.chat_label,
            (left + pad + 9.0 * ui).round() as i32,
            (chip_y + (chip_h - card.chat_label.h as f32) / 2.0).round() as i32,
            k,
            clip,
        );

        let q_y = chip_y + chip_h + 6.0 * ui;
        self.blit_clipped(&card.subtitle, (left + pad).round() as i32, q_y.round() as i32, 0.92 * k, clip);

        let (sw_rect, kp_rect) = card.button_rects(layout);
        let over = if card.closing { None } else { card.hit(layout, cursor.0, cursor.1) };
        let want_sw = if over == Some(VoiceSwitchButton::Switch) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
        let want_kp = if over == Some(VoiceSwitchButton::Keep) { if pressed { -0.5 } else { 1.0 } } else { 0.0 };
        spring(&mut card.hover_switch.cur_w, &mut card.hover_switch.vel_w, want_sw, dt, 24.0, 0.60);
        spring(&mut card.hover_keep.cur_w, &mut card.hover_keep.vel_w, want_kp, dt, 24.0, 0.60);

        let (sx, sy, sw, sh) = sw_rect;
        let scx = sx + sw / 2.0;
        let scy = sy + sh / 2.0 + slide;
        let sv = card.hover_switch.cur_w.clamp(-0.6, 1.0);
        self.rrect(scx, scy, sw / 2.0, sh / 2.0, sh / 2.0, GLASS_CRYSTAL, (0.82 + 0.16 * sv.max(0.0)) * k);
        self.rrect_ring(scx, scy, sw / 2.0, sh / 2.0, sh / 2.0, 1.0 * ui, GLASS_CRYSTAL_INK, (0.30 + 0.28 * sv.max(0.0)) * k);
        self.blit_clipped(&card.btn_switch, (scx - card.btn_switch.w as f32 / 2.0).round() as i32, (scy - card.btn_switch.h as f32 / 2.0).round() as i32, k, clip);

        let (kx, ky, kw, kh) = kp_rect;
        let kcx = kx + kw / 2.0;
        let kcy = ky + kh / 2.0 + slide;
        let kv = card.hover_keep.cur_w.clamp(-0.6, 1.0);
        self.rrect(kcx, kcy, kw / 2.0, kh / 2.0, kh / 2.0, GLASS_EDGE, (0.09 + 0.10 * kv.max(0.0)) * k);
        self.rrect_ring(kcx, kcy, kw / 2.0, kh / 2.0, kh / 2.0, 1.0 * ui, GLASS_EDGE, (0.18 + 0.22 * kv.max(0.0)) * k);
        self.blit_clipped(&card.btn_keep, (kcx - card.btn_keep.w as f32 / 2.0).round() as i32, (kcy - card.btn_keep.h as f32 / 2.0).round() as i32, k, clip);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceButton {
    Mic,
    Pause,
    End,
    Resume,
    Snooze,
}

fn voice_status_color(status: &str) -> Rgb {
    match status {
        "listening" => GLASS_GREEN,
        "speaking" => (178.0, 148.0, 255.0),
        "thinking" => GLASS_CRYSTAL,
        "paused" => (166.0, 142.0, 255.0),
        "connecting" | "reconnecting" => GLASS_AMBER,
        "muted" => GLASS_RED,
        _ => GLASS_MUTED,
    }
}

fn voice_wave_color(status: &str) -> Rgb {
    match status {
        "speaking" => (182.0, 154.0, 255.0),
        "listening" => GLASS_CRYSTAL,
        "thinking" | "connecting" | "reconnecting" => GLASS_AMBER,
        _ => GLASS_MUTED,
    }
}

/// Barra flutuante interativa de chamada de voz.
pub struct VoiceBar {
    pub key: String,
    pub status: String,
    pub working: bool,
    pub level: f32,
    status_main: ChipStrip,
    status_sub: Option<ChipStrip>,
    end_label: ChipStrip,
    resume_label: ChipStrip,
    snooze_label: ChipStrip,
    shown: f32,
    pub closing: bool,
    hover_mic: BubbleAnim,
    hover_pause: BubbleAnim,
    hover_end: BubbleAnim,
    hover_resume: BubbleAnim,
    hover_snooze: BubbleAnim,
}

impl VoiceBar {
    pub fn build(layout: &Layout, status: &str, working: bool, chat_label: &str, agent_name: &str) -> Option<Self> {
        let ui = layout.ui;
        let px = |v: f32| (v * ui).round() as i32;
        let who = if agent_name.trim().is_empty() { "Geodo" } else { agent_name.trim() };
        let (main_txt, sub_txt) = if status == "paused" {
            let sub = if !chat_label.trim().is_empty() {
                Some(chat_label.trim().to_string())
            } else {
                Some("pausada".to_string())
            };
            ("Em silêncio".to_string(), sub)
        } else if working {
            ("Trabalhando".to_string(), Some("você pode pedir mais".to_string()))
        } else {
            let main = match status {
                "listening" => "Ouvindo".to_string(),
                "speaking" => format!("{who} falando"),
                "thinking" => "Pensando…".to_string(),
                "muted" => "Microfone mutado".to_string(),
                "connecting" => "Conectando…".to_string(),
                "reconnecting" => "Reconectando…".to_string(),
                _ => "Chamada ativa".to_string(),
            };
            let sub = match status {
                "listening" if !chat_label.trim().is_empty() => Some(chat_label.trim().to_string()),
                "listening" => Some("pode falar".to_string()),
                _ => None,
            };
            (main, sub)
        };
        let status_main = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text(&chip_fit_text(&main_txt, px(160.0), px(12.0)), px(12.0), GLASS_INK)
        })?;
        let status_sub = sub_txt.and_then(|s| {
            with_font(400, false, || strip_text(&chip_fit_text(&s, px(180.0), px(11.5)), px(11.5), GLASS_MUTED))
        });
        let end_label = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text("Encerrar", px(12.0), (255.0, 232.0, 232.0))
        })?;
        let resume_label = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text("Retomar", px(12.0), (255.0, 255.0, 255.0))
        })?;
        let snooze_label = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text("+5m", px(11.5), GLASS_INK)
        })?;
        let key = format!("{status}:{working}:{chat_label}:{who}");
        Some(Self {
            key,
            status: status.to_string(),
            working,
            level: 0.0,
            status_main,
            status_sub,
            end_label,
            resume_label,
            snooze_label,
            shown: 0.0,
            closing: false,
            hover_mic: BubbleAnim::default(),
            hover_pause: BubbleAnim::default(),
            hover_end: BubbleAnim::default(),
            hover_resume: BubbleAnim::default(),
            hover_snooze: BubbleAnim::default(),
        })
    }

    pub fn update(&mut self, layout: &Layout, status: &str, working: bool, chat_label: &str, agent_name: &str) {
        let who = if agent_name.trim().is_empty() { "Geodo" } else { agent_name.trim() };
        let new_key = format!("{status}:{working}:{chat_label}:{who}");
        if self.key == new_key {
            self.closing = false;
            return;
        }
        if let Some(fresh) = Self::build(layout, status, working, chat_label, who) {
            self.key = fresh.key;
            self.status = fresh.status;
            self.working = fresh.working;
            self.status_main = fresh.status_main;
            self.status_sub = fresh.status_sub;
            self.end_label = fresh.end_label;
            self.resume_label = fresh.resume_label;
            self.snooze_label = fresh.snooze_label;
            self.closing = false;
        }
    }

    /// Retangulos do dock em modo pausado: (dock, retomar, +5m, encerrar).
    #[allow(clippy::type_complexity)]
    pub fn paused_dock_rects(
        &self,
        layout: &Layout,
    ) -> ((f32, f32, f32, f32), (f32, f32, f32, f32), (f32, f32, f32, f32), (f32, f32, f32, f32)) {
        let ui = layout.ui;
        let zone = (layout.cell_y + layout.cell_h) as f32;
        let dock_y = zone + 27.0 * ui;
        let pad = 4.0 * ui;
        let gap = 5.0 * ui;
        let btn_h = 28.0 * ui;
        let dock_h = btn_h + pad * 2.0;
        let res_w = (22.0 * ui + self.resume_label.w as f32 + 12.0 * ui).max(86.0 * ui);
        let snz_w = (self.snooze_label.w as f32 + 18.0 * ui).max(42.0 * ui);
        let end_w = btn_h;
        let dock_w = pad + res_w + gap + snz_w + gap + end_w + pad;
        let left = layout.core_cx() - dock_w / 2.0;
        let res_x = left + pad;
        let snz_x = res_x + res_w + gap;
        let end_x = snz_x + snz_w + gap;
        (
            (left, dock_y, dock_w, dock_h),
            (res_x, dock_y + pad, res_w, btn_h),
            (snz_x, dock_y + pad, snz_w, btn_h),
            (end_x, dock_y + pad, end_w, btn_h),
        )
    }

    /// Retorna os retangulos (dock, mic, pause, encerrar) da barra ativa de chamada.
    #[allow(clippy::type_complexity)]
    pub fn active_dock_rects(
        &self,
        layout: &Layout,
    ) -> ((f32, f32, f32, f32), (f32, f32, f32, f32), (f32, f32, f32, f32), (f32, f32, f32, f32)) {
        let ui = layout.ui;
        let zone = (layout.cell_y + layout.cell_h) as f32;
        let dock_y = zone + 27.0 * ui;
        let pad = 4.0 * ui;
        let gap = 4.0 * ui;
        let btn_h = 28.0 * ui;
        let dock_h = btn_h + pad * 2.0;
        let mic_w = btn_h;
        let pause_w = btn_h;
        let eq_w = 32.0 * ui;
        let end_w = (22.0 * ui + self.end_label.w as f32 + 12.0 * ui).max(84.0 * ui);
        let dock_w = pad + mic_w + gap + pause_w + eq_w + end_w + pad;
        let left = layout.core_cx() - dock_w / 2.0;
        let mic_x = left + pad;
        let pause_x = mic_x + mic_w + gap;
        let end_x = pause_x + pause_w + eq_w;
        (
            (left, dock_y, dock_w, dock_h),
            (mic_x, dock_y + pad, mic_w, btn_h),
            (pause_x, dock_y + pad, pause_w, btn_h),
            (end_x, dock_y + pad, end_w, btn_h),
        )
    }

    /// Retorna os retangulos (x, y, w, h) dos botoes [Mic] e [Encerrar].
    #[cfg(test)]
    pub fn button_rects(&self, layout: &Layout) -> ((f32, f32, f32, f32), (f32, f32, f32, f32)) {
        let (_, mic, _, end) = self.active_dock_rects(layout);
        (mic, end)
    }

    pub fn hit(&self, layout: &Layout, x: i32, y: i32) -> Option<VoiceButton> {
        let (xf, yf) = (x as f32, y as f32);
        let in_r = |r: (f32, f32, f32, f32)| xf >= r.0 && xf < r.0 + r.2 && yf >= r.1 && yf < r.1 + r.3;
        if self.status == "paused" {
            let (_, res, snz, end) = self.paused_dock_rects(layout);
            if in_r(res) { return Some(VoiceButton::Resume); }
            if in_r(snz) { return Some(VoiceButton::Snooze); }
            if in_r(end) { return Some(VoiceButton::End); }
            return None;
        }
        let (_, mic, pause, end) = self.active_dock_rects(layout);
        if in_r(mic) { return Some(VoiceButton::Mic); }
        if in_r(pause) { return Some(VoiceButton::Pause); }
        if in_r(end) { return Some(VoiceButton::End); }
        None
    }

    pub fn gone(&self) -> bool {
        self.closing && self.shown <= 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceSwitchButton {
    Switch,
    Keep,
}

/// Cartao de confirmacao exibido quando o usuario muda de chat no OpenCode durante uma chamada.
pub struct VoiceSwitchCard {
    pub session_id: String,
    pub chat_title: String,
    pub project: String,
    title: ChipStrip,
    chat_label: ChipStrip,
    subtitle: ChipStrip,
    btn_switch: ChipStrip,
    btn_keep: ChipStrip,
    shown: f32,
    pub closing: bool,
    hover_switch: BubbleAnim,
    hover_keep: BubbleAnim,
}

impl VoiceSwitchCard {
    pub fn build(layout: &Layout, session_id: &str, chat_title: &str, project: &str) -> Option<Self> {
        let ui = layout.ui;
        let px = |v: f32| (v * ui).round() as i32;
        let max_inner = layout.core_w - px(48.0);
        let title = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text(&chip_fit_text("Vi que você trocou de chat", max_inner - px(14.0), px(12.5)), px(12.5), GLASS_INK)
        })?;
        let display_chat = if !project.trim().is_empty() {
            format!("{}  ·  {}", chat_title.trim(), project.trim())
        } else {
            chat_title.trim().to_string()
        };
        let chat_label = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text(&chip_fit_text(&display_chat, max_inner - px(28.0), px(12.0)), px(12.0), GLASS_CRYSTAL_INK)
        })?;
        let subtitle = with_font(400, false, || {
            strip_text(&chip_fit_text("Quer trazer a chamada de voz pra cá?", max_inner, px(11.5)), px(11.5), GLASS_MUTED)
        })?;
        let btn_switch = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text("Trazer pra cá", px(12.0), (255.0, 255.0, 255.0))
        })?;
        let btn_keep = with_font(FW_SEMIBOLD as i32, false, || {
            strip_text("Manter atual", px(12.0), GLASS_INK)
        })?;
        Some(Self {
            session_id: session_id.to_string(),
            chat_title: chat_title.to_string(),
            project: project.to_string(),
            title,
            chat_label,
            subtitle,
            btn_switch,
            btn_keep,
            shown: 0.0,
            closing: false,
            hover_switch: BubbleAnim::default(),
            hover_keep: BubbleAnim::default(),
        })
    }

    pub fn card_rect(&self, layout: &Layout) -> (f32, f32, f32, f32) {
        let ui = layout.ui;
        let pad = 12.0 * ui;
        let w = (layout.core_w as f32 - 22.0 * ui).clamp(240.0 * ui, 324.0 * ui);
        let chip_h = (self.chat_label.h as f32 + 10.0 * ui).max(24.0 * ui);
        let btn_h = 28.0 * ui;
        let h = pad + self.title.h as f32 + 7.0 * ui + chip_h + 6.0 * ui + self.subtitle.h as f32 + 10.0 * ui + btn_h + pad;
        let ox = layout.core_cx() - w / 2.0;
        let oy = layout.bubble_zone as f32 - 10.0 * ui - h;
        (ox, oy, w, h)
    }

    pub fn button_rects(&self, layout: &Layout) -> ((f32, f32, f32, f32), (f32, f32, f32, f32)) {
        let ui = layout.ui;
        let pad = 12.0 * ui;
        let gap = 8.0 * ui;
        let btn_h = 28.0 * ui;
        let (ox, oy, w, h) = self.card_rect(layout);
        let bw = (w - pad * 2.0 - gap) / 2.0;
        let by = oy + h - pad - btn_h;
        ((ox + pad, by, bw, btn_h), (ox + pad + bw + gap, by, bw, btn_h))
    }

    pub fn hit(&self, layout: &Layout, x: i32, y: i32) -> Option<VoiceSwitchButton> {
        let (xf, yf) = (x as f32, y as f32);
        let ((sx, sy, sw, sh), (kx, ky, kw, kh)) = self.button_rects(layout);
        if xf >= sx && xf < sx + sw && yf >= sy && yf < sy + sh {
            return Some(VoiceSwitchButton::Switch);
        }
        if xf >= kx && xf < kx + kw && yf >= ky && yf < ky + kh {
            return Some(VoiceSwitchButton::Keep);
        }
        None
    }

    pub fn contains(&self, layout: &Layout, x: i32, y: i32) -> bool {
        let (ox, oy, w, h) = self.card_rect(layout);
        (0.0..w).contains(&(x as f32 - ox)) && (0.0..h).contains(&(y as f32 - oy))
    }

    pub fn gone(&self) -> bool {
        self.closing && self.shown <= 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_never_reaches_gdi() {
        assert!(measure_or_draw_text("", None, 480, 12).is_none());
        assert!(measure_or_draw_text("", Some((60, 14)), 480, 12).is_none());
        assert!(strip_text("", 12, GLASS_INK).is_none());
    }

    #[test]
    fn allow_only_when_everything_is_visible() {
        let l = Layout::new(1.0, 1.0);
        let short = plan_ask(&l, "Posso rodar esse comando?", "shell", "cargo test", true, 0, "OpenCode").unwrap();
        assert!(short.buttons.iter().any(|b| b.kind == AskButton::Allow));
        let long = plan_ask(&l, "Posso rodar esse comando?", "shell", &"echo oi && ".repeat(80), true, 0, "OpenCode").unwrap();
        assert!(!long.buttons.iter().any(|b| b.kind == AskButton::Allow));
        assert!(long.origin(&l).1 >= 0.0, "cartao saiu da janela");
        let question = plan_ask(&l, "Tenho uma pergunta", "", "", false, 0, "OpenCode").unwrap();
        assert_eq!(question.buttons.len(), 1);
    }

    #[test]
    fn bubble_reveals_letter_by_letter() {
        let t = plan_bubble(&Layout::new(1.0, 1.0), "Oi, tudo bem?").unwrap();
        assert_eq!(t.words.len(), 11);
        assert!(t.words.windows(2).all(|w| w[0].start_ms < w[1].start_ms && (w[0].x < w[1].x || w[0].y < w[1].y)));
    }

    #[test]
    fn spring_settles_on_target() {
        let (mut x, mut v) = (50.0, 0.0);
        for _ in 0..70 { spring(&mut x, &mut v, 300.0, 16.0, 21.0, 0.82); }
        assert!((x - 300.0).abs() < 0.5);
    }

    fn sample_rows(n: usize) -> Vec<TeamRowSpec> {
        let kinds = [
            (TeamRowKind::Working, "edit"),
            (TeamRowKind::Entering, "read"),
            (TeamRowKind::DoneOk, "ok"),
            (TeamRowKind::Waiting, "shield"),
            (TeamRowKind::DoneError, "error"),
            (TeamRowKind::Working, "test"),
        ];
        (0..n)
            .map(|i| {
                let (kind, icon) = kinds[i % kinds.len()];
                TeamRowSpec {
                    name: format!("Agente {}", i + 1),
                    detail: format!("src/modulo_{}.rs", i + 1),
                    icon: icon.into(),
                    kind,
                }
            })
            .collect()
    }

    #[test]
    fn custom_icon_atlas_decodes_all_16_icons() {
        let atlas = icon_atlas().expect("assets/icons.webp deve decodificar");
        assert_eq!(atlas.dimensions(), (256, 256));
        let names = [
            "edit", "create", "read", "search",
            "web", "test", "build", "install",
            "server", "git", "delegate", "todo",
            "shield", "ok", "error", "command",
        ];
        for name in names {
            let mut canvas = Canvas::new(48, 48);
            canvas.sprite_icon_clipped(name, 24.0, 24.0, 24.0, 1.0, false, (0, 0, 48, 48));
            let opaque = (0..48 * 48).filter(|&i| canvas.px[i * 4 + 3] > 20).count();
            assert!(opaque > 40, "icone '{name}' deveria desenhar pixels visiveis, mas teve {opaque}");
        }
    }

    #[test]
    fn orbit_short_name_strips_common_prefix_and_keeps_differentiator() {
        let rows = vec![
            TeamRowSpec { name: "grupo-pesquisa-1".into(), detail: "web".into(), icon: "web".into(), kind: TeamRowKind::Working },
            TeamRowSpec { name: "grupo-pesquisa-2".into(), detail: "web".into(), icon: "web".into(), kind: TeamRowKind::Working },
            TeamRowSpec { name: "grupo-pesquisa-3".into(), detail: "web".into(), icon: "web".into(), kind: TeamRowKind::Working },
        ];
        let pref = common_segment_prefix(&rows);
        assert_eq!(pref, "grupo-");
        assert_eq!(orbit_short_name("grupo-pesquisa-1", &pref), "pesquisa-1");
        assert_eq!(orbit_short_name("grupo-pesquisa-2", &pref), "pesquisa-2");
        assert_eq!(orbit_short_name("arquitetura-backend-2", ""), "arquitetu…-2");
    }

    #[test]
    fn side_pills_float_independently_on_left_and_right_without_touching_bubble_zone() {
        for side in [SideWing::Left, SideWing::Right] {
            let l = Layout::with_side(1.0, 1.0, side);
            let spec = TeamCardSpec {
                title: "Equipe · 4 ativos".into(),
                status: "running",
                dots: vec![TeamDot::Active, TeamDot::Active, TeamDot::Ok, TeamDot::Waiting],
                done_count: 1,
                total_count: 4,
                rows: sample_rows(4),
                footer: "✦ Revisão entrou".into(),
                hovered_row: None,
            };
            let plan = plan_team(&l, &spec).unwrap();
            assert_eq!(plan.pills.len(), 5, "4 chips + 1 mini-chip de resumo");
            // Curva de orbita: chip do meio projeta mais que os extremos
            assert!(plan.pills[2].arc_x > plan.pills[0].arc_x);

            let mut canvas = Canvas::new(l.win_w as usize, l.win_h as usize);
            assert!(canvas.draw_team(&l, &plan, 450.0, 1500.0, plan.w as f32, plan.h as f32, 350.0));

            for pill in &plan.pills {
                let (px, py) = pill.pos(&l, &plan);
                assert!(px >= 2.0 && px + pill.w <= l.win_w as f32 - 2.0, "chip fora da janela em {side:?}: {px}..{}", px + pill.w);
                if side == SideWing::Left {
                    assert!(px + pill.w <= l.cell_x as f32, "chip invadiu pet pela esquerda");
                } else {
                    assert!(px >= (l.cell_x + l.cell_w) as f32, "chip invadiu pet pela direita");
                }
                assert!(canvas.alpha_at((px + pill.w / 2.0) as i32, (py + pill.h / 2.0) as i32) > 180);
            }

            // Vao entre chips deve permanecer transparente (sem caixa envolvendo!)
            let (p0x, p0y) = plan.pills[0].pos(&l, &plan);
            let (p1x, p1y) = plan.pills[1].pos(&l, &plan);
            let gap_y = ((p0y + plan.pills[0].h + p1y) / 2.0).round() as i32;
            let sample_x = (p0x.max(p1x) + 32.0) as i32;
            assert!(canvas.alpha_at(sample_x, gap_y) < 60, "nao deve haver caixa opaca no vao entre chips");

            // Topo (bubble_zone) continua 100% livre para falas
            assert_eq!(canvas.alpha_at(l.core_cx() as i32, l.bubble_zone / 2), 0);
        }
    }

    #[test]
    fn side_pills_6_rows_expanded_fit_cleanly() {
        let l = Layout::with_side(0.75, 1.0, SideWing::Left);
        let spec = TeamCardSpec {
            title: "Equipe · 6 ativos".into(),
            status: "waiting",
            dots: vec![TeamDot::Active; 6],
            done_count: 2,
            total_count: 6,
            rows: sample_rows(6),
            footer: "+2 ativos · 1 ✓ · 1 ✗".into(),
            hovered_row: Some(1),
        };
        let plan = plan_team(&l, &spec).unwrap();
        assert_eq!(plan.pills.len(), 7);
        assert!(plan.pills[1].w > plan.pills[0].w, "chip sob hover deve expandir para mostrar detalhes");
        let (_, oy) = plan.stack_bounds(&l);
        assert!(oy >= 0.0, "chips expandidos nao podem cortar no topo");

        let mut canvas = Canvas::new(l.win_w as usize, l.win_h as usize);
        assert!(canvas.draw_team(&l, &plan, 500.0, 1500.0, plan.w as f32, plan.h as f32, 100.0));
    }

    #[test]
    fn team_plan_contains_hit_tests_side_pill_stack() {
        let l = Layout::with_side(1.0, 1.0, SideWing::Left);
        let spec = TeamCardSpec {
            title: "Equipe · 2 ativos".into(),
            status: "ok",
            dots: vec![TeamDot::Ok, TeamDot::Ok],
            done_count: 2,
            total_count: 2,
            rows: sample_rows(2),
            footer: String::new(),
            hovered_row: None,
        };
        let plan = plan_team(&l, &spec).unwrap();
        let (p0x, p0y) = plan.pills[0].pos(&l, &plan);
        assert_eq!(plan.hovered_index(&l, (p0x + 20.0) as i32, (p0y + 10.0) as i32), Some(0));
        assert!(plan.contains(&l, (p0x + 20.0) as i32, (p0y + 10.0) as i32));
        assert!(!plan.contains(&l, l.core_cx() as i32, l.cell_y + l.cell_h / 2));
        assert!(!plan.contains(&l, 0, 0));
    }

    #[test]
    fn plan_ask_with_worker_attributes_and_preserves_safety() {
        let l = Layout::new(1.0, 1.0);
        let short = plan_ask_with_worker(
            &l,
            "Posso rodar esse comando?",
            "shell",
            "cargo test",
            true,
            2,
            "OpenCode",
            "Testes",
        )
        .unwrap();
        assert!(short.buttons.iter().any(|b| b.kind == AskButton::Allow));
        assert!(!short.rows.is_empty());

        let without_worker = plan_ask_with_worker(
            &l,
            "Posso rodar esse comando?",
            "shell",
            "cargo test",
            true,
            0,
            "OpenCode",
            "",
        )
        .unwrap();
        let with_worker = plan_ask_with_worker(
            &l,
            "Posso rodar esse comando?",
            "shell",
            "cargo test",
            true,
            0,
            "OpenCode",
            "Testes",
        )
        .unwrap();
        assert!(
            with_worker.rows[0].0.w > without_worker.rows[0].0.w,
            "expected subtitle with worker prefix to be wider ({} vs {})",
            with_worker.rows[0].0.w,
            without_worker.rows[0].0.w
        );

        // Long command still hides Allow button even with worker attribution
        let long = plan_ask_with_worker(
            &l,
            "Posso rodar esse comando?",
            "shell",
            &"echo oi && ".repeat(80),
            true,
            1,
            "OpenCode",
            "Testes",
        )
        .unwrap();
        assert!(!long.buttons.iter().any(|b| b.kind == AskButton::Allow));
        assert!(long.origin(&l).1 >= 0.0, "cartao saiu da janela");
    }

    #[test]
    fn voice_bar_renders_and_hit_tests_mic_and_end_buttons() {
        let l = Layout::new(1.0, 1.0);
        let mut bar = VoiceBar::build(&l, "listening", true, "GoPets", "Luna").unwrap();
        bar.level = 0.65;
        let ((mx, my, mw, mh), (ex, ey, ew, eh)) = bar.button_rects(&l);
        assert_eq!(bar.hit(&l, (mx + mw / 2.0) as i32, (my + mh / 2.0) as i32), Some(VoiceButton::Mic));
        assert_eq!(bar.hit(&l, (ex + ew / 2.0) as i32, (ey + eh / 2.0) as i32), Some(VoiceButton::End));
        assert_eq!(bar.hit(&l, 0, 0), None);
        assert!(ey + eh <= l.win_h as f32, "barra de voz saiu da altura da janela");

        let mut canvas = Canvas::new(l.win_w as usize, l.win_h as usize);
        canvas.draw_voice_bar(&l, &mut bar, 600.0, 260.0, (0, 0), false);
        assert!(canvas.alpha_at((mx + mw / 2.0) as i32, (my + mh / 2.0) as i32) > 180);
        assert!(canvas.alpha_at((ex + ew / 2.0) as i32, (ey + eh / 2.0) as i32) > 180);

        let mut sw = VoiceSwitchCard::build(&l, "ses_2", "Novo chat do mapa", "Sandbox").unwrap();
        let ((sx, sy, sww, sh), (kx, ky, kw, kh)) = sw.button_rects(&l);
        assert_eq!(sw.hit(&l, (sx + sww / 2.0) as i32, (sy + sh / 2.0) as i32), Some(VoiceSwitchButton::Switch));
        assert_eq!(sw.hit(&l, (kx + kw / 2.0) as i32, (ky + kh / 2.0) as i32), Some(VoiceSwitchButton::Keep));
        assert!(sw.card_rect(&l).1 >= 0.0);
        canvas.draw_voice_switch(&l, &mut sw, 260.0, (0, 0), false);
        assert!(canvas.alpha_at((sx + sww / 2.0) as i32, (sy + sh / 2.0) as i32) > 180);
    }
}
