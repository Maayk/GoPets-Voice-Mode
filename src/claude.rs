//! Acompanha o Claude Code pelos ganchos (hooks) dele. So leitura e so neste computador:
//! `gopets hook` recebe o evento pela entrada padrao, avisa o pet e sai sem escrever nada,
//! entao nada volta para a conversa e nenhum token e gasto.

use serde_json::{Map, Value, json};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

const EVENTS: [&str; 10] = [
    "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure", "PermissionRequest", "PermissionDenied", "Stop", "StopFailure", "Interrupt", "SessionEnd",
];

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("") }

/// So o programa e o subcomando: argumentos podem ter senhas ou tokens.
fn words(segment: &str) -> Vec<String> {
    let mut w: Vec<String> = segment.split_whitespace().map(|x| x.trim_matches(['"', '\'']).to_string()).collect();
    while w.first().is_some_and(|x| x.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_'))) { w.remove(0); }
    if let Some(p) = w.first_mut() {
        let base = p.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        *p = base.strip_suffix(".exe").unwrap_or(&base).to_string();
    }
    w
}

fn segment_kind(w: &[String]) -> &'static str {
    let at = |i: usize| w.get(i).map(|x| x.to_lowercase()).unwrap_or_default();
    let (p, mut a) = (at(0), at(1));
    if a == "run" { a = at(2); }
    let js = matches!(p.as_str(), "npm" | "pnpm" | "yarn" | "bun" | "deno");
    let tool = if matches!(p.as_str(), "npx" | "bunx") || (matches!(p.as_str(), "python" | "python3" | "py") && a == "-m") { if a == "-m" { at(2) } else { a.clone() } } else { p.clone() };
    match tool.as_str() {
        "vitest" | "jest" | "pytest" | "playwright" => return "test",
        "uvicorn" | "http.server" => return "server",
        "tsc" | "make" | "cmake" | "gradle" | "gradlew" | "mvn" | "msbuild" => return "build",
        "git" | "gh" => return "git",
        "rg" | "grep" | "find" | "ls" | "dir" | "fd" | "tree" | "get-childitem" | "select-string" => return "search",
        "cat" | "type" | "head" | "tail" | "get-content" => return "read",
        "winget" | "choco" | "scoop" => return "install",
        "next" | "astro" | "nuxt" | "wrangler" if at(1) == "dev" || at(2) == "dev" => return "server",
        "vite" => return if at(1) == "build" || at(2) == "build" { "build" } else { "server" },
        "flask" if a == "run" || at(1) == "run" => return "server",
        "pip" | "pip3" | "poetry" | "uv" if matches!(a.as_str(), "install" | "add" | "sync" | "pip") || at(2) == "install" || at(3) == "install" => return "install",
        _ => {}
    }
    let build_tool = matches!(p.as_str(), "cargo" | "go" | "dotnet");
    if (js || build_tool) && (a == "test" || a.starts_with("test:")) { return "test"; }
    if js && matches!(a.as_str(), "dev" | "start" | "serve" | "preview") { return "server"; }
    if js && matches!(a.as_str(), "i" | "install" | "add" | "ci") || p == "cargo" && matches!(a.as_str(), "add" | "install") { return "install"; }
    if js && a.starts_with("build") || build_tool && matches!(a.as_str(), "build" | "check" | "clippy") { return "build"; }
    "command"
}

