//! Menus e painéis nativos desenhados com Canvas e UpdateLayeredWindow.

mod voice_panel;

pub fn check_voice_catalog() -> Result<serde_json::Value, &'static str> {
    voice_panel::Panel::check_catalog()
}
use crate::pet::PetPackage;
use crate::render::{
    chip_fit_text, ease_out_back, ease_out_cubic, prerender_pet_avatar, spring, strip_text,
    with_font, BubbleAnim, Canvas, ChipStrip, LayeredSurface, Rgb, GLASS_AMBER, GLASS_BG,
    GLASS_CRYSTAL, GLASS_CRYSTAL_INK, GLASS_EDGE, GLASS_GREEN, GLASS_INK, GLASS_MUTED, GLASS_RED,
};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr;
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::FW_SEMIBOLD;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON, VK_LEFT, VK_RBUTTON, VK_RETURN,
    VK_RIGHT, VK_TAB,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CF_UNICODETEXT: u32 = 13;
const SHADOW_PAD: f32 = 14.0;
const TIMER_UI: usize = 7;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn work_area() -> RECT {
    let mut r = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut c_void, 0);
    }
    r
}

fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if handle.is_null() {
            None
        } else {
            let locked = GlobalLock(handle) as *const u16;
            if locked.is_null() {
                None
            } else {
                let mut len = 0usize;
                while len < 512 && *locked.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(locked, len);
                let text = String::from_utf16_lossy(slice)
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>();
                GlobalUnlock(handle);
                if text.is_empty() { None } else { Some(text) }
            }
        };
        CloseClipboard();
        result
    }
}

fn ctrl_down() -> bool {
    unsafe { (GetKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0 }
}

fn click_pos(lparam: LPARAM) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32)
}

fn draw_check(canvas: &mut Canvas, cx: f32, cy: f32, ui: f32, col: Rgb, a: f32) {
    canvas.line_seg(cx - 3.8 * ui, cy + 0.2 * ui, cx - 1.0 * ui, cy + 3.0 * ui, 1.65 * ui, col, a);
    canvas.line_seg(cx - 1.0 * ui, cy + 3.0 * ui, cx + 4.2 * ui, cy - 3.0 * ui, 1.65 * ui, col, a);
}

fn draw_chevron(canvas: &mut Canvas, cx: f32, cy: f32, ui: f32, col: Rgb, a: f32) {
    canvas.line_seg(cx - 2.0 * ui, cy - 3.6 * ui, cx + 2.0 * ui, cy, 1.45 * ui, col, a);
    canvas.line_seg(cx + 2.0 * ui, cy, cx - 2.0 * ui, cy + 3.6 * ui, 1.45 * ui, col, a);
}

fn draw_close_x(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, ui: f32, col: Rgb, a: f32) {
    canvas.line_seg(cx - r, cy - r, cx + r, cy + r, 1.55 * ui, col, a);
    canvas.line_seg(cx + r, cy - r, cx - r, cy + r, 1.55 * ui, col, a);
}


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAccent {
    Neutral,
    Primary,
    Danger,
    Success,
}

#[derive(Clone, Debug)]
pub enum MenuEntry {
    Action {
        id: u32,
        label: String,
        badge: Option<String>,
        accent: MenuAccent,
        checked: bool,
        enabled: bool,
        mic_icon: bool,
    },
    Submenu {
        label: String,
        badge: Option<String>,
        items: Vec<MenuEntry>,
    },
    Separator,
}

struct MenuRowLayout {
    entry_idx: usize,
    y: f32,
    h: f32,
    is_sep: bool,
    label: Option<ChipStrip>,
    badge: Option<ChipStrip>,
}

struct MenuPanel {
    entries: Vec<MenuEntry>,
    rows: Vec<MenuRowLayout>,
    header_avatar: Option<ChipStrip>,
    header_title: Option<ChipStrip>,
    header_sub: Option<ChipStrip>,
    card_w: f32,
    card_h: f32,
    pad: f32,
    has_header: bool,
}

impl MenuPanel {
    fn build(
        entries: Vec<MenuEntry>,
        pet: Option<&PetPackage>,
        ui: f32,
        header: Option<(&str, &str)>,
        min_w: f32,
        max_w: f32,
    ) -> Self {
        let px = |v: f32| (v * ui).round() as i32;
        let pad = 8.0 * ui;
        let row_h = 30.0 * ui;
        let cta_h = 34.0 * ui;
        let sep_h = 9.0 * ui;
        let header_h = if header.is_some() { 38.0 * ui } else { 0.0 };
        let header_avatar = if header.is_some() {
            pet.and_then(|p| prerender_pet_avatar(p, 22.0 * ui))
        } else {
            None
        };

        let (header_title, header_sub) = match header {
            Some((t, s)) => (
                with_font(FW_SEMIBOLD as i32, false, || {
                    strip_text(&chip_fit_text(t, px(160.0), px(12.5)), px(12.5), GLASS_INK)
                }),
                if s.trim().is_empty() {
                    None
                } else {
                    with_font(400, false, || {
                        strip_text(&chip_fit_text(s, px(110.0), px(10.5)), px(10.5), GLASS_MUTED)
                    })
                },
            ),
            None => (None, None),
        };

        let mut max_content_w = min_w;
        if let Some(ht) = &header_title {
            let hw = 36.0 * ui + ht.w as f32 + header_sub.as_ref().map_or(0.0, |s| s.w as f32 + 16.0 * ui) + pad * 2.0;
            max_content_w = max_content_w.max(hw);
        }

        let mut rows = Vec::with_capacity(entries.len());
        let mut y = pad + header_h;

        for (idx, e) in entries.iter().enumerate() {
            match e {
                MenuEntry::Separator => {
                    rows.push(MenuRowLayout { entry_idx: idx, y, h: sep_h, is_sep: true, label: None, badge: None });
                    y += sep_h;
                }
                MenuEntry::Action { label, badge, accent, enabled, mic_icon, .. } => {
                    let h = if matches!(accent, MenuAccent::Primary | MenuAccent::Danger) { cta_h } else { row_h };
                    let col = if !enabled {
                        GLASS_MUTED
                    } else {
                        match accent {
                            MenuAccent::Primary => GLASS_CRYSTAL_INK,
                            MenuAccent::Danger => (255.0, 214.0, 214.0),
                            MenuAccent::Success => (214.0, 252.0, 232.0),
                            MenuAccent::Neutral => GLASS_INK,
                        }
                    };
                    let weight = if matches!(accent, MenuAccent::Primary | MenuAccent::Danger) { FW_SEMIBOLD as i32 } else { 400 };
                    let bdg = badge.as_deref().filter(|s| !s.is_empty()).and_then(|s| {
                        with_font(400, false, || strip_text(&chip_fit_text(s, px(84.0), px(10.5)), px(10.5), GLASS_MUTED))
                    });
                    let lead = if *mic_icon { 32.0 * ui } else { 28.0 * ui };
                    let bdg_reserve = bdg.as_ref().map_or(0.0, |b| b.w as f32 + 18.0 * ui);
                    let row_budget = (max_w - pad * 2.0 - lead - bdg_reserve - 10.0 * ui).max(80.0 * ui).round() as i32;
                    let lbl = with_font(weight, false, || strip_text(&chip_fit_text(label, row_budget, px(12.5)), px(12.5), col));
                    let rw = pad * 2.0 + lead + lbl.as_ref().map_or(0.0, |s| s.w as f32) + bdg_reserve + 10.0 * ui;
                    max_content_w = max_content_w.max(rw);
                    rows.push(MenuRowLayout { entry_idx: idx, y, h, is_sep: false, label: lbl, badge: bdg });
                    y += h + 2.0 * ui;
                }
                MenuEntry::Submenu { label, badge, .. } => {
                    let bdg = badge.as_deref().filter(|s| !s.is_empty()).and_then(|s| {
                        with_font(400, false, || strip_text(&chip_fit_text(s, px(82.0), px(10.5)), px(10.5), GLASS_MUTED))
                    });
                    let bdg_reserve = bdg.as_ref().map_or(0.0, |b| b.w as f32 + 16.0 * ui);
                    let row_budget = (max_w - pad * 2.0 - 28.0 * ui - bdg_reserve - 22.0 * ui).max(80.0 * ui).round() as i32;
                    let lbl = with_font(400, false, || strip_text(&chip_fit_text(label, row_budget, px(12.5)), px(12.5), GLASS_INK));
                    let rw = pad * 2.0 + 28.0 * ui + lbl.as_ref().map_or(0.0, |s| s.w as f32) + bdg_reserve + 22.0 * ui;
                    max_content_w = max_content_w.max(rw);
                    rows.push(MenuRowLayout { entry_idx: idx, y, h: row_h, is_sep: false, label: lbl, badge: bdg });
                    y += row_h + 2.0 * ui;
                }
            }
        }

        let card_w = max_content_w.clamp(min_w, max_w).ceil();
        let card_h = (y + pad - 2.0 * ui).ceil();
        Self { entries, rows, header_avatar, header_title, header_sub, card_w, card_h, pad, has_header: header.is_some() }
    }

