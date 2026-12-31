//! The additional pages share the voice dialog's surface, header, footer and message loop.
use super::*;
use crate::voice_options::{self as store, Files, MEMORY, Model, POLICY, SILENCE, SPEED};
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Tab(usize),
    Background,
    Policy(usize),
    Primary,
    Fallback,
    Mic(usize),
    Speaker,
    Speed(usize),
    Silence(usize),
    Download,
    Mode(usize),
    File,
    Prev,
    Next,
    Row(usize),
    Remove(usize),
    New,
    Back,
    Apply,
}
type Rect = (f32, f32, f32, f32);
type StripKey = (String, i32, i32, bool, [u8; 3]);
const PAGE: usize = 6;
const INSET: Rgb = (14., 14., 19.);
enum Event {
    Catalog(Option<Vec<Model>>),
    Installed(bool),
}

pub(super) struct Panel {
    pub tab: usize,
    files: Files,
    loaded: bool,
    models: Vec<Model>,
    fetching: bool,
    downloading: bool,
    installed: bool,
    tx: mpsc::Sender<Event>,
    rx: Receiver<Event>,
    file: usize,
    page: usize,
    picker: Option<Action>,
    editing: Option<usize>,
    input: TextField,
    hits: Vec<(Rect, Action)>,
    cache: HashMap<StripKey, Option<ChipStrip>>,
    pub error: String,
}

