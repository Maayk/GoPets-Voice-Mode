use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

const VERSION: u32 = 3;

fn default_pet() -> String { "geodo".to_string() }
fn default_talk() -> String { "all".to_string() }
fn default_voice_name() -> String { "Puck".to_string() }
fn default_voice_agent_name() -> String { "Geodo".to_string() }
fn default_voice_style() -> String { "natural".to_string() }
fn default_scale() -> f32 { 1.0 }
fn default_true() -> bool { true }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_pet")]
    pub pet_id: String,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default = "default_true")]
    pub gaze: bool,
    #[serde(default = "default_true")]
    pub bubble: bool,
    /// Como o pet se dirige ao usuário (ex.: "Alex"). Vazio = sem vocativo.
    #[serde(default)]
    pub user_title: String,
    /// "all" (narra), "alerts" (so avisos importantes) ou "off".
    #[serde(default = "default_talk")]
    pub talk: String,
    #[serde(default = "default_true")]
    pub sound: bool,
    #[serde(default = "default_true")]
    pub walk: bool,
    /// Voz padrão do Geodo na chamada de voz (Gemini Live API).
    #[serde(default = "default_voice_name")]
    pub voice_name: String,
    /// Nome personalizado do agente de voz (ex.: "Geodo", "Luna", "Jarvis").
    #[serde(default = "default_voice_agent_name")]
    pub voice_agent_name: String,
    /// Modelo opcional para sobrescrever o padrão da Gemini Live API.
    #[serde(default)]
    pub voice_model: String,
    /// Estilo de personalidade no modo voz: "natural", "resenha" ou "focada".
    #[serde(default = "default_voice_style")]
    pub voice_style: String,
    /// Preferência livre de jeito de falar do agente de voz (ex.: "direta, sem gíria").
    #[serde(default)]
    pub voice_custom_style: String,
    /// Frase de voz para sair do modo "Só pelo nome" (vazio = "{nome} acorda").
    #[serde(default)]
    pub voice_wake_phrase: String,
    /// 3 = ja passou pela troca do pet padrao para o Geodo
    #[serde(default)]
    pub version: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pet_id: default_pet(),
            scale: default_scale(),
            x: None,
            y: None,
            visible: true,
            gaze: true,
            bubble: true,
            user_title: String::new(),
            talk: default_talk(),
            sound: true,
            walk: true,
            voice_name: default_voice_name(),
            voice_agent_name: default_voice_agent_name(),
            voice_model: String::new(),
            voice_style: default_voice_style(),
            voice_custom_style: String::new(),
            voice_wake_phrase: String::new(),
            version: VERSION,
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("GoPets")
}

pub fn pets_dir() -> PathBuf { data_dir().join("pets") }

pub fn voice_dir() -> PathBuf { data_dir().join("voice") }

pub fn voice_env_path() -> PathBuf { data_dir().join("voice.env") }

/// Lê a GEMINI_API_KEY salva em %APPDATA%\GoPets\voice.env (se existir e for não-vazia).
pub fn load_voice_api_key() -> Option<String> {
    let text = fs::read_to_string(voice_env_path()).ok()?;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
        if let Some(rest) = trimmed.strip_prefix("GEMINI_API_KEY=") {
            let val = rest.trim().trim_matches('"').trim_matches('\'').trim();
            if !val.is_empty() && !val.starts_with("cole_sua_chave") {
                return Some(val.to_string());
            }
        }
    }
    None
}

/// Salva ou atualiza GEMINI_API_KEY em %APPDATA%\GoPets\voice.env preservando outras chaves.
pub fn save_voice_api_key(key: &str) -> Result<(), String> {
    let clean = key.trim().trim_matches('"').trim_matches('\'').trim();
    if clean.is_empty() {
        return Err("API key vazia".into());
    }
    let path = voice_env_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut lines: Vec<String> = fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    let mut replaced = false;
    for line in &mut lines {
        if line.trim_start().starts_with("GEMINI_API_KEY=") {
            *line = format!("GEMINI_API_KEY={clean}");
            replaced = true;
            break;
        }
    }
    if !replaced {
        lines.insert(0, format!("GEMINI_API_KEY={clean}"));
    }
    let mut out = lines.join("\n");
    if !out.ends_with('\n') { out.push('\n'); }
    fs::write(&path, out).map_err(|e| e.to_string())
}

/// Mascara a chave para exibição segura na interface (ex.: "sample••••••demo").
pub fn mask_api_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() <= 10 {
        return "••••••••".into();
    }
    let head: String = chars[..6].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}••••••{tail}")
}

pub fn settings_path() -> PathBuf { data_dir().join("settings.json") }

pub fn load() -> Settings {
    let path = settings_path();
    match fs::read_to_string(&path) {
        Ok(text) => parse(&text).unwrap_or_else(|e| {
            log(&format!("settings parse failed ({e}); using defaults"));
            Settings::default()
        }),
        Err(_) => Settings::default(),
    }
}

/// Preferencias da 0.2 passam para o Geodo uma unica vez; depois vale a escolha do usuario.
fn parse(text: &str) -> serde_json::Result<Settings> {
    let mut s: Settings = serde_json::from_str(text)?;
    // Ao atualizar da 0.4.6, mantenha o modelo Live e use uma voz válida.
    if matches!(s.voice_name.as_str(), "F2" | "F5") {
        s.voice_name = "Kore".into();
    }
    if s.version < VERSION {
        s.pet_id = default_pet();
        s.version = VERSION;
    }
    Ok(s)
}

pub fn save(s: &Settings) {
    let path = settings_path();
    if let Some(dir) = path.parent() { let _ = fs::create_dir_all(dir); }
    match serde_json::to_string_pretty(s) {
        Ok(json) => { if let Err(e) = fs::write(&path, json + "\n") { log(&format!("settings save failed: {e}")); } }
        Err(e) => log(&format!("settings serialize failed: {e}")),
    }
}

pub fn log(msg: &str) {
    use std::io::Write;
    let dir = data_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(dir.join("gopets.log")) {
        let _ = writeln!(f, "[{}] {}", timestamp(), msg);
    }
}

fn timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_voices_keep_the_live_model() {
        for (old, expected) in [("F2", "Kore"), ("F5", "Kore"), ("Leda", "Leda")] {
            let config = serde_json::json!({"voice_name": old, "voice_model": "gemini-live-1"});
            let s = parse(&config.to_string()).unwrap();
            assert_eq!(s.voice_name, expected);
            assert_eq!(s.voice_model, "gemini-live-1");
        }
    }

    #[test]
    fn old_settings_move_to_geodo_only_once() {
        let mut s = parse(r#"{"pet_id":"seixo","scale":1.25,"user_title":"Alex"}"#).unwrap();
        assert_eq!((s.pet_id.as_str(), s.scale, s.user_title.as_str(), s.voice_name.as_str()), ("geodo", 1.25, "Alex", "Puck"));
        s.pet_id = "seixo".into();
        s.voice_name = "Aoede".into();
        let reparsed = parse(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!((reparsed.pet_id.as_str(), reparsed.voice_name.as_str()), ("seixo", "Aoede"));
        assert_eq!(mask_api_key("sample-key-for-tests-demo"), "sample••••••demo");
        assert_eq!(mask_api_key("short"), "••••••••");
    }
}