    fn row_at(&self, ox: f32, oy: f32, x: f32, y: f32) -> Option<usize> {
        let lx = x - ox;
        let ly = y - oy;
        if lx < self.pad || lx > self.card_w - self.pad { return None; }
        self.rows.iter().position(|r| !r.is_sep && ly >= r.y && ly < r.y + r.h)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        canvas: &mut Canvas,
        ox: f32,
        oy: f32,
        ui: f32,
        alpha: f32,
        hovered: Option<usize>,
        active_sub: Option<usize>,
        hover_y: Option<f32>,
    ) {
        if alpha <= 0.004 { return; }
        let hw = self.card_w / 2.0;
        let hh = self.card_h / 2.0;
        let cx = ox + hw;
        let cy = oy + hh;
        let r = 14.0 * ui;

        canvas.shadow(cx, cy + 3.0 * ui, hw, hh, r, 4.2 * ui, 0.34 * alpha);
        canvas.rrect(cx, cy, hw, hh, r, GLASS_BG, 0.955 * alpha);
        canvas.rrect_ring(cx, cy, hw, hh, r, 1.0 * ui, GLASS_EDGE, 0.19 * alpha);

        let clip = ((ox + 2.0 * ui) as i32, (oy + 2.0 * ui) as i32, (ox + self.card_w - 2.0 * ui) as i32, (oy + self.card_h - 2.0 * ui) as i32);

        if self.has_header {
            let hy = oy + self.pad + 14.0 * ui;
            let av_x = ox + self.pad + 14.0 * ui;
            if let Some(av) = &self.header_avatar {
                canvas.rrect(av_x, hy, 12.0 * ui, 12.0 * ui, 12.0 * ui, GLASS_CRYSTAL, 0.16 * alpha);
                canvas.blit_clipped(av, (av_x - av.w as f32 / 2.0).round() as i32, (hy - av.h as f32 / 2.0).round() as i32, alpha, clip);
            } else {
                canvas.blend_circle(av_x, hy, 4.0 * ui, GLASS_CRYSTAL.0, GLASS_CRYSTAL.1, GLASS_CRYSTAL.2, alpha);
            }
            if let Some(ht) = &self.header_title {
                canvas.blit_clipped(ht, (ox + self.pad + 32.0 * ui).round() as i32, (hy - ht.h as f32 / 2.0).round() as i32, alpha, clip);
            }
            if let Some(hs) = &self.header_sub {
                let bx = ox + self.card_w - self.pad - hs.w as f32 - 8.0 * ui;
                let bw = hs.w as f32 + 12.0 * ui;
                canvas.rrect(bx + bw / 2.0 - 4.0 * ui, hy, bw / 2.0, 9.5 * ui, 9.5 * ui, GLASS_EDGE, 0.08 * alpha);
                canvas.blit_clipped(hs, (bx + 2.0 * ui).round() as i32, (hy - hs.h as f32 / 2.0).round() as i32, 0.9 * alpha, clip);
            }
            let div_y = oy + self.pad + 32.0 * ui;
            canvas.rrect(cx, div_y, hw - self.pad, 0.5 * ui, 0.0, GLASS_EDGE, 0.10 * alpha);
        }

        if let (Some(ri), Some(hy)) = (hovered, hover_y) {
            if let Some(row) = self.rows.get(ri) {
                let is_special = matches!(
                    self.entries.get(row.entry_idx),
                    Some(MenuEntry::Action { accent: MenuAccent::Primary | MenuAccent::Danger, .. })
                );
                let enabled = match self.entries.get(row.entry_idx) {
                    Some(MenuEntry::Action { enabled, .. }) => *enabled,
                    _ => true,
                };
                if !is_special && enabled {
                    let rh = row.h;
                    canvas.rrect(cx, oy + hy + rh / 2.0, hw - self.pad, rh / 2.0, 8.5 * ui, GLASS_EDGE, 0.10 * alpha);
                }
            }
        }

        for (ri, row) in self.rows.iter().enumerate() {
            let ry = oy + row.y;
            let rcy = ry + row.h / 2.0;
            if row.is_sep {
                canvas.rrect(cx, rcy, hw - self.pad - 4.0 * ui, 0.5 * ui, 0.0, GLASS_EDGE, 0.09 * alpha);
                continue;
            }
            let is_hov = hovered == Some(ri);
            let is_open = active_sub == Some(ri);
            match &self.entries[row.entry_idx] {
                MenuEntry::Action { accent, checked, enabled, mic_icon, .. } => {
                    let rhw = hw - self.pad;
                    let rhh = row.h / 2.0;
                    if *accent == MenuAccent::Primary {
                        let fa = if is_hov { 0.36 } else { 0.24 };
                        canvas.rrect(cx, rcy, rhw, rhh, 9.5 * ui, GLASS_CRYSTAL, fa * alpha);
                        canvas.rrect_ring(cx, rcy, rhw, rhh, 9.5 * ui, 1.0 * ui, GLASS_CRYSTAL, (if is_hov { 0.78 } else { 0.50 }) * alpha);
                    } else if *accent == MenuAccent::Danger {
                        let fa = if is_hov { 0.34 } else { 0.20 };
                        canvas.rrect(cx, rcy, rhw, rhh, 9.5 * ui, GLASS_RED, fa * alpha);
                        canvas.rrect_ring(cx, rcy, rhw, rhh, 9.5 * ui, 1.0 * ui, GLASS_RED, (if is_hov { 0.72 } else { 0.42 }) * alpha);
                    } else if *accent == MenuAccent::Success && is_hov {
                        canvas.rrect(cx, rcy, rhw, rhh, 8.5 * ui, GLASS_GREEN, 0.16 * alpha);
                    }

                    let icon_x = ox + self.pad + 14.0 * ui;
                    if *mic_icon {
                        let mcol = match accent {
                            MenuAccent::Primary => GLASS_CRYSTAL_INK,
                            MenuAccent::Danger => GLASS_RED,
                            _ => GLASS_INK,
                        };
                        canvas.draw_mic_icon(icon_x, rcy, ui * 0.88, mcol, alpha, false);
                    } else if *checked {
                        draw_check(canvas, icon_x, rcy, ui, GLASS_CRYSTAL, alpha);
                    } else if *accent == MenuAccent::Danger {
                        draw_close_x(canvas, icon_x, rcy, 3.4 * ui, ui, GLASS_RED, alpha);
                    }

                    let text_x = (ox + self.pad + if *mic_icon { 30.0 * ui } else { 26.0 * ui }).round() as i32;
                    let text_a = if *enabled { alpha } else { alpha * 0.55 };
                    if let Some(lbl) = &row.label {
                        canvas.blit_clipped(lbl, text_x, (rcy - lbl.h as f32 / 2.0).round() as i32, text_a, clip);
                    }
                    if let Some(bdg) = &row.badge {
                        let bx = (ox + self.card_w - self.pad - bdg.w as f32 - 8.0 * ui).round() as i32;
                        canvas.blit_clipped(bdg, bx, (rcy - bdg.h as f32 / 2.0).round() as i32, text_a * 0.85, clip);
                    }
                }
                MenuEntry::Submenu { .. } => {
                    if is_open && !is_hov {
                        canvas.rrect(cx, rcy, hw - self.pad, row.h / 2.0, 8.5 * ui, GLASS_EDGE, 0.08 * alpha);
                    }
                    let text_x = (ox + self.pad + 26.0 * ui).round() as i32;
                    if let Some(lbl) = &row.label {
                        canvas.blit_clipped(lbl, text_x, (rcy - lbl.h as f32 / 2.0).round() as i32, alpha, clip);
                    }
                    if let Some(bdg) = &row.badge {
                        let bx = (ox + self.card_w - self.pad - bdg.w as f32 - 20.0 * ui).round() as i32;
                        canvas.blit_clipped(bdg, bx, (rcy - bdg.h as f32 / 2.0).round() as i32, alpha * 0.85, clip);
                    }
                    draw_chevron(canvas, ox + self.card_w - self.pad - 10.0 * ui, rcy, ui, if is_hov || is_open { GLASS_INK } else { GLASS_MUTED }, alpha);
                }
                MenuEntry::Separator => {}
            }
        }
    }
}

