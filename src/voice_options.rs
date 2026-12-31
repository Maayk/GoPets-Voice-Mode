//! Shared disk format with the voice bridge. Opening the panel never writes preferences.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use unicode_normalization::UnicodeNormalization;

pub const POLICY: [&str; 4] = ["free", "prefer", "fixed", "same"];
pub const MEMORY: [&str; 3] = ["smart", "manual", "off"];
pub const SPEED: [f32; 4] = [0.9, 1., 1.1, 1.2];
pub const SILENCE: [u16; 4] = [550, 720, 900, 1100];
const MODEL: &str = "vosk-model-small-pt-0.3";

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Preferences {
    pub memory: String,
    pub policy: String,
    pub primary: String,
    pub fallback: String,
    pub background: bool,
    pub speaker: bool,
    pub ptt: bool,
    pub speed: f32,
    pub silence_ms: u16,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            memory: "smart".into(),
            policy: "free".into(),
            primary: "opencode/hy4-flash-free".into(),
            fallback: String::new(),
            background: true,
            speaker: false,
            ptt: false,
            speed: 1.,
            silence_ms: 720,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Document {
    pub label: String,
    pub limit: usize,
    pub lines: Vec<String>,
    heading: String,
    path: PathBuf,
    original: Option<String>,
    initial: Vec<String>,
}
fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
fn atomic(path: &Path, text: &str) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(text.as_bytes())?;
    tmp.persist(path)?;
    Ok(())
}
fn normalize(s: &str) -> String {
    s.to_lowercase()
        .nfkd()
        .filter(char::is_ascii)
        .collect::<String>()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn secret(s: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(?:senha|password|token|segredo|api[ _-]?key|chave (?:da |de )?(?:api|acesso|privada)|bearer)\b|(?:AIza|sk-|gh[pousr]_|github_pat_|AKIA)[\w-]{10,}|[A-Za-z0-9_+/=-]{38,}|://[^/\s]+:[^/\s]+@").unwrap()
    });
    RE.is_match(s)
}
impl Document {
    fn load(path: PathBuf, label: String, heading: &str, limit: usize) -> io::Result<Self> {
        let original = read(&path)?;
        let lines: Vec<_> = original
            .as_deref()
            .unwrap_or_default()
            .trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|s| s.strip_prefix("- "))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        Ok(Self {
            path,
            label,
            heading: heading.into(),
            limit,
            original,
            initial: lines.clone(),
            lines,
        })
    }
    pub fn check(&self, text: &str, skip: Option<usize>) -> Result<(), String> {
        if text.is_empty()
            || text.chars().count() > 240
            || text.contains(['\n', '\r'])
            || secret(text)
        {
            return Err("Use uma regra curta, sem dados sensíveis.".into());
        }
        if self.lines.len() >= self.limit && skip.is_none() {
            return Err("Limite atingido. Edite uma regra existente.".into());
        }
        if self
            .lines
            .iter()
            .enumerate()
            .any(|(i, s)| Some(i) != skip && normalize(s) == normalize(text))
        {
            return Err("Essa regra já existe.".into());
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Files {
    pub prefs: Preferences,
    pub docs: Vec<Document>,
    initial: Preferences,
    original: Option<String>,
    path: PathBuf,
}
impl Files {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let path = dir.join("voice_options.json");
        let original = read(&path)?;
        let prefs: Preferences =
            serde_json::from_str(original.as_deref().unwrap_or("{}")).map_err(io::Error::other)?;
        let mem = dir.join("memory");
        let mut docs = vec![
            Document::load(mem.join("USER.md"), "Pessoal".into(), "Usuário", 30)?,
            Document::load(
                mem.join("PERSONALITY.md"),
                "Personalidade".into(),
                "Personalidade",
                20,
            )?,
        ];
        if docs[0].original.is_none() && !mem.join(".migrated").exists() {
            for line in read(&dir.join("voice_memory.md"))?
                .unwrap_or_default()
                .trim_start_matches('\u{feff}')
                .lines()
                .map(str::trim)
                .filter(|s| s.starts_with(['-', '•', '*']))
            {
                let s = line.trim_start_matches(['-', '•', '*', ' ']);
                if docs[0].check(s, None).is_ok() {
                    docs[0].lines.push(s.into());
                }
            }
            docs[0].initial = docs[0].lines.clone();
        }
        if mem.join("projects").is_dir() {
            let mut paths = fs::read_dir(mem.join("projects"))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "md") && !p.is_symlink())
                .collect::<Vec<_>>();
            paths.sort();
            for p in paths {
                let name = p.file_stem().unwrap().to_string_lossy();
                let label = match name.rsplit_once('-') {
                    Some((a, b)) if b.len() == 12 && b.is_ascii() => {
                        format!("Projeto · {a} · {}", &b[..4])
                    }
                    _ => format!("Projeto · {name}"),
                };
                docs.push(Document::load(p, label, "Projeto", 50)?);
            }
        }
        Ok(Self {
            initial: prefs.clone(),
            prefs,
            docs,
            path,
            original,
        })
    }
    pub fn save(&mut self) -> Result<(), String> {
        let changed = self.prefs != self.initial;
        let err = |_: io::Error| "Não consegui salvar as preferências.".to_string();
        if changed {
            if self.prefs.background
                && self.prefs.policy == "prefer"
                && !self.prefs.fallback.starts_with("opencode-go/")
            {
                return Err("Escolha uma alternativa Go.".into());
            }
            if self.prefs.background
                && self.prefs.policy == "fixed"
                && self.prefs.primary.is_empty()
            {
                return Err("Escolha o modelo auxiliar.".into());
            }
            if read(&self.path).map_err(err)? != self.original {
                return Err("Preferências alteradas. Reabra o painel.".into());
            }
        }
        for d in self.docs.iter().filter(|d| d.lines != d.initial) {
            if read(&d.path).map_err(err)? != d.original {
                return Err("A memória mudou. Reabra o painel.".into());
            }
            for (i, s) in d.lines.iter().enumerate() {
                d.check(s, Some(i))?;
            }
        }
        for d in self.docs.iter_mut().filter(|d| d.lines != d.initial) {
            let mut text = format!("# {}\n\n", d.heading);
            for s in &d.lines {
                text.push_str(&format!("- {s}\n"));
            }
            atomic(&d.path, &text).map_err(err)?;
            d.original = Some(text);
            d.initial.clone_from(&d.lines);
        }
        if changed {
            let json = serde_json::to_string_pretty(&self.prefs).map_err(|e| e.to_string())?;
            atomic(&self.path, &json).map_err(err)?;
            self.original = Some(json);
            self.initial.clone_from(&self.prefs);
        }
        Ok(())
    }
}