/// (tipo, rotulo) de um comando de terminal, pelo trecho mais relevante.
fn command(cmd: &str) -> (&'static str, String) {
    const RANK: [&str; 8] = ["test", "server", "install", "build", "git", "command", "read", "search"];
    let head: String = cmd.chars().take(4000).collect();
    let best = head.split(['\n', ';', '|', '&']).map(words)
        .filter(|w| w.first().is_some_and(|p| !p.is_empty() && !p.starts_with('#') && !matches!(p.to_lowercase().as_str(), "cd" | "set-location" | "echo" | "export" | "sleep" | "true")))
        .take(24)
        .map(|w| (segment_kind(&w), w))
        .min_by_key(|(k, _)| RANK.iter().position(|r| r == k));
    let Some((kind, w)) = best else { return ("command", String::new()) };
    let ok = |x: &str| x.len() <= 24 && x.starts_with(|c: char| c.is_ascii_alphabetic()) && x.chars().all(|c| c.is_ascii_alphanumeric() || "-_:.".contains(c));
    let known = ["npm", "pnpm", "yarn", "bun", "cargo", "git", "gh", "go", "dotnet", "docker", "deno", "uv", "pip", "pip3", "npx"];
    let mut label = w[0].clone();
    if !ok(&label) { return (kind, String::new()); }
    if known.contains(&w[0].to_lowercase().as_str()) {
        for x in w.iter().skip(1).take(if w.get(1).is_some_and(|x| x == "run") { 2 } else { 1 }).take_while(|x| ok(x)) { label = format!("{label} {x}"); }
    }
    (kind, label)
}

fn tool_kind(tool: &str, input: &Value) -> (&'static str, String) {
    match tool {
        "Bash" | "PowerShell" => command(s(input, "command")),
        "Read" => ("read", String::new()),
        "Write" => ("create", String::new()),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("edit", String::new()),
        "Grep" | "Glob" | "LS" | "ToolSearch" => ("search", String::new()),
        "WebFetch" | "WebSearch" => ("web", String::new()),
        "Agent" | "Task" => ("delegate", String::new()),
        t if t.starts_with("Task") || t.starts_with("Todo") || t.ends_with("update_plan") => ("todo", String::new()),
        t if t.starts_with("mcp__") => {
            let short = t.rsplit("__").next().unwrap_or(t);
            (if t.to_lowercase().contains("browser") || t.contains("chrome") { "web" } else { "command" }, short.replace('_', " "))
        }
        t => ("command", t.to_string()),
    }
}

/// Porta de um servidor local citada na saida do comando.
fn port_in(text: &str) -> Option<u16> {
    ["localhost:", "127.0.0.1:", "0.0.0.0:", "[::1]:", "[::]:"].iter().find_map(|h| {
        text.match_indices(h).find_map(|(i, _)| {
            let digits: String = text[i + h.len()..].chars().take_while(char::is_ascii_digit).collect();
            digits.parse::<u16>().ok().filter(|p| *p >= 80)
        })
    })
}

/// Identifica o pedido pelo conteudo: o aviso de permissao nao traz o id da ferramenta.
fn request_id(session: &str, tool: &str, input: &Value) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (session, tool, input.to_string()).hash(&mut h);
    format!("claude-{:x}", h.finish())
}