impl Default for Panel {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tab: 0,
            files: Files::default(),
            loaded: false,
            models: vec![],
            fetching: false,
            downloading: false,
            installed: false,
            tx,
            rx,
            file: 0,
            page: 0,
            picker: None,
            editing: None,
            input: TextField::new(String::new(), "", 240, false),
            hits: vec![],
            cache: HashMap::new(),
            error: String::new(),
        }
    }
}
impl Panel {
    /// Read-only panel diagnostic. Exercise the real picker with the local Rune
    /// catalog, without opening the microphone or writing the user's preferences.
    pub(crate) fn check_catalog() -> Result<serde_json::Value, &'static str> {
        use Action::*;
        let mut panel = Self::default();
        panel.models = store::catalog().ok_or("Não consegui consultar o Rune.")?;
        if panel.models.is_empty() {
            return Err("Catálogo vazio.");
        }
        panel.loaded = true;
        panel.tab = 1;
        let mut checked = Vec::new();
        for scale in [1., 1.5] {
            let lay = SettingsLayout::new(scale);
            let mut canvas = Canvas::new(lay.win_w as usize, lay.win_h as usize);
            for (policy, picker) in [(0, Primary), (1, Fallback), (2, Primary)] {
                panel.act(Policy(policy));
                panel.draw(&mut canvas, &lay, None, 1., 0., true);
                let &((x, y, w, h), _) = panel
                    .hits
                    .iter()
                    .find(|(_, a)| *a == picker)
                    .ok_or("Seletor de modelos ausente.")?;
                let hit = panel.hit(
                    &lay,
                    lay.sp + (x + w / 2.) * scale,
                    lay.sp + (y + h / 2.) * scale,
                );
                if hit != Some(SettingsHit::Option(picker)) {
                    return Err("Área de clique incorreta.");
                }
                panel.act(picker);
                let count = panel.count();
                panel.draw(&mut canvas, &lay, None, 1., 0., true);
                panel.insert("flash");
                panel.draw(&mut canvas, &lay, None, 1., 0., false);
                for _ in 0..5 {
                    panel.key(VK_BACK);
                }
                if panel.count() != count {
                    return Err("Busca não foi limpa.");
                }
                for page in 0..count.div_ceil(PAGE).max(1) {
                    panel.page = page;
                    panel.draw(&mut canvas, &lay, None, 1., 0., true);
                    let rows = panel
                        .hits
                        .iter()
                        .filter(|(_, a)| matches!(a, Row(_)))
                        .count();
                    if rows != (count - page * PAGE).min(PAGE) {
                        return Err("Página incompleta.");
                    }
                }
                if count > 0 {
                    panel.act(Row(0));
                } else {
                    panel.act(Back);
                }
                if scale == 1. {
                    checked.push(count);
                }
            }
        }
        Ok(serde_json::json!({"ok":true,"free":checked[0],"go":checked[1],"all":checked[2]}))
    }

    #[cfg(test)]
    pub fn fixture(&mut self, dir: &std::path::Path) {
        self.files = Files::load(dir).unwrap();
        self.loaded = true;
        self.models.push(Model {
            key: "opencode/hy4-flash-free".into(),
            free: true,
        });
    }
    pub fn open(&mut self, tab: usize) {
        self.tab = tab;
        self.picker = None;
        self.page = 0;
        if tab == 0 || self.loaded {
            return;
        }
        match Files::load(&crate::settings::data_dir()) {
            Ok(files) => {
                self.files = files;
                self.loaded = true
            }
            Err(_) => {
                self.error = "Não foi possível abrir as preferências.".into();
                return;
            }
        }
        self.installed = store::installed();
        self.fetching = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Event::Catalog(store::catalog()));
        });
    }
    pub fn poll(&mut self) -> bool {
        let mut dirty = false;
        while let Ok(event) = self.rx.try_recv() {
            dirty = true;
            match event {
                Event::Catalog(models) => {
                    self.fetching = false;
                    self.models = models.unwrap_or_default();
                }
                Event::Installed(ok) => {
                    self.downloading = false;
                    self.installed = ok;
                    if !ok {
                        self.error = "Falha no download. Tente novamente.".into();
                    }
                }
            }
        }
        dirty
    }
    pub fn hit(&self, lay: &SettingsLayout, x: f32, y: f32) -> Option<SettingsHit> {
        let (a, b) = ((x - lay.sp) / lay.ui, (y - lay.sp) / lay.ui);
        if let Some((_, id)) = self
            .hits
            .iter()
            .rev()
            .find(|((x, y, w, h), _)| a >= *x && a < x + w && b >= *y && b < y + h)
        {
            return Some(SettingsHit::Option(*id));
        }
        lay.hit(x, y).filter(|h| {
            self.tab == 0
                || matches!(
                    h,
                    SettingsHit::Save
                        | SettingsHit::Cancel
                        | SettingsHit::DragHeader
                        | SettingsHit::Close
                )
        })
    }
    pub fn editing(&self) -> bool {
        self.editing.is_some()
    }
    pub fn nested(&self) -> bool {
        self.editing() || self.picker.is_some()
    }
    fn choices(&self, kind: Action) -> Vec<String> {
        if kind == Action::File {
            return self.files.docs.iter().map(|d| d.label.clone()).collect();
        }
        let query = self.input.value.to_lowercase();
        self.models
            .iter()
            .filter(|m| {
                if kind == Action::Fallback {
                    m.key.starts_with("opencode-go/")
                } else {
                    self.files.prefs.policy == "fixed" || m.free
                }
            })
            .filter(|m| m.key.to_lowercase().contains(&query))
            .map(|m| m.key.clone())
            .collect()
    }
    fn count(&self) -> usize {
        if let Some(k) = self.picker {
            self.choices(k).len()
        } else if self.tab == 2 && !self.editing() {
            self.files.docs.get(self.file).map_or(0, |d| d.lines.len())
        } else {
            0
        }
    }
    pub fn scroll(&mut self, next: bool) {
        if next {
            if (self.page + 1) * PAGE < self.count() {
                self.page += 1;
            }
        } else {
            self.page = self.page.saturating_sub(1);
        }
    }
    fn apply(&mut self) -> bool {
        if let Some(idx) = self.editing {
            let d = &mut self.files.docs[self.file];
            let value = self.input.value.trim().to_owned();
            if let Err(e) = d.check(&value, (idx < d.lines.len()).then_some(idx)) {
                self.error = e;
                return false;
            }
            if idx == d.lines.len() {
                d.lines.push(value);
            } else {
                d.lines[idx] = value;
            }
            self.page = idx / PAGE;
            self.editing = None;
        }
        self.error.clear();
        true
    }
    pub fn save(&mut self) -> bool {
        if !self.apply() {
            return false;
        }
        if self.loaded
            && let Err(err) = self.files.save()
        {
            if self.tab == 0 {
                self.tab = 1;
            }
            self.error = err;
            return false;
        }
        true
    }
    pub fn act(&mut self, a: Action) {
        use Action::*;
        self.error.clear();
        let p = &mut self.files.prefs;
        match a {
            Tab(t) => {
                if self.editing() && self.input.value.trim().is_empty() {
                    self.editing = None;
                }
                if self.apply() {
                    self.open(t);
                }
            }
            Background => p.background = !p.background,
            Speaker => p.speaker = !p.speaker,
            Policy(i) => {
                p.policy = POLICY[i].into();
                if i < 2
                    && !self.models.is_empty()
                    && !self.models.iter().any(|m| m.key == p.primary && m.free)
                {
                    p.primary = self
                        .models
                        .iter()
                        .find(|m| m.free)
                        .map(|m| m.key.clone())
                        .unwrap_or_default();
                }
            }
            Speed(i) => p.speed = SPEED[i],
            Silence(i) => p.silence_ms = SILENCE[i],
            Mic(i) => p.ptt = i == 1,
            Mode(i) => p.memory = MEMORY[i].into(),
            Primary | Fallback | File => {
                self.picker = Some(a);
                self.page = 0;
                self.input = TextField::new(String::new(), "Buscar modelo…", 80, false);
            }
            Prev | Next => self.scroll(a == Next),
            Row(idx) if self.picker.is_some() => {
                let kind = self.picker.unwrap();
                let Some(value) = self.choices(kind).get(idx).cloned() else {
                    return;
                };
                match kind {
                    Primary => self.files.prefs.primary = value,
                    Fallback => self.files.prefs.fallback = value,
                    _ => self.file = idx,
                }
                self.picker = None;
                self.page = 0;
            }
            Remove(idx) => {
                self.files.docs[self.file].lines.remove(idx);
                self.page = self.page.min(self.count().saturating_sub(1) / PAGE);
            }
            Row(_) | New => {
                let lines = &self.files.docs[self.file].lines;
                let idx = if let Row(i) = a { i } else { lines.len() };
                self.input = TextField::new(
                    lines.get(idx).cloned().unwrap_or_default(),
                    "Escreva uma regra…",
                    240,
                    false,
                );
                self.editing = Some(idx);
            }
            Apply => {
                self.apply();
            }
            Back => {
                self.editing = None;
                self.picker = None;
                self.page = 0;
            }
            Download if !self.downloading && !self.installed => {
                self.downloading = true;
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Event::Installed(store::download()));
                });
            }
            Download => {}
        }
    }
    pub fn accepts_text(&self) -> bool {
        self.editing() || matches!(self.picker, Some(Action::Primary | Action::Fallback))
    }
    pub fn insert(&mut self, s: &str) {
        if self.accepts_text() {
            self.input.insert_str(s);
            self.error.clear();
            if self.picker.is_some() {
                self.page = 0;
            }
        }
    }
    pub fn key(&mut self, vk: u16) {
        if vk == VK_RETURN {
            if self.editing() {
                self.act(Action::Apply);
            } else if self.count() > 0 {
                self.act(Action::Row(self.page * PAGE));
            }
            return;
        }
        if !self.accepts_text() {
            return;
        }
        if self.picker.is_some() {
            self.page = 0;
        }
        let field = &mut self.input;
        match vk {
            VK_BACK => field.backspace(),
            VK_DELETE => field.delete(),
            VK_HOME => field.cursor = 0,
            VK_END => field.cursor = field.value.chars().count(),
            VK_LEFT => field.cursor = field.cursor.saturating_sub(1),
            VK_RIGHT => field.cursor = (field.cursor + 1).min(field.value.chars().count()),
            _ if ctrl_down() && vk == b'V' as u16 => {
                if let Some(text) = read_clipboard_text() {
                    self.insert(text.trim());
                }
            }
            _ => {}
        }
    }
}

