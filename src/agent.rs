//! Acompanha as tarefas do agente (eventos do plugin) e decide o que o pet faz e fala.
//! Nada aqui chama modelo de IA: so le eventos locais e escolhe frases prontas.

use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Sem sinal de vida do plugin por este tempo, a sessao e descartada (OpenCode fechado ou travado).
const LOST_AFTER: Duration = Duration::from_secs(45);
/// O Claude Code so avisa quando algo acontece: aguenta pensamentos e comandos longos.
const LOST_QUIET: Duration = Duration::from_secs(12 * 60);
const LOST_QUIET_TOOL: Duration = Duration::from_secs(60 * 60);
/// Mantem a pose da ultima ferramenta por um instante, para nao piscar entre acoes curtas.
const LINGER: Duration = Duration::from_millis(1600);
/// Depois deste intervalo sem repetir, o contador recomeca.
const GROUP_GAP: Duration = Duration::from_secs(8);
const CHATTER_GAP: Duration = Duration::from_secs(12);
const REMIND_EVERY: Duration = Duration::from_secs(60);
/// Modo equipe (OpenCode): 3 slots estaveis, holds de saida/onda e calmaria de pose.
const VISIBLE_SLOTS: usize = 3;
const WORKER_NAME_MAX: usize = 18;
const WORKER_ENTER_HOLD: Duration = Duration::from_millis(1200);
const WORKER_OK_HOLD: Duration = Duration::from_secs(3);
const WORKER_ERR_HOLD: Duration = Duration::from_secs(6);
const INTER_WAVE_HOLD: Duration = Duration::from_secs(4);
const TICKER_HOLD: Duration = Duration::from_millis(2500);
const DETAIL_COALESCE: Duration = Duration::from_millis(450);
const ASK_SOUND_GAP: Duration = Duration::from_secs(4);
const AGENT_SAY_RECENT: Duration = Duration::from_secs(25);
const TEAM_POSE_HYSTERESIS: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    /// texto + se e importante (aparece tambem no modo "so avisos")
    Say(String, bool),
    React(&'static str),
    /// uma linha so: acoes repetidas viram contador ("lendo ×5") com o nome mais recente
    Card { kind: String, name: String, count: usize, status: &'static str },
    Sound,
    Finished { secs: u64, files: usize, commands: u32, errors: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerPhase {
    Entering,
    Working,
    Waiting,
    DoneOk,
    DoneError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotState {
    Active,
    Ok,
    Error,
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRow {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub tool_kind: String,
    pub phase: WorkerPhase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamView {
    pub active: usize,
    pub done_ok: usize,
    pub done_err: usize,
    pub total: usize,
    pub dots: Vec<DotState>,
    pub rows: Vec<TeamRow>,
    pub footer: String,
    pub inter_wave: bool,
    pub header_status: &'static str,
}

#[derive(Debug, Clone)]
struct Tool {
    id: String,
    kind: String,
    names: Vec<String>,
    started: Instant,
    warned: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerStatus {
    Active,
    DoneOk { at: Instant, dur_secs: u64 },
    DoneError { at: Instant, dur_secs: u64 },
}

#[derive(Debug, Clone)]
struct Worker {
    id: String,
    name: String,
    started: Instant,
    entered_at: Instant,
    beat: Instant,
    slot: Option<usize>,
    status: WorkerStatus,
    holding: bool,
    tool_kind: String,
    detail: String,
    pending_detail: Option<String>,
    detail_updated: Instant,
    tools: Vec<Tool>,
    order: usize,
}

#[derive(Debug, Clone)]
pub struct Ask {
    pub session: String,
    pub request: String,
    pub token: String,
    pub action: String,
    pub detail: String,
    /// false = pergunta/formulario: so da para responder no programa do agente
    pub can_reply: bool,
    /// nome do programa do agente (OpenCode, Claude Code)
    pub app: String,
    /// nome do subagente que pediu permissao (vazio se for a sessao principal)
    pub worker_name: String,
    worker_id: String,
    expires: Option<Instant>,
    pub from: SocketAddr,
    reminded: Instant,
}

#[derive(Debug, Clone)]
struct Session {
    id: String,
    project: String,
    app: String,
    started: Instant,
    beat: Instant,
    tools: Vec<Tool>,
    last_kind: Option<(String, Instant)>,
    files: HashSet<String>,
    commands: u32,
    errors: u32,
    streak: u32,
    tests: Option<bool>,
    workers: Vec<Worker>,
    next_worker_num: usize,
    next_worker_order: usize,
    inter_wave_until: Option<Instant>,
    ticker: Option<(String, Instant)>,
}

/// Acoes seguidas do mesmo tipo, mostradas como uma linha com contador.
#[derive(Debug, Clone)]
struct Group {
    kind: String,
    name: String,
    count: usize,
    pending: usize,
    failed: bool,
    touched: Instant,
}

impl Group {
    fn card(&self) -> Out {
        let status = if self.failed { "error" } else if self.pending > 0 { "running" } else { "ok" };
        Out::Card { kind: self.kind.clone(), name: self.name.clone(), count: self.count, status }
    }
}

#[derive(Default)]
pub struct Tracker {
    group: Option<Group>,
    sessions: Vec<Session>,
    asks: VecDeque<Ask>,
    last_chat: Option<Instant>,
    last_chat_kind: String,
    last_agent_say: Option<Instant>,
    last_ask_sound: Option<Instant>,
    team_pose: Option<(&'static str, Instant)>,
    seq: usize,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string()
}

/// Tira caracteres invisiveis ou de controle que poderiam disfarcar o que esta sendo pedido.
pub fn visible(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\r' => '⏎',
            '\t' => ' ',
            c if c.is_control() => '\u{FFFD}',
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' => '\u{FFFD}',
            c => c,
        })
        .collect()
}

pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn spoken(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 if secs % 60 == 0 => format!("{} min", secs / 60),
        60..=3599 => format!("{}min{:02}", secs / 60, secs % 60),
        _ => format!("{}h{:02}", secs / 3600, secs / 60 % 60),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Programa de onde veio o evento.
fn app_of(v: &Value) -> String {
    if text(v, "app") == "Claude Code" { "Claude Code".into() } else { "OpenCode".into() }
}

pub fn ask_title(action: &str, can_reply: bool, app: &str) -> String {
    let a = action.to_lowercase();
    if !can_reply { return format!("Preciso de você no {app}!"); }
    if ["bash", "shell", "exec", "command"].iter().any(|k| a.contains(k)) { "Posso rodar esse comando?" }
    else if ["edit", "write", "patch"].iter().any(|k| a.contains(k)) { "Posso editar isso?" }
    else if a.contains("web") || a.contains("fetch") { "Posso acessar isso na internet?" }
    else if a.contains("external") { "Posso mexer fora do projeto?" }
    else if a.contains("read") { "Posso ler isso?" }
    else { "Posso fazer isso?" }.to_string()
}

pub fn reaction_for(kind: &str) -> &'static str {
    match kind {
        "edit" | "create" => "editing",
        "read" => "reading",
        "search" | "web" => "searching",
        "test" => "testing",
        "build" | "install" | "server" => "building",
        "think" | "delegate" | "todo" => "thinking",
        _ => "running",
    }
}

fn start_line(kind: &str, name: &str) -> &'static [&'static str] {
    match (kind, name.is_empty()) {
        ("edit", false) => &["Deixa eu mexer no {}.", "Tô editando o {}.", "Ajustando o {} aqui."],
        ("edit", true) => &["Tô editando uns arquivos."],
        ("create", false) => &["Criando o {} do zero.", "Vou escrever o {}."],
        ("read", false) => &["Tô lendo o {}.", "Deixa eu ver o {}.", "Dando uma olhada no {}."],
        ("search", _) => &["Tô procurando uma coisa no projeto.", "Cadê, cadê... tô procurando.", "Vasculhando o código."],
        ("web", _) => &["Vou dar uma pesquisada na internet.", "Consultando a documentação."],
        ("test", _) => &["Vou rodar os testes.", "Hora de testar, cruza os dedos.", "Testando pra ver se passa."],
        ("build", _) => &["Compilando tudo.", "Tô montando a build."],
        ("install", _) => &["Instalando as dependências.", "Baixando uns pacotes."],
        ("server", _) => &["Tô ligando o servidor.", "Subindo o dev server."],
        ("git", _) => &["Mexendo no git.", "Conferindo o git."],
        ("delegate", _) => &["Pedi ajuda pra outro agente.", "Dividi o trabalho com um ajudante."],
        ("command", false) => &["Deixa eu executar {}.", "Rodando {}.", "Vou rodar {} aqui."],
        ("command", true) => &["Deixa eu executar um comando."],
        _ => &[],
    }
}

fn clean_worker_name(raw: &str) -> String {
    visible(raw.trim()).chars().take(WORKER_NAME_MAX).collect::<String>().trim().to_string()
}

fn worker_action_detail(kind: &str, file: &str, label: &str) -> String {
    let raw = match kind {
        "read" => if !file.is_empty() { format!("lendo {file}") } else { "lendo código".into() },
        "edit" => if !file.is_empty() { format!("editando {file}") } else { "editando arquivos".into() },
        "create" => if !file.is_empty() { format!("criando {file}") } else { "criando arquivo".into() },
        "search" => if !label.is_empty() { format!("buscando {label}") } else { "buscando no código".into() },
        "web" => if !label.is_empty() { format!("pesquisando {label}") } else { "pesquisando na web".into() },
        "test" => if !label.is_empty() { format!("$ {label}") } else { "rodando testes".into() },
        "build" => if !label.is_empty() { format!("$ {label}") } else { "compilando".into() },
        "install" => if !label.is_empty() { format!("$ {label}") } else { "instalando pacotes".into() },
        "server" => if !label.is_empty() { format!("$ {label}") } else { "subindo servidor".into() },
        "git" => if !label.is_empty() { format!("$ {label}") } else { "rodando git".into() },
        "command" => if !label.is_empty() { format!("$ {label}") } else { "rodando comando".into() },
        "think" => "pensando".into(),
        "delegate" => "delegando tarefa".into(),
        "todo" => "organizando plano".into(),
        _ => if !file.is_empty() { file.to_string() } else if !label.is_empty() { format!("$ {label}") } else { "trabalhando".into() },
    };
    visible(&raw).chars().take(48).collect()
}

fn worker_hold_until(w: &Worker) -> Option<Instant> {
    if !w.holding { return None; }
    match w.status {
        WorkerStatus::DoneOk { at, .. } => Some(at + WORKER_OK_HOLD),
        WorkerStatus::DoneError { at, .. } => Some(at + WORKER_ERR_HOLD),
        WorkerStatus::Active => None,
    }
}

fn worker_is_holding(w: &Worker, now: Instant) -> bool {
    worker_hold_until(w).is_some_and(|until| now < until)
}

fn session_in_team_mode(s: &Session, now: Instant) -> bool {
    if s.app == "Claude Code" { return false; }
    s.workers.iter().any(|w| w.status == WorkerStatus::Active || worker_is_holding(w, now))
        || s.inter_wave_until.is_some_and(|until| now < until)
}

fn free_slot_in(workers: &[Worker]) -> Option<usize> {
    (0..VISIBLE_SLOTS).find(|&slot| !workers.iter().any(|w| w.slot == Some(slot)))
}

fn promote_overflow_into_slot(s: &mut Session, slot: usize, waiting_ids: &[String]) {
    let candidate = s.workers.iter().enumerate()
        .filter(|(_, w)| w.status == WorkerStatus::Active && w.slot.is_none())
        .min_by_key(|(_, w)| (!waiting_ids.iter().any(|id| id == &w.id), w.order))
        .map(|(idx, _)| idx);
    if let Some(idx) = candidate {
        s.workers[idx].slot = Some(slot);
    }
}

fn expire_session_holds(s: &mut Session, now: Instant, waiting_ids: &[String]) {
    if s.app == "Claude Code" { return; }
    for w in &mut s.workers {
        if let Some(pending) = w.pending_detail.as_ref() {
            if now.saturating_duration_since(w.detail_updated) >= DETAIL_COALESCE {
                w.detail = pending.clone();
                w.pending_detail = None;
                w.detail_updated = now;
            }
        }
    }
    if s.ticker.as_ref().is_some_and(|(_, until)| now >= *until) {
        s.ticker = None;
    }
    if s.inter_wave_until.is_some_and(|until| now >= until) {
        s.inter_wave_until = None;
    }
    let mut freed = Vec::new();
    for w in &mut s.workers {
        if worker_hold_until(w).is_some_and(|until| now >= until) {
            w.holding = false;
            if let Some(slot) = w.slot.take() {
                freed.push(slot);
            }
        }
    }
    for slot in freed {
        promote_overflow_into_slot(s, slot, waiting_ids);
    }
    while let Some(slot) = free_slot_in(&s.workers) {
        let before = s.workers.iter().filter(|w| w.slot.is_some()).count();
        promote_overflow_into_slot(s, slot, waiting_ids);
        let after = s.workers.iter().filter(|w| w.slot.is_some()).count();
        if after == before { break; }
    }
}

fn ensure_worker(s: &mut Session, worker_id: &str, raw_name: &str, now: Instant, explicit_start: bool) -> usize {
    let clean = clean_worker_name(raw_name);
    if let Some(idx) = s.workers.iter().position(|w| w.id == worker_id) {
        let was_done = s.workers[idx].status != WorkerStatus::Active;
        s.workers[idx].beat = now;
        if !clean.is_empty() {
            s.workers[idx].name = clean;
        }
        if explicit_start || was_done {
            s.workers[idx].entered_at = now;
            if was_done {
                s.workers[idx].started = now;
                s.workers[idx].status = WorkerStatus::Active;
                s.workers[idx].holding = false;
                s.workers[idx].detail.clear();
                s.workers[idx].pending_detail = None;
                s.workers[idx].detail_updated = now;
                s.workers[idx].tool_kind.clear();
                s.workers[idx].tools.clear();
                if s.workers[idx].slot.is_none() {
                    if let Some(slot) = free_slot_in(&s.workers) {
                        s.workers[idx].slot = Some(slot);
                    } else {
                        let name = s.workers[idx].name.clone();
                        s.ticker = Some((format!("✦ {name} entrou"), now + TICKER_HOLD));
                    }
                }
            }
        }
        return idx;
    }
    let name = if !clean.is_empty() {
        clean
    } else {
        let n = s.next_worker_num;
        s.next_worker_num += 1;
        format!("Agente {n}")
    };
    let slot = free_slot_in(&s.workers);
    let order = s.next_worker_order;
    s.next_worker_order += 1;
    if slot.is_none() {
        s.ticker = Some((format!("✦ {name} entrou"), now + TICKER_HOLD));
    }
    s.workers.push(Worker {
        id: worker_id.to_string(),
        name,
        started: now,
        entered_at: now,
        beat: now,
        slot,
        status: WorkerStatus::Active,
        holding: false,
        tool_kind: String::new(),
        detail: String::new(),
        pending_detail: None,
        detail_updated: now,
        tools: Vec::new(),
        order,
    });
    s.workers.len() - 1
}

fn set_worker_detail(w: &mut Worker, new_detail: String, now: Instant) {
    if new_detail.is_empty() { return; }
    if w.detail.is_empty() || now.saturating_duration_since(w.detail_updated) >= DETAIL_COALESCE {
        w.detail = new_detail;
        w.pending_detail = None;
        w.detail_updated = now;
    } else {
        w.pending_detail = Some(new_detail);
    }
}

impl Tracker {
    pub fn active(&self) -> bool { !self.sessions.is_empty() }
    pub fn ask(&self) -> Option<&Ask> { self.asks.front() }
    pub fn app(&self) -> Option<String> { self.sessions.iter().max_by_key(|s| s.beat).map(|s| s.app.clone()) }
    pub fn asks_waiting(&self) -> usize { self.asks.len() }
    pub fn tool_running(&self) -> bool {
        self.sessions.iter().any(|s| {
            s.tools.iter().any(|t| t.kind != "think")
                || (s.app != "Claude Code" && s.workers.iter().any(|w| w.status == WorkerStatus::Active && w.tools.iter().any(|t| t.kind != "think")))
        })
    }

    pub fn note_agent_say(&mut self, now: Instant) {
        self.last_agent_say = Some(now);
    }

    pub fn team_mode(&self, now: Instant) -> bool {
        self.sessions.iter().any(|s| session_in_team_mode(s, now))
    }

    pub fn take_ask(&mut self) -> Option<Ask> { self.asks.pop_front() }

    fn pick(&mut self, options: &[&str], name: &str) -> String {
        self.seq += 1;
        options.get(self.seq % options.len().max(1)).map(|s| s.replace("{}", name)).unwrap_or_default()
    }

    fn spoke_recently(&self, now: Instant, session_started: Instant) -> bool {
        self.last_agent_say.is_some_and(|t| t >= session_started && now.saturating_duration_since(t) <= AGENT_SAY_RECENT)
    }

    fn waiting_worker_ids(&self, session_id: &str) -> Vec<String> {
        self.asks.iter()
            .filter(|a| a.session == session_id && !a.worker_id.is_empty())
            .map(|a| a.worker_id.clone())
            .collect()
    }

    fn dominant_team_reaction(&self, now: Instant) -> &'static str {
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        for s in self.sessions.iter().filter(|s| session_in_team_mode(s, now)) {
            for w in s.workers.iter().filter(|w| w.status == WorkerStatus::Active) {
                let kind = w.tools.last().map(|t| t.kind.as_str()).filter(|k| !k.is_empty()).unwrap_or(w.tool_kind.as_str());
                if kind.is_empty() { continue; }
                let r = reaction_for(kind);
                if let Some(entry) = counts.iter_mut().find(|(k, _)| *k == r) {
                    entry.1 += 1;
                } else {
                    counts.push((r, 1));
                }
            }
        }
        if counts.is_empty() { return "focus"; }
        let max_count = counts.iter().map(|(_, c)| *c).max().unwrap_or(0);
        if let Some((cur, _)) = self.team_pose {
            if counts.iter().any(|(r, c)| *r == cur && *c == max_count) {
                return cur;
            }
        }
        counts.into_iter().find(|(_, c)| *c == max_count).map(|(r, _)| r).unwrap_or("focus")
    }

    fn update_team_pose(&mut self, now: Instant) {
        if !self.team_mode(now) {
            self.team_pose = None;
            return;
        }
        match self.team_pose {
            None => {
                self.team_pose = Some(("focus", now));
            }
            Some((cur, since)) => {
                if now.saturating_duration_since(since) >= TEAM_POSE_HYSTERESIS {
                    let desired = self.dominant_team_reaction(now);
                    if desired != cur {
                        self.team_pose = Some((desired, now));
                    }
                }
            }
        }
    }

    fn session(&mut self, id: &str, project: &str, app: &str, now: Instant) -> usize {
        if let Some(i) = self.sessions.iter().position(|s| s.id == id) {
            self.sessions[i].beat = now;
            if !project.is_empty() { self.sessions[i].project = project.to_string(); }
            return i;
        }
        self.sessions.push(Session {
            id: id.to_string(),
            project: project.to_string(),
            app: app.to_string(),
            started: now,
            beat: now,
            tools: Vec::new(),
            last_kind: None,
            files: HashSet::new(),
            commands: 0,
            errors: 0,
            streak: 0,
            tests: None,
            workers: Vec::new(),
            next_worker_num: 1,
            next_worker_order: 0,
            inter_wave_until: None,
            ticker: None,
        });
        self.sessions.len() - 1
    }

    pub fn handle(&mut self, v: &Value, from: SocketAddr, now: Instant) -> Vec<Out> {
        let id = text(v, "session");
        if id.is_empty() || id.len() > 128 { return Vec::new(); }
        let project = text(v, "project");
        let app = app_of(v);
        let mut out = Vec::new();
        match text(v, "event").as_str() {
            "start" => {
                let fresh = !self.sessions.iter().any(|s| s.id == id);
                let i = self.session(&id, &project, &app, now);
                if fresh {
                    let p = self.sessions[i].project.clone();
                    let line = if p.is_empty() { self.pick(&["Bora trabalhar!", "Deixa comigo.", "Recebi, tô começando."], "") }
                        else { self.pick(&["Bora trabalhar no {}!", "Deixa comigo, já tô no {}.", "Recebi, começando no {}."], &p) };
                    out.push(Out::Say(line, false));
                    self.last_chat = Some(now);
                }
            }
            "beat" => { if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) { s.beat = now; } }
            "worker_start" => {
                if app == "Claude Code" { return out; }
                let worker_id = text(v, "worker");
                if worker_id.is_empty() || worker_id.len() > 128 { return out; }
                let raw_name = text(v, "worker_name");
                let i = self.session(&id, &project, &app, now);
                if self.sessions[i].app == "Claude Code" { return out; }
                let waiting = self.waiting_worker_ids(&id);
                let s = &mut self.sessions[i];
                expire_session_holds(s, now, &waiting);
                s.inter_wave_until = None;
                ensure_worker(s, &worker_id, &raw_name, now, true);
                self.update_team_pose(now);
            }
            "worker_end" => {
                if app == "Claude Code" { return out; }
                let worker_id = text(v, "worker");
                if worker_id.is_empty() { return out; }
                let Some(i) = self.sessions.iter().position(|s| s.id == id) else { return out };
                if self.sessions[i].app == "Claude Code" { return out; }
                self.asks.retain(|a| !(a.session == id && a.worker_id == worker_id));
                let waiting = self.waiting_worker_ids(&id);
                let s = &mut self.sessions[i];
                s.beat = now;
                expire_session_holds(s, now, &waiting);
                let Some(wi) = s.workers.iter().position(|w| w.id == worker_id) else {
                    self.update_team_pose(now);
                    return out;
                };
                let is_err = text(v, "status") == "error";
                let dur_secs = now.saturating_duration_since(s.workers[wi].started).as_secs();
                let was_overflow = s.workers[wi].slot.is_none();
                let wname = s.workers[wi].name.clone();
                s.workers[wi].beat = now;
                s.workers[wi].tools.clear();
                s.workers[wi].holding = true;
                s.workers[wi].status = if is_err {
                    WorkerStatus::DoneError { at: now, dur_secs }
                } else {
                    WorkerStatus::DoneOk { at: now, dur_secs }
                };
                if was_overflow {
                    let dur = spoken(dur_secs);
                    let notice = if is_err {
                        format!("✗ {wname} falhou ({dur})")
                    } else {
                        format!("✓ {wname} concluiu ({dur})")
                    };
                    s.ticker = Some((notice, now + TICKER_HOLD));
                }
                if !s.workers.iter().any(|w| w.status == WorkerStatus::Active) {
                    let max_hold = s.workers.iter().filter_map(worker_hold_until).max().unwrap_or(now);
                    s.inter_wave_until = Some(max_hold + INTER_WAVE_HOLD);
                }
                self.update_team_pose(now);
            }
            "tool" => {
                let i = self.session(&id, &project, &app, now);
                let kind = text(v, "kind");
                let mut names: Vec<String> = v.get("files").and_then(|f| f.as_array()).into_iter().flatten()
                    .filter_map(|x| x.as_str())
                    .map(|p| visible(p.rsplit(['/', '\\']).next().unwrap_or("").trim()).chars().take(48).collect::<String>())
                    .filter(|n| !n.is_empty()).take(12).collect();
                names.dedup();
                let first_file = names.first().cloned().unwrap_or_default();
                let label: String = visible(&text(v, "label")).chars().take(48).collect();
                let worker_id = text(v, "worker");
                let is_subagent = !worker_id.is_empty() && worker_id.len() <= 128 && self.sessions[i].app != "Claude Code";
                if is_subagent {
                    let raw_name = text(v, "worker_name");
                    let waiting = self.waiting_worker_ids(&id);
                    let s = &mut self.sessions[i];
                    expire_session_holds(s, now, &waiting);
                    s.inter_wave_until = None;
                    if matches!(kind.as_str(), "edit" | "create") {
                        for p in v.get("files").and_then(|f| f.as_array()).into_iter().flatten().filter_map(|x| x.as_str()) {
                            s.files.insert(p.to_lowercase());
                        }
                    }
                    if matches!(kind.as_str(), "command" | "test" | "build" | "install" | "server" | "git") {
                        s.commands += 1;
                    }
                    if names.is_empty() && !label.is_empty() { names.push(format!("$ {label}")); }
                    let wi = ensure_worker(s, &worker_id, &raw_name, now, false);
                    let detail = worker_action_detail(&kind, &first_file, &label);
                    let w = &mut s.workers[wi];
                    w.tools.push(Tool { id: text(v, "id"), kind: kind.clone(), names, started: now, warned: 0 });
                    w.tool_kind = kind;
                    set_worker_detail(w, detail, now);
                    self.update_team_pose(now);
                    return out;
                }
                let s = &mut self.sessions[i];
                if matches!(kind.as_str(), "edit" | "create") {
                    for p in v.get("files").and_then(|f| f.as_array()).into_iter().flatten().filter_map(|x| x.as_str()) { s.files.insert(p.to_lowercase()); }
                }
                if matches!(kind.as_str(), "command" | "test" | "build" | "install" | "server" | "git") { s.commands += 1; }
                if names.is_empty() && !label.is_empty() { names.push(format!("$ {label}")); }
                s.tools.push(Tool { id: text(v, "id"), kind: kind.clone(), names: names.clone(), started: now, warned: 0 });
                s.last_kind = Some((kind.clone(), now));
                let name = names.last().cloned().unwrap_or_default();
                let step = names.len().max(1);
                match &mut self.group {
                    Some(g) if g.kind == kind && (g.pending > 0 || now.duration_since(g.touched) < GROUP_GAP) => {
                        g.count += step;
                        g.pending += 1;
                        g.failed = false;
                        g.name = name;
                        g.touched = now;
                    }
                    g => *g = Some(Group { kind: kind.clone(), name, count: step, pending: 1, failed: false, touched: now }),
                }
                let in_team = session_in_team_mode(&self.sessions[i], now);
                if !in_team {
                    out.extend(self.group.as_ref().map(Group::card));
                    let quiet = self.last_chat.is_none_or(|t| now.duration_since(t) >= CHATTER_GAP);
                    if quiet && self.last_chat_kind != kind {
                        let subject = names.first().map(|n| n.trim_start_matches("$ ").to_string()).unwrap_or_default();
                        let line = self.pick(start_line(&kind, &subject), &subject);
                        if !line.is_empty() {
                            out.push(Out::Say(line, false));
                            self.last_chat = Some(now);
                            self.last_chat_kind = kind;
                        }
                    }
                }
            }
            "tool_end" => {
                let Some(i) = self.sessions.iter().position(|s| s.id == id) else { return out };
                let ok = text(v, "status") != "error";
                let tid = text(v, "id");
                let worker_id = text(v, "worker");
                let is_subagent = !worker_id.is_empty() && self.sessions[i].app != "Claude Code";
                if is_subagent {
                    let s = &mut self.sessions[i];
                    s.beat = now;
                    let Some(wi) = s.workers.iter().position(|w| w.id == worker_id) else { return out };
                    let w = &mut s.workers[wi];
                    w.beat = now;
                    let removed = if tid.is_empty() {
                        w.tools.pop()
                    } else {
                        w.tools.iter().position(|t| t.id == tid).map(|p| w.tools.remove(p))
                    };
                    if removed.is_none() && !tid.is_empty() && !w.tools.is_empty() {
                        return out;
                    }
                    if let Some(last) = w.tools.last() {
                        w.tool_kind = last.kind.clone();
                    }
                    if ok {
                        s.streak = 0;
                    } else {
                        s.errors += 1;
                        s.streak += 1;
                        if s.streak >= 3 && s.streak % 3 == 0 {
                            out.push(Out::React("error"));
                            out.push(Out::Say(format!("Já é o {}º erro seguido. Acho que vale você dar uma olhada.", s.streak), true));
                            out.push(Out::Sound);
                        }
                    }
                    self.update_team_pose(now);
                    return out;
                }
                let s = &mut self.sessions[i];
                s.beat = now;
                let Some(t) = s.tools.iter().position(|t| t.id == tid).map(|p| s.tools.remove(p)) else { return out };
                s.last_kind = Some((t.kind.clone(), now));
                if t.kind == "test" { s.tests = Some(ok); }
                if ok { s.streak = 0; } else { s.errors += 1; s.streak += 1; }
                let streak = s.streak;
                match &mut self.group {
                    Some(g) if g.kind == t.kind => {
                        g.pending = g.pending.saturating_sub(1);
                        g.touched = now;
                        if !ok { g.failed = true; g.name = t.names.last().cloned().unwrap_or_default(); }
                        out.push(g.card());
                    }
                    // terminou algo de outro tipo: so interrompe a linha atual se deu erro
                    _ if !ok => out.push(Out::Card { kind: t.kind.clone(), name: t.names.last().cloned().unwrap_or_default(), count: 1, status: "error" }),
                    _ => {}
                }
                let took = now.duration_since(t.started);
                if !ok {
                    out.push(Out::React("error"));
                    if streak >= 3 && streak % 3 == 0 {
                        out.push(Out::Say(format!("Já é o {streak}º erro seguido. Acho que vale você dar uma olhada."), true));
                        out.push(Out::Sound);
                    } else if t.kind == "test" {
                        out.push(Out::Say(self.pick(&["Os testes falharam. Vou ver o que houve.", "Ih, teste vermelho."], ""), true));
                    } else if t.kind == "build" {
                        out.push(Out::Say(self.pick(&["A build quebrou. Deixa eu ver.", "Não compilou ainda."], ""), true));
                    }
                } else if t.kind == "test" {
                    out.push(Out::React("success"));
                    out.push(Out::Say(self.pick(&["Os testes passaram!", "Tudo verde!"], ""), true));
                } else if t.kind == "build" && took > Duration::from_secs(5) {
                    out.push(Out::React("success"));
                    out.push(Out::Say(format!("Compilou em {}!", spoken(took.as_secs())), false));
                }
            }
            "ask" => {
                let i = self.session(&id, &project, &app, now);
                let request = text(v, "request");
                if request.is_empty() || self.asks.iter().any(|a| a.request == request) || self.asks.len() >= 8 { return out; }
                let can_reply = v.get("can_reply").and_then(|b| b.as_bool()).unwrap_or(false) && !text(v, "token").is_empty();
                let is_claude = self.sessions[i].app == "Claude Code";
                let (worker_id, worker_name) = if is_claude {
                    (String::new(), String::new())
                } else {
                    let wid = text(v, "worker");
                    let raw_wname = text(v, "worker_name");
                    if !wid.is_empty() && wid.len() <= 128 {
                        let waiting = self.waiting_worker_ids(&id);
                        let s = &mut self.sessions[i];
                        expire_session_holds(s, now, &waiting);
                        s.inter_wave_until = None;
                        let wi = ensure_worker(s, &wid, &raw_wname, now, false);
                        let wname = s.workers[wi].name.clone();
                        (wid, wname)
                    } else if !raw_wname.is_empty() {
                        (String::new(), clean_worker_name(&raw_wname))
                    } else {
                        (String::new(), String::new())
                    }
                };
                let was_empty = self.asks.is_empty();
                self.asks.push_back(Ask {
                    session: id,
                    request,
                    token: text(v, "token"),
                    action: visible(&text(v, "action")),
                    detail: visible(&text(v, "detail")),
                    can_reply,
                    app,
                    worker_name,
                    worker_id,
                    from,
                    reminded: now,
                    expires: v.get("expires").and_then(|e| e.as_u64()).map(|e| now + Duration::from_secs(e.min(3600))),
                });
                let should_beep = if is_claude {
                    true
                } else {
                    was_empty || self.last_ask_sound.is_none_or(|t| now.saturating_duration_since(t) >= ASK_SOUND_GAP)
                };
                if should_beep {
                    self.last_ask_sound = Some(now);
                    out.push(Out::Sound);
                }
                self.update_team_pose(now);
            }
            "answered" => {
                let request = text(v, "request");
                self.asks.retain(|a| a.request != request);
                if let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) { s.beat = now; }
                self.update_team_pose(now);
            }
            "end" => {
                self.asks.retain(|a| a.session != id);
                let Some(i) = self.sessions.iter().position(|s| s.id == id) else { return out };
                let s = self.sessions.remove(i);
                self.last_chat_kind.clear();
                let secs = now.duration_since(s.started).as_secs();
                out.push(Out::Finished { secs, files: s.files.len(), commands: s.commands, errors: s.errors });
                match text(v, "status").as_str() {
                    "ok" => {
                        out.push(Out::React(if secs >= 60 || !s.files.is_empty() || !s.workers.is_empty() { "celebrating" } else { "success" }));
                        let is_claude = s.app == "Claude Code";
                        let suppress = if is_claude {
                            false
                        } else {
                            let already_said = v.get("already_said").and_then(|b| b.as_bool()).unwrap_or(false);
                            let spoke = self.spoke_recently(now, s.started);
                            let trivial = secs < 20 && s.errors == 0 && s.files.is_empty() && s.workers.is_empty();
                            already_said || spoke || trivial
                        };
                        if !suppress {
                            out.push(Out::Say(summary(&s, secs), true));
                        }
                        if secs >= 30 { out.push(Out::Sound); }
                    }
                    "error" => {
                        out.push(Out::React("error"));
                        out.push(Out::Say(format!("Travei depois de {}. Dá uma olhada no {}.", spoken(secs), s.app), true));
                        out.push(Out::Sound);
                    }
                    _ => out.push(Out::Say("Beleza, parei por aqui.".into(), false)),
                }
                self.update_team_pose(now);
            }
            _ => {}
        }
        out
    }

    /// Avisos por tempo: comando demorado, pedido esquecido, holds de equipe e sessao perdida.
    pub fn tick(&mut self, now: Instant) -> Vec<Out> {
        let mut out = Vec::new();
        let lost: Vec<String> = self.sessions.iter().filter(|s| {
            let limit = if s.app != "Claude Code" {
                LOST_AFTER
            } else if s.tools.is_empty() {
                LOST_QUIET
            } else {
                LOST_QUIET_TOOL
            };
            now.duration_since(s.beat) > limit
        }).map(|s| s.id.clone()).collect();
        if !lost.is_empty() {
            self.sessions.retain(|s| !lost.contains(&s.id));
            self.asks.retain(|a| !lost.contains(&a.session));
        }
        self.asks.retain(|a| a.expires.is_none_or(|e| now < e));
        for i in 0..self.sessions.len() {
            let sid = self.sessions[i].id.clone();
            let waiting = self.waiting_worker_ids(&sid);
            expire_session_holds(&mut self.sessions[i], now, &waiting);
        }
        const MARKS: [u64; 4] = [120, 300, 600, 1200];
        for t in self.sessions.iter_mut().flat_map(|s| s.tools.iter_mut()) {
            if matches!(t.kind.as_str(), "server" | "delegate" | "think") { continue; }
            if t.warned < MARKS.len() && now.duration_since(t.started).as_secs() >= MARKS[t.warned] {
                if self.asks.is_empty() {
                    let what = t.names.first().map(|n| n.trim_start_matches("$ ").to_string()).unwrap_or_else(|| "isso".into());
                    out.push(Out::Say(format!("{what} já tá rodando há {} min.", MARKS[t.warned] / 60), true));
                }
                t.warned += 1;
            }
        }
        if let Some(a) = self.asks.front_mut() {
            if now.duration_since(a.reminded) >= REMIND_EVERY {
                a.reminded = now;
                self.last_ask_sound = Some(now);
                out.push(Out::Sound);
            }
        }
        self.update_team_pose(now);
        out
    }

    /// Visao estruturada da equipe ativa (None quando nenhuma sessao OpenCode esta em modo equipe).
    pub fn team_view(&self, now: Instant, max_rows: usize) -> Option<TeamView> {
        let s = self.sessions.iter()
            .filter(|s| session_in_team_mode(s, now))
            .max_by_key(|s| {
                let has_ask = self.asks.iter().any(|a| a.session == s.id);
                let has_workers = s.workers.iter().any(|w| w.status == WorkerStatus::Active || worker_is_holding(w, now));
                (has_ask, has_workers, s.beat)
            })?;

        let is_waiting = |w: &Worker| self.asks.iter().any(|a| a.session == s.id && !a.worker_id.is_empty() && a.worker_id == w.id);

        let mut active = 0usize;
        let mut done_ok = 0usize;
        let mut done_err = 0usize;
        let mut dots = Vec::with_capacity(s.workers.len());
        let mut any_active_or_holding = false;

        for w in &s.workers {
            let waiting = is_waiting(w);
            match w.status {
                WorkerStatus::Active => {
                    active += 1;
                    any_active_or_holding = true;
                    dots.push(if waiting { DotState::Waiting } else { DotState::Active });
                }
                WorkerStatus::DoneOk { .. } => {
                    done_ok += 1;
                    if worker_is_holding(w, now) { any_active_or_holding = true; }
                    dots.push(if waiting { DotState::Waiting } else { DotState::Ok });
                }
                WorkerStatus::DoneError { .. } => {
                    done_err += 1;
                    if worker_is_holding(w, now) { any_active_or_holding = true; }
                    dots.push(if waiting { DotState::Waiting } else { DotState::Error });
                }
            }
        }

        let inter_wave = !any_active_or_holding && s.inter_wave_until.is_some_and(|until| now < until);

        let mut rows = Vec::new();
        let mut shown_active = 0usize;
        let mut shown_done = 0usize;

        if !inter_wave && max_rows > 0 {
            let mut candidates: Vec<(u8, usize, usize, &Worker, WorkerPhase)> = Vec::new();
            for w in &s.workers {
                let waiting = is_waiting(w);
                let holding = worker_is_holding(w, now);
                if w.status != WorkerStatus::Active && !holding && !waiting {
                    continue;
                }
                let phase = if waiting {
                    WorkerPhase::Waiting
                } else {
                    match w.status {
                        WorkerStatus::Active => {
                            if now.saturating_duration_since(w.entered_at) < WORKER_ENTER_HOLD {
                                WorkerPhase::Entering
                            } else {
                                WorkerPhase::Working
                            }
                        }
                        WorkerStatus::DoneOk { .. } => WorkerPhase::DoneOk,
                        WorkerStatus::DoneError { .. } => WorkerPhase::DoneError,
                    }
                };
                let (tier, sub_key) = match phase {
                    WorkerPhase::Waiting => {
                        let ask_pos = self.asks.iter()
                            .position(|a| a.session == s.id && a.worker_id == w.id)
                            .unwrap_or(usize::MAX);
                        (0, ask_pos)
                    }
                    WorkerPhase::DoneError => (1, w.slot.unwrap_or(usize::MAX)),
                    WorkerPhase::Entering | WorkerPhase::Working | WorkerPhase::DoneOk => {
                        if let Some(slot) = w.slot {
                            (2, slot)
                        } else if w.status == WorkerStatus::Active {
                            (3, w.order)
                        } else {
                            (4, w.order)
                        }
                    }
                };
                candidates.push((tier, sub_key, w.order, w, phase));
            }
            candidates.sort_by_key(|(tier, sub, order, _, _)| (*tier, *sub, *order));

            for (_, _, _, w, phase) in candidates.into_iter().take(max_rows) {
                if w.status == WorkerStatus::Active {
                    shown_active += 1;
                } else {
                    shown_done += 1;
                }
                let action = match &w.pending_detail {
                    Some(p) if now.saturating_duration_since(w.detail_updated) >= DETAIL_COALESCE => p.as_str(),
                    _ => w.detail.as_str(),
                };
                let detail = match phase {
                    WorkerPhase::Waiting => "aguardando permissão".to_string(),
                    WorkerPhase::DoneOk => match w.status {
                        WorkerStatus::DoneOk { dur_secs, .. } => format!("concluiu · {}", spoken(dur_secs)),
                        _ => "concluiu".to_string(),
                    },
                    WorkerPhase::DoneError => match w.status {
                        WorkerStatus::DoneError { dur_secs, .. } => format!("falhou · {}", spoken(dur_secs)),
                        _ => "falhou".to_string(),
                    },
                    WorkerPhase::Entering => {
                        if action.is_empty() { "entrou".to_string() } else { format!("entrou · {action}") }
                    }
                    WorkerPhase::Working => {
                        if action.is_empty() { "trabalhando".to_string() } else { action.to_string() }
                    }
                };
                let tool_kind = w.tools.last()
                    .map(|t| t.kind.clone())
                    .filter(|k| !k.is_empty())
                    .unwrap_or_else(|| w.tool_kind.clone());
                rows.push(TeamRow {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    detail,
                    tool_kind,
                    phase,
                });
            }
        }

        let footer = if inter_wave {
            "Orquestrador analisando…".to_string()
        } else if let Some((msg, until)) = &s.ticker {
            if now < *until {
                msg.clone()
            } else {
                team_summary_footer(active.saturating_sub(shown_active), done_ok, done_err, shown_done)
            }
        } else {
            team_summary_footer(active.saturating_sub(shown_active), done_ok, done_err, shown_done)
        };

        let header_status = if self.asks.iter().any(|a| a.session == s.id) {
            "waiting"
        } else if active > 0 || inter_wave {
            "running"
        } else if done_err > 0 {
            "error"
        } else {
            "ok"
        };

        Some(TeamView {
            active,
            done_ok,
            done_err,
            total: s.workers.len(),
            dots,
            rows,
            footer,
            inter_wave,
            header_status,
        })
    }

    /// Pose que o pet deve manter agora (None = sem tarefa, vida normal).
    pub fn reaction(&self, now: Instant) -> Option<&'static str> {
        if !self.asks.is_empty() { return Some("waiting"); }
        if self.sessions.is_empty() { return None; }
        if self.team_mode(now) {
            return Some(match self.team_pose {
                Some((pose, since)) if now.saturating_duration_since(since) < TEAM_POSE_HYSTERESIS => pose,
                Some(_) => self.dominant_team_reaction(now),
                None => "focus",
            });
        }
        if let Some(t) = self.sessions.iter().flat_map(|s| &s.tools).max_by_key(|t| t.started) { return Some(reaction_for(&t.kind)); }
        let last = self.sessions.iter().filter_map(|s| s.last_kind.as_ref()).max_by_key(|(_, at)| *at);
        match last {
            Some((k, at)) if now.duration_since(*at) < LINGER => Some(reaction_for(k)),
            _ => Some("thinking"),
        }
    }

    /// Texto da barrinha: tempo de trabalho, arquivos mexidos, agentes ativos e projetos.
    pub fn pill(&self, now: Instant) -> Option<String> {
        let s = self.sessions.iter().min_by_key(|s| s.started)?;
        let mut t = clock(now.duration_since(s.started));
        let files: usize = self.sessions.iter().map(|s| s.files.len()).sum();
        if files > 0 { t.push_str(&format!("  ·  {}", plural(files, "arquivo", "arquivos"))); }
        let active_workers: usize = self.sessions.iter()
            .filter(|s| s.app != "Claude Code")
            .flat_map(|s| &s.workers)
            .filter(|w| w.status == WorkerStatus::Active)
            .count();
        if active_workers > 0 { t.push_str(&format!("  ·  {}", plural(active_workers, "agente", "agentes"))); }
        if self.sessions.len() > 1 { t.push_str(&format!("  ·  {}", plural(self.sessions.len(), "projeto", "projetos"))); }
        Some(t)
    }

    /// Resposta ao clique enquanto trabalha.
    pub fn progress(&self, now: Instant) -> Option<String> {
        let s = self.sessions.iter().max_by_key(|s| s.beat)?;
        let active_workers = if s.app != "Claude Code" {
            s.workers.iter().filter(|w| w.status == WorkerStatus::Active).count()
        } else {
            0
        };
        let doing = if active_workers > 0 {
            format!("coordenando {}", plural(active_workers, "agente", "agentes"))
        } else {
            match s.tools.last().map(|t| t.kind.as_str()) {
                Some("edit" | "create") => "editando",
                Some("read") => "lendo o código",
                Some("search" | "web") => "pesquisando",
                Some("test") => "rodando os testes",
                Some("build") => "compilando",
                Some("install") => "instalando pacotes",
                Some("delegate") => "esperando um ajudante",
                Some("think") | None => "pensando",
                Some(_) => "rodando um comando",
            }.to_string()
        };
        let mut t = format!("Tô há {} nisso, agora {doing}.", spoken(now.duration_since(s.started).as_secs()));
        if !s.files.is_empty() { t.push_str(&format!(" Mexi em {} até agora.", plural(s.files.len(), "arquivo", "arquivos"))); }
        Some(t)
    }
}

fn team_summary_footer(hidden_active: usize, done_ok: usize, done_err: usize, shown_done: usize) -> String {
    let total_done = done_ok + done_err;
    if hidden_active == 0 && total_done <= shown_done {
        return String::new();
    }
    let mut parts = Vec::new();
    if hidden_active > 0 {
        parts.push(format!("+{hidden_active} {}", if hidden_active == 1 { "ativo" } else { "ativos" }));
    }
    if done_ok > 0 { parts.push(format!("{done_ok} ✓")); }
    if done_err > 0 { parts.push(format!("{done_err} ✗")); }
    parts.join(" · ")
}

fn summary(s: &Session, secs: u64) -> String {
    let mut parts = Vec::new();
    if !s.files.is_empty() { parts.push(format!("mexi em {}", plural(s.files.len(), "arquivo", "arquivos"))); }
    match s.tests {
        Some(true) => parts.push("os testes passaram".into()),
        Some(false) => parts.push("os testes ainda falham".into()),
        None if s.commands > 0 => parts.push(format!("rodei {}", plural(s.commands as usize, "comando", "comandos"))),
        None => {}
    }
    let place = if s.project.is_empty() { String::new() } else { format!(" no {}", s.project) };
    let team = if s.workers.is_empty() { String::new() } else { format!(" com {}", plural(s.workers.len(), "ajudante", "ajudantes")) };
    if parts.is_empty() { format!("Terminei{place}{team}! Levei {}.", spoken(secs)) }
    else { format!("Terminei{place}{team} em {}: {}.", spoken(secs), parts.join(" e ")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn from() -> SocketAddr { "127.0.0.1:5000".parse().unwrap() }
    fn says(o: &[Out]) -> Vec<String> {
        o.iter().filter_map(|x| if let Out::Say(t, _) = x { Some(t.clone()) } else { None }).collect()
    }

    #[test]
    fn never_idles_while_task_is_active() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"a"}), from(), t0);
        // pensamento longo, muito alem dos 30 s que antes devolviam o pet ao ocio
        for s in (10..600).step_by(10) {
            let now = t0 + Duration::from_secs(s);
            t.handle(&json!({"event":"beat","session":"a"}), from(), now);
            t.tick(now);
            assert_eq!(t.reaction(now), Some("thinking"));
        }
        t.handle(&json!({"event":"end","session":"a","status":"ok"}), from(), t0 + Duration::from_secs(601));
        assert_eq!(t.reaction(t0 + Duration::from_secs(601)), None);
    }

    #[test]
    fn lost_session_is_dropped() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"a"}), from(), t0);
        t.handle(&json!({"event":"ask","session":"a","request":"r","token":"x","can_reply":true}), from(), t0);
        t.tick(t0 + Duration::from_secs(46));
        assert!(!t.active() && t.ask().is_none());
    }

    #[test]
    fn parallel_tools_do_not_mix_up() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"tool","session":"a","id":"1","kind":"test","label":"cargo test"}), from(), t0);
        t.handle(&json!({"event":"tool","session":"a","id":"2","kind":"edit","files":["src/a.rs"]}), from(), t0 + Duration::from_millis(5));
        let o = t.handle(&json!({"event":"tool_end","session":"a","id":"2","status":"ok"}), from(), t0 + Duration::from_secs(1));
        assert_eq!(o[0], Out::Card { kind: "edit".into(), name: "a.rs".into(), count: 1, status: "ok" });
        assert_eq!(t.reaction(t0 + Duration::from_secs(9)), Some("testing"));
    }

    #[test]
    fn repeated_actions_become_one_counted_line() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        let mut all = Vec::new();
        for i in 0..5 {
            all.extend(t.handle(&json!({"event":"tool","session":"a","id":i.to_string(),"kind":"read","files":[format!("f{i}.rs")]}), from(), t0));
        }
        assert_eq!(says(&all).len(), 1, "cinco leituras, uma fala so");
        assert_eq!(all.iter().rfind(|o| matches!(o, Out::Card { .. })), Some(&Out::Card { kind: "read".into(), name: "f4.rs".into(), count: 5, status: "running" }));
        let mut end = Vec::new();
        for i in 0..5 { end = t.handle(&json!({"event":"tool_end","session":"a","id":i.to_string(),"status":"ok"}), from(), t0); }
        assert_eq!(end, [Out::Card { kind: "read".into(), name: "f4.rs".into(), count: 5, status: "ok" }]);
        let o = t.handle(&json!({"event":"tool","session":"a","id":"x","kind":"read","files":["z.rs"]}), from(), t0 + Duration::from_secs(20));
        assert!(o.contains(&Out::Card { kind: "read".into(), name: "z.rs".into(), count: 1, status: "running" }));
    }

    #[test]
    fn summary_counts_distinct_files_and_tests() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"a","project":"GoPets"}), from(), t0);
        for (i, f) in ["x/a.rs", "y/a.rs", "x/a.rs"].iter().enumerate() {
            t.handle(&json!({"event":"tool","session":"a","id":i.to_string(),"kind":"edit","files":[f]}), from(), t0);
            t.handle(&json!({"event":"tool_end","session":"a","id":i.to_string(),"status":"ok"}), from(), t0);
        }
        t.handle(&json!({"event":"tool","session":"a","id":"t","kind":"test"}), from(), t0);
        t.handle(&json!({"event":"tool_end","session":"a","id":"t","status":"ok"}), from(), t0);
        let o = t.handle(&json!({"event":"end","session":"a","status":"ok"}), from(), t0 + Duration::from_secs(252));
        assert_eq!(says(&o), ["Terminei no GoPets em 4min12: mexi em 2 arquivos e os testes passaram."]);
    }

    #[test]
    fn warns_on_repeated_errors_and_long_commands() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        let mut last = Vec::new();
        for i in 0..3 {
            t.handle(&json!({"event":"tool","session":"a","id":i.to_string(),"kind":"command","label":"npm run x"}), from(), t0);
            last = t.handle(&json!({"event":"tool_end","session":"a","id":i.to_string(),"status":"error"}), from(), t0);
        }
        assert!(says(&last)[0].contains("3º erro"));
        t.handle(&json!({"event":"tool","session":"a","id":"z","kind":"command","label":"npm run x"}), from(), t0);
        t.handle(&json!({"event":"beat","session":"a"}), from(), t0 + Duration::from_secs(120));
        assert_eq!(says(&t.tick(t0 + Duration::from_secs(121))), ["npm run x já tá rodando há 2 min."]);
        assert!(t.tick(t0 + Duration::from_secs(122)).is_empty());
    }

    #[test]
    fn ask_needs_token_to_be_answerable_and_shows_hidden_chars() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"ask","session":"a","request":"r1","can_reply":true,"detail":"rm x\u{202E}\ny"}), from(), t0);
        let a = t.ask().unwrap();
        assert!(!a.can_reply);
        assert_eq!(a.detail, "rm x\u{FFFD}⏎y");
        assert_eq!(a.worker_name, "");
        assert_eq!(t.reaction(t0), Some("waiting"));
        t.handle(&json!({"event":"answered","session":"a","request":"r1"}), from(), t0);
        assert!(t.ask().is_none());
    }

    #[test]
    fn worker_lifecycle_names_coalescing_and_quiet_subagents() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"root","project":"GoPets"}), from(), t0);

        // worker_start com nome longo (trunca em 18) e fallback "Agente 1"
        let o1 = t.handle(&json!({"event":"worker_start","session":"root","worker":"w1","worker_name":"RevisaoDeArquiteturaLonga"}), from(), t0);
        let o2 = t.handle(&json!({"event":"worker_start","session":"root","worker":"w2"}), from(), t0);
        assert!(o1.is_empty() && o2.is_empty(), "subagentes nao disparam Say/React ao entrar");
        assert!(t.team_mode(t0));

        // Entering dura 1.2s mostrando "entrou"
        let v0 = t.team_view(t0 + Duration::from_millis(200), 3).unwrap();
        assert_eq!(v0.active, 2);
        assert_eq!(v0.total, 2);
        assert_eq!(v0.header_status, "running");
        assert_eq!(v0.rows[0].name.chars().count(), 18);
        assert_eq!(v0.rows[0].phase, WorkerPhase::Entering);
        assert_eq!(v0.rows[0].detail, "entrou");
        assert_eq!(v0.rows[1].name, "Agente 1");

        // Tool durante Entering mostra "entrou · <acao>"
        let ot = t.handle(&json!({"event":"tool","session":"root","worker":"w1","id":"t1","kind":"read","files":["src/auth.rs"]}), from(), t0 + Duration::from_millis(300));
        assert!(ot.is_empty(), "tool de subagente nao emite Card nem Say");
        let v1 = t.team_view(t0 + Duration::from_millis(400), 3).unwrap();
        assert_eq!(v1.rows[0].phase, WorkerPhase::Entering);
        assert_eq!(v1.rows[0].detail, "entrou · lendo auth.rs");

        // Apos 1.2s passa para Working; coalescing (~450ms) segura rajada de atualizacoes
        let t2 = t0 + Duration::from_secs(2);
        t.handle(&json!({"event":"tool","session":"root","worker":"w1","id":"t2","kind":"edit","files":["src/main.rs"]}), from(), t2);
        let v2 = t.team_view(t2, 3).unwrap();
        assert_eq!(v2.rows[0].phase, WorkerPhase::Working);
        assert_eq!(v2.rows[0].detail, "editando main.rs");

        t.handle(&json!({"event":"tool","session":"root","worker":"w1","id":"t3","kind":"test","label":"cargo test"}), from(), t2 + Duration::from_millis(150));
        // Dentro da janela de 450ms mantem texto anterior sem piscar
        assert_eq!(t.team_view(t2 + Duration::from_millis(250), 3).unwrap().rows[0].detail, "editando main.rs");
        // Depois de 450ms aplica o texto pendente
        assert_eq!(t.team_view(t2 + Duration::from_millis(500), 3).unwrap().rows[0].detail, "$ cargo test");

        // Auto-registro via tool (sem worker_start previo)
        t.handle(&json!({"event":"tool","session":"root","worker":"w3","kind":"test"}), from(), t2 + Duration::from_secs(1));
        let v3 = t.team_view(t2 + Duration::from_secs(3), 3).unwrap();
        assert_eq!(v3.rows[2].name, "Agente 2");
        assert_eq!(v3.rows[2].detail, "rodando testes");

        // tool_end individual de subagente nao emite React/Say; apenas no streak de 3 erros
        let e1 = t.handle(&json!({"event":"tool_end","session":"root","worker":"w1","id":"t3","status":"error"}), from(), t2 + Duration::from_secs(3));
        let e2 = t.handle(&json!({"event":"tool_end","session":"root","worker":"w1","id":"t2","status":"error"}), from(), t2 + Duration::from_secs(3));
        assert!(e1.is_empty() && e2.is_empty());
        let e3 = t.handle(&json!({"event":"tool_end","session":"root","worker":"w1","id":"t1","status":"error"}), from(), t2 + Duration::from_secs(3));
        assert!(e3.contains(&Out::React("error")));
        assert!(says(&e3).iter().any(|s| s.contains("3º erro")));
        assert!(e3.contains(&Out::Sound));

        // worker_end nunca emite Say/React
        let we = t.handle(&json!({"event":"worker_end","session":"root","worker":"w2","status":"ok"}), from(), t0 + Duration::from_secs(12));
        assert!(we.is_empty());
        let v4 = t.team_view(t0 + Duration::from_secs(13), 3).unwrap();
        assert_eq!(v4.rows[1].phase, WorkerPhase::DoneOk);
        assert_eq!(v4.rows[1].detail, "concluiu · 12s");
    }

    #[test]
    fn ok_hold_3s_and_in_place_slot_replacement_by_fourth_worker() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"r"}), from(), t0);
        for (id, name) in [("w1", "Auth"), ("w2", "Parser"), ("w3", "Testes"), ("w4", "Docs")] {
            t.handle(&json!({"event":"worker_start","session":"r","worker":id,"worker_name":name}), from(), t0);
        }

        // 3 slots ocupados por Auth, Parser, Testes; Docs e overflow (aparece com max_rows=6)
        let v0 = t.team_view(t0 + Duration::from_secs(2), 3).unwrap();
        let names3: Vec<&str> = v0.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names3, ["Auth", "Parser", "Testes"]);
        assert_eq!(v0.footer, "✦ Docs entrou");
        let v0_expanded = t.team_view(t0 + Duration::from_secs(2), 6).unwrap();
        assert_eq!(v0_expanded.rows.len(), 4);
        assert_eq!(v0_expanded.rows[3].name, "Docs");

        // Parser (slot 1) conclui aos 5s -> segura slot 1 por 3s (ate 8s)
        let t5 = t0 + Duration::from_secs(5);
        t.handle(&json!({"event":"worker_end","session":"r","worker":"w2","status":"ok"}), from(), t5);

        let v_hold = t.team_view(t5 + Duration::from_secs(2), 3).unwrap();
        let hold_names: Vec<&str> = v_hold.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(hold_names, ["Auth", "Parser", "Testes"]);
        assert_eq!(v_hold.rows[1].phase, WorkerPhase::DoneOk);
        assert_eq!(v_hold.rows[1].detail, "concluiu · 5s");

        // Aos 8.1s (hold de 3s expirou): tick promove Docs exatamente para o slot 1 (in-place!)
        let t8 = t5 + Duration::from_millis(3100);
        t.tick(t8);
        let v_after = t.team_view(t8, 3).unwrap();
        let after_names: Vec<&str> = v_after.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(after_names, ["Auth", "Docs", "Testes"], "Docs ocupa o slot 1 no lugar de Parser sem pular linhas");
        assert_eq!(v_after.done_ok, 1);
        assert_eq!(v_after.active, 3);
        assert_eq!(v_after.footer, "1 ✓");
    }

    #[test]
    fn overflow_footer_ticker_on_spawn_and_completion_and_error_elevation() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"r"}), from(), t0);
        for (id, name) in [("w1", "A"), ("w2", "B"), ("w3", "C"), ("w4", "Revisão"), ("w5", "Lint")] {
            t.handle(&json!({"event":"worker_start","session":"r","worker":id,"worker_name":name}), from(), t0);
        }

        // Ticker do ultimo overflow que entrou dura 2.5s
        assert_eq!(t.team_view(t0 + Duration::from_secs(1), 3).unwrap().footer, "✦ Lint entrou");
        // Apos 2.5s cai para resumo compacto "+2 ativos"
        assert_eq!(t.team_view(t0 + Duration::from_secs(3), 3).unwrap().footer, "+2 ativos");

        // Overflow w4 conclui ok -> ticker 2.5s "✓ Revisão concluiu (5s)"
        let t5 = t0 + Duration::from_secs(5);
        t.handle(&json!({"event":"worker_end","session":"r","worker":"w4","status":"ok"}), from(), t5);
        assert_eq!(t.team_view(t5 + Duration::from_secs(1), 3).unwrap().footer, "✓ Revisão concluiu (5s)");
        // Apos 2.5s cai para "+1 ativo · 1 ✓"
        assert_eq!(t.team_view(t5 + Duration::from_secs(3), 3).unwrap().footer, "+1 ativo · 1 ✓");

        // Overflow w5 falha -> ticker "✗ Lint falhou (9s)" e eleva ao topo por 6s
        let t9 = t0 + Duration::from_secs(9);
        t.handle(&json!({"event":"worker_end","session":"r","worker":"w5","status":"error"}), from(), t9);
        let v_err = t.team_view(t9 + Duration::from_secs(1), 3).unwrap();
        assert_eq!(v_err.footer, "✗ Lint falhou (9s)");
        assert_eq!(v_err.rows[0].name, "Lint");
        assert_eq!(v_err.rows[0].phase, WorkerPhase::DoneError);
        assert_eq!(v_err.rows[0].detail, "falhou · 9s");

        // Aos 5s de erro ainda segura no topo; apos 6s sai
        assert_eq!(t.team_view(t9 + Duration::from_secs(5), 3).unwrap().rows[0].name, "Lint");
        t.tick(t9 + Duration::from_secs(6) + Duration::from_millis(100));
        let v_clear = t.team_view(t9 + Duration::from_secs(6) + Duration::from_millis(100), 3).unwrap();
        let names: Vec<&str> = v_clear.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"]);
    }

    #[test]
    fn inter_wave_hold_4s_keeps_card_open_between_waves() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"r"}), from(), t0);
        t.handle(&json!({"event":"worker_start","session":"r","worker":"w1","worker_name":"Alpha"}), from(), t0);

        // Termina aos 5s -> hold DoneOk de 3s (ate 8s) + inter-wave hold de 4s (ate 12s)
        let t5 = t0 + Duration::from_secs(5);
        t.handle(&json!({"event":"worker_end","session":"r","worker":"w1","status":"ok"}), from(), t5);

        // Durante os 3s de hold mostra linha DoneOk
        let v_done = t.team_view(t5 + Duration::from_secs(2), 3).unwrap();
        assert!(!v_done.inter_wave);
        assert_eq!(v_done.header_status, "ok");
        assert_eq!(v_done.rows.len(), 1);

        // Apos os 3s de hold (8.5s), entra em inter-wave por 4s (ate 12s)
        let t8_5 = t5 + Duration::from_millis(3500);
        t.tick(t8_5);
        assert!(t.team_mode(t8_5));
        let v_wave = t.team_view(t8_5, 3).unwrap();
        assert!(v_wave.inter_wave);
        assert_eq!(v_wave.footer, "Orquestrador analisando…");
        assert_eq!(v_wave.header_status, "running");
        assert!(v_wave.rows.is_empty());

        // Se chegar nova onda durante inter-wave, retoma sem fechar
        let t10 = t5 + Duration::from_secs(5);
        t.handle(&json!({"event":"worker_start","session":"r","worker":"w2","worker_name":"Beta"}), from(), t10);
        let v_wave2 = t.team_view(t10, 3).unwrap();
        assert!(!v_wave2.inter_wave);
        assert_eq!(v_wave2.active, 1);
        assert_eq!(v_wave2.rows[0].name, "Beta");

        // Quando a segunda onda terminar e passarem 3s + 4s = 7s sem novos workers, sai do modo equipe
        t.handle(&json!({"event":"worker_end","session":"r","worker":"w2","status":"ok"}), from(), t10 + Duration::from_secs(2));
        let t_expired = t10 + Duration::from_secs(2) + Duration::from_secs(7) + Duration::from_millis(100);
        t.handle(&json!({"event":"beat","session":"r"}), from(), t_expired);
        t.tick(t_expired);
        assert!(!t.team_mode(t_expired));
        assert!(t.team_view(t_expired, 3).is_none());
    }

    #[test]
    fn calm_pose_hysteresis_in_team_mode() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"r"}), from(), t0);
        t.handle(&json!({"event":"worker_start","session":"r","worker":"w1","worker_name":"A"}), from(), t0);
        t.handle(&json!({"event":"worker_start","session":"r","worker":"w2","worker_name":"B"}), from(), t0);
        assert_eq!(t.reaction(t0), Some("focus"));

        // Mudancas rapidas de tools nos primeiros 4s NAO trocam a pose
        t.handle(&json!({"event":"tool","session":"r","worker":"w1","id":"1","kind":"read","files":["a.rs"]}), from(), t0 + Duration::from_secs(1));
        assert_eq!(t.reaction(t0 + Duration::from_secs(1)), Some("focus"));
        t.handle(&json!({"event":"tool","session":"r","worker":"w1","id":"2","kind":"edit","files":["a.rs"]}), from(), t0 + Duration::from_secs(2));
        t.handle(&json!({"event":"tool","session":"r","worker":"w2","id":"3","kind":"edit","files":["b.rs"]}), from(), t0 + Duration::from_secs(2));
        assert_eq!(t.reaction(t0 + Duration::from_secs(4)), Some("focus"));

        // Apos >= 5s muda suavemente para a acao dominante ("editing")
        t.tick(t0 + Duration::from_secs(6));
        assert_eq!(t.reaction(t0 + Duration::from_secs(6)), Some("editing"));

        // Nova mudanca aos 8s (apenas 2s apos trocar) mantem "editing" ate completar 5s de histerese
        t.handle(&json!({"event":"tool","session":"r","worker":"w1","id":"4","kind":"test"}), from(), t0 + Duration::from_secs(8));
        t.handle(&json!({"event":"tool","session":"r","worker":"w2","id":"5","kind":"test"}), from(), t0 + Duration::from_secs(8));
        assert_eq!(t.reaction(t0 + Duration::from_secs(9)), Some("editing"));
        t.tick(t0 + Duration::from_secs(12));
        assert_eq!(t.reaction(t0 + Duration::from_secs(12)), Some("testing"));

        // Pedido de permissao fura a histerese imediatamente -> "waiting"
        t.handle(&json!({"event":"ask","session":"r","worker":"w2","request":"req1","action":"bash","detail":"rm"}), from(), t0 + Duration::from_secs(13));
        assert_eq!(t.reaction(t0 + Duration::from_secs(13)), Some("waiting"));
    }

    #[test]
    fn simultaneous_asks_throttle_sound_and_mark_worker_waiting() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"r"}), from(), t0);
        for (id, name) in [("w1", "A"), ("w2", "B"), ("w3", "C"), ("w4", "Segurança")] {
            t.handle(&json!({"event":"worker_start","session":"r","worker":id,"worker_name":name}), from(), t0);
        }

        // 5 asks quase simultaneos -> so o primeiro toca som
        let o1 = t.handle(&json!({"event":"ask","session":"r","worker":"w4","request":"r1","action":"bash","detail":"cmd1"}), from(), t0 + Duration::from_millis(100));
        let o2 = t.handle(&json!({"event":"ask","session":"r","worker":"w1","request":"r2","action":"bash","detail":"cmd2"}), from(), t0 + Duration::from_millis(200));
        let o3 = t.handle(&json!({"event":"ask","session":"r","worker":"w2","request":"r3","action":"bash","detail":"cmd3"}), from(), t0 + Duration::from_millis(300));
        let o4 = t.handle(&json!({"event":"ask","session":"r","worker":"w3","request":"r4","action":"bash","detail":"cmd4"}), from(), t0 + Duration::from_millis(400));
        assert_eq!(o1, vec![Out::Sound]);
        assert!(o2.is_empty() && o3.is_empty() && o4.is_empty());

        // Ask traz o worker_name resolvido da sessao e eleva o overflow "Segurança" ao topo como Waiting
        assert_eq!(t.ask().unwrap().worker_name, "Segurança");
        let v = t.team_view(t0 + Duration::from_secs(2), 3).unwrap();
        assert_eq!(v.header_status, "waiting");
        assert_eq!(v.rows[0].name, "Segurança");
        assert_eq!(v.rows[0].phase, WorkerPhase::Waiting);
        assert_eq!(v.rows[0].detail, "aguardando permissão");
        assert!(v.dots.contains(&DotState::Waiting));

        // Outro ask depois de >= 4s pode tocar som novamente
        let o5 = t.handle(&json!({"event":"ask","session":"r","worker":"w1","request":"r5","action":"bash","detail":"cmd5"}), from(), t0 + Duration::from_secs(5));
        assert_eq!(o5, vec![Out::Sound]);
    }

    #[test]
    fn end_suppresses_generic_summary_when_agent_spoke_or_already_said() {
        // 1. already_said: true suprime resumo generico mas mantem Finished + React + Sound (>=30s)
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"a","project":"GoPets"}), from(), t0);
        t.handle(&json!({"event":"tool","session":"a","id":"1","kind":"edit","files":["src/a.rs"]}), from(), t0);
        t.handle(&json!({"event":"tool_end","session":"a","id":"1","status":"ok"}), from(), t0);
        let o = t.handle(&json!({"event":"end","session":"a","status":"ok","already_said":true}), from(), t0 + Duration::from_secs(45));
        assert!(says(&o).is_empty());
        assert!(o.iter().any(|x| matches!(x, Out::Finished { secs: 45, files: 1, .. })));
        assert!(o.contains(&Out::React("celebrating")));
        assert!(o.contains(&Out::Sound));

        // 2. note_agent_say recente (<=25s) tambem suprime resumo generico
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"b","project":"GoPets"}), from(), t0);
        t.handle(&json!({"event":"tool","session":"b","id":"1","kind":"edit","files":["src/b.rs"]}), from(), t0);
        t.note_agent_say(t0 + Duration::from_secs(40));
        let o = t.handle(&json!({"event":"end","session":"b","status":"ok"}), from(), t0 + Duration::from_secs(50));
        assert!(says(&o).is_empty());
        assert!(o.contains(&Out::Sound));

        // 3. Tarefa trivial curta (<20s, sem arquivos/erros/workers) suprime resumo generico
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"c"}), from(), t0);
        let o = t.handle(&json!({"event":"end","session":"c","status":"ok"}), from(), t0 + Duration::from_secs(8));
        assert!(says(&o).is_empty());
        assert!(o.contains(&Out::React("success")));

        // 4. Fallback com workers inclui contagem de ajudantes quando o agente nao falou
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"d","project":"GoPets"}), from(), t0);
        for i in 0..6 {
            t.handle(&json!({"event":"worker_start","session":"d","worker":format!("w{i}")}), from(), t0);
            t.handle(&json!({"event":"worker_end","session":"d","worker":format!("w{i}"),"status":"ok"}), from(), t0 + Duration::from_secs(10));
        }
        let o = t.handle(&json!({"event":"end","session":"d","status":"ok"}), from(), t0 + Duration::from_secs(40));
        assert_eq!(says(&o).len(), 1);
        assert!(says(&o)[0].contains("6 ajudantes"), "got: {}", says(&o)[0]);
    }

    #[test]
    fn pill_separates_team_agents_from_multiple_projects() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"p1","project":"App1"}), from(), t0);
        for i in 0..4 {
            t.handle(&json!({"event":"worker_start","session":"p1","worker":format!("w{i}")}), from(), t0);
        }
        let p_team = t.pill(t0 + Duration::from_secs(5)).unwrap();
        assert!(p_team.contains("4 agentes"), "pill: {p_team}");
        assert!(!p_team.contains("projetos"), "pill: {p_team}");

        // Segunda sessao raiz independente mostra "2 projetos"
        t.handle(&json!({"event":"start","session":"p2","project":"App2"}), from(), t0 + Duration::from_secs(5));
        let p_both = t.pill(t0 + Duration::from_secs(10)).unwrap();
        assert!(p_both.contains("4 agentes"), "pill: {p_both}");
        assert!(p_both.contains("2 projetos"), "pill: {p_both}");
    }

    #[test]
    fn claude_code_never_enters_team_mode_or_suppresses_end_summary() {
        let (mut t, t0) = (Tracker::default(), Instant::now());
        t.handle(&json!({"event":"start","session":"cc","project":"GoPets","app":"Claude Code"}), from(), t0);
        t.handle(&json!({"event":"worker_start","session":"cc","worker":"w1","worker_name":"Sub","app":"Claude Code"}), from(), t0);
        assert!(!t.team_mode(t0));
        assert!(t.team_view(t0, 3).is_none());

        // Mesmo com already_said: true, note_agent_say e secs < 20, Claude Code mantem resumo padrao
        t.note_agent_say(t0 + Duration::from_secs(5));
        let o = t.handle(&json!({"event":"end","session":"cc","status":"ok","app":"Claude Code","already_said":true}), from(), t0 + Duration::from_secs(10));
        assert_eq!(says(&o), ["Terminei no GoPets! Levei 10s."]);
    }
}