/// Converte um evento do Claude Code nas mensagens que o pet entende.
pub fn translate(v: &Value) -> Vec<Value> {
    let session = s(v, "session_id");
    if session.is_empty() { return Vec::new(); }
    let project = s(v, "cwd").trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    let msg = |event: &str, extra: Value| {
        let mut m = json!({"cmd": "task", "event": event, "session": session, "project": project, "app": "Claude Code"});
        if let (Some(m), Value::Object(e)) = (m.as_object_mut(), extra) { m.extend(e); }
        m
    };
    let (tool, id) = (s(v, "tool_name"), s(v, "tool_use_id"));
    let empty = json!({});
    let input = v.get("tool_input").unwrap_or(&empty);
    if tool.contains("gopets_") { return Vec::new(); }
    let request = || request_id(session, tool, input);
    match s(v, "hook_event_name") {
        "UserPromptSubmit" => vec![msg("start", json!({"foreground": true}))],
        // perguntas e planos ficam esperando voce
        "PreToolUse" if tool == "AskUserQuestion" || tool == "ExitPlanMode" => {
            let q = input.pointer("/questions/0/question").and_then(Value::as_str).unwrap_or("Tem um plano pronto para você aprovar.");
            vec![msg("ask", json!({"request": request(), "action": "Pergunta", "detail": q.chars().take(400).collect::<String>()}))]
        }
        "PreToolUse" => {
            let (kind, label) = tool_kind(tool, input);
            let files: Vec<String> = ["file_path", "notebook_path"].iter().map(|k| s(input, k)).filter(|f| !f.is_empty()).map(|f| f.chars().take(260).collect()).collect();
            vec![msg("tool", json!({"id": id, "kind": kind, "label": label, "files": files}))]
        }
        e @ ("PostToolUse" | "PostToolUseFailure" | "PermissionDenied") => {
            let failed = e == "PostToolUseFailure" && !v.get("is_interrupt").and_then(Value::as_bool).unwrap_or(false);
            let mut out = vec![msg("answered", json!({"request": request()})), msg("tool_end", json!({"id": id, "status": if failed { "error" } else { "ok" }}))];
            if e == "PostToolUse" && matches!(tool, "Bash" | "PowerShell") && command(s(input, "command")).0 == "server" {
                if let Some(port) = v.get("tool_response").and_then(|r| port_in(&r.to_string())) { out.push(json!({"cmd": "server", "port": port})); }
            }
            out
        }
        "PermissionRequest" if tool != "AskUserQuestion" && tool != "ExitPlanMode" => {
            let detail = ["command", "file_path", "url", "query"].iter().map(|k| s(input, k)).find(|d| !d.is_empty()).unwrap_or(tool);
            // nao ha aviso quando voce responde por la: o cartao sai sozinho depois de um tempo
            vec![msg("ask", json!({"request": request(), "action": tool, "detail": detail.chars().take(400).collect::<String>(), "expires": 25}))]
        }
        "Stop" => vec![msg("end", json!({"status": "ok"}))],
        "StopFailure" => vec![msg("end", json!({"status": "error"}))],
        "Interrupt" | "SessionEnd" => vec![msg("end", json!({"status": "interrupted"}))],
        _ => Vec::new(),
    }
}

/// `gopets hook`: nunca escreve nada e sempre termina com 0, para jamais atrapalhar o Claude Code.
pub fn run_hook(addr: &str) -> i32 {
    let mut raw = Vec::new();
    let _ = std::io::stdin().take(32 * 1024 * 1024).read_to_end(&mut raw);
    if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
        if let Ok(sock) = std::net::UdpSocket::bind("127.0.0.1:0") {
            for m in translate(&v) { let _ = sock.send_to(m.to_string().as_bytes(), addr); }
        }
    }
    0
}

pub fn settings_path() -> Option<PathBuf> {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".claude")))?;
    Some(dir.join("settings.json"))
}

fn is_ours(hook: &Value) -> bool {
    let exe = s(hook, "command").rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
    exe == "gopets.exe" && hook.get("args").and_then(|a| a.get(0)).and_then(Value::as_str) == Some("hook")
}