struct Painter<'a> {
    canvas: &'a mut Canvas,
    cache: &'a mut HashMap<StripKey, Option<ChipStrip>>,
    hits: &'a mut Vec<(Rect, Action)>,
    hover: Option<SettingsHit>,
    ui: f32,
    sp: f32,
    slide: f32,
    alpha: f32,
}
impl Painter<'_> {
    fn hover(&self, id: Action) -> bool {
        self.hover == Some(SettingsHit::Option(id))
    }
    fn rect(&mut self, (x, y, w, h): Rect, r: f32, fill: Rgb, opacity: f32, edge: Rgb, line: f32) {
        let u = self.ui;
        let (cx, cy) = (
            self.sp + (x + w / 2.) * u,
            self.sp + (y + h / 2.) * u + self.slide,
        );
        self.canvas.rrect(
            cx,
            cy,
            w * u / 2.,
            h * u / 2.,
            r * u,
            fill,
            opacity * self.alpha,
        );
        if line > 0. {
            self.canvas.rrect_ring(
                cx,
                cy,
                w * u / 2.,
                h * u / 2.,
                r * u,
                u,
                edge,
                line * self.alpha,
            );
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        size: f32,
        color: Rgb,
        bold: bool,
        align: f32,
    ) {
        let px = (size * self.ui).round() as i32;
        let width = (w * self.ui).round() as i32;
        let key = (
            text.to_owned(),
            px,
            width,
            bold,
            [color.0 as u8, color.1 as u8, color.2 as u8],
        );
        let strip = self.cache.entry(key).or_insert_with(|| {
            with_font(if bold { 600 } else { 400 }, false, || {
                // Fit long model IDs and rules once, keeping the full value for editing.
                let raw = strip_text(text, px, color)?;
                if raw.w <= width {
                    return Some(raw);
                }
                let chars: Vec<_> = text.chars().collect();
                let (mut lo, mut hi) = (0, chars.len());
                while lo < hi {
                    let mid = (lo + hi).div_ceil(2);
                    let sample = chars[..mid].iter().collect::<String>() + "…";
                    if strip_text(&sample, px, color).is_some_and(|s| s.w <= width) {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                strip_text(&(chars[..lo].iter().collect::<String>() + "…"), px, color)
            })
        });
        if let Some(st) = strip {
            let l = (self.sp + x * self.ui).round() as i32;
            let top = (self.sp + y * self.ui + self.slide - st.h as f32 / 2.).round() as i32;
            let left = l + ((width - st.w).max(0) as f32 * align) as i32;
            self.canvas
                .blit_clipped(st, left, top, self.alpha, (l, top, l + width, top + st.h));
        }
    }
    fn label(&mut self, s: &str, y: f32) {
        self.text(s, 24., y, 180., 12., GLASS_INK, true, 0.);
    }
    fn hint(&mut self, s: &str, y: f32) {
        self.text(s, 24., y, 480., 11., GLASS_MUTED, false, 0.);
    }
    fn sep(&mut self, y: f32) {
        self.rect((24., y, 480., 1.), 0., GLASS_EDGE, 0.08, GLASS_EDGE, 0.);
    }
    fn segments(&mut self, rect: Rect, labels: &[&str], sel: usize, action: fn(usize) -> Action) {
        let (x, y, w, h) = rect;
        self.rect(rect, 7., INSET, 0.95, GLASS_EDGE, 0.10);
        let sw = (w - 6.) / labels.len() as f32;
        for (i, s) in labels.iter().enumerate() {
            let a = action(i);
            let r = (x + 3. + i as f32 * sw, y + 3., sw, h - 6.);
            self.hits.push((r, a));
            if i == sel {
                self.rect(r, 5., GLASS_CRYSTAL, 0.28, GLASS_CRYSTAL, 0.65);
            } else if self.hover(a) {
                self.rect(r, 5., GLASS_EDGE, 0.08, GLASS_EDGE, 0.);
            }
            self.text(
                s,
                r.0,
                y + h / 2.,
                sw,
                11.5,
                if i == sel {
                    GLASS_CRYSTAL_INK
                } else {
                    GLASS_MUTED
                },
                i == sel,
                0.5,
            );
        }
    }
    fn button(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let hovered = active && self.hover(a);
        if active {
            self.hits.push((r, a));
        }
        self.rect(
            r,
            6.5,
            GLASS_EDGE,
            if hovered { 0.13 } else { 0.045 },
            GLASS_EDGE,
            0.10,
        );
        self.text(
            s,
            r.0,
            r.1 + r.3 / 2.,
            r.2,
            11.5,
            if active {
                GLASS_CRYSTAL_INK
            } else {
                GLASS_MUTED
            },
            true,
            0.5,
        );
    }
    fn switch(&mut self, y: f32, id: Action, on: bool) {
        self.hits.push(((450., y - 15., 54., 30.), id));
        let hov = self.hover(id);
        self.rect(
            (468., y - 10., 36., 20.),
            10.,
            if on { GLASS_CRYSTAL } else { GLASS_EDGE },
            if on { 0.83 } else { 0.1 },
            GLASS_EDGE,
            if hov { 0.4 } else { 0.15 },
        );
        self.rect(
            (if on { 487. } else { 471. }, y - 7., 14., 14.),
            7.,
            GLASS_INK,
            if on || hov { 1. } else { 0.65 },
            GLASS_EDGE,
            0.,
        );
    }
    fn select(&mut self, r: Rect, s: &str, a: Action, enabled: bool) {
        if enabled {
            self.hits.push((r, a));
        }
        self.rect(
            r,
            6.5,
            INSET,
            0.95,
            GLASS_EDGE,
            if enabled && self.hover(a) { 0.32 } else { 0.11 },
        );
        self.text(
            s,
            r.0 + 11.,
            r.1 + 15.,
            r.2 - 40.,
            11.5,
            if enabled { GLASS_INK } else { GLASS_MUTED },
            false,
            0.,
        );
        self.text(
            "▾",
            r.0 + r.2 - 23.,
            r.1 + 15.,
            18.,
            13.,
            GLASS_MUTED,
            false,
            0.5,
        );
    }
    fn pagination(&mut self, page: usize, count: usize, y: f32) {
        let total = count.div_ceil(PAGE).max(1);
        self.text(
            &format!("{} / {}", page + 1, total),
            359.,
            y,
            62.,
            11.,
            GLASS_MUTED,
            false,
            1.,
        );
        self.button((432., y - 13., 32., 26.), "‹", Action::Prev, page > 0);
        self.button(
            (472., y - 13., 32., 26.),
            "›",
            Action::Next,
            page + 1 < total,
        );
    }
}

impl Panel {
    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        lay: &SettingsLayout,
        hover: Option<SettingsHit>,
        alpha: f32,
        slide: f32,
        blink: bool,
    ) {
        use Action::*;
        self.hits.clear();
        if self.cache.len() > 240 {
            self.cache.clear();
        }
        let available = self.picker.map(|k| self.choices(k));
        let mut c = Painter {
            canvas,
            cache: &mut self.cache,
            hits: &mut self.hits,
            hover,
            ui: lay.ui,
            sp: lay.sp,
            alpha,
            slide,
        };
        c.segments(
            (194., 16., 270., 30.),
            &["Voz", "Conversa", "Memória"],
            self.tab,
            Tab,
        );
        if self.tab == 0 {
            return;
        }
        let foot = (lay.footer_y - lay.sp) / lay.ui + 27.;
        c.text(
            if !self.error.is_empty() {
                &self.error
            } else {
                "Alterações valem na próxima chamada"
            },
            24.,
            foot,
            268.,
            10.5,
            if self.error.is_empty() {
                GLASS_MUTED
            } else {
                GLASS_AMBER
            },
            false,
            0.,
        );
        if !self.loaded {
            c.hint("Reabra o painel para tentar novamente.", 95.);
            return;
        }
        let p = &self.files.prefs;
        if self.editing.is_some() || self.picker.is_some() {
            let title = match self.picker {
                Some(File) => "Arquivo de memória",
                Some(Fallback) => "Alternativa Go",
                Some(_) => "Modelo auxiliar",
                _ => "Editar regra",
            };
            c.label(title, 94.);
            c.button((418., 80., 86., 28.), "Voltar", Back, true);
            if self.picker != Some(File) {
                let edit = self.editing.is_some();
                c.rect(
                    (24., 124., 480., if edit { 155. } else { 34. }),
                    6.5,
                    INSET,
                    0.95,
                    GLASS_CRYSTAL,
                    0.8,
                );
                let field = &self.input;
                if field.value.is_empty() {
                    c.text(
                        &field.placeholder,
                        35.,
                        141.,
                        451.,
                        12.,
                        GLASS_MUTED,
                        false,
                        0.,
                    );
                }
                let chars: Vec<_> = field.value.chars().collect();
                let px = (12. * lay.ui).round() as i32;
                let mut start = 0;
                let mut y = 141.;
                loop {
                    let mut end = chars.len().min(start + 100);
                    let width = (451. * lay.ui) as i32;
                    let mut low = start;
                    while low < end {
                        let mid = (low + end).div_ceil(2);
                        let s = chars[start..mid].iter().collect::<String>();
                        if strip_text(&s, px, GLASS_INK).is_none_or(|t| t.w <= width) {
                            low = mid
                        } else {
                            end = mid - 1
                        }
                    }
                    end = low;
                    if start < end {
                        let line = chars[start..end].iter().collect::<String>();
                        c.text(&line, 35., y, 455., 12., GLASS_INK, false, 0.);
                    }
                    if blink
                        && (start..=end).contains(&field.cursor)
                        && (field.cursor < end || end == chars.len())
                    {
                        let before = chars[start..field.cursor].iter().collect::<String>();
                        let dx = if before.is_empty() {
                            0.
                        } else {
                            strip_text(&before, px, GLASS_INK).map_or(0., |t| t.w as f32 / lay.ui)
                        };
                        c.rect(
                            (35. + dx, y - 8., 1.5, 16.),
                            0.75,
                            GLASS_CRYSTAL,
                            0.95,
                            GLASS_EDGE,
                            0.,
                        );
                    }
                    if end == chars.len() || end == start {
                        break;
                    }
                    start = end;
                    y += 18.;
                }
                if edit {
                    c.hint(
                        &format!(
                            "{}   ·   {} / 240 caracteres",
                            self.files.docs[self.file].label,
                            chars.len()
                        ),
                        304.,
                    );
                    c.hint("Use uma frase curta, sem senhas ou chaves de acesso.", 330.);
                    c.button((368., 366., 136., 30.), "Aplicar regra", Apply, true);
                    return;
                }
            }
            if let Some(values) = available {
                let y = if self.picker == Some(File) {
                    128.
                } else {
                    174.
                };
                for (idx, s) in values.iter().enumerate().skip(self.page * PAGE).take(PAGE) {
                    let r = (24., y + (idx % PAGE) as f32 * 43., 480., 37.);
                    c.hits.push((r, Row(idx)));
                    let selected = match self.picker {
                        Some(File) => idx == self.file,
                        Some(Fallback) => s == &p.fallback,
                        _ => s == &p.primary,
                    };
                    c.rect(
                        r,
                        6.,
                        if selected { GLASS_CRYSTAL } else { GLASS_EDGE },
                        if selected {
                            0.19
                        } else if c.hover(Row(idx)) {
                            0.1
                        } else {
                            0.035
                        },
                        GLASS_EDGE,
                        0.08,
                    );
                    c.text(
                        s,
                        36.,
                        r.1 + 18.,
                        458.,
                        12.,
                        if selected {
                            GLASS_CRYSTAL_INK
                        } else {
                            GLASS_INK
                        },
                        selected,
                        0.,
                    );
                }
                if values.is_empty() {
                    c.hint("Nenhuma opção encontrada.", 192.);
                }
                c.pagination(self.page, values.len(), 474.);
            }
            return;
        }
        if self.tab == 1 {
            c.label("Microfone", 97.);
            c.segments(
                (196., 82., 308., 30.),
                &["Contínuo", "Segurar F8"],
                p.ptt as usize,
                Mic,
            );
            c.label("Velocidade da voz", 138.);
            c.segments(
                (196., 123., 308., 30.),
                &["0,9×", "1,0×", "1,1×", "1,2×"],
                SPEED.iter().position(|x| *x == p.speed).unwrap_or(1),
                Speed,
            );
            c.label("Pausa entre frases", 179.);
            c.segments(
                (196., 164., 308., 30.),
                &["550 ms", "720 ms", "900 ms", "1.100 ms"],
                SILENCE.iter().position(|x| *x == p.silence_ms).unwrap_or(1),
                Silence,
            );
            c.label("Reduzir eco", 219.);
            c.switch(219., Speaker, p.speaker);
            c.sep(244.);
            c.label("Consultas pessoais", 268.);
            c.switch(268., Background, p.background);
            c.hint(
                "Perguntas sobre o projeto usam o modelo do chat e podem consumir sua cota.",
                291.,
            );
            if p.background {
                c.segments(
                    (24., 309., 480., 30.),
                    &[
                        "Só gratuitos",
                        "Grátis + Go",
                        "Modelo fixo",
                        "Igual ao agente",
                    ],
                    POLICY.iter().position(|x| *x == p.policy).unwrap_or(0),
                    Policy,
                );
                let same = p.policy == "same";
                let go = p.policy == "prefer";
                c.label("Modelo auxiliar", 366.);
                let primary = if same {
                    "Modelo do chat atual"
                } else if p.primary.is_empty() {
                    "Selecionar modelo"
                } else {
                    &p.primary
                };
                c.select(
                    (161., 351., 343., 30.),
                    primary,
                    Primary,
                    !same && !self.models.is_empty(),
                );
                if go {
                    c.label("Alternativa Go", 406.);
                    c.select(
                        (161., 391., 343., 30.),
                        if p.fallback.is_empty() {
                            "Escolher modelo Go"
                        } else {
                            &p.fallback
                        },
                        Fallback,
                        !self.models.is_empty(),
                    );
                }
                let hint = if self.fetching {
                    "Carregando modelos do OpenCode…"
                } else if self.models.is_empty() {
                    "Rune indisponível. A escolha anterior será mantida."
                } else {
                    match p.policy.as_str() {
                        "free" => "Apenas modelos gratuitos do OpenCode.",
                        "prefer" => {
                            "Se os gratuitos falharem, a alternativa consome sua franquia Go."
                        }
                        _ => "O modelo escolhido pode gerar cobranças.",
                    }
                };
                c.hint(hint, if go { 438. } else { 404. });
            } else {
                c.hint("Pesquisas pessoais pelo OpenCode estão desativadas.", 324.);
            }
            c.sep(454.);
            c.label("Só pelo nome", 477.);
            c.text(
                "Sem o modelo local, use F8 nesse modo.",
                24.,
                499.,
                284.,
                10.7,
                GLASS_MUTED,
                false,
                0.,
            );
            c.button(
                (314., 473., 190., 30.),
                if self.installed {
                    "Reconhecimento instalado"
                } else if self.downloading {
                    "Baixando…"
                } else {
                    "Baixar modelo · 31 MB"
                },
                Download,
                !self.downloading && !self.installed,
            );
        } else {
            c.label("Memória da chamada", 90.);
            c.segments(
                (24., 111., 480., 30.),
                &["Inteligente", "Manual", "Desativada"],
                MEMORY.iter().position(|x| *x == p.memory).unwrap_or(0),
                Mode,
            );
            c.hint(match p.memory.as_str(){"off"=>"As chamadas não vão ler ou atualizar sua memória. Os arquivos são preservados.","manual"=>"O pet só guarda uma regra quando você pede explicitamente.",_=>"O pet pede confirmação antes de transformar uma preferência em regra."},161.);
            c.sep(185.);
            let doc = &self.files.docs[self.file];
            c.label("Regras salvas", 213.);
            c.text(
                &format!("{} de {}", doc.lines.len(), doc.limit),
                24.,
                231.,
                130.,
                10.5,
                GLASS_MUTED,
                false,
                0.,
            );
            c.select((169., 206., 335., 30.), &doc.label, File, true);
            if doc.lines.is_empty() {
                c.rect((24., 257., 480., 175.), 7., INSET, 0.6, GLASS_EDGE, 0.09);
                c.text(
                    "Nenhuma regra salva",
                    24.,
                    331.,
                    480.,
                    13.,
                    GLASS_INK,
                    true,
                    0.5,
                );
                c.text(
                    "Adicione uma regra aqui ou peça ao pet durante a chamada.",
                    24.,
                    356.,
                    480.,
                    11.,
                    GLASS_MUTED,
                    false,
                    0.5,
                );
            }
            for (idx, s) in doc
                .lines
                .iter()
                .enumerate()
                .skip(self.page * PAGE)
                .take(PAGE)
            {
                let r = (24., 251. + (idx % PAGE) as f32 * 35., 440., 30.);
                c.hits.push((r, Row(idx)));
                c.rect(
                    r,
                    6.,
                    INSET,
                    if c.hover(Row(idx)) { 0.4 } else { 0.95 },
                    if c.hover(Row(idx)) {
                        GLASS_CRYSTAL
                    } else {
                        GLASS_EDGE
                    },
                    0.17,
                );
                c.text(s, 35., r.1 + 15., 416., 11.5, GLASS_INK, false, 0.);
                c.button((474., r.1, 30., 30.), "×", Remove(idx), true);
            }
            c.button(
                (24., 474., 142., 30.),
                "+ Adicionar regra",
                New,
                doc.lines.len() < doc.limit,
            );
            if !doc.lines.is_empty() {
                c.pagination(self.page, doc.lines.len(), 489.);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, *};

    #[test]
    fn tabs_share_drafts_and_cancel_leaves_no_files() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = Panel::default();
        p.fixture(tmp.path());
        p.act(Tab(1));
        assert!(!p.files.prefs.ptt);
        p.act(Mic(1));
        p.act(Speed(3));
        p.act(Speaker);
        p.act(Tab(2));
        p.act(New);
        p.insert("Prefiro conversar em português.");
        p.act(Apply);
        p.act(Tab(0));
        assert!(p.files.prefs.ptt);
        assert_eq!(p.files.docs[0].lines.len(), 1);
        drop(p);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
    #[test]
    fn editor_preserves_other_scopes_and_detects_simultaneous_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = Panel::default();
        p.fixture(tmp.path());
        p.act(Tab(2));
        p.act(Mode(1));
        p.act(File);
        p.act(Row(1));
        p.act(New);
        p.insert("Prefiro respostas curtas");
        p.act(Apply);
        p.act(New);
        p.insert("prefiro respostas curtas.");
        assert!(!p.save());
        p.act(Back);
        p.act(New);
        p.insert("minha senha é 123");
        assert!(!p.save());
        p.act(Back);
        assert!(p.save());
        let saved = Files::load(tmp.path()).unwrap();
        assert_eq!(saved.prefs.memory, "manual");
        assert!(saved.docs[0].lines.is_empty());
        assert_eq!(saved.docs[1].lines, ["Prefiro respostas curtas"]);
        p.act(Row(0));
        p.insert(" em português");
        p.act(Apply);
        assert!(p.save());
        p.act(Remove(0));
        let path = tmp.path().join("memory/PERSONALITY.md");
        std::fs::write(&path, "- Nova regra de voz").unwrap();
        assert!(!p.save());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "- Nova regra de voz"
        );
    }
    #[test]
    fn draw_empty_model_search_and_rule_editor() {
        let tmp = tempfile::tempdir().unwrap();
        let mut panel = Panel::default();
        panel.fixture(tmp.path());
        panel.models.push(Model {
            key: "opencode-go/flash".into(),
            free: false,
        });
        for scale in [0.85, 1.0, 1.5, 2.0] {
            let layout = SettingsLayout::new(scale);
            let mut canvas = Canvas::new(layout.win_w as usize, layout.win_h as usize);
            panel.act(Tab(1));
            panel.act(Policy(1));
            for action in [Primary, Fallback, New] {
                if action == New {
                    panel.act(Tab(2));
                }
                panel.draw(&mut canvas, &layout, None, 1., 0., true);
                let &((x, y, w, h), _) = panel.hits.iter().find(|(_, a)| *a == action).unwrap();
                assert_eq!(
                    panel.hit(
                        &layout,
                        layout.sp + (x + w / 2.) * scale,
                        layout.sp + (y + h / 2.) * scale
                    ),
                    Some(SettingsHit::Option(action))
                );
                panel.act(action);
                for text in ["", "a", ""] {
                    if text.is_empty() {
                        panel.key(VK_BACK);
                    } else {
                        panel.insert(text);
                    }
                    panel.draw(&mut canvas, &layout, None, 1., 0., true);
                    if action != New && text.is_empty() {
                        assert!(panel.hits.iter().any(|(_, a)| *a == Row(0)));
                    }
                }
                panel.act(Back);
            }
        }
    }
    #[test]
    fn catalog_filters_and_validates_go_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let mut p = Panel::default();
        p.fixture(tmp.path());
        p.models.push(Model {
            key: "opencode-go/flash".into(),
            free: false,
        });
        p.act(Tab(1));
        assert_eq!(p.choices(Primary).len(), 1);
        p.act(Policy(2));
        p.act(Primary);
        p.insert("GO/");
        p.act(Row(0));
        assert_eq!(p.files.prefs.primary, "opencode-go/flash");
        p.act(Policy(1));
        assert!(!p.save());
        p.act(Fallback);
        p.act(Row(0));
        p.act(Speed(2));
        p.act(Silence(2));
        assert!(p.save());
        let saved = Files::load(tmp.path()).unwrap().prefs;
        assert_eq!(saved.primary, "opencode/hy4-flash-free");
        assert_eq!(saved.fallback, "opencode-go/flash");
        assert_eq!(saved.silence_ms, 900);
        assert_eq!(saved.speed, 1.1);
        assert!(!saved.ptt);
    }
}