/// Retorna o ID selecionado no menu ou zero se o usuário cancelar.
pub fn show_glass_menu(
    owner: HWND,
    pet: &PetPackage,
    header_title: &str,
    header_sub: &str,
    entries: Vec<MenuEntry>,
    anchor: (i32, i32),
    dpi_scale: f32,
) -> u32 {
    const MENU_CLASS: &str = "GoPetsGlassMenu";
    let ui = dpi_scale.max(0.75);
    let sp = (SHADOW_PAD * ui).round();
    let main_panel = MenuPanel::build(entries, Some(pet), ui, Some((header_title, header_sub)), 232.0 * ui, 290.0 * ui);

    // Pre-construi submenus para dimensionar e abrir instantaneamente
    let mut sub_panels: Vec<Option<MenuPanel>> = Vec::with_capacity(main_panel.entries.len());
    let mut max_sub_w = 0.0f32;
    let mut max_sub_h = 0.0f32;
    for e in &main_panel.entries {
        if let MenuEntry::Submenu { items, .. } = e {
            let p = MenuPanel::build(items.clone(), None, ui, None, 196.0 * ui, 276.0 * ui);
            max_sub_w = max_sub_w.max(p.card_w);
            max_sub_h = max_sub_h.max(p.card_h);
            sub_panels.push(Some(p));
        } else {
            sub_panels.push(None);
        }
    }

    let gap = 6.0 * ui;
    let work = work_area();
    let total_sub_space = if max_sub_w > 0.0 { max_sub_w + gap } else { 0.0 };
    let open_sub_left = (anchor.0 as f32 + main_panel.card_w + total_sub_space + sp) > work.right as f32;

    let win_w = (sp * 2.0 + main_panel.card_w + total_sub_space).ceil() as i32;
    let win_h = (sp * 2.0 + main_panel.card_h.max(max_sub_h + 40.0 * ui)).ceil() as i32;

    let main_ox = if open_sub_left { sp + total_sub_space } else { sp };
    let main_oy = sp;

    let mut win_x = anchor.0 - main_ox as i32;
    let mut win_y = anchor.1 - main_oy as i32;
    if win_y + main_panel.card_h as i32 + sp as i32 > work.bottom {
        win_y = (anchor.1 - main_panel.card_h as i32 - sp as i32).max(work.top);
    }
    win_x = win_x.clamp(work.left, (work.right - win_w).max(work.left));
    win_y = win_y.clamp(work.top, (work.bottom - win_h).max(work.top));

    unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let cls = wide(MENU_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(menu_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            wide("GoPetsMenu").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            win_x,
            win_y,
            win_w,
            win_h,
            owner,
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() { return 0; }
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        SetTimer(hwnd, TIMER_UI, 16, None);

        let mut canvas = Canvas::new(win_w as usize, win_h as usize);
        let Some(mut surface) = LayeredSurface::new(win_w, win_h) else {
            KillTimer(hwnd, TIMER_UI);
            DestroyWindow(hwnd);
            return 0;
        };

        let started = Instant::now();
        let mut last_frame = started;
        let mut hovered_main: Option<usize> = None;
        let mut hover_main_anim = BubbleAnim::default();
        let mut active_sub: Option<usize> = None;
        let mut sub_opened_at = started;
        let mut hovered_sub: Option<usize> = None;
        let mut hover_sub_anim = BubbleAnim::default();
        let mut chosen: u32 = 0;
        let mut dirty = true;
        let mut outside_btn_was_down = ((GetAsyncKeyState(VK_LBUTTON as i32) as u16)
            | (GetAsyncKeyState(VK_RBUTTON as i32) as u16))
            & 0x8000
            != 0;

        let sub_origin = |row_idx: usize, sub: &MenuPanel| -> (f32, f32) {
            let sx = if open_sub_left { main_ox - gap - sub.card_w } else { main_ox + main_panel.card_w + gap };
            let desired_y = main_oy + main_panel.rows[row_idx].y - sub.pad;
            let sy = desired_y.clamp(sp, (win_h as f32 - sp - sub.card_h).max(sp));
            (sx, sy)
        };

        let point_inside_menu = |sx: f32, sy: f32, active_sub: Option<usize>| -> bool {
            let lx = sx - win_x as f32;
            let ly = sy - win_y as f32;
            if lx >= main_ox && lx <= main_ox + main_panel.card_w && ly >= main_oy && ly <= main_oy + main_panel.card_h {
                return true;
            }
            if let Some(si) = active_sub {
                if let Some(Some(sub)) = sub_panels.get(main_panel.rows[si].entry_idx) {
                    let (ox, oy) = sub_origin(si, sub);
                    if lx >= ox && lx <= ox + sub.card_w && ly >= oy && ly <= oy + sub.card_h {
                        return true;
                    }
                }
            }
            false
        };

        let mut msg: MSG = zeroed();
        let mut done = false;
        while !done {
            let now = Instant::now();
            let dt = (now.saturating_duration_since(last_frame).as_secs_f32() * 1000.0).clamp(1.0, 64.0);
            last_frame = now;
            let elapsed = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
            let in_intro = elapsed < 210.0;
            let in_sub_intro = active_sub.is_some() && (now.saturating_duration_since(sub_opened_at).as_secs_f32() * 1000.0) < 160.0;

            let mut anim_moving = in_intro || in_sub_intro;
            if let Some(ri) = hovered_main {
                let target_y = main_panel.rows[ri].y;
                if hover_main_anim.cur_w <= 0.0 { hover_main_anim.cur_w = target_y; }
                let before = hover_main_anim.cur_w;
                spring(&mut hover_main_anim.cur_w, &mut hover_main_anim.vel_w, target_y, dt, 26.0, 0.80);
                if (hover_main_anim.cur_w - before).abs() > 0.08 || hover_main_anim.vel_w.abs() > 0.08 {
                    anim_moving = true;
                }
            }
            if let (Some(si), Some(ri)) = (active_sub, hovered_sub) {
                if let Some(Some(sub)) = sub_panels.get(main_panel.rows[si].entry_idx) {
                    let target_y = sub.rows[ri].y;
                    if hover_sub_anim.cur_w <= 0.0 { hover_sub_anim.cur_w = target_y; }
                    let before = hover_sub_anim.cur_w;
                    spring(&mut hover_sub_anim.cur_w, &mut hover_sub_anim.vel_w, target_y, dt, 26.0, 0.80);
                    if (hover_sub_anim.cur_w - before).abs() > 0.08 || hover_sub_anim.vel_w.abs() > 0.08 {
                        anim_moving = true;
                    }
                }
            }

            if dirty || anim_moving {
                let alpha = ease_out_cubic((elapsed / 160.0).clamp(0.0, 1.0));
                let slide = (1.0 - ease_out_cubic((elapsed / 190.0).clamp(0.0, 1.0))) * 6.0 * ui;
                canvas.clear();
                main_panel.draw(
                    &mut canvas,
                    main_ox,
                    main_oy + slide,
                    ui,
                    alpha,
                    hovered_main,
                    active_sub,
                    hovered_main.map(|_| hover_main_anim.cur_w),
                );
                if let Some(si) = active_sub {
                    if let Some(Some(sub)) = sub_panels.get(main_panel.rows[si].entry_idx) {
                        let sub_ms = now.saturating_duration_since(sub_opened_at).as_secs_f32() * 1000.0;
                        let sub_a = ease_out_cubic((sub_ms / 140.0).clamp(0.0, 1.0)) * alpha;
                        let sub_dx = (1.0 - sub_a) * if open_sub_left { 6.0 * ui } else { -6.0 * ui };
                        let (sx, sy) = sub_origin(si, sub);
                        sub.draw(
                            &mut canvas,
                            sx + sub_dx,
                            sy + slide,
                            ui,
                            sub_a,
                            hovered_sub,
                            None,
                            hovered_sub.map(|_| hover_sub_anim.cur_w),
                        );
                    }
                }
                surface.present_at(hwnd, &canvas, None);
                dirty = false;
            }

            if GetMessageW(&mut msg, ptr::null_mut(), 0, 0) <= 0 {
                break;
            }
            // Fecha imediatamente ao clicar fora do menu (desktop, outro app ou no proprio pet)
            if msg.message == WM_TIMER && msg.hwnd == hwnd {
                let btn_down = ((GetAsyncKeyState(VK_LBUTTON as i32) as u16)
                    | (GetAsyncKeyState(VK_RBUTTON as i32) as u16))
                    & 0x8000
                    != 0;
                if btn_down && !outside_btn_was_down && elapsed > 120.0 {
                    let mut pt = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut pt);
                    if !point_inside_menu(pt.x as f32, pt.y as f32, active_sub) {
                        done = true;
                        continue;
                    }
                }
                outside_btn_was_down = btn_down;
            }

            if msg.hwnd == hwnd {
                match msg.message {
                    WM_MOUSEMOVE => {
                        let (lx, ly) = click_pos(msg.lParam);
                        let (fx, fy) = (lx as f32, ly as f32);
                        let prev_hm = hovered_main;
                        let prev_hs = hovered_sub;
                        let prev_sub = active_sub;
                        let mut hit_sub = false;
                        if let Some(si) = active_sub {
                            if let Some(Some(sub)) = sub_panels.get(main_panel.rows[si].entry_idx) {
                                let (sx, sy) = sub_origin(si, sub);
                                if fx >= sx && fx <= sx + sub.card_w && fy >= sy && fy <= sy + sub.card_h {
                                    hit_sub = true;
                                    hovered_sub = sub.row_at(sx, sy, fx, fy);
                                    hovered_main = Some(si);
                                }
                            }
                        }
                        if !hit_sub {
                            hovered_sub = None;
                            let prev = hovered_main;
                            hovered_main = main_panel.row_at(main_ox, main_oy, fx, fy);
                            if let Some(ri) = hovered_main {
                                if matches!(main_panel.entries[main_panel.rows[ri].entry_idx], MenuEntry::Submenu { .. }) {
                                    if active_sub != Some(ri) {
                                        active_sub = Some(ri);
                                        sub_opened_at = Instant::now();
                                        hover_sub_anim = BubbleAnim::default();
                                    }
                                } else if prev != hovered_main {
                                    active_sub = None;
                                }
                            }
                        }
                        if hovered_main != prev_hm || hovered_sub != prev_hs || active_sub != prev_sub {
                            dirty = true;
                        }
                    }
                    WM_LBUTTONUP | WM_RBUTTONUP => {
                        let (lx, ly) = click_pos(msg.lParam);
                        let (fx, fy) = (lx as f32, ly as f32);
                        if let Some(si) = active_sub {
                            if let Some(Some(sub)) = sub_panels.get(main_panel.rows[si].entry_idx) {
                                let (sx, sy) = sub_origin(si, sub);
                                if let Some(ri) = sub.row_at(sx, sy, fx, fy) {
                                    if let MenuEntry::Action { id, enabled: true, .. } = sub.entries[sub.rows[ri].entry_idx] {
                                        chosen = id;
                                        done = true;
                                        continue;
                                    }
                                }
                            }
                        }
                        if let Some(ri) = main_panel.row_at(main_ox, main_oy, fx, fy) {
                            match &main_panel.entries[main_panel.rows[ri].entry_idx] {
                                MenuEntry::Action { id, enabled: true, .. } => {
                                    chosen = *id;
                                    done = true;
                                }
                                MenuEntry::Submenu { .. } => {
                                    active_sub = Some(ri);
                                    sub_opened_at = Instant::now();
                                    dirty = true;
                                }
                                _ => {}
                            }
                        } else {
                            done = true;
                        }
                    }
                    WM_KEYDOWN if msg.wParam as u16 == VK_ESCAPE => { done = true; }
                    WM_ACTIVATE if (msg.wParam & 0xFFFF) == 0 => { done = true; }
                    WM_NCACTIVATE if msg.wParam == 0 => { done = true; }
                    WM_ACTIVATEAPP if msg.wParam == 0 => { done = true; }
                    WM_KILLFOCUS | WM_CANCELMODE => { done = true; }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        KillTimer(hwnd, TIMER_UI);
        surface.destroy();
        DestroyWindow(hwnd);
        chosen
    }
}


#[derive(Clone, Debug)]
pub struct VoiceSettingsInput {
    pub user_title: String,
    pub agent_name: String,
    pub voice_name: String,
    pub voice_model: String,
    pub voice_style: String,
    pub voice_custom_style: String,
    pub wake_phrase: String,
    pub api_key_masked: Option<String>,
}

#[derive(Clone, Debug)]
pub struct VoiceSettingsOutput {
    pub user_title: String,
    pub agent_name: String,
    pub voice_name: String,
    pub voice_model: String,
    pub voice_style: String,
    pub voice_custom_style: String,
    pub wake_phrase: String,
    pub new_api_key: Option<String>,
}

const STYLES_GRID: [(&str, &str, &str); 3] = [
    ("natural", "Natural", "colega real, sem puxa-saquismo"),
    ("resenha", "Resenha", "solta e bem-humorada"),
    ("focada", "Focada", "curta e direta"),
];

const VOICES_GRID: [(&str, &str); 12] = [
    ("Aoede", "leve · F"),
    ("Kore", "firme · F"),
    ("Zephyr", "brilhante · F"),
    ("Leda", "jovem · F"),
    ("Sulafat", "calorosa · F"),
    ("Despina", "suave · F"),
    ("Puck", "animado · M"),
    ("Fenrir", "intenso · M"),
    ("Charon", "grave · M"),
    ("Orus", "sério · M"),
    ("Algenib", "rouco · M"),
    ("Umbriel", "tranquilo · M"),
];

const MODELS_GRID: [(&str, &str, &str); 5] = [
    ("gemini-4-live", "Gemini 4 Live", "conversa"),
    ("gemini-live-1", "Gemini Live 1", "multilíngue"),
    ("gemini-3.1-flash-live-preview", "Gemini 3.1 Flash", "rápido"),
    ("gemini-3.8-live", "Gemini 3.8 Live", "equilibrado"),
    ("gemini-2.5-flash-native-audio-preview-12-2025", "Gemini 2.5 Audio", "affective"),
];

struct TextField {
    value: String,
    cursor: usize,
    placeholder: String,
    max_chars: usize,
    masked_display: bool,
}

impl TextField {
    fn new(value: String, placeholder: &str, max_chars: usize, masked_display: bool) -> Self {
        let len = value.chars().count();
        Self { value, cursor: len, placeholder: placeholder.into(), max_chars, masked_display }
    }

    fn insert_str(&mut self, s: &str) {
        let clean: Vec<char> = s.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() { return; }
        let mut chars: Vec<char> = self.value.chars().collect();
        let pos = self.cursor.min(chars.len());
        let room = self.max_chars.saturating_sub(chars.len());
        let take = clean.len().min(room);
        if take == 0 { return; }
        for (i, ch) in clean.into_iter().take(take).enumerate() {
            chars.insert(pos + i, ch);
        }
        self.value = chars.into_iter().collect();
        self.cursor = pos + take;
    }

    fn backspace(&mut self) {
        if self.cursor == 0 { return; }
        let mut chars: Vec<char> = self.value.chars().collect();
        let pos = self.cursor.min(chars.len());
        if pos > 0 {
            chars.remove(pos - 1);
            self.value = chars.into_iter().collect();
            self.cursor = pos - 1;
        }
    }

    fn delete(&mut self) {
        let mut chars: Vec<char> = self.value.chars().collect();
        let pos = self.cursor.min(chars.len());
        if pos < chars.len() {
            chars.remove(pos);
            self.value = chars.into_iter().collect();
        }
    }

    fn display_text(&self) -> (String, bool) {
        if self.value.is_empty() {
            return (self.placeholder.clone(), true);
        }
        if self.masked_display {
            let chars: Vec<char> = self.value.chars().collect();
            if chars.len() <= 10 {
                return ("•".repeat(chars.len()), false);
            }
            let head: String = chars[..6].iter().collect();
            let tail: String = chars[chars.len() - 4..].iter().collect();
            return (format!("{head}••••••••{tail}"), false);
        }
        (self.value.clone(), false)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsHit {
    Option(voice_panel::Action),
    Close,
    Field(usize),
    Style(usize),
    Voice(usize),
    Model(usize),
    PasteKey,
    OpenSite,
    Cancel,
    Save,
    DragHeader,
}

struct SettingsLayout {
    sp: f32,
    card_w: f32,
    card_h: f32,
    win_w: i32,
    win_h: i32,
    ui: f32,
    close_rect: (f32, f32, f32, f32),
    field_rects: [(f32, f32, f32, f32); 5],
    style_seg_rect: (f32, f32, f32, f32),
    style_rects: [(f32, f32, f32, f32); 3],
    voice_seg_rect: (f32, f32, f32, f32),
    voice_rects: [(f32, f32, f32, f32); 12],
    model_seg_rect: (f32, f32, f32, f32),
    model_rects: [(f32, f32, f32, f32); MODELS_GRID.len()],
    paste_rect: (f32, f32, f32, f32),
    site_rect: (f32, f32, f32, f32),
    cancel_rect: (f32, f32, f32, f32),
    save_rect: (f32, f32, f32, f32),
    row_y: [f32; 6],
    footer_y: f32,
}

impl SettingsLayout {
    fn new(dpi_scale: f32) -> Self {
        let ui = dpi_scale.max(0.75);
        let sp = (SHADOW_PAD * ui).round();
        let pad = 24.0 * ui;
        let card_w = (528.0 * ui).round();
        let inner_w = card_w - pad * 2.0;

        let close_s = 26.0 * ui;
        let close_rect = (sp + card_w - pad - close_s, sp + 18.0 * ui, close_s, close_s);

        let f_h = 30.0 * ui;
        let seg_h = 30.0 * ui;
        let seg_pad = 3.0 * ui;

        let row0_y = sp + 62.0 * ui;
        let col_gap = 12.0 * ui;
        let col_w = (inner_w - col_gap) / 2.0;
        let f0 = (sp + pad, row0_y + 25.0 * ui, col_w, f_h);
        let f1 = (sp + pad + col_w + col_gap, row0_y + 25.0 * ui, col_w, f_h);

        let row1_y = row0_y + 67.0 * ui;
        let style_seg_rect = (sp + pad, row1_y + 26.0 * ui, inner_w, seg_h);
        let sw_cell = (inner_w - seg_pad * 2.0) / 3.0;
        let mut style_rects = [(0.0, 0.0, 0.0, 0.0); 3];
        for i in 0..3 {
            style_rects[i] = (
                style_seg_rect.0 + seg_pad + i as f32 * sw_cell,
                style_seg_rect.1 + seg_pad,
                sw_cell,
                seg_h - seg_pad * 2.0,
            );
        }
        let f2 = (sp + pad, style_seg_rect.1 + seg_h + 7.0 * ui, inner_w, f_h);

        let row2_y = f2.1 + f_h + 12.0 * ui;
        let wake_ctrl_x = sp + pad + 174.0 * ui;
        let wake_ctrl_w = sp + card_w - pad - wake_ctrl_x;
        let f3 = (wake_ctrl_x, row2_y + 10.0 * ui, wake_ctrl_w, f_h);

        let row3_y = row2_y + 52.0 * ui;
        let v_tray_h = 60.0 * ui;
        let voice_seg_rect = (sp + pad, row3_y + 26.0 * ui, inner_w, v_tray_h);
        let vw = (inner_w - seg_pad * 2.0) / 6.0;
        let v_row_gap = 2.0 * ui;
        let vh = (v_tray_h - seg_pad * 2.0 - v_row_gap) / 2.0;
        let mut voice_rects = [(0.0, 0.0, 0.0, 0.0); 12];
        for i in 0..12 {
            let row = i / 6;
            let col = i % 6;
            voice_rects[i] = (
                voice_seg_rect.0 + seg_pad + col as f32 * vw,
                voice_seg_rect.1 + seg_pad + row as f32 * (vh + v_row_gap),
                vw,
                vh,
            );
        }

        let row4_y = row3_y + 98.0 * ui;
        let model_seg_rect = (sp + pad, row4_y + 26.0 * ui, inner_w, seg_h);
        let mw = (inner_w - seg_pad * 2.0) / MODELS_GRID.len() as f32;
        let mut model_rects = [(0.0, 0.0, 0.0, 0.0); MODELS_GRID.len()];
        for i in 0..MODELS_GRID.len() {
            model_rects[i] = (
                model_seg_rect.0 + seg_pad + i as f32 * mw,
                model_seg_rect.1 + seg_pad,
                mw,
                seg_h - seg_pad * 2.0,
            );
        }

        let row5_y = row4_y + 68.0 * ui;
        let key_y = row5_y + 26.0 * ui;
        let paste_w = 54.0 * ui;
        let gap = 6.0 * ui;
        let key_w = inner_w - paste_w - gap;
        let f4 = (sp + pad, key_y, key_w, f_h);
        let paste_rect = (sp + pad + key_w + gap, key_y, paste_w, f_h);
        let site_rect = (sp + card_w - pad - 102.0 * ui, row5_y + 4.0 * ui, 102.0 * ui, 20.0 * ui);

        let footer_y = key_y + f_h + 18.0 * ui;
        let act_h = 30.0 * ui;
        let save_w = 112.0 * ui;
        let cancel_w = 78.0 * ui;
        let save_rect = (sp + card_w - pad - save_w, footer_y + 12.0 * ui, save_w, act_h);
        let cancel_rect = (save_rect.0 - 8.0 * ui - cancel_w, footer_y + 12.0 * ui, cancel_w, act_h);

        let card_h = (footer_y + 12.0 * ui + act_h + 14.0 * ui - sp).ceil();
        let win_w = (card_w + sp * 2.0).ceil() as i32;
        let win_h = (card_h + sp * 2.0).ceil() as i32;

        Self {
            sp,
            card_w,
            card_h,
            win_w,
            win_h,
            ui,
            close_rect,
            field_rects: [f0, f1, f2, f3, f4],
            style_seg_rect,
            style_rects,
            voice_seg_rect,
            voice_rects,
            model_seg_rect,
            model_rects,
            paste_rect,
            site_rect,
            cancel_rect,
            save_rect,
            row_y: [row0_y, row1_y, row2_y, row3_y, row4_y, row5_y],
            footer_y,
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<SettingsHit> {
        let in_r = |r: (f32, f32, f32, f32)| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
        if in_r(self.close_rect) { return Some(SettingsHit::Close); }
        for (i, &r) in self.field_rects.iter().enumerate() { if in_r(r) { return Some(SettingsHit::Field(i)); } }
        for (i, &r) in self.style_rects.iter().enumerate() { if in_r(r) { return Some(SettingsHit::Style(i)); } }
        for (i, &r) in self.voice_rects.iter().enumerate() { if in_r(r) { return Some(SettingsHit::Voice(i)); } }
        for (i, &r) in self.model_rects.iter().enumerate() { if in_r(r) { return Some(SettingsHit::Model(i)); } }
        if in_r(self.paste_rect) { return Some(SettingsHit::PasteKey); }
        if in_r(self.site_rect) { return Some(SettingsHit::OpenSite); }
        if in_r(self.cancel_rect) { return Some(SettingsHit::Cancel); }
        if in_r(self.save_rect) { return Some(SettingsHit::Save); }
        if x >= self.sp && x < self.sp + self.card_w && y >= self.sp && y < self.sp + 62.0 * self.ui {
            return Some(SettingsHit::DragHeader);
        }
        None
    }
}

struct SettingsAssets {
    avatar: Option<ChipStrip>,
    title: Option<ChipStrip>,
    subtitle: Option<ChipStrip>,
    lbl_user: Option<ChipStrip>,
    lbl_agent: Option<ChipStrip>,
    lbl_style: Option<ChipStrip>,
    lbl_wake: Option<ChipStrip>,
    hint_wake: Option<ChipStrip>,
    lbl_voice: Option<ChipStrip>,
    lbl_model: Option<ChipStrip>,
    lbl_key: Option<ChipStrip>,
    style_descs: Vec<Option<ChipStrip>>,
    style_sel: Vec<Option<ChipStrip>>,
    style_unsel: Vec<Option<ChipStrip>>,
    voice_descs: Vec<Option<ChipStrip>>,
    voice_sel: Vec<Option<ChipStrip>>,
    voice_unsel: Vec<Option<ChipStrip>>,
    model_infos: Vec<Option<ChipStrip>>,
    model_sel: Vec<Option<ChipStrip>>,
    model_unsel: Vec<Option<ChipStrip>>,
    status_active: Option<ChipStrip>,
    status_pending: Option<ChipStrip>,
    site_normal: Option<ChipStrip>,
    site_hover: Option<ChipStrip>,
    paste_label: Option<ChipStrip>,
    foot_default: Option<ChipStrip>,
    cancel_normal: Option<ChipStrip>,
    cancel_hover: Option<ChipStrip>,
    save_label: Option<ChipStrip>,
}

impl SettingsAssets {
    fn build(pet: &PetPackage, lay: &SettingsLayout) -> Self {
        let ui = lay.ui;
        let px = |v: f32| (v * ui).round() as i32;
        let pad = 24.0 * ui;
        let foot_budget = (lay.cancel_rect.0 - (lay.sp + pad) - 10.0 * ui).max(80.0 * ui).round() as i32;
        const SHORT_MODELS: [&str; MODELS_GRID.len()] = ["4 Live", "Live 1", "3.1 Flash", "3.8 Live", "2.5 Audio"];

        Self {
            avatar: prerender_pet_avatar(pet, 30.0 * ui),
            title: with_font(FW_SEMIBOLD as i32, false, || strip_text("Modo Voz", px(14.5), GLASS_INK)),
            subtitle: with_font(400, false, || strip_text("Configurações", px(11.0), GLASS_MUTED)),
            lbl_user: with_font(FW_SEMIBOLD as i32, false, || strip_text("Como te chamar", px(11.5), GLASS_INK)),
            lbl_agent: with_font(FW_SEMIBOLD as i32, false, || strip_text("Nome do agente", px(11.5), GLASS_INK)),
            lbl_style: with_font(FW_SEMIBOLD as i32, false, || strip_text("Personalidade", px(12.0), GLASS_INK)),
            lbl_wake: with_font(FW_SEMIBOLD as i32, false, || strip_text("Frase pra acordar", px(12.0), GLASS_INK)),
            hint_wake: with_font(400, false, || strip_text("Sai do modo Só pelo nome", px(10.0), GLASS_MUTED)),
            lbl_voice: with_font(FW_SEMIBOLD as i32, false, || strip_text("Voz", px(12.0), GLASS_INK)),
            lbl_model: with_font(FW_SEMIBOLD as i32, false, || strip_text("Modelo", px(12.0), GLASS_INK)),
            lbl_key: with_font(FW_SEMIBOLD as i32, false, || strip_text("API Key", px(12.0), GLASS_INK)),
            style_descs: STYLES_GRID
                .iter()
                .map(|(_, label, desc)| with_font(400, false, || strip_text(&format!("{label} · {desc}"), px(10.4), GLASS_CRYSTAL_INK)))
                .collect(),
            style_sel: STYLES_GRID
                .iter()
                .map(|(_, label, _)| with_font(FW_SEMIBOLD as i32, false, || strip_text(label, px(11.5), GLASS_CRYSTAL_INK)))
                .collect(),
            style_unsel: STYLES_GRID
                .iter()
                .map(|(_, label, _)| with_font(400, false, || strip_text(label, px(11.5), GLASS_MUTED)))
                .collect(),
            voice_descs: VOICES_GRID
                .iter()
                .map(|(n, d)| with_font(400, false, || strip_text(&format!("{n} · {d}"), px(10.5), GLASS_CRYSTAL_INK)))
                .collect(),
            voice_sel: VOICES_GRID
                .iter()
                .map(|(n, _)| with_font(FW_SEMIBOLD as i32, false, || strip_text(n, px(11.2), GLASS_CRYSTAL_INK)))
                .collect(),
            voice_unsel: VOICES_GRID
                .iter()
                .map(|(n, _)| with_font(400, false, || strip_text(n, px(11.2), GLASS_MUTED)))
                .collect(),
            model_infos: MODELS_GRID
                .iter()
                .map(|(_, _, tag)| with_font(400, false, || strip_text(&format!("{tag} · Free Tier"), px(10.5), GLASS_GREEN)))
                .collect(),
            model_sel: SHORT_MODELS
                .iter()
                .map(|s| with_font(FW_SEMIBOLD as i32, false, || strip_text(s, px(11.5), GLASS_CRYSTAL_INK)))
                .collect(),
            model_unsel: SHORT_MODELS
                .iter()
                .map(|s| with_font(400, false, || strip_text(s, px(11.5), GLASS_MUTED)))
                .collect(),
            status_active: with_font(400, false, || strip_text("ativa", px(10.2), GLASS_GREEN)),
            status_pending: with_font(400, false, || strip_text("pendente", px(10.2), GLASS_AMBER)),
            site_normal: with_font(FW_SEMIBOLD as i32, false, || strip_text("Obter chave ↗", px(10.8), GLASS_CRYSTAL)),
            site_hover: with_font(FW_SEMIBOLD as i32, false, || strip_text("Obter chave ↗", px(10.8), GLASS_CRYSTAL_INK)),
            paste_label: with_font(FW_SEMIBOLD as i32, false, || strip_text("Colar", px(11.2), GLASS_INK)),
            foot_default: with_font(400, false, || strip_text(&chip_fit_text("Configuração salva localmente", foot_budget, px(10.5)), px(10.5), GLASS_MUTED)),
            cancel_normal: with_font(FW_SEMIBOLD as i32, false, || strip_text("Cancelar", px(11.8), GLASS_MUTED)),
            cancel_hover: with_font(FW_SEMIBOLD as i32, false, || strip_text("Cancelar", px(11.8), GLASS_INK)),
            save_label: with_font(FW_SEMIBOLD as i32, false, || strip_text("Salvar", px(12.0), (255.0, 255.0, 255.0))),
        }
    }
}

struct SettingsState {
    panel: voice_panel::Panel,
    fields: [TextField; 5],
    field_cache: [Option<(String, bool, Option<ChipStrip>)>; 5],
    focused: usize,
    style_idx: usize,
    voice_idx: usize,
    model_idx: usize,
    api_key_saved_masked: Option<String>,
    hovered: Option<SettingsHit>,
    status_toast: Option<(String, Instant, Option<ChipStrip>)>,
}

impl SettingsState {
    fn from_input(inp: &VoiceSettingsInput) -> Self {
        let style_idx = STYLES_GRID
            .iter()
            .position(|(id, _, _)| id.eq_ignore_ascii_case(inp.voice_style.trim()))
            .unwrap_or(0);
        let voice_idx = VOICES_GRID
            .iter()
            .position(|(id, _)| id.eq_ignore_ascii_case(inp.voice_name.trim()))
            .unwrap_or(0);
        let model_idx = MODELS_GRID
            .iter()
            .position(|(id, _, _)| *id == inp.voice_model.trim())
            .unwrap_or(0);
        let key_placeholder = match &inp.api_key_masked {
            Some(m) => format!("Chave salva: {m}"),
            None => "Cole sua chave gratuita (Ctrl+V)...".into(),
        };
        let agent = if inp.agent_name.trim().is_empty() { "Geodo".to_string() } else { inp.agent_name.clone() };
        let wake_ph = format!("ex.: {agent} acorda");
        Self {
            panel: voice_panel::Panel::default(),
            fields: [
                TextField::new(inp.user_title.clone(), "ex.: Alex, Dani...", 24, false),
                TextField::new(agent, "ex.: Geodo, Luna, Jarvis...", 24, false),
                TextField::new(inp.voice_custom_style.clone(), "Jeito de falar (opcional) — ex.: direta, sem gíria, humor seco...", 120, false),
                TextField::new(inp.wake_phrase.clone(), &wake_ph, 48, false),
                TextField::new(String::new(), &key_placeholder, 128, true),
            ],
            field_cache: [None, None, None, None, None],
            focused: 0,
            style_idx,
            voice_idx,
            model_idx,
            api_key_saved_masked: inp.api_key_masked.clone(),
            hovered: None,
            status_toast: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, canvas: &mut Canvas, assets: &SettingsAssets, lay: &SettingsLayout, alpha: f32, slide: f32, blink_on: bool) {
        if alpha <= 0.004 { return; }
        let ui = lay.ui;
        let pad = 24.0 * ui;
        let hw = lay.card_w / 2.0;
        let hh = lay.card_h / 2.0;
        let cx = lay.sp + hw;
        let cy = lay.sp + hh + slide;
        let r = 11.0 * ui;

        const SURFACE: Rgb = (20.0, 20.0, 26.0);
        const INSET: Rgb = (14.0, 14.0, 19.0);

        canvas.shadow(cx, cy + 4.0 * ui, hw, hh, r, 5.5 * ui, 0.42 * alpha);
        canvas.rrect(cx, cy, hw, hh, r, SURFACE, 0.975 * alpha);
        canvas.rrect_ring(cx, cy, hw, hh, r, 1.0 * ui, GLASS_EDGE, 0.14 * alpha);

        let clip = (
            (lay.sp + 4.0 * ui) as i32,
            (lay.sp + slide) as i32,
            (lay.sp + lay.card_w - 4.0 * ui) as i32,
            (lay.sp + lay.card_h + slide) as i32,
        );

        let av_cx = lay.sp + pad + 15.0 * ui;
        let av_cy = lay.sp + 31.0 * ui + slide;
        if let Some(av) = &assets.avatar {
            canvas.blit_clipped(av, (av_cx - av.w as f32 / 2.0).round() as i32, (av_cy - av.h as f32 / 2.0).round() as i32, alpha, clip);
        }

        if let Some(t) = &assets.title {
            canvas.blit_clipped(t, (av_cx + 22.0 * ui).round() as i32, (lay.sp + 15.0 * ui + slide).round() as i32, alpha, clip);
        }
        if let Some(sub) = &assets.subtitle {
            canvas.blit_clipped(sub, (av_cx + 22.0 * ui).round() as i32, (lay.sp + 34.0 * ui + slide).round() as i32, alpha * 0.86, clip);
        }

        let (clx, cly, clw, clh) = lay.close_rect;
        let cl_hov = self.hovered == Some(SettingsHit::Close);
        if cl_hov {
            canvas.rrect(clx + clw / 2.0, cly + clh / 2.0 + slide, clw / 2.0, clh / 2.0, 6.0 * ui, GLASS_EDGE, 0.10 * alpha);
        }
        draw_close_x(canvas, clx + clw / 2.0, cly + clh / 2.0 + slide, 4.0 * ui, ui, if cl_hov { GLASS_INK } else { GLASS_MUTED }, alpha);

        let sep = |canvas: &mut Canvas, y: f32| {
            canvas.rrect(cx, y + slide, hw - pad, 0.5 * ui, 0.0, GLASS_EDGE, 0.08 * alpha);
        };
        sep(canvas, lay.row_y[0]);

        self.panel.draw(canvas, lay, self.hovered, alpha, slide, blink_on);
        if self.panel.tab == 0 {
        if let Some(l) = &assets.lbl_user {
            canvas.blit_clipped(l, lay.field_rects[0].0.round() as i32, (lay.row_y[0] + 7.0 * ui + slide).round() as i32, alpha, clip);
        }
        self.draw_text_field(canvas, 0, lay.field_rects[0], self.focused == 0, self.hovered == Some(SettingsHit::Field(0)), slide, ui, alpha, blink_on);
        if let Some(l) = &assets.lbl_agent {
            canvas.blit_clipped(l, lay.field_rects[1].0.round() as i32, (lay.row_y[0] + 7.0 * ui + slide).round() as i32, alpha, clip);
        }
        self.draw_text_field(canvas, 1, lay.field_rects[1], self.focused == 1, self.hovered == Some(SettingsHit::Field(1)), slide, ui, alpha, blink_on);
        sep(canvas, lay.row_y[1]);

        if let Some(l) = &assets.lbl_style {
            canvas.blit_clipped(l, (lay.sp + pad).round() as i32, (lay.row_y[1] + 7.0 * ui + slide).round() as i32, alpha, clip);
        }
        if let Some(Some(sd)) = assets.style_descs.get(self.style_idx) {
            canvas.blit_clipped(sd, (lay.sp + lay.card_w - pad - sd.w as f32).round() as i32, (lay.row_y[1] + 8.0 * ui + slide).round() as i32, alpha * 0.85, clip);
        }
        let (ssx, ssy, ssw, ssh) = lay.style_seg_rect;
        canvas.rrect(ssx + ssw / 2.0, ssy + ssh / 2.0 + slide, ssw / 2.0, ssh / 2.0, 7.0 * ui, INSET, 0.95 * alpha);
        canvas.rrect_ring(ssx + ssw / 2.0, ssy + ssh / 2.0 + slide, ssw / 2.0, ssh / 2.0, 7.0 * ui, 1.0 * ui, GLASS_EDGE, 0.10 * alpha);
        for i in 0..STYLES_GRID.len() {
            let (sx, sy, sw, sh) = lay.style_rects[i];
            let scx = sx + sw / 2.0;
            let scy = sy + sh / 2.0 + slide;
            let sel = self.style_idx == i;
            let hov = self.hovered == Some(SettingsHit::Style(i));
            if sel {
                canvas.rrect(scx, scy, sw / 2.0, sh / 2.0, 5.0 * ui, GLASS_CRYSTAL, 0.28 * alpha);
                canvas.rrect_ring(scx, scy, sw / 2.0, sh / 2.0, 5.0 * ui, 1.0 * ui, GLASS_CRYSTAL, 0.65 * alpha);
            } else if hov {
                canvas.rrect(scx, scy, sw / 2.0, sh / 2.0, 5.0 * ui, GLASS_EDGE, 0.08 * alpha);
            }
            let strip = if sel { assets.style_sel.get(i) } else { assets.style_unsel.get(i) };
            if let Some(Some(st)) = strip {
                let sc = (sx as i32, (sy + slide) as i32, (sx + sw) as i32, (sy + sh + slide) as i32);
                canvas.blit_clipped(st, (scx - st.w as f32 / 2.0).round() as i32, (scy - st.h as f32 / 2.0).round() as i32, alpha, sc);
            }
        }
        self.draw_text_field(canvas, 2, lay.field_rects[2], self.focused == 2, self.hovered == Some(SettingsHit::Field(2)), slide, ui, alpha, blink_on);
        sep(canvas, lay.row_y[2]);

        let r2_cy = lay.field_rects[3].1 + lay.field_rects[3].3 / 2.0 + slide;
        if let Some(l) = &assets.lbl_wake {
            canvas.blit_clipped(l, (lay.sp + pad).round() as i32, (r2_cy - l.h as f32 / 2.0 - 5.0 * ui).round() as i32, alpha, clip);
        }
        if let Some(h) = &assets.hint_wake {
            canvas.blit_clipped(h, (lay.sp + pad).round() as i32, (r2_cy + 3.0 * ui).round() as i32, alpha * 0.80, clip);
        }
        self.draw_text_field(canvas, 3, lay.field_rects[3], self.focused == 3, self.hovered == Some(SettingsHit::Field(3)), slide, ui, alpha, blink_on);
        sep(canvas, lay.row_y[3]);

        if let Some(l) = &assets.lbl_voice {
            canvas.blit_clipped(l, (lay.sp + pad).round() as i32, (lay.row_y[3] + 7.0 * ui + slide).round() as i32, alpha, clip);
        }
        if let Some(Some(vd)) = assets.voice_descs.get(self.voice_idx) {
            canvas.blit_clipped(vd, (lay.sp + lay.card_w - pad - vd.w as f32).round() as i32, (lay.row_y[3] + 8.0 * ui + slide).round() as i32, alpha * 0.85, clip);
        }
        let (vsx, vsy, vsw, vsh) = lay.voice_seg_rect;
        canvas.rrect(vsx + vsw / 2.0, vsy + vsh / 2.0 + slide, vsw / 2.0, vsh / 2.0, 7.0 * ui, INSET, 0.95 * alpha);
        canvas.rrect_ring(vsx + vsw / 2.0, vsy + vsh / 2.0 + slide, vsw / 2.0, vsh / 2.0, 7.0 * ui, 1.0 * ui, GLASS_EDGE, 0.10 * alpha);
        for i in 0..VOICES_GRID.len() {
            let (vx, vy, vw, vh) = lay.voice_rects[i];
            let vcx = vx + vw / 2.0;
            let vcy = vy + vh / 2.0 + slide;
            let sel = self.voice_idx == i;
            let hov = self.hovered == Some(SettingsHit::Voice(i));
            if sel {
                canvas.rrect(vcx, vcy, vw / 2.0, vh / 2.0, 5.0 * ui, GLASS_CRYSTAL, 0.28 * alpha);
                canvas.rrect_ring(vcx, vcy, vw / 2.0, vh / 2.0, 5.0 * ui, 1.0 * ui, GLASS_CRYSTAL, 0.65 * alpha);
            } else if hov {
                canvas.rrect(vcx, vcy, vw / 2.0, vh / 2.0, 5.0 * ui, GLASS_EDGE, 0.08 * alpha);
            }
            let strip = if sel { assets.voice_sel.get(i) } else { assets.voice_unsel.get(i) };
            if let Some(Some(nt)) = strip {
                let vc = (vx as i32, (vy + slide) as i32, (vx + vw) as i32, (vy + vh + slide) as i32);
                canvas.blit_clipped(nt, (vcx - nt.w as f32 / 2.0).round() as i32, (vcy - nt.h as f32 / 2.0).round() as i32, alpha, vc);
            }
        }
        sep(canvas, lay.row_y[4]);

        if let Some(l) = &assets.lbl_model {
            canvas.blit_clipped(l, (lay.sp + pad).round() as i32, (lay.row_y[4] + 7.0 * ui + slide).round() as i32, alpha, clip);
        }
        if let Some(Some(mi)) = assets.model_infos.get(self.model_idx) {
            canvas.blit_clipped(mi, (lay.sp + lay.card_w - pad - mi.w as f32).round() as i32, (lay.row_y[4] + 8.0 * ui + slide).round() as i32, alpha * 0.9, clip);
        }
        let (msx, msy, msw, msh) = lay.model_seg_rect;
        canvas.rrect(msx + msw / 2.0, msy + msh / 2.0 + slide, msw / 2.0, msh / 2.0, 7.0 * ui, INSET, 0.95 * alpha);
        canvas.rrect_ring(msx + msw / 2.0, msy + msh / 2.0 + slide, msw / 2.0, msh / 2.0, 7.0 * ui, 1.0 * ui, GLASS_EDGE, 0.10 * alpha);
        for i in 0..MODELS_GRID.len() {
            let (mx, my, mw, mh) = lay.model_rects[i];
            let mcx = mx + mw / 2.0;
            let mcy = my + mh / 2.0 + slide;
            let sel = self.model_idx == i;
            let hov = self.hovered == Some(SettingsHit::Model(i));
            if sel {
                canvas.rrect(mcx, mcy, mw / 2.0, mh / 2.0, 5.0 * ui, GLASS_CRYSTAL, 0.28 * alpha);
                canvas.rrect_ring(mcx, mcy, mw / 2.0, mh / 2.0, 5.0 * ui, 1.0 * ui, GLASS_CRYSTAL, 0.65 * alpha);
            } else if hov {
                canvas.rrect(mcx, mcy, mw / 2.0, mh / 2.0, 5.0 * ui, GLASS_EDGE, 0.08 * alpha);
            }
            let strip = if sel { assets.model_sel.get(i) } else { assets.model_unsel.get(i) };
            if let Some(Some(mt)) = strip {
                let mc = (mx as i32, (my + slide) as i32, (mx + mw) as i32, (my + mh + slide) as i32);
                canvas.blit_clipped(mt, (mcx - mt.w as f32 / 2.0).round() as i32, (mcy - mt.h as f32 / 2.0).round() as i32, alpha, mc);
            }
        }
        sep(canvas, lay.row_y[5]);

        let has_key = !self.fields[4].value.trim().is_empty() || self.api_key_saved_masked.is_some();
        if let Some(l) = &assets.lbl_key {
            canvas.blit_clipped(l, (lay.sp + pad).round() as i32, (lay.row_y[5] + 7.0 * ui + slide).round() as i32, alpha, clip);
            let dot_col = if has_key { GLASS_GREEN } else { GLASS_AMBER };
            canvas.blend_circle(lay.sp + pad + l.w as f32 + 10.0 * ui, lay.row_y[5] + 14.0 * ui + slide, 3.0 * ui, dot_col.0, dot_col.1, dot_col.2, alpha);
            let st_strip = if has_key { &assets.status_active } else { &assets.status_pending };
            if let Some(st) = st_strip {
                canvas.blit_clipped(st, (lay.sp + pad + l.w as f32 + 17.0 * ui).round() as i32, (lay.row_y[5] + 8.0 * ui + slide).round() as i32, alpha * 0.92, clip);
            }
        }
        let (sx0, sy0, sw, sh) = lay.site_rect;
        let shov = self.hovered == Some(SettingsHit::OpenSite);
        if let Some(st) = if shov { &assets.site_hover } else { &assets.site_normal } {
            canvas.blit_clipped(st, (sx0 + sw - st.w as f32).round() as i32, (sy0 + (sh - st.h as f32) / 2.0 + slide).round() as i32, alpha, clip);
        }
        self.draw_text_field(canvas, 4, lay.field_rects[4], self.focused == 4, self.hovered == Some(SettingsHit::Field(4)), slide, ui, alpha, blink_on);

        let (px0, py0, pw, ph) = lay.paste_rect;
        let phov = self.hovered == Some(SettingsHit::PasteKey);
        canvas.rrect(px0 + pw / 2.0, py0 + ph / 2.0 + slide, pw / 2.0, ph / 2.0, 6.0 * ui, GLASS_EDGE, (if phov { 0.14 } else { 0.06 }) * alpha);
        canvas.rrect_ring(px0 + pw / 2.0, py0 + ph / 2.0 + slide, pw / 2.0, ph / 2.0, 6.0 * ui, 1.0 * ui, GLASS_EDGE, (if phov { 0.28 } else { 0.13 }) * alpha);
        if let Some(pt) = &assets.paste_label {
            canvas.blit_clipped(pt, (px0 + (pw - pt.w as f32) / 2.0).round() as i32, (py0 + (ph - pt.h as f32) / 2.0 + slide).round() as i32, alpha, clip);
        }

        }

        sep(canvas, lay.footer_y);
        let toast_strip = self
            .status_toast
            .as_ref()
            .filter(|(_, at, _)| at.elapsed().as_secs_f32() < 2.5)
            .and_then(|(_, _, s)| s.as_ref());
        if self.panel.tab == 0 && let Some(fn_s) = toast_strip.or(assets.foot_default.as_ref()) {
            canvas.blit_clipped(fn_s, (lay.sp + pad).round() as i32, (lay.footer_y + 20.0 * ui + slide).round() as i32, alpha * 0.85, clip);
        }

        let (cx0, cy0, cw, ch) = lay.cancel_rect;
        let chov = self.hovered == Some(SettingsHit::Cancel);
        if chov {
            canvas.rrect(cx0 + cw / 2.0, cy0 + ch / 2.0 + slide, cw / 2.0, ch / 2.0, 6.5 * ui, GLASS_EDGE, 0.10 * alpha);
        }
        if let Some(ct) = if chov { &assets.cancel_hover } else { &assets.cancel_normal } {
            canvas.blit_clipped(ct, (cx0 + (cw - ct.w as f32) / 2.0).round() as i32, (cy0 + (ch - ct.h as f32) / 2.0 + slide).round() as i32, alpha, clip);
        }

        let (bx0, by0, bw, bh) = lay.save_rect;
        let bhov = self.hovered == Some(SettingsHit::Save);
        canvas.rrect(bx0 + bw / 2.0, by0 + bh / 2.0 + slide, bw / 2.0, bh / 2.0, 6.5 * ui, GLASS_CRYSTAL, (if bhov { 0.96 } else { 0.84 }) * alpha);
        canvas.rrect_ring(bx0 + bw / 2.0, by0 + bh / 2.0 + slide, bw / 2.0, bh / 2.0, 6.5 * ui, 1.0 * ui, GLASS_CRYSTAL_INK, (if bhov { 0.50 } else { 0.25 }) * alpha);
        if let Some(bt) = &assets.save_label {
            canvas.blit_clipped(bt, (bx0 + (bw - bt.w as f32) / 2.0).round() as i32, (by0 + (bh - bt.h as f32) / 2.0 + slide).round() as i32, alpha, clip);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_field(
        &mut self,
        canvas: &mut Canvas,
        idx: usize,
        rect: (f32, f32, f32, f32),
        focused: bool,
        hovered: bool,
        slide: f32,
        ui: f32,
        alpha: f32,
        blink_on: bool,
    ) {
        let px = |v: f32| (v * ui).round() as i32;
        let (fx, fy, fw, fh) = rect;
        let fcx = fx + fw / 2.0;
        let fcy = fy + fh / 2.0 + slide;
        let r = 6.5 * ui;
        canvas.rrect(fcx, fcy, fw / 2.0, fh / 2.0, r, (14.0, 14.0, 19.0), 0.95 * alpha);
        let (ecol, ea) = if focused {
            (GLASS_CRYSTAL, 0.80)
        } else if hovered {
            (GLASS_EDGE, 0.24)
        } else {
            (GLASS_EDGE, 0.11)
        };
        canvas.rrect_ring(fcx, fcy, fw / 2.0, fh / 2.0, r, if focused { 1.25 * ui } else { 1.0 * ui }, ecol, ea * alpha);

        let (shown, is_placeholder) = self.fields[idx].display_text();
        let needs_rebuild = match &self.field_cache[idx] {
            Some((cached_txt, cached_ph, _)) => cached_txt != &shown || *cached_ph != is_placeholder,
            None => true,
        };
        if needs_rebuild {
            let text_col = if is_placeholder { GLASS_MUTED } else { GLASS_INK };
            let inner_max = (fw - 20.0 * ui).max(40.0) as i32;
            let fitted = chip_fit_text(&shown, inner_max, px(12.0));
            let strip = with_font(400, false, || strip_text(&fitted, px(12.0), text_col));
            self.field_cache[idx] = Some((shown, is_placeholder, strip));
        }

        let fclip = ((fx + 8.0 * ui) as i32, (fy + slide) as i32, (fx + fw - 8.0 * ui) as i32, (fy + fh + slide) as i32);
        let mut caret_x = fx + 10.0 * ui;
        if let Some((_, is_ph, Some(strip))) = &self.field_cache[idx] {
            canvas.blit_clipped(strip, (fx + 10.0 * ui).round() as i32, (fcy - strip.h as f32 / 2.0).round() as i32, alpha * if *is_ph { 0.62 } else { 1.0 }, fclip);
            if !*is_ph {
                caret_x = (fx + 10.0 * ui + strip.w as f32 + 1.0 * ui).min(fx + fw - 9.0 * ui);
            }
        }
        if focused && blink_on {
            canvas.rrect(caret_x, fcy, 0.85 * ui, 8.0 * ui, 0.8 * ui, GLASS_CRYSTAL, 0.95 * alpha);
        }
    }
}

/// Abre as configurações de voz, conversa e memória.
pub fn show_voice_settings(
    owner: HWND,
    pet: &PetPackage,
    input: VoiceSettingsInput,
    dpi_scale: f32,
    page: usize,
) -> Option<VoiceSettingsOutput> {
    const DLG_CLASS: &str = "GoPetsGlassVoiceSettings";
    let r = work_area();
    let fit = ((r.bottom - r.top) as f32 / 612.0).min((r.right - r.left) as f32 / 556.0);
    let lay = SettingsLayout::new(dpi_scale.min(fit));
    let assets = SettingsAssets::build(pet, &lay);
    let mut win_x = r.left + (r.right - r.left - lay.win_w) / 2;
    let mut win_y = r.top + (r.bottom - r.top - lay.win_h) / 2;

    unsafe extern "system" fn dlg_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe {
        let hinst = GetModuleHandleW(ptr::null());
        let cls = wide(DLG_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(dlg_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            wide("GoPets — Configurações de Voz").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            win_x,
            win_y,
            lay.win_w,
            lay.win_h,
            owner,
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() { return None; }
        if !owner.is_null() { EnableWindow(owner, 0); }
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        SetTimer(hwnd, TIMER_UI, 33, None);

        let mut canvas = Canvas::new(lay.win_w as usize, lay.win_h as usize);
        let Some(mut surface) = LayeredSurface::new(lay.win_w, lay.win_h) else {
            if !owner.is_null() { EnableWindow(owner, 1); }
            KillTimer(hwnd, TIMER_UI);
            DestroyWindow(hwnd);
            return None;
        };

        let mut state = SettingsState::from_input(&input);
        state.panel.open(page);
        let started = Instant::now();
        let mut dragging: Option<(POINT, (i32, i32))> = None;
        let mut result: Option<VoiceSettingsOutput> = None;
        let mut done = false;
        let mut dirty = true;
        let mut last_blink = true;
        let mut msg: MSG = zeroed();

        while !done {
            let now = Instant::now();
            let elapsed = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
            let in_intro = elapsed < 260.0;
            let blink = ((elapsed as u64) / 530) % 2 == 0;
            dirty |= state.panel.poll();
            if blink != last_blink && (state.panel.tab == 0 || state.panel.accepts_text()) {
                last_blink = blink;
                dirty = true;
            }
            if let Some((_, at, _)) = &state.status_toast {
                if at.elapsed().as_secs_f32() >= 2.5 {
                    state.status_toast = None;
                    dirty = true;
                }
            }

            if (dirty || in_intro) && dragging.is_none() {
                let alpha = ease_out_cubic((elapsed / 180.0).clamp(0.0, 1.0));
                let slide = (1.0 - ease_out_back((elapsed / 240.0).clamp(0.0, 1.0))) * 10.0 * lay.ui;
                canvas.clear();
                state.draw(&mut canvas, &assets, &lay, alpha, slide, blink);
                surface.present_at(hwnd, &canvas, None);
                dirty = false;
            }

            if GetMessageW(&mut msg, ptr::null_mut(), 0, 0) <= 0 { break; }
            if msg.hwnd == hwnd {
                match msg.message {
                    WM_MOUSEMOVE => {
                        if let Some((origin_pt, (ox, oy))) = dragging {
                            let mut cur = POINT { x: 0, y: 0 };
                            GetCursorPos(&mut cur);
                            let nx = ox + (cur.x - origin_pt.x);
                            let ny = oy + (cur.y - origin_pt.y);
                            if nx != win_x || ny != win_y {
                                win_x = nx;
                                win_y = ny;
                                SetWindowPos(hwnd, HWND_TOPMOST, win_x, win_y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                            }
                        } else {
                            let (lx, ly) = click_pos(msg.lParam);
                            let next_hov = state.panel.hit(&lay, lx as f32, ly as f32);
                            if next_hov != state.hovered {
                                state.hovered = next_hov;
                                dirty = true;
                            }
                        }
                    }
                    WM_LBUTTONDOWN => {
                        let (lx, ly) = click_pos(msg.lParam);
                        if state.panel.hit(&lay, lx as f32, ly as f32) == Some(SettingsHit::DragHeader) {
                            let mut pt = POINT { x: 0, y: 0 };
                            GetCursorPos(&mut pt);
                            dragging = Some((pt, (win_x, win_y)));
                            SetCapture(hwnd);
                        }
                    }
                    WM_CAPTURECHANGED => {
                        dragging = None;
                    }
                    WM_LBUTTONUP => {
                        if dragging.take().is_some() {
                            ReleaseCapture();
                            continue;
                        }
                        let (lx, ly) = click_pos(msg.lParam);
                        match state.panel.hit(&lay, lx as f32, ly as f32) {
                            Some(SettingsHit::Option(action)) => {
                                state.panel.act(action);
                                state.hovered = None;
                                dirty = true;
                            }
                            Some(SettingsHit::Close) | Some(SettingsHit::Cancel) => { done = true; }
                            Some(SettingsHit::Field(i)) => { state.focused = i; dirty = true; }
                            Some(SettingsHit::Style(i)) => { state.style_idx = i; dirty = true; }
                            Some(SettingsHit::Voice(i)) => { state.voice_idx = i; dirty = true; }
                            Some(SettingsHit::Model(i)) => { state.model_idx = i; dirty = true; }
                            Some(SettingsHit::PasteKey) => {
                                state.focused = 4;
                                if let Some(clip) = read_clipboard_text() {
                                    state.fields[4].value.clear();
                                    state.fields[4].cursor = 0;
                                    state.fields[4].insert_str(clip.trim());
                                    let foot_budget = (lay.cancel_rect.0 - (lay.sp + 24.0 * lay.ui) - 10.0 * lay.ui).max(80.0 * lay.ui).round() as i32;
                                    let px_f = (10.5 * lay.ui).round() as i32;
                                    let msg_t = "Chave colada! Clique em Salvar.";
                                    let strip = with_font(400, false, || strip_text(&chip_fit_text(msg_t, foot_budget, px_f), px_f, GLASS_GREEN));
                                    state.status_toast = Some((msg_t.into(), Instant::now(), strip));
                                }
                                dirty = true;
                            }
                            Some(SettingsHit::OpenSite) => {
                                let (verb, url) = (wide("open"), wide("https://aistudio.google.com/apikey"));
                                ShellExecuteW(ptr::null_mut(), verb.as_ptr(), url.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL);
                            }
                            Some(SettingsHit::Save) => {
                                if !state.panel.save() { dirty = true; continue; }
                                let user_title = state.fields[0].value.trim().to_string();
                                let raw_agent = state.fields[1].value.trim().to_string();
                                let agent_name = if raw_agent.is_empty() { "Geodo".into() } else { raw_agent };
                                let voice_custom_style = state.fields[2].value.trim().to_string();
                                let wake_phrase = state.fields[3].value.trim().to_string();
                                let new_key = state.fields[4].value.trim().to_string();
                                result = Some(VoiceSettingsOutput {
                                    user_title,
                                    agent_name,
                                    voice_name: VOICES_GRID[state.voice_idx].0.to_string(),
                                    voice_model: MODELS_GRID[state.model_idx].0.to_string(),
                                    voice_style: STYLES_GRID[state.style_idx].0.to_string(),
                                    voice_custom_style,
                                    wake_phrase,
                                    new_api_key: if new_key.is_empty() { None } else { Some(new_key) },
                                });
                                done = true;
                            }
                            _ => {}
                        }
                    }
                    WM_MOUSEWHEEL if state.panel.tab != 0 => {
                        state.panel.scroll(((msg.wParam >> 16) as i16) < 0);
                        dirty = true;
                    }
                    WM_KEYDOWN => {
                        let vk = msg.wParam as u16;
                        if vk == VK_ESCAPE {
                            if state.panel.nested() { state.panel.act(voice_panel::Action::Back); dirty = true; }
                            else { done = true; }
                        } else if state.panel.tab != 0 && (vk != VK_RETURN || state.panel.nested()) {
                            state.panel.key(vk);
                            if !ctrl_down() { TranslateMessage(&msg); }
                            dirty = true;
                        } else if vk == VK_RETURN {
                            if !state.panel.save() { dirty = true; continue; }
                            let user_title = state.fields[0].value.trim().to_string();
                            let raw_agent = state.fields[1].value.trim().to_string();
                            let agent_name = if raw_agent.is_empty() { "Geodo".into() } else { raw_agent };
                            let voice_custom_style = state.fields[2].value.trim().to_string();
                            let wake_phrase = state.fields[3].value.trim().to_string();
                            let new_key = state.fields[4].value.trim().to_string();
                            result = Some(VoiceSettingsOutput {
                                user_title,
                                agent_name,
                                voice_name: VOICES_GRID[state.voice_idx].0.to_string(),
                                voice_model: MODELS_GRID[state.model_idx].0.to_string(),
                                voice_style: STYLES_GRID[state.style_idx].0.to_string(),
                                voice_custom_style,
                                wake_phrase,
                                new_api_key: if new_key.is_empty() { None } else { Some(new_key) },
                            });
                            done = true;
                        } else if vk == VK_TAB {
                            state.focused = (state.focused + 1) % 5;
                            dirty = true;
                        } else if vk == VK_BACK {
                            state.fields[state.focused].backspace();
                            dirty = true;
                        } else if vk == VK_DELETE {
                            state.fields[state.focused].delete();
                            dirty = true;
                        } else if vk == VK_LEFT {
                            state.fields[state.focused].cursor = state.fields[state.focused].cursor.saturating_sub(1);
                            dirty = true;
                        } else if vk == VK_RIGHT {
                            let len = state.fields[state.focused].value.chars().count();
                            state.fields[state.focused].cursor = (state.fields[state.focused].cursor + 1).min(len);
                            dirty = true;
                        } else if vk == VK_HOME {
                            state.fields[state.focused].cursor = 0;
                            dirty = true;
                        } else if vk == VK_END {
                            state.fields[state.focused].cursor = state.fields[state.focused].value.chars().count();
                            dirty = true;
                        } else if ctrl_down() && (vk == b'V' as u16) {
                            if let Some(clip) = read_clipboard_text() {
                                if state.focused == 4 {
                                    state.fields[4].value.clear();
                                    state.fields[4].cursor = 0;
                                }
                                state.fields[state.focused].insert_str(clip.trim());
                                dirty = true;
                            }
                        } else if ctrl_down() && (vk == b'A' as u16) {
                            state.fields[state.focused].value.clear();
                            state.fields[state.focused].cursor = 0;
                            dirty = true;
                        } else {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    WM_CHAR => {
                        let code = msg.wParam as u32;
                        if code >= 32 && !ctrl_down() {
                            if let Some(ch) = char::from_u32(code) {
                                let mut s = [0u8; 4];
                                if state.panel.tab == 0 {
                                    state.fields[state.focused].insert_str(ch.encode_utf8(&mut s));
                                } else {
                                    state.panel.insert(ch.encode_utf8(&mut s));
                                }
                                dirty = true;
                            }
                        }
                    }
                    WM_CLOSE => { done = true; }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if dragging.is_some() {
            ReleaseCapture();
        }
        if !owner.is_null() { EnableWindow(owner, 1); }
        KillTimer(hwnd, TIMER_UI);
        surface.destroy();
        DestroyWindow(hwnd);
        result
    }
}

/// Exporta BMPs de preview (composicao sobre fundo escuro) para inspecao visual dos componentes.
#[cfg(test)]
pub fn write_bmp_bgra(path: &std::path::Path, canvas: &Canvas, bg: (u8, u8, u8)) -> std::io::Result<()> {
    use std::io::Write;
    let w = canvas.w as u32;
    let h = canvas.h as u32;
    let row_bytes = w * 3;
    let pad = (4 - (row_bytes % 4)) % 4;
    let img_size = (row_bytes + pad) * h;
    let file_size = 54 + img_size;
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&img_size.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // BMP bottom-up BGR, composite premultiplied BGRA over bg
    for y in (0..canvas.h).rev() {
        for x in 0..canvas.w {
            let i = (y * canvas.w + x) * 4;
            let a = canvas.px[i + 3] as f32 / 255.0;
            let b = (canvas.px[i] as f32 + bg.2 as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8;
            let g = (canvas.px[i + 1] as f32 + bg.1 as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8;
            let r = (canvas.px[i + 2] as f32 + bg.0 as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8;
            out.push(b);
            out.push(g);
            out.push(r);
        }
        for _ in 0..pad { out.push(0); }
    }
    let mut f = std::fs::File::create(path)?;
    f.write_all(&out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Layout, VoiceBar, VoiceSwitchCard};

    #[test]
    fn dark_glass_ui_renders_clean_previews_and_hits() {
        let pet_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pets").join("geodo");
        let pet = PetPackage::load_dir(&pet_dir).expect("geodo pet deve existir");

        let lay = SettingsLayout::new(1.0);
        let assets = SettingsAssets::build(&pet, &lay);
        let mut state = SettingsState::from_input(&VoiceSettingsInput {
            user_title: "Alex".into(),
            agent_name: "Luna".into(),
            voice_name: "Aoede".into(),
            voice_model: "gemini-4-live".into(),
            voice_style: "natural".into(),
            voice_custom_style: String::new(),
            wake_phrase: String::new(),
            api_key_masked: Some("sample••••••demo".into()),
        });
        assert_eq!(lay.hit(lay.save_rect.0 + 10.0, lay.save_rect.1 + 10.0), Some(SettingsHit::Save));
        assert_eq!(lay.hit(lay.style_rects[1].0 + 10.0, lay.style_rects[1].1 + 10.0), Some(SettingsHit::Style(1)));
        assert_eq!(lay.hit(lay.voice_rects[7].0 + 10.0, lay.voice_rects[7].1 + 10.0), Some(SettingsHit::Voice(7)));
        let mut c_set = Canvas::new(lay.win_w as usize, lay.win_h as usize);
        state.draw(&mut c_set, &assets, &lay, 1.0, 0.0, true);
        assert!(c_set.alpha_at(lay.win_w / 2, lay.win_h / 2) > 220);

        let fixture=tempfile::tempdir().unwrap();
        state.panel.fixture(fixture.path());
        for tab in [1,2] {
            let x=lay.sp+195.+(tab as f32+0.5)*90.;
            let y=lay.sp+32.;
            assert_eq!(state.panel.hit(&lay,x,y),Some(SettingsHit::Option(voice_panel::Action::Tab(tab))));
            state.panel.act(voice_panel::Action::Tab(tab));
            let mut c=Canvas::new(lay.win_w as usize,lay.win_h as usize);
            state.draw(&mut c,&assets,&lay,1.,0.,true);
            assert_eq!(state.panel.hit(&lay,lay.save_rect.0+5.,lay.save_rect.1+5.),Some(SettingsHit::Save));
            assert!(!matches!(state.panel.hit(&lay,lay.field_rects[4].0+8.,lay.field_rects[4].1+8.),Some(SettingsHit::Field(_))));
            if let Ok(dir)=std::env::var("GOPETS_PREVIEW_DIR"){
                let path=std::path::Path::new(&dir);
                std::fs::create_dir_all(path).unwrap();
                write_bmp_bgra(&path.join(format!("preview_settings_{tab}.bmp")),&c,(16,16,20)).unwrap();
            }
        }
        let entries = vec![
            MenuEntry::Action { id: 90, label: "Ligar chamada de voz".into(), badge: Some("Gemini 4".into()), accent: MenuAccent::Primary, checked: false, enabled: true, mic_icon: true },
            MenuEntry::Action { id: 98, label: "Configurações de Voz...".into(), badge: Some("Aoede".into()), accent: MenuAccent::Neutral, checked: false, enabled: true, mic_icon: false },
            MenuEntry::Submenu {
                label: "Chat da chamada".into(),
                badge: Some("Boas-vindas".into()),
                items: vec![
                    MenuEntry::Action { id: 111, label: "Boas-vindas".into(), badge: Some("Demo".into()), accent: MenuAccent::Neutral, checked: true, enabled: true, mic_icon: false },
                    MenuEntry::Action { id: 112, label: "Configurar o microfone".into(), badge: Some("Demo".into()), accent: MenuAccent::Neutral, checked: false, enabled: true, mic_icon: false },
                    MenuEntry::Action { id: 113, label: "Carregar o mapa de exemplo".into(), badge: Some("Sandbox".into()), accent: MenuAccent::Neutral, checked: false, enabled: true, mic_icon: false },
                ],
            },
            MenuEntry::Separator,
            MenuEntry::Action { id: 2, label: "Ir para o OpenCode".into(), badge: None, accent: MenuAccent::Neutral, checked: false, enabled: true, mic_icon: false },
            MenuEntry::Action { id: 3, label: "Resumo de hoje".into(), badge: None, accent: MenuAccent::Neutral, checked: false, enabled: true, mic_icon: false },
            MenuEntry::Submenu { label: "Modo foco".into(), badge: None, items: vec![] },
            MenuEntry::Submenu { label: "Tamanho".into(), badge: Some("100%".into()), items: vec![] },
            MenuEntry::Separator,
            MenuEntry::Action { id: 99, label: "Sair do GoPets".into(), badge: None, accent: MenuAccent::Neutral, checked: false, enabled: true, mic_icon: false },
        ];
        let main_p = MenuPanel::build(entries, Some(&pet), 1.0, Some(("GoPets", "Luna")), 242.0, 290.0);
        let sub_items = match &main_p.entries[2] { MenuEntry::Submenu { items, .. } => items.clone(), _ => vec![] };
        let sub_p = MenuPanel::build(sub_items, None, 1.0, None, 210.0, 286.0);
        let mw = (28.0 + main_p.card_w + 8.0 + sub_p.card_w).ceil() as usize;
        let mh = (28.0 + main_p.card_h).ceil() as usize;
        let mut c_menu = Canvas::new(mw, mh);
        main_p.draw(&mut c_menu, 14.0, 14.0, 1.0, 1.0, Some(2), Some(2), Some(main_p.rows[2].y));
        sub_p.draw(&mut c_menu, 14.0 + main_p.card_w + 8.0, 14.0 + main_p.rows[2].y - sub_p.pad, 1.0, 1.0, Some(1), None, Some(sub_p.rows[1].y));

        let gl = Layout::new(1.0, 1.0);
        let mut c_pet = Canvas::new(gl.win_w as usize, gl.win_h as usize);
        c_pet.blit_cell(&pet, 0, 0, &gl);
        let mut bar = VoiceBar::build(&gl, "listening", false, "Boas-vindas", "Luna").unwrap();
        bar.level = 0.72;
        c_pet.draw_voice_bar(&gl, &mut bar, 900.0, 260.0, (0, 0), false);
        let mut sw = VoiceSwitchCard::build(&gl, "ses_2", "Carregar o mapa de exemplo", "Sandbox").unwrap();
        c_pet.draw_voice_switch(&gl, &mut sw, 260.0, (0, 0), false);

        let mut c_paused = Canvas::new(gl.win_w as usize, gl.win_h as usize);
        c_paused.blit_cell(&pet, 0, 0, &gl);
        let mut pbar = VoiceBar::build(&gl, "paused", false, "04:58", "Nico").unwrap();
        let (_, res_r, snz_r, end_r) = pbar.paused_dock_rects(&gl);
        assert_eq!(pbar.hit(&gl, (res_r.0 + 10.0) as i32, (res_r.1 + 10.0) as i32), Some(crate::render::VoiceButton::Resume));
        assert_eq!(pbar.hit(&gl, (snz_r.0 + 10.0) as i32, (snz_r.1 + 10.0) as i32), Some(crate::render::VoiceButton::Snooze));
        assert_eq!(pbar.hit(&gl, (end_r.0 + 10.0) as i32, (end_r.1 + 10.0) as i32), Some(crate::render::VoiceButton::End));
        c_paused.draw_voice_bar(&gl, &mut pbar, 500.0, 260.0, (0, 0), false);

        if let Ok(out_dir) = std::env::var("GOPETS_PREVIEW_DIR") {
            let dir = std::path::Path::new(&out_dir);
            let _ = std::fs::create_dir_all(dir);
            let _ = write_bmp_bgra(&dir.join("preview_settings.bmp"), &c_set, (16, 16, 20));
            let _ = write_bmp_bgra(&dir.join("preview_menu.bmp"), &c_menu, (16, 16, 20));
            let _ = write_bmp_bgra(&dir.join("preview_dock_switch.bmp"), &c_pet, (16, 16, 20));
            let _ = write_bmp_bgra(&dir.join("preview_paused_dock.bmp"), &c_paused, (16, 16, 20));
        }
    }
}