fn read_config(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Ok(json!({})),
        Ok(t) => serde_json::from_str::<Value>(t.trim_start_matches('\u{FEFF}')).ok().filter(Value::is_object).ok_or_else(|| "o settings.json do Claude Code não pôde ser lido; não mexi nele".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

pub fn enabled(path: &Path) -> bool {
    read_config(path).is_ok_and(|v| v.get("hooks").and_then(Value::as_object).is_some_and(|h| {
        h.values().filter_map(Value::as_array).flatten().filter_map(|g| g.get("hooks")?.as_array()).flatten().any(is_ours)
    }))
}

/// Liga ou desliga os ganchos, preservando todo o resto do arquivo (copia em settings.json.gopets.bak).
pub fn set_enabled(path: &Path, exe: &str, on: bool) -> Result<(), String> {
    let mut cfg = read_config(path)?;
    let before = cfg.clone();
    let root = cfg.as_object_mut().ok_or("formato inesperado")?;
    if on || root.contains_key("hooks") {
        let hooks: &mut Map<String, Value> = root.entry("hooks").or_insert_with(|| json!({})).as_object_mut().ok_or("a seção hooks tem um formato inesperado; não mexi nela")?;
        for groups in hooks.values_mut().filter_map(Value::as_array_mut) {
            groups.retain_mut(|g| match g.get_mut("hooks").and_then(Value::as_array_mut) {
                Some(l) if l.iter().any(is_ours) => { l.retain(|h| !is_ours(h)); !l.is_empty() }
                _ => true,
            });
        }
        if on {
            for e in EVENTS {
                hooks.entry(e).or_insert_with(|| json!([])).as_array_mut().ok_or("a seção hooks tem um formato inesperado; não mexi nela")?
                    .push(json!({"hooks": [{"type": "command", "command": exe, "args": ["hook"], "timeout": 5}]}));
            }
        } else {
            hooks.retain(|k, v| !(EVENTS.contains(&k.as_str()) && v.as_array().is_some_and(Vec::is_empty)));
            if hooks.is_empty() { root.shift_remove("hooks"); }
        }
    }
    if cfg == before { return Ok(()); }
    let err = |e: std::io::Error| e.to_string();
    if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(err)?; }
    if path.exists() { std::fs::copy(path, path.with_extension("json.gopets.bak")).map_err(err)?; }
    let tmp = path.with_extension("json.gopets.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())? + "\n").map_err(err)?;
    std::fs::rename(&tmp, path).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_understood_without_leaking_arguments() {
        assert_eq!(command("cd app && npm run dev -- --token abc"), ("server", "npm run dev".into()));
        assert_eq!(command("TOKEN=x cargo test --release | tail"), ("test", "cargo test".into()));
        assert_eq!(command("curl -H 'Authorization: segredo' https://x"), ("command", "curl".into()));
        assert_eq!(command("ls -la").0, "search");
        assert_eq!(command("\"C:\\Program Files\\x.exe\"").0, "command");
        assert_eq!(port_in("Local: http://localhost:5173/"), Some(5173));
    }

    #[test]
    fn permission_is_matched_with_the_tool_that_follows() {
        let base = json!({"session_id": "s", "cwd": "C:\\Projetos\\Loja", "tool_name": "Bash", "tool_input": {"command": "npm test"}, "tool_use_id": "t1"});
        let ev = |name: &str| { let mut b = base.clone(); b["hook_event_name"] = json!(name); translate(&b) };
        let ask = ev("PermissionRequest");
        assert_eq!((ask[0]["event"].as_str(), ask[0]["project"].as_str()), (Some("ask"), Some("Loja")));
        assert!(ask[0].get("token").is_none());
        assert_eq!(ev("PostToolUse")[0]["request"], ask[0]["request"]);
        assert_eq!(ev("PreToolUse")[0]["kind"], "test");
        assert_eq!(ev("PostToolUseFailure")[1]["status"], "error");
        assert!(translate(&json!({"hook_event_name": "Stop"})).is_empty());
    }

    #[test]
    fn settings_round_trip_keeps_everything_else() {
        let dir = std::env::temp_dir().join(format!("gopets-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.json");
        let orig = json!({"z": 1, "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "meu.js"}]}]}, "a": 2});
        std::fs::write(&f, orig.to_string()).unwrap();
        for _ in 0..2 { set_enabled(&f, "C:\\x\\gopets.exe", true).unwrap(); }
        assert!(enabled(&f));
        let on = read_config(&f).unwrap();
        assert_eq!(on["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        assert_eq!(on.as_object().unwrap().keys().collect::<Vec<_>>(), ["z", "hooks", "a"]);
        set_enabled(&f, "", false).unwrap();
        assert_eq!(read_config(&f).unwrap(), orig);
        std::fs::write(&f, "{ quebrado").unwrap();
        assert!(set_enabled(&f, "x", true).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ quebrado");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
