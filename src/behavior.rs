use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

/// Sobe quando os padroes mudam; um behavior.json mais antigo e guardado como .bak e refeito.
const VERSION: u32 = 2;

fn one() -> f32 { 1.0 }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Behavior {
    pub version: u32,
    pub idle: IdleCfg,
    pub life: LifeCfg,
}

impl Default for Behavior {
    fn default() -> Self {
        Self { version: VERSION, idle: IdleCfg::default(), life: LifeCfg::default() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct IdleCfg {
    pub first_action_delay_sec: u64,
    pub cooldown_sec_min: u64,
    pub cooldown_sec_max: u64,
    pub cooldown_after_agent_sec: u64,
    pub glance_ms_min: u64,
    pub glance_ms_max: u64,
    pub glance_gap_ms_min: u64,
    pub glance_gap_ms_max: u64,
    pub glance_start_delay_ms: u64,
}

impl Default for IdleCfg {
    fn default() -> Self {
        Self {
            first_action_delay_sec: 5,
            cooldown_sec_min: 9,
            cooldown_sec_max: 20,
            cooldown_after_agent_sec: 12,
            glance_ms_min: 650,
            glance_ms_max: 1200,
            glance_gap_ms_min: 1800,
            glance_gap_ms_max: 4400,
            glance_start_delay_ms: 2500,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NeedMode {
    #[default]
    Low,
    High,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct EffectCfg {
    pub energy: Option<f32>,
    pub curiosity: Option<f32>,
    pub affection: Option<f32>,
    pub naps: Option<u32>,
}

impl EffectCfg {
    pub fn apply(&self, st: &mut crate::life::LifeState) {
        if let Some(v) = self.energy { st.energy = (st.energy + v).clamp(0.0, 1.0); }
        if let Some(v) = self.curiosity { st.curiosity = (st.curiosity + v).clamp(0.0, 1.0); }
        if let Some(v) = self.affection { st.affection = (st.affection + v).clamp(0.0, 1.0); }
        if let Some(v) = self.naps { st.naps = st.naps.saturating_add(v); }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct RateSet {
    pub energy: f32,
    pub curiosity: f32,
    pub affection: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityCfg {
    pub reaction: String,
    #[serde(default = "one")]
    pub weight: f32,
    #[serde(default)]
    pub need: Option<String>,
    #[serde(default)]
    pub mode: NeedMode,
    #[serde(default)]
    pub threshold: f32,
    #[serde(default)]
    pub gain: f32,
    pub duration_sec: u64,
    #[serde(default)]
    pub effect: EffectCfg,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoodRule {
    pub label: String,
    pub need: String,
    pub op: String,
    pub value: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LifeCfg {
    pub activities: Vec<ActivityCfg>,
    pub idle_rates: RateSet,
    pub active_rates: RateSet,
    pub offline_rates_per_hour: RateSet,
    pub offline_cap_hours: f32,
    pub click: EffectCfg,
    pub mood: Vec<MoodRule>,
    pub default_mood: String,
    pub save_interval_sec: u64,
}

fn default_activities() -> Vec<ActivityCfg> {
    let act = |reaction: &str, weight: f32, need: Option<&str>, mode: NeedMode, threshold: f32, gain: f32, duration_sec: u64, effect: EffectCfg| ActivityCfg {
        reaction: reaction.to_string(), weight, need: need.map(|s| s.to_string()), mode, threshold, gain, duration_sec, effect,
    };
    vec![
        act("sleeping", 0.25, Some("energy"), NeedMode::Low, 0.40, 6.0, 14, EffectCfg { energy: Some(0.07), naps: Some(1), ..Default::default() }),
        act("coffee", 0.70, Some("energy"), NeedMode::Low, 0.60, 3.5, 10, EffectCfg { energy: Some(0.06), curiosity: Some(-0.04), ..Default::default() }),
        act("love", 0.50, Some("affection"), NeedMode::Low, 0.55, 4.0, 8, EffectCfg { affection: Some(0.05), ..Default::default() }),
        act("studying", 0.50, Some("curiosity"), NeedMode::High, 0.30, 4.0, 11, EffectCfg { curiosity: Some(-0.16), ..Default::default() }),
        act("thinking", 0.60, Some("curiosity"), NeedMode::High, 0.20, 3.0, 8, EffectCfg { curiosity: Some(-0.08), ..Default::default() }),
        act("idea", 0.30, Some("curiosity"), NeedMode::High, 0.40, 4.0, 7, EffectCfg { curiosity: Some(-0.20), affection: Some(0.02), ..Default::default() }),
        act("waving", 0.90, Some("affection"), NeedMode::Low, 0.45, 3.5, 6, EffectCfg { affection: Some(0.03), ..Default::default() }),
        act("walk", 1.60, None, NeedMode::Low, 0.0, 0.0, 12, EffectCfg { curiosity: Some(-0.05), ..Default::default() }),
        act("stretching", 0.70, None, NeedMode::Low, 0.0, 0.0, 6, EffectCfg { energy: Some(0.02), ..Default::default() }),
        act("dancing", 0.55, None, NeedMode::Low, 0.0, 0.0, 8, EffectCfg { energy: Some(-0.01), affection: Some(0.02), ..Default::default() }),
        act("idle", 0.30, None, NeedMode::Low, 0.0, 0.0, 7, EffectCfg { energy: Some(0.01), ..Default::default() }),
    ]
}

impl Default for LifeCfg {
    fn default() -> Self {
        Self {
            activities: default_activities(),
            idle_rates: RateSet { energy: -0.00028, curiosity: 0.0009, affection: -0.00012 },
            active_rates: RateSet { energy: -0.00010, curiosity: -0.0020, affection: 0.0005 },
            offline_rates_per_hour: RateSet { energy: -0.035, curiosity: 0.06, affection: -0.035 },
            offline_cap_hours: 12.0,
            click: EffectCfg { energy: None, curiosity: Some(-0.05), affection: Some(0.16), naps: None },
            mood: vec![
                MoodRule { label: "sonolento".into(), need: "energy".into(), op: "lt".into(), value: 0.30 },
                MoodRule { label: "curioso".into(), need: "curiosity".into(), op: "gt".into(), value: 0.72 },
                MoodRule { label: "carente".into(), need: "affection".into(), op: "lt".into(), value: 0.32 },
                MoodRule { label: "contente".into(), need: "affection".into(), op: "gt".into(), value: 0.70 },
            ],
            default_mood: "tranquilo".into(),
            save_interval_sec: 20,
        }
    }
}

/// Falas da vida ociosa, em primeira pessoa.
pub fn life_lines(reaction: &str) -> &'static [&'static str] {
    match reaction {
        "click" => &["Oi! Tô por aqui.", "Hihi, faz cócegas!", "Chamou?", "Se precisar, é só mandar.", "Tô pronto pra próxima!"],
        "sleeping" => &["Vou tirar um cochilo...", "Só cinco minutinhos..."],
        "coffee" => &["Pausa pro café.", "Hmm, quentinho."],
        "love" => &["Gosto de trabalhar com você.", "Você é demais!"],
        "studying" => &["Deixa eu estudar um pouco.", "Esse capítulo é bom."],
        "thinking" => &["No que será que a gente mexe depois?", "Hmm, pensando na vida."],
        "idea" => &["Tive uma ideia!", "E se a gente refatorasse?"],
        "waving" => &["Tudo bem por aí?", "Ei, tô aqui!"],
        "stretching" => &["Aaah, que esticada boa.", "Alonga aí também!"],
        "dancing" => &["Essa música é boa!", "Dançando enquanto espero."],
        _ => &[],
    }
}

pub fn behavior_path() -> PathBuf {
    crate::settings::data_dir().join("behavior.json")
}

/// Carrega behavior.json do usuário; cria com os padrões no primeiro uso.
pub fn load() -> Behavior {
    let path = behavior_path();
    if !path.exists() {
        let defaults = Behavior::default();
        if let Some(dir) = path.parent() { let _ = fs::create_dir_all(dir); }
        if let Ok(json) = serde_json::to_string_pretty(&defaults) {
            let _ = fs::write(&path, json + "\n");
        }
        return defaults;
    }
    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Behavior>(&text) {
            Ok(_) if serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v.get("version")?.as_u64()).unwrap_or(1) < VERSION as u64 => {
                let fresh = Behavior::default();
                let saved = fs::rename(&path, path.with_extension("json.bak")).is_ok();
                if let (true, Ok(json)) = (saved, serde_json::to_string_pretty(&fresh)) { let _ = fs::write(&path, json + "\n"); }
                crate::settings::log("behavior.json antigo guardado como behavior.json.bak");
                fresh
            }
            Ok(b) => b,
            Err(e) => {
                crate::settings::log(&format!("behavior.json invalido ({e}); usando padroes"));
                Behavior::default()
            }
        },
        Err(_) => Behavior::default(),
    }
}
