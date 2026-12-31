use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

pub const CELL_W: u32 = 192;
pub const CELL_H: u32 = 208;
pub const COLS: u32 = 8;

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimDef {
    pub row: u32,
    pub frames: u32,
    pub duration_ms: u64,
    #[serde(default)]
    pub iterations: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReactionDef {
    pub animation: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default = "default_true")]
    pub base: bool,
}

fn default_true() -> bool { true }

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDefs {
    #[serde(default)]
    pub greeting: Option<String>,
}

/// Definicoes de comportamento visual do motor (embutidas em assets/defaults.json,
/// sobrescreviveis pelo pet.json de cada pet).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineDefs {
    pub animations: HashMap<String, AnimDef>,
    pub reactions: HashMap<String, ReactionDef>,
    #[serde(default)]
    pub voice: VoiceDefs,
}

pub fn builtin_defs() -> EngineDefs {
    serde_json::from_str(include_str!("../assets/defaults.json")).expect("assets/defaults.json invalido")
}

impl EngineDefs {
    pub fn greeting(&self, name: &str) -> String {
        let tpl = self.voice.greeting.as_deref().unwrap_or("Oi! Eu sou {name}.");
        tpl.replace("{name}", name)
    }
    pub fn has_reaction(&self, name: &str) -> bool { self.reactions.contains_key(name) }
    pub fn reaction_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.reactions.keys().cloned().collect();
        v.sort();
        v
    }
    fn merge(&mut self, animations: HashMap<String, AnimDef>, reactions: HashMap<String, ReactionDef>, voice: VoiceDefs) {
        self.animations.extend(animations);
        self.reactions.extend(reactions);
        if voice.greeting.is_some() { self.voice.greeting = voice.greeting; }
    }
    fn idle_def(&self) -> AnimDef {
        self.animations.get("idle").cloned().unwrap_or(AnimDef { row: 0, frames: 6, duration_ms: 2800, iterations: 0 })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PetMeta {
    id: String,
    display_name: String,
    spritesheet_path: String,
    sprite_version_number: Option<u8>,
    gaze_anchor: Option<GazeAnchor>,
    /// v3: primeira das 8 linhas de olhar (8 direcoes x 8 quadros de respiracao)
    gaze_row: Option<u32>,
    #[serde(default)]
    animations: HashMap<String, AnimDef>,
    #[serde(default)]
    reactions: HashMap<String, ReactionDef>,
    #[serde(default)]
    voice: VoiceDefs,
}

#[derive(Debug, Deserialize, Clone, Copy)]
struct GazeAnchor { x: f32, y: f32 }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VariantScope {
    #[default]
    Any,
    Work,
    Life,
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub group: String,
    pub def: AnimDef,
    pub say: String,
    pub scope: VariantScope,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExtraMeta {
    reaction: String,
    frames: u32,
    duration_ms: u64,
    #[serde(default)]
    iterations: u32,
    say: String,
    #[serde(default)]
    scope: VariantScope,
}

/// extras.webp + extras.json (opcionais): uma linha por variacao, empilhadas abaixo do atlas base.
fn load_extras(dir: &Path, base: RgbaImage, defs: &EngineDefs) -> Result<(RgbaImage, Vec<Variant>), String> {
    if !dir.join("extras.json").exists() { return Ok((base, Vec::new())); }
    let txt = fs::read_to_string(dir.join("extras.json")).map_err(|e| format!("extras.json: {e}"))?;
    let metas: Vec<ExtraMeta> = serde_json::from_str(&txt).map_err(|e| format!("extras.json invalido: {e}"))?;
    let extra = image::open(dir.join("extras.webp")).map_err(|e| format!("extras.webp: {e}"))?.to_rgba8();
    if metas.len() > 64 || extra.dimensions() != (COLS * CELL_W, metas.len() as u32 * CELL_H) {
        return Err("extras.webp nao bate com extras.json".into());
    }
    let first_row = base.height() / CELL_H;
    let extra_raw = extra.as_raw();
    let stride = (COLS * CELL_W * CELL_H * 4) as usize;
    let row_ok: Vec<bool> = (0..metas.len())
        .map(|i| extra_raw.get(i * stride..(i + 1) * stride).map_or(false, |band| band.chunks_exact(4).any(|p| p[3] > 8)))
        .collect();
    let mut pixels = base.into_raw();
    pixels.extend_from_slice(extra_raw);
    let atlas = RgbaImage::from_raw(COLS * CELL_W, (first_row + metas.len() as u32) * CELL_H, pixels).ok_or("atlas invalido")?;
    let mut variants = Vec::new();
    for (i, m) in metas.into_iter().enumerate() {
        if !row_ok.get(i).copied().unwrap_or(false) {
            crate::settings::log(&format!("extras: linha {i} vazia ({:?}) - variante ignorada", m.say));
            continue;
        }
        let rd = defs.reactions.get(&m.reaction).ok_or_else(|| format!("reaction desconhecida: {}", m.reaction))?;
        let group = rd.group.clone().unwrap_or_else(|| m.reaction.clone());
        if m.frames == 0 || m.frames > COLS || m.duration_ms == 0 { return Err("variacao invalida".into()); }
        let def = AnimDef { row: first_row + i as u32, frames: m.frames, duration_ms: m.duration_ms, iterations: m.iterations };
        variants.push(Variant { group, def, say: m.say, scope: m.scope });
    }
    Ok((atlas, variants))
}

/// Quadro guardado ja recortado (sem as bordas transparentes), para gastar menos memoria.
struct Cell { x: u32, y: u32, img: RgbaImage }

fn cut_cells(atlas: &RgbaImage) -> Vec<Cell> {
    let rows = atlas.height() / CELL_H;
    (0..rows * COLS).map(|i| {
        let (ox, oy) = (i % COLS * CELL_W, i / COLS * CELL_H);
        let (mut x0, mut y0, mut x1, mut y1) = (CELL_W, CELL_H, 0, 0);
        for y in 0..CELL_H {
            for x in 0..CELL_W {
                if atlas.get_pixel(ox + x, oy + y)[3] > 0 {
                    x0 = x0.min(x); x1 = x1.max(x + 1); y0 = y0.min(y); y1 = y1.max(y + 1);
                }
            }
        }
        if x1 == 0 { return Cell { x: 0, y: 0, img: RgbaImage::new(0, 0) }; }
        Cell { x: x0, y: y0, img: image::imageops::crop_imm(atlas, ox + x0, oy + y0, x1 - x0, y1 - y0).to_image() }
    }).collect()
}

pub struct PetPackage {
    pub id: String,
    pub display_name: String,
    cells: Vec<Cell>,
    pub version: u8,
    gaze_row: u32,
    pub gaze_anchor: (f32, f32),
    pub defs: EngineDefs,
    pub variants: Vec<Variant>,
}

impl PetPackage {
    /// Quadro completo (CELL_W x CELL_H) ou None se nao existe.
    pub fn cell(&self, row: u32, col: u32) -> Option<RgbaImage> {
        if col >= COLS { return None; }
        let c = self.cells.get((row * COLS + col) as usize)?;
        let mut full = RgbaImage::new(CELL_W, CELL_H);
        image::imageops::replace(&mut full, &c.img, c.x as i64, c.y as i64);
        Some(full)
    }

    pub fn has_gaze(&self) -> bool { self.version >= 2 }

    /// Celula olhando para o setor (0..16). Na v3 ele continua respirando enquanto olha.
    pub fn gaze(&self, sector: u8, phase: f32) -> (u32, u32) {
        if self.version < 3 { return gaze_cell(sector); }
        let dir = (sector as u32 + 1) / 2 % 8;
        (self.gaze_row + dir, ((phase * 8.0) as u32).min(7))
    }

    pub fn load_dir(dir: &Path) -> Result<Self, String> {
        let meta_txt = fs::read_to_string(dir.join("pet.json")).map_err(|e| format!("pet.json: {e}"))?;
        let meta: PetMeta = serde_json::from_str(&meta_txt).map_err(|e| format!("pet.json invalido: {e}"))?;
        if meta.id.trim().is_empty() || meta.id.len() > 64 || !meta.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err(format!("id de pet invalido: {:?}", meta.id));
        }
        if meta.spritesheet_path != "spritesheet.webp" {
            return Err(format!("spritesheet nao suportada no GoPets ainda: {} (use spritesheet.webp)", meta.spritesheet_path));
        }
        let sheet_path = dir.join(&meta.spritesheet_path);
        let img = image::open(&sheet_path).map_err(|e| format!("falha ao abrir spritesheet: {e}"))?.to_rgba8();
        let version = meta.sprite_version_number.unwrap_or(1);
        let (w, h) = img.dimensions();
        let size_ok = match version {
            1 => (w, h) == (1536, 1872),
            2 => (w, h) == (1536, 2288),
            3 => w == COLS * CELL_W && h > 0 && h % CELL_H == 0,
            other => return Err(format!("spriteVersionNumber invalido: {other}")),
        };
        if !size_ok { return Err(format!("atlas {w}x{h} nao serve para a versao {version}")); }
        let gaze_row = meta.gaze_row.unwrap_or(0);
        if version == 3 {
            let rows = h / CELL_H;
            let gaze_ok = meta.gaze_row.is_some_and(|r| r.checked_add(8).is_some_and(|end| end <= rows));
            if !gaze_ok { return Err("gazeRow ausente ou fora do atlas".into()); }
            for (name, a) in &meta.animations {
                if a.frames == 0 || a.duration_ms == 0 || a.row.checked_add(a.frames.div_ceil(COLS)).is_none_or(|end| end > rows) {
                    return Err(format!("animacao {name} fora do atlas"));
                }
            }
        }
        let (gx, gy) = match meta.gaze_anchor {
            Some(a) if a.x.is_finite() && a.y.is_finite() && (0.0..=1.0).contains(&a.x) && (0.0..=1.0).contains(&a.y) => (a.x, a.y),
            Some(_) => return Err("gazeAnchor fora de 0..1".into()),
            None => (0.5, 0.85),
        };
        let mut defs = builtin_defs();
        defs.merge(meta.animations, meta.reactions, meta.voice);
        let (img, variants) = load_extras(dir, img, &defs)?;
        Ok(Self { id: meta.id, display_name: meta.display_name, cells: cut_cells(&img), version, gaze_row, gaze_anchor: (gx, gy), defs, variants })
    }
}

pub struct Animator {
    loop_animation: String,
    loop_def: AnimDef,
    loop_started: Instant,
    transient: Option<(AnimDef, Instant)>,
    last_pick: Option<u32>,
}

impl Animator {
    pub fn new(defs: &EngineDefs, now: Instant) -> Self {
        Self { loop_animation: "idle".to_string(), loop_def: defs.idle_def(), loop_started: now, transient: None, last_pick: None }
    }

    pub fn react(&mut self, reaction: &str, defs: &EngineDefs, now: Instant) {
        let Some(rd) = defs.reactions.get(reaction) else { return; };
        let Some(anim) = defs.animations.get(&rd.animation).cloned() else { return; };
        let idle = defs.idle_def();
        if rd.animation == "idle" {
            self.loop_animation = "idle".to_string();
            self.loop_def = idle;
            self.loop_started = now;
            self.transient = None;
        } else if anim.iterations > 0 {
            self.transient = Some((anim, now));
            self.loop_animation = "idle".to_string();
            self.loop_def = idle;
            self.loop_started = now;
        } else {
            self.loop_animation = rd.animation.clone();
            self.loop_def = anim;
            self.loop_started = now;
            self.transient = None;
        }
    }

    /// Sorteia entre a animacao base e as variacoes do grupo da reacao, sem repetir a ultima.
    /// life_mode = true (ocio/mini-vida): apenas variantes Life/Any; false (agente): Work/Any.
    pub fn react_variant(&mut self, reaction: &str, variants: &[Variant], roll: u64, defs: &EngineDefs, now: Instant, life_mode: bool) -> Option<String> {
        self.react(reaction, defs, now);
        let rd = defs.reactions.get(reaction)?;
        let group = rd.group.as_deref().unwrap_or(reaction);
        let mut options: Vec<Option<&Variant>> = variants.iter()
            .filter(|v| v.group == group)
            .filter(|v| match v.scope {
                VariantScope::Any => true,
                VariantScope::Life => life_mode,
                VariantScope::Work => !life_mode,
            })
            .map(Some)
            .collect();
        if rd.base { options.push(None); }
        let base_row = defs.animations.get(&rd.animation).map(|d| d.row).unwrap_or(0);
        let row_of = |o: &Option<&Variant>| o.map_or(base_row, |v| v.def.row);
        if options.len() > 1 { options.retain(|o| Some(row_of(o)) != self.last_pick); }
        if options.is_empty() { return None; }
        let pick = options[(roll % options.len() as u64) as usize];
        self.last_pick = Some(row_of(&pick));
        let v = pick?;
        if v.def.iterations > 0 {
            self.transient = Some((v.def, now));
            self.loop_animation = "idle".to_string();
            self.loop_def = defs.idle_def();
        } else {
            self.transient = None;
            self.loop_animation = rd.animation.clone();
            self.loop_def = v.def;
        }
        Some(v.say.clone())
    }

    /// Troca direta do loop (usado ao arrastar: "running-left"/"running-right").
    pub fn set_loop(&mut self, animation: &str, defs: &EngineDefs, now: Instant) {
        let def = defs.animations.get(animation).cloned().unwrap_or_else(|| defs.idle_def());
        let changed = self.loop_animation != animation || self.transient.is_some() || self.loop_def.row != def.row || self.loop_def.duration_ms != def.duration_ms;
        if changed {
            self.loop_animation = animation.to_string();
            self.loop_def = def;
            self.loop_started = now;
            self.transient = None;
        }
    }

    pub fn loop_animation(&self) -> &str { &self.loop_animation }
    pub fn is_idle(&self) -> bool { self.loop_animation == "idle" && self.transient.is_none() }
    pub fn has_transient(&self) -> bool { self.transient.is_some() }

    pub fn current_cell(&mut self, now: Instant) -> (u32, u32) {
        if let Some((def, start)) = self.transient {
            let elapsed = now.saturating_duration_since(start).as_millis() as u64;
            let total = def.duration_ms.saturating_mul(def.iterations.max(1) as u64);
            if elapsed >= total {
                self.transient = None;
            } else {
                return cell_at(&def, elapsed);
            }
        }
        let elapsed = now.saturating_duration_since(self.loop_started).as_millis() as u64;
        cell_at(&self.loop_def, elapsed)
    }

    /// Posicao no ciclo atual, de 0 a 1.
    pub fn phase(&self, now: Instant) -> f32 {
        let d = self.loop_def.duration_ms.max(1);
        (now.saturating_duration_since(self.loop_started).as_millis() as u64 % d) as f32 / d as f32
    }
}

/// Quadro no instante `elapsed`; cada repeticao recomeca do primeiro quadro.
fn cell_at(def: &AnimDef, elapsed: u64) -> (u32, u32) {
    let d = def.duration_ms.max(1);
    let frames = def.frames.max(1);
    let frame = ((elapsed % d) * frames as u64 / d) as u32;
    (def.row + frame / COLS, frame % COLS)
}

/// V2 gaze cells: 16 sectors of 22.5 degrees, index 0 = up, clockwise.
pub fn gaze_cell(index: u8) -> (u32, u32) {
    let i = index % 16;
    (9 + (i as u32) / 8, (i as u32) % 8)
}

pub fn gaze_index(dx: f32, dy: f32) -> u8 {
    let angle = dx.atan2(-dy);
    let a = if angle < 0.0 { angle + std::f32::consts::TAU } else { angle };
    ((a / (std::f32::consts::TAU / 16.0)).round() as u32 % 16) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn gaze_angles() {
        assert_eq!(gaze_index(0.0, -10.0), 0);
        assert_eq!(gaze_index(10.0, 0.0), 4);
        assert_eq!(gaze_index(0.0, 10.0), 8);
        assert_eq!(gaze_index(-10.0, 0.0), 12);
    }

    #[test]
    fn oneshot_returns_to_idle() {
        let defs = builtin_defs();
        let t0 = Instant::now();
        let mut a = Animator::new(&defs, t0);
        a.react("success", &defs, t0);
        assert_eq!(a.current_cell(t0 + Duration::from_millis(100)).0, 4);
        let end = t0 + Duration::from_millis(840 * 2 + 10);
        assert_eq!(a.current_cell(end).0, 0);
        assert!(!a.has_transient());
        assert!(a.is_idle());
    }

    #[test]
    fn repeated_oneshot_keeps_moving() {
        let defs = builtin_defs();
        let t0 = Instant::now();
        let mut a = Animator::new(&defs, t0);
        a.transient = Some((AnimDef { row: 30, frames: 12, duration_ms: 1200, iterations: 3 }, t0));
        // antes, da 2a repeticao em diante ficava congelado no ultimo quadro
        assert_eq!(a.current_cell(t0 + Duration::from_millis(1250)), (30, 0));
        assert_eq!(a.current_cell(t0 + Duration::from_millis(2350)), (31, 3));
    }

    #[test]
    fn variants_are_scoped() {
        let defs = builtin_defs();
        let t0 = Instant::now();
        let variant = |row: u32, scope: VariantScope, say: &str| Variant {
            group: "thinking".into(),
            def: AnimDef { row, frames: 6, duration_ms: 1000, iterations: 0 },
            say: say.into(),
            scope,
        };
        let variants = vec![variant(20, VariantScope::Work, "work line"), variant(21, VariantScope::Life, "life line")];
        let mut a = Animator::new(&defs, t0);
        // reaction thinking has base animation (row 8); test only that work scope is never picked in life mode
        for roll in 0..20u64 {
            let mut b = Animator::new(&defs, t0);
            let said = b.react_variant("thinking", &variants, roll, &defs, t0, true);
            if let Some(s) = said { assert_ne!(s, "work line"); }
            let mut c = Animator::new(&defs, t0);
            let said = c.react_variant("thinking", &variants, roll, &defs, t0, false);
            if let Some(s) = said { assert_ne!(s, "life line"); }
        }
        let _ = a.react_variant("thinking", &variants, 0, &defs, t0, true);
    }
}
