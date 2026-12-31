use crate::behavior::{ActivityCfg, LifeCfg, NeedMode};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LifeState {
    #[serde(default = "d_energy")] pub energy: f32,
    #[serde(default = "d_mid")] pub curiosity: f32,
    #[serde(default = "d_mid")] pub affection: f32,
    #[serde(default)] pub last_ts: u64,
    #[serde(default)] pub naps: u32,
}

fn d_energy() -> f32 { 0.75 }
fn d_mid() -> f32 { 0.45 }

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Default for LifeState {
    fn default() -> Self {
        Self { energy: d_energy(), curiosity: d_mid(), affection: d_mid(), last_ts: now_secs(), naps: 0 }
    }
}

fn life_path() -> std::path::PathBuf { crate::settings::data_dir().join("life.json") }

/// Carrega o estado de vida; aplica o afastamento (limitado por offline_cap_hours).
pub fn load(cfg: &LifeCfg) -> LifeState {
    match std::fs::read_to_string(life_path()) {
        Ok(text) => {
            let mut st: LifeState = serde_json::from_str(&text).unwrap_or_default();
            let now = now_secs();
            let away = (now.saturating_sub(st.last_ts) as f32 / 3600.0).min(cfg.offline_cap_hours.max(0.0));
            st.energy = (st.energy + cfg.offline_rates_per_hour.energy * away).clamp(0.0, 1.0);
            st.curiosity = (st.curiosity + cfg.offline_rates_per_hour.curiosity * away).clamp(0.0, 1.0);
            st.affection = (st.affection + cfg.offline_rates_per_hour.affection * away).clamp(0.0, 1.0);
            st.last_ts = now;
            st
        }
        Err(_) => LifeState::default(),
    }
}

pub fn save(st: &LifeState) {
    let path = life_path();
    if let Some(dir) = path.parent() { let _ = std::fs::create_dir_all(dir); }
    let mut s = st.clone();
    s.last_ts = now_secs();
    if let Ok(json) = serde_json::to_string_pretty(&s) {
        let _ = std::fs::write(&path, json + "\n");
    }
}

impl LifeState {
    pub fn tick(&mut self, dt_s: f32, agent_active: bool, cfg: &LifeCfg) {
        let dt = dt_s.clamp(0.0, 1.0);
        let r = if agent_active { &cfg.active_rates } else { &cfg.idle_rates };
        self.energy = (self.energy + r.energy * dt).clamp(0.0, 1.0);
        self.curiosity = (self.curiosity + r.curiosity * dt).clamp(0.0, 1.0);
        self.affection = (self.affection + r.affection * dt).clamp(0.0, 1.0);
    }

    pub fn need(&self, name: &str) -> Option<f32> {
        match name {
            "energy" => Some(self.energy),
            "curiosity" => Some(self.curiosity),
            "affection" => Some(self.affection),
            _ => None,
        }
    }

    pub fn mood(&self, cfg: &LifeCfg) -> String {
        for r in &cfg.mood {
            if let Some(v) = self.need(&r.need) {
                let ok = match r.op.as_str() {
                    "lt" => v < r.value,
                    "lte" => v <= r.value,
                    "gt" => v > r.value,
                    "gte" => v >= r.value,
                    _ => false,
                };
                if ok { return r.label.clone(); }
            }
        }
        cfg.default_mood.clone()
    }

    pub fn weight_for(&self, act: &ActivityCfg) -> f32 {
        let mut w = act.weight.max(0.0);
        if let Some(need) = &act.need {
            if let Some(v) = self.need(need) {
                let delta = match act.mode {
                    NeedMode::Low => (act.threshold - v).max(0.0),
                    NeedMode::High => (v - act.threshold).max(0.0),
                };
                w += delta * act.gain;
            }
        }
        w
    }
}