fn endpoint() -> (String, String) {
    let mut vars = std::collections::HashMap::new();
    let mut envs = vec![crate::settings::voice_env_path()];
    if let Some((_, script)) = crate::find_voice_bridge() {
        envs.insert(0, script.with_file_name(".env"));
    }
    for f in envs {
        for line in fs::read_to_string(f).unwrap_or_default().lines() {
            if let Some((k, v)) = line.split_once('=')
                && matches!(
                    k.trim(),
                    "OPENCODE_URL" | "OPENCODE_PASSWORD" | "OPENCODE_SERVER_PASSWORD"
                )
            {
                vars.insert(
                    k.trim().to_owned(),
                    v.trim().trim_matches(['\'', '"']).to_owned(),
                );
            }
        }
    }
    let get = |k: &str| {
        vars.get(k)
            .cloned()
            .or_else(|| std::env::var(k).ok())
            .unwrap_or_default()
    };
    let mut password = get("OPENCODE_PASSWORD");
    if password.is_empty() {
        password = get("OPENCODE_SERVER_PASSWORD");
    }
    let mut url = get("OPENCODE_URL");
    if url.is_empty() {
        let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        let mut dirs: Vec<_> = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .into_iter()
            .collect();
        dirs.extend([home.join(".local/state"), home.join(".config")]);
        for d in dirs {
            if let Some(v) = fs::read(d.join("opencode/service.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                && let Some(u) = v["url"].as_str().filter(|u| !u.is_empty())
            {
                // Never pair a URL with credentials from a different service file.
                if password.is_empty() {
                    password = v["password"].as_str().unwrap_or_default().into();
                }
                url = u.into();
                break;
            }
        }
    }
    if url.is_empty() {
        url = "http://127.0.0.1:28894".into()
    }
    (
        url.trim_end_matches('/')
            .replace("://0.0.0.0", "://127.0.0.1")
            .replace("://[::]", "://127.0.0.1"),
        password,
    )
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .max_redirects(0)
        .proxy(None)
        .build()
        .into()
}
#[derive(Debug)]
pub struct Model {
    pub key: String,
    pub free: bool,
}
fn local_rune(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri.authority().is_some_and(|a| !a.as_str().contains('@'))
        && uri.query().is_none()
        && uri.host().is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
}
pub fn catalog() -> Option<Vec<Model>> {
    let (url, password) = endpoint();
    if !local_rune(&url) {
        return None;
    }
    let mut req = agent(6)
        .get(format!("{url}/api/model"))
        .header("Accept", "application/json");
    if !password.is_empty() {
        req = req.header(
            "Authorization",
            format!("Basic {}", STANDARD.encode(format!("opencode:{password}"))),
        );
    }
    let data = req
        .call()
        .ok()?
        .body_mut()
        .with_config()
        .limit(16_000_000)
        .read_to_vec()
        .ok()?;
    let json: Value = serde_json::from_slice(&data).ok()?;
    let mut result = vec![];
    for m in json["data"].as_array()? {
        if m["enabled"] != true || m["type"] != "chat" || m["status"] == "deprecated" {
            continue;
        }
        let (Some(id), Some(provider)) = (m["id"].as_str(), m["providerID"].as_str()) else {
            continue;
        };
        let free = provider == "opencode"
            && (id.ends_with("-free") || id == "big-pickle")
            && m["cost"].as_array().is_some_and(|prices| {
                !prices.is_empty()
                    && prices.iter().all(|p| {
                        p["input"].as_f64() == Some(0.)
                            && p["output"].as_f64() == Some(0.)
                            && p["cache"].as_object().is_none_or(|c| {
                                c.values().all(|v| v.is_null() || v.as_f64() == Some(0.))
                            })
                    })
            });
        result.push(Model {
            key: format!("{provider}/{id}"),
            free,
        });
    }
    result.sort_by(|a, b| a.key.cmp(&b.key));
    Some(result)
}
pub fn installed() -> bool {
    crate::settings::data_dir()
        .join("models")
        .join(MODEL)
        .join("final.mdl")
        .is_file()
}
fn extract(dir: &Path, bytes: Vec<u8>) -> io::Result<()> {
    if format!("{:x}", Sha256::digest(&bytes))
        != "6e1ce909032e1afa7a88e68a3d628ecafff302bdf195befab308826c395e93b7"
    {
        return Err(io::Error::other("Modelo inválido"));
    }
    fs::create_dir_all(dir)?;
    let tmp = tempfile::tempdir_in(dir)?;
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes))?;
    zip.extract(tmp.path())?;
    fs::rename(tmp.path().join(MODEL), dir.join(MODEL))
}
pub fn download() -> bool {
    let Ok(mut resp) = agent(60)
        .get(format!("https://alphacephei.com/vosk/models/{MODEL}.zip"))
        .call()
    else {
        return false;
    };
    let Ok(data) = resp
        .body_mut()
        .with_config()
        .limit(40_000_000)
        .read_to_vec()
    else {
        return false;
    };
    extract(&crate::settings::data_dir().join("models"), data).is_ok() && installed()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_preview_does_not_touch_user_files() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("voice_memory.md"),
            "- Português\n- portugues\n- senha: teste\n",
        )
        .unwrap();
        let mut files = Files::load(tmp.path()).unwrap();
        assert_eq!(files.docs[0].lines, ["Português"]);
        files.save().unwrap();
        assert!(!tmp.path().join("memory").exists());
    }
    #[test]
    fn wake_model_integrity() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(extract(tmp.path(), vec![0; 10]).is_err());
        let archive = Path::new("target").join(format!("{MODEL}.zip"));
        if archive.is_file() {
            extract(tmp.path(), fs::read(archive).unwrap()).unwrap();
            assert!(tmp.path().join(MODEL).join("final.mdl").is_file());
        }
    }
    #[test]
    fn catalog_only_accepts_local_rune() {
        assert!(local_rune("http://127.0.0.1:28894"));
        assert!(local_rune("http://[::1]:28894"));
        assert!(!local_rune("https://example.invalid"));
        assert!(!local_rune("http://localhost@example.invalid"));
    }
    #[test]
    fn local_catalog_if_requested() {
        if std::env::var_os("GOPETS_CHECK_RUNE").is_some() {
            let list = catalog().expect("Rune ativo");
            assert!(list.iter().any(|m| m.free));
            println!(
                "Rune: {} modelos, {} gratuitos",
                list.len(),
                list.iter().filter(|m| m.free).count()
            );
        }
    }
}
