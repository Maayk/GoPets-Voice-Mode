#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]

mod agent;
mod behavior;
mod claude;
mod life;
mod pet;
mod render;
mod settings;
mod stats;
mod ui;
mod voice_options;

use behavior::Behavior;
use life::LifeState;
use pet::{gaze_index, Animator, PetPackage};
use render::{plan_ask, plan_ask_with_worker, plan_bubble, AskAnim, AskButton, AskPlan, Pill, BubbleAnim, Canvas, Layout, LayeredSurface, MotionText, SideWing, VoiceBar, VoiceButton, VoiceSwitchButton, VoiceSwitchCard, ACTIVITY_HOLD_MS, ACTIVITY_IN_MS, ACTIVITY_OUT_MS, BUBBLE_EXIT_MS, BUBBLE_HOLD_MS, BUBBLE_TYPE_DELAY_MS};
use settings::Settings;
use stats::Stats;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::net::UdpSocket;
use std::ptr;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM, ERROR_ALREADY_EXISTS,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, RGBQUAD,
};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: &str = "GoPetsWindowClass";
const WINDOW_TITLE: &str = "GoPets";
const TIMER_TICK: usize = 1;
const WM_TRAY: u32 = WM_APP + 100;
const TRAY_ID: u32 = 1;
const WALK_SPEED: f32 = 78.0;
const TALK: [(&str, &str); 3] = [("all", "Narrar o trabalho"), ("alerts", "Só avisos importantes"), ("off", "Ficar quieto")];
const VOICES: [(&str, &str); 12] = [
    ("Aoede", "Aoede (leve · F)"),
    ("Kore", "Kore (firme · F)"),
    ("Zephyr", "Zephyr (brilhante · F)"),
    ("Leda", "Leda (jovem · F)"),
    ("Sulafat", "Sulafat (calorosa · F)"),
    ("Despina", "Despina (suave · F)"),
    ("Puck", "Puck (animado · M)"),
    ("Fenrir", "Fenrir (intenso · M)"),
    ("Charon", "Charon (grave · M)"),
    ("Orus", "Orus (sério · M)"),
    ("Algenib", "Algenib (rouco · M)"),
    ("Umbriel", "Umbriel (tranquilo · M)"),
];
const VOICE_MODELS: [(&str, &str); 5] = [
    ("gemini-4-live", "Gemini 4 Live"),
    ("gemini-live-1", "Gemini Live 1"),
    ("gemini-3.1-flash-live-preview", "Gemini 3.1 Flash Live"),
    ("gemini-3.8-live", "Gemini 3.8 Live"),
    ("gemini-2.5-flash-native-audio-preview-12-2025", "Gemini 2.5 Native Audio (Affective)"),
];
const REMINDERS: [u64; 4] = [5, 15, 30, 60];
const VOICE_STALE_AFTER: Duration = Duration::from_secs(18);
const VOICE_SWITCH_TIMEOUT: Duration = Duration::from_secs(20);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Tempo minimo na tela antes de aceitar clique num pedido (evita aprovar sem querer).
const ASK_ARM: Duration = Duration::from_millis(700);
/// Debounce antes de recolher o cartao de equipe expandido quando o cursor sai.
const TEAM_COLLAPSE_DEBOUNCE: Duration = Duration::from_millis(350);
/// Limite de falas enfileiradas para nao acumular comentarios velhos.
const BUBBLE_QUEUE_MAX: usize = 3;

fn pet_dirs() -> Vec<std::path::PathBuf> {
    let app = settings::pets_dir();
    let mut dirs = vec![app.clone()];
    if let Some(portable) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("pets"))) {
        if portable != app { dirs.push(portable); }
    }
    dirs
}

fn find_pet_dir(id: &str) -> Option<std::path::PathBuf> {
    for base in pet_dirs() {
        let dir = base.join(id);
        if dir.join("pet.json").is_file() { return Some(dir); }
    }
    None
}

fn load_pet(id: &str) -> Result<PetPackage, String> {
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
        return Err("id de pet invalido".to_string());
    }
    match find_pet_dir(id) {
        Some(dir) => PetPackage::load_dir(&dir),
        None => Err(format!("pet '{id}' nao encontrado em {:?}", pet_dirs())),
    }
}
const SCALES: [f32; 5] = [0.75, 1.0, 1.25, 1.5, 2.0];
const UDP_ADDR: &str = "127.0.0.1:49873";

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

fn clamp_to_work(x: &mut i32, y: &mut i32, w: i32, h: i32) {
    let r = work_area();
    *x = (*x).clamp(r.left, (r.right - w).max(r.left));
    *y = (*y).clamp(r.top, (r.bottom - h).max(r.top));
}

fn sanitize_speech(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    line.chars().take(140).collect()
}

/// Acrescenta o vocativo configurado antes da pontuação final (ex.: "Pronto!" -> "Pronto, Alex!").
/// Se o título estiver vazio ou já aparecer na mensagem, não altera nada.
fn with_title(msg: &str, title: &str) -> String {
    let title = title.trim();
    if title.is_empty() { return msg.to_string(); }
    if msg.to_lowercase().contains(&title.to_lowercase()) { return msg.to_string(); }
    let trimmed = msg.trim_end();
    let base_end = trimmed.trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | '…' | ',' | ';' | ':')).trim_end();
    if base_end.is_empty() { return msg.to_string(); }
    let punct: String = trimmed[base_end.len()..].chars().filter(|c| !matches!(c, ',' | ';' | ':')).collect();
    let punct = if punct.is_empty() { "!".to_string() } else { punct };
    format!("{base_end}, {title}{punct}")
}

struct DragState {
    press_cursor: POINT,
    press_win: (i32, i32),
    moved: bool,
}

struct ActivityState {
    kind: String,
    name: String,
    count: usize,
    status: String,
    started: Instant,
    updated: Instant,
    status_changed: Instant,
    plan: Option<render::ActivityPlan>,
    size: BubbleAnim,
    last_frame: Instant,
}

impl ActivityState {
    fn signature(&self) -> String { format!("{}:{}:{}:{}", self.kind, self.count, self.status, self.name) }
    fn anim_active(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32() * 1000.0;
        let remaining = ACTIVITY_HOLD_MS + ACTIVITY_OUT_MS - now.saturating_duration_since(self.updated).as_secs_f32() * 1000.0;
        let growing = self.plan.as_ref().is_some_and(|pl| (pl.w as f32 - self.size.cur_w).abs() > 0.4 || (pl.h as f32 - self.size.cur_h).abs() > 0.4);
        let pulse = now.saturating_duration_since(self.status_changed).as_secs_f32() * 1000.0 < 400.0;
        growing || elapsed < ACTIVITY_IN_MS + 250.0 || remaining < ACTIVITY_OUT_MS + 25.0 || pulse
    }
}

struct TeamState {
    plan: Option<render::TeamPlan>,
    sig: String,
    pulse_sig: String,
    continuous_anim: bool,
    started: Instant,
    updated: Instant,
    closing_at: Option<Instant>,
    pulse_at: Instant,
    size: BubbleAnim,
    last_frame: Instant,
    expanded: bool,
    hover_left_at: Option<Instant>,
}

impl TeamState {
    fn remaining_ms(&self, now: Instant) -> f32 {
        match self.closing_at {
            Some(at) => (ACTIVITY_OUT_MS - now.saturating_duration_since(at).as_secs_f32() * 1000.0).max(0.0),
            None => ACTIVITY_HOLD_MS + ACTIVITY_OUT_MS,
        }
    }

    fn anim_active(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.started).as_secs_f32() * 1000.0;
        let growing = self.plan.as_ref().is_some_and(|pl| {
            (pl.w as f32 - self.size.cur_w).abs() > 0.4
                || (pl.h as f32 - self.size.cur_h).abs() > 0.4
                || self.size.vel_w.abs() > 0.4
                || self.size.vel_h.abs() > 0.4
        });
        let pulse = now.saturating_duration_since(self.pulse_at).as_secs_f32() * 1000.0 < 400.0;
        growing || elapsed < ACTIVITY_IN_MS + 250.0 || self.closing_at.is_some() || pulse
    }
}

fn map_team_dot(d: agent::DotState) -> render::TeamDot {
    match d {
        agent::DotState::Active => render::TeamDot::Active,
        agent::DotState::Ok => render::TeamDot::Ok,
        agent::DotState::Error => render::TeamDot::Error,
        agent::DotState::Waiting => render::TeamDot::Waiting,
    }
}

fn map_team_row_kind(p: agent::WorkerPhase) -> render::TeamRowKind {
    match p {
        agent::WorkerPhase::Entering => render::TeamRowKind::Entering,
        agent::WorkerPhase::Working => render::TeamRowKind::Working,
        agent::WorkerPhase::Waiting => render::TeamRowKind::Waiting,
        agent::WorkerPhase::DoneOk => render::TeamRowKind::DoneOk,
        agent::WorkerPhase::DoneError => render::TeamRowKind::DoneError,
    }
}

fn worker_row_icon(phase: agent::WorkerPhase, tool_kind: &str) -> String {
    match phase {
        agent::WorkerPhase::DoneOk => "ok".into(),
        agent::WorkerPhase::DoneError => "error".into(),
        agent::WorkerPhase::Waiting => "shield".into(),
        agent::WorkerPhase::Entering => if tool_kind.is_empty() { "delegate".into() } else { tool_kind.to_string() },
        agent::WorkerPhase::Working => if tool_kind.is_empty() { "delegate".into() } else { tool_kind.to_string() },
    }
}

fn team_card_spec(view: &agent::TeamView, hovered_row: Option<usize>) -> render::TeamCardSpec {
    let title = if view.header_status == "waiting" {
        "Equipe · aguardando".to_string()
    } else if view.active == 1 {
        "Equipe · 1 ativo".to_string()
    } else if view.active > 1 {
        format!("Equipe · {} ativos", view.active)
    } else if view.inter_wave {
        "Equipe concluiu".to_string()
    } else if view.header_status == "error" {
        "Equipe · falha".to_string()
    } else {
        "Equipe concluiu".to_string()
    };
    render::TeamCardSpec {
        title,
        status: view.header_status,
        dots: view.dots.iter().copied().map(map_team_dot).collect(),
        done_count: view.done_ok + view.done_err,
        total_count: view.total,
        rows: view.rows.iter().map(|r| render::TeamRowSpec {
            name: r.name.clone(),
            detail: r.detail.clone(),
            icon: worker_row_icon(r.phase, &r.tool_kind),
            kind: map_team_row_kind(r.phase),
        }).collect(),
        footer: view.footer.clone(),
        hovered_row,
    }
}

fn team_pulse_sig(view: &agent::TeamView) -> String {
    let phases: Vec<(&str, agent::WorkerPhase)> = view.rows.iter().map(|r| (r.id.as_str(), r.phase)).collect();
    format!("{}:{:?}:{:?}", view.header_status, view.dots, phases)
}

fn team_has_continuous_anim(view: &agent::TeamView) -> bool {
    view.header_status == "running"
        || view.dots.iter().any(|d| matches!(d, agent::DotState::Active | agent::DotState::Waiting))
        || view.rows.iter().any(|r| matches!(r.phase, agent::WorkerPhase::Entering | agent::WorkerPhase::Waiting))
}

/// Servidor local que o agente ligou; uma thread confere de tempos em tempos se a porta responde.
struct Server { port: u16, up: bool }

#[derive(Debug, Clone)]
struct VoiceSessionEntry {
    id: String,
    title: String,
    project: String,
}

/// Estado da ponte de chamada de voz full-duplex (Gemini Live API <-> OpenCode).
struct VoiceState {
    child: Option<std::process::Child>,
    peer: Option<std::net::SocketAddr>,
    status: String,
    session_id: String,
    session_title: String,
    project: String,
    pinned: bool,
    wake_only: bool,
    sessions: Vec<VoiceSessionEntry>,
    level: f32,
    pause_until: Option<u64>,
    last_seen: Instant,
}

impl VoiceState {
    fn new(now: Instant) -> Self {
        Self {
            child: None,
            peer: None,
            status: "off".into(),
            session_id: String::new(),
            session_title: String::new(),
            project: String::new(),
            pinned: false,
            wake_only: false,
            sessions: Vec::new(),
            level: 0.0,
            pause_until: None,
            last_seen: now,
        }
    }

    fn active(&self) -> bool {
        self.status != "off" || self.child.is_some()
    }

    fn bar_label(&self) -> String {
        if self.status == "paused" {
            if let Some(until) = self.pause_until {
                if until > 0 {
                    let now_s = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let rem = until.saturating_sub(now_s);
                    return format!("{:02}:{:02}", rem / 60, rem % 60);
                }
            }
            return "até retomar".into();
        }
        if self.wake_only {
            return "Só pelo nome".into();
        }
        if !self.session_title.trim().is_empty() {
            self.session_title.clone()
        } else {
            self.project.clone()
        }
    }
}

fn find_voice_bridge() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.join("voice"));
            if let Some(parent) = dir.parent().and_then(|p| p.parent()) {
                roots.push(parent.join("voice"));
            }
        }
    }
    roots.push(settings::voice_dir());
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.join("voice"));
    }
    for dir in roots {
        let script = dir.join("voice_call.py");
        if !script.is_file() { continue; }
        let venv_pyw = dir.join(".venv").join("Scripts").join("pythonw.exe");
        let venv_py = dir.join(".venv").join("Scripts").join("python.exe");
        let python = if venv_py.is_file() {
            venv_py
        } else if venv_pyw.is_file() {
            venv_pyw
        } else {
            std::path::PathBuf::from("python")
        };
        return Some((python, script));
    }
    None
}

struct AskView { request: String, more: usize, worker_name: String, plan: AskPlan, since: Instant, anim: AskAnim, closing: Option<Instant>, last_frame: Instant }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueAction {
    ShowNow,
    Queued,
    Dropped,
}

fn enqueue_bubble(
    queue: &mut VecDeque<(String, bool)>,
    active_urgent: Option<bool>,
    asking: bool,
    clean: String,
    urgent: bool,
    force_preempt_urgent: bool,
) -> QueueAction {
    if clean.is_empty() { return QueueAction::Dropped; }
    if urgent {
        // fala prioritaria (gopets_say / alerta / usuario): descarta chatter nao-urgente enfileirado
        queue.retain(|(_, u)| *u);
        let can_preempt = !asking && match active_urgent {
            None => true,
            Some(is_urgent) => !is_urgent || force_preempt_urgent,
        };
        if can_preempt {
            return QueueAction::ShowNow;
        }
        if queue.back().is_some_and(|(t, _)| t == &clean) {
            return QueueAction::Dropped;
        }
        while queue.len() >= BUBBLE_QUEUE_MAX {
            queue.pop_front();
        }
        queue.push_back((clean, true));
        QueueAction::Queued
    } else {
        if !asking && active_urgent.is_none() && queue.is_empty() {
            return QueueAction::ShowNow;
        }
        if queue.len() >= BUBBLE_QUEUE_MAX || queue.back().is_some_and(|(t, _)| t == &clean) {
            return QueueAction::Dropped;
        }
        queue.push_back((clean, false));
        QueueAction::Queued
    }
}

struct BubbleState {
    text: String,
    urgent: bool,
    plan: MotionText,
    started: Instant,
    last_frame: Instant,
    total_ms: f32,
    anim_end_ms: f32,
    size: BubbleAnim,
}

struct App {
    hwnd: HWND,
    tray: NOTIFYICONDATAW,
    hicon: HICON,
    settings: Settings,
    pet: PetPackage,
    animator: Animator,
    layout: Layout,
    canvas: Canvas,
    surface: LayeredSurface,
    dpi_scale: f32,
    win_x: i32,
    win_y: i32,
    pos_dirty: bool,
    bubble: Option<BubbleState>,
    bubble_queue: VecDeque<(String, bool)>,
    auto_at: Instant,
    auto_until: Option<Instant>,
    dragging: Option<DragState>,
    last_cursor: POINT,
    last_cursor_move: Instant,
    gaze_index: u8,
    auto_glance_index: u8,
    glance_until: Option<Instant>,
    next_glance_at: Instant,
    rng_state: u64,
    last_cell: Option<(u32, u32)>,
    last_bubble: Option<String>,
    last_activity: Option<String>,
    last_team: Option<String>,
    activity: Option<ActivityState>,
    team: Option<TeamState>,
    /// 1 = cartao de atividade/equipe a vista, 0 = recolhido por causa de um pedido
    act_show: f32,
    click_through: bool,
    dirty: bool,
    quit_requested: bool,
    udp: Option<std::rc::Rc<UdpSocket>>,
    menu_pets: Vec<String>,
    behavior: Behavior,
    life: LifeState,
    life_last_tick: Instant,
    life_save_at: Instant,
    agent_active_until: Instant,
    tracker: agent::Tracker,
    working: bool,
    pose_until: Instant,
    ask: Option<AskView>,
    pressed_ask: Option<String>,
    pill: Option<Pill>,
    pill_frame: Instant,
    voice_bar: Option<VoiceBar>,
    voice_bar_started: Instant,
    voice_bar_frame: Instant,
    pressed_voice: Option<VoiceButton>,
    voice_switch: Option<VoiceSwitchCard>,
    voice_switch_since: Instant,
    voice_switch_frame: Instant,
    pressed_switch: Option<VoiceSwitchButton>,
    declined_switch_session: String,
    last_present: Instant,
    timers: Vec<(Instant, String)>,
    /// (fim, em pausa?)
    focus: Option<(Instant, bool)>,
    servers: Vec<Server>,
    server_tx: std::sync::mpsc::Sender<(u16, bool)>,
    server_rx: std::sync::mpsc::Receiver<(u16, bool)>,
    opencode: HWND,
    claude: HWND,
    walk_to: Option<i32>,
    walk_x: f32,
    home_x: i32,
    last_click: Instant,
    stats: Stats,
    voice: VoiceState,
}

impl App {
    fn new(hwnd: HWND, settings: Settings, pet: PetPackage, dpi_scale: f32, win_x: i32, win_y: i32, behavior: Behavior, life: LifeState) -> Option<Self> {
        let layout = Layout::new(settings.scale, dpi_scale);
        let canvas = Canvas::new(layout.win_w as usize, layout.win_h as usize);
        let surface = LayeredSurface::new(layout.win_w, layout.win_h)?;
        let hicon = unsafe { make_tray_icon(&pet) };
        let (server_tx, server_rx) = std::sync::mpsc::channel();
        let mut tray: NOTIFYICONDATAW = unsafe { zeroed() };
        tray.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        tray.hWnd = hwnd;
        tray.uID = TRAY_ID;
        tray.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        tray.uCallbackMessage = WM_TRAY;
        tray.hIcon = hicon;
        for (i, ch) in "GoPets".encode_utf16().take(127).enumerate() {
            tray.szTip[i] = ch;
        }
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &tray) };
        if ok == 0 {
            settings::log("Shell_NotifyIconW(NIM_ADD) failed");
        }
        let udp = match UdpSocket::bind(UDP_ADDR) {
            Ok(s) => {
                if let Err(e) = s.set_nonblocking(true) { settings::log(&format!("udp nonblocking failed: {e}")); }
                Some(std::rc::Rc::new(s))
            }
            Err(e) => { settings::log(&format!("udp bind {UDP_ADDR} failed: {e}")); None }
        };
        let now = Instant::now();
        let cursor = current_cursor();
        let animator = Animator::new(&pet.defs, now);
        let first_action_sec = behavior.idle.first_action_delay_sec;
        let glance_start_ms = behavior.idle.glance_start_delay_ms;
        let life_save_sec = behavior.life.save_interval_sec.max(5);
        let mut app = Self {
            hwnd,
            tray,
            hicon,
            settings,
            pet,
            animator,
            layout,
            canvas,
            surface,
            dpi_scale,
            win_x,
            win_y,
            pos_dirty: false,
            bubble: None,
            bubble_queue: VecDeque::new(),
            auto_at: now + Duration::from_secs(first_action_sec),
            auto_until: None,
            dragging: None,
            last_cursor: cursor,
            last_cursor_move: now - Duration::from_secs(10),
            gaze_index: 0,
            auto_glance_index: 0,
            glance_until: None,
            next_glance_at: now + Duration::from_millis(glance_start_ms),
            rng_state: 0x9E3779B97F4A7C15 ^ std::process::id() as u64,
            last_cell: None,
            last_bubble: None,
            last_activity: None,
            last_team: None,
            activity: None,
            team: None,
            act_show: 1.0,
            click_through: true,
            dirty: true,
            quit_requested: false,
            udp,
            menu_pets: Vec::new(),
            behavior,
            life,
            life_last_tick: now,
            life_save_at: now + Duration::from_secs(life_save_sec),
            agent_active_until: now - Duration::from_secs(1),
            tracker: agent::Tracker::default(),
            working: false,
            pose_until: now,
            ask: None,
            pressed_ask: None,
            pill: None,
            pill_frame: now,
            voice_bar: None,
            voice_bar_started: now,
            voice_bar_frame: now,
            pressed_voice: None,
            voice_switch: None,
            voice_switch_since: now,
            voice_switch_frame: now,
            pressed_switch: None,
            declined_switch_session: String::new(),
            last_present: now,
            timers: Vec::new(),
            focus: None,
            servers: Vec::new(),
            server_tx,
            server_rx,
            opencode: ptr::null_mut(),
            claude: ptr::null_mut(),
            walk_to: None,
            walk_x: win_x as f32,
            home_x: win_x,
            last_click: now - Duration::from_secs(5),
            stats: Stats::load(),
            voice: VoiceState::new(now),
        };
        app.set_click_through(true);
        app.tick();
        Some(app)
    }

    fn set_click_through(&mut self, ct: bool) {
        if self.click_through == ct { return; }
        unsafe {
            let mut ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            if ct { ex |= WS_EX_TRANSPARENT; } else { ex &= !WS_EX_TRANSPARENT; }
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex as isize);
        }
        self.click_through = ct;
    }

    fn gaze_anchor_screen(&self) -> (i32, i32) {
        let ax = self.win_x + self.layout.cell_x + (self.pet.gaze_anchor.0 * self.layout.cell_w as f32).round() as i32;
        let ay = self.win_y + self.layout.cell_y + (self.pet.gaze_anchor.1 * self.layout.cell_h as f32).round() as i32;
        (ax, ay)
    }

    fn rng_next(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545F4914F6CDD1D) >> 32
    }

    /// Reacao vinda do agente/plugin/CLI: usa variantes de trabalho (Work/Any) para a animacao.
    /// Por padrao NAO fala (o texto automatico nao sabe o que de fato aconteceu); o agente fala via gopets_say.
    fn react_with_variant(&mut self, reaction: &str, now: Instant, speak: bool) {
        let roll = self.rng_next();
        let said = self.animator.react_variant(reaction, &self.pet.variants, roll, &self.pet.defs, now, false);
        if speak {
            if let Some(text) = said { self.say(&text); }
        }
        self.auto_until = None;
        let cooldown = self.behavior.idle.cooldown_after_agent_sec;
        self.auto_at = now + Duration::from_secs(cooldown);
        self.agent_active_until = now + Duration::from_secs(cooldown);
        self.pose_until = now + Duration::from_secs(4);
        self.walk_to = None;
        self.dirty = true;
    }

    /// Acao da mini-vida (ocio): usa apenas variantes Life/Any.
    fn react_life(&mut self, reaction: &str, now: Instant) -> Option<String> {
        let roll = self.rng_next();
        let said = self.animator.react_variant(reaction, &self.pet.variants, roll, &self.pet.defs, now, true);
        // fala so de vez em quando, para fazer companhia sem cansar
        if self.settings.talk == "all" && self.rng_next() % 100 < 35 {
            let roll = self.rng_next() as usize;
            let lines = behavior::life_lines(reaction);
            if let Some(text) = said.clone().or_else(|| lines.get(roll % lines.len().max(1)).map(|s| s.to_string())) { self.say_queued(&text, false); }
        }
        self.dirty = true;
        said
    }

    /// Quando ocioso, escolhe uma atividade da mini-vida (configurada em behavior.json).
    fn auto_act(&mut self, now: Instant) {
        if self.auto_until.is_some_and(|t| now >= t) {
            self.auto_until = None;
            self.animator.react("idle", &self.pet.defs, now);
        }
        let idle = self.dragging.is_none() && self.animator.is_idle() && !self.animator.has_transient();
        if !idle || now < self.auto_at || self.auto_until.is_some() { return; }
        let can_walk = self.settings.walk && self.settings.visible;
        let activities: Vec<_> = self.behavior.life.activities.iter().filter(|a| can_walk || a.reaction != "walk").cloned().collect();
        let total: f32 = activities.iter().map(|a| self.life.weight_for(a)).sum();
        if activities.is_empty() || total <= 0.0 {
            self.auto_at = now + Duration::from_secs(self.behavior.idle.cooldown_sec_min.max(1));
            return;
        }
        let mut roll = (self.rng_next() as f32 / u32::MAX as f32) * total;
        let mut idx = activities.len() - 1;
        for (i, a) in activities.iter().enumerate() {
            let w = self.life.weight_for(a);
            if w <= 0.0 { continue; }
            if roll <= w { idx = i; break; }
            roll -= w;
        }
        let reaction = activities[idx].reaction.clone();
        let duration = activities[idx].duration_sec.max(1);
        let effect = activities[idx].effect;
        if reaction == "walk" { self.start_walk(); } else { self.react_life(&reaction, now); }
        effect.apply(&mut self.life);
        settings::log(&format!("life: {} ({})", reaction, self.life.mood(&self.behavior.life)));
        // animacoes com repeticoes terminam sozinhas; o limite vale para as que ficam em loop
        self.auto_until = Some(now + Duration::from_secs(duration));
        let cfg = &self.behavior.idle;
        let span = cfg.cooldown_sec_max.saturating_sub(cfg.cooldown_sec_min).max(1);
        let wait = cfg.cooldown_sec_min + self.rng_next() % span;
        self.auto_at = now + Duration::from_secs(wait);
    }

    fn start_walk(&mut self) {
        let r = work_area();
        let max = r.right - self.layout.win_w;
        // so passeia no monitor principal e sem ir longe de onde voce deixou
        if self.home_x < r.left || self.home_x > max { return; }
        let reach = (280.0 * self.layout.ui) as i32;
        let target = (self.home_x - reach + (self.rng_next() % (reach as u64 * 2 + 1)) as i32).clamp(r.left, max);
        if (target - self.win_x).abs() < (60.0 * self.layout.ui) as i32 { return; }
        self.walk_x = self.win_x as f32;
        self.walk_to = Some(target);
    }

    fn step_walk(&mut self, now: Instant, dt_s: f32, hovered: bool) {
        let Some(target) = self.walk_to else { return };
        let left = target as f32 - self.walk_x;
        let step = WALK_SPEED * self.layout.render_scale * dt_s.min(0.1);
        if hovered || self.dragging.is_some() || left.abs() <= step {
            self.walk_to = None;
            self.auto_until = None;
            if self.dragging.is_none() { self.animator.react("idle", &self.pet.defs, now); }
            self.dirty = true;
            return;
        }
        self.animator.set_loop(if left > 0.0 { "running-right" } else { "running-left" }, &self.pet.defs, now);
        self.walk_x += step * left.signum();
        let nx = self.walk_x.round() as i32;
        if nx != self.win_x {
            self.win_x = nx;
            unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, nx, self.win_y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE) };
        }
    }

    fn beep(&self, urgent: bool) {
        if self.settings.sound { unsafe { MessageBeep(if urgent { MB_ICONEXCLAMATION } else { MB_ICONASTERISK }) }; }
    }

    fn set_card(&mut self, kind: &str, name: &str, count: usize, status: &str, now: Instant) {
        if self.tracker.team_mode(now) { return; }
        // se o cartao de equipe estava apenas saindo, solta antes para nao colidir
        if self.team.as_ref().is_some_and(|t| t.closing_at.is_some()) {
            self.team = None;
        }
        let plan = render::plan_activity(&self.layout, kind, name, count, status);
        let visible = self.activity.take().filter(|a| now.saturating_duration_since(a.updated).as_secs_f32() * 1000.0 < ACTIVITY_HOLD_MS);
        self.activity = Some(match visible {
            Some(mut a) => {
                if a.status != status || a.count != count || a.kind != kind { a.status_changed = now; }
                a.kind = kind.into(); a.name = name.into(); a.count = count; a.status = status.into();
                a.updated = now; a.plan = plan;
                a
            }
            None => ActivityState {
                kind: kind.into(), name: name.into(), count, status: status.into(), started: now, updated: now, status_changed: now,
                size: BubbleAnim { cur_w: 34.0 * self.layout.ui, cur_h: 16.0 * self.layout.ui, ..Default::default() }, plan, last_frame: now,
            },
        });
        self.dirty = true;
    }

    fn apply(&mut self, outs: Vec<agent::Out>, now: Instant) {
        for o in outs {
            match o {
                agent::Out::Say(t, important) => if self.settings.talk == "all" || (important && self.settings.talk == "alerts") { self.say_queued(&t, important); },
                agent::Out::React(r) => {
                    let roll = self.rng_next();
                    self.animator.react_variant(r, &self.pet.variants, roll, &self.pet.defs, now, false);
                    self.dirty = true;
                }
                agent::Out::Card { kind, name, count, status } => self.set_card(&kind, &name, count, status, now),
                agent::Out::Sound => { let urgent = self.tracker.ask().is_some(); self.beep(urgent); }
                agent::Out::Finished { secs, files, commands, errors } => {
                    self.stats.add(secs, files, commands, errors);
                    // nada mais roda: o cartao "em andamento" sai junto
                    if !self.tracker.tool_running() {
                        if let Some(a) = self.activity.as_mut().filter(|a| a.status == "running") {
                            a.updated = now.checked_sub(Duration::from_millis(ACTIVITY_HOLD_MS as u64)).unwrap_or(now).min(a.updated);
                        }
                    }
                }
            }
        }
    }

    /// Pose de trabalho, foco, lembretes, servidores e pedidos.
    fn tick_agent(&mut self, now: Instant) {
        let outs = self.tracker.tick(now);
        self.apply(outs, now);
        while let Ok((port, up)) = self.server_rx.try_recv() {
            match self.servers.iter_mut().find(|s| s.port == port) {
                Some(s) if up && !s.up => {
                    s.up = true;
                    if self.settings.talk == "all" { self.say(&format!("Servidor ligado na porta {port}!")); }
                }
                Some(_) if !up => {
                    let was = self.servers.iter().any(|s| s.port == port && s.up);
                    self.servers.retain(|s| s.port != port);
                    if was && self.settings.talk != "off" { self.say(&format!("O servidor da porta {port} desligou.")); }
                }
                _ => {}
            }
        }
        if let Some(i) = self.timers.iter().position(|t| now >= t.0) {
            let (_, text) = self.timers.remove(i);
            self.animator.react("idea", &self.pet.defs, now);
            self.say(&text);
            self.beep(true);
        }
        if let Some((end, pause)) = self.focus {
            if now >= end {
                self.focus = if pause { None } else { Some((now + Duration::from_secs(300), true)) };
                self.animator.react(if pause { "waving" } else { "celebrating" }, &self.pet.defs, now);
                self.say(if pause { "Pausa encerrada. Bora voltar?" } else { "Foco concluído! Descansa 5 minutinhos." });
                self.beep(false);
            }
        }
        // pedido na tela
        let front = self.tracker.ask().map(|a| (a.request.clone(), a.action.clone(), a.detail.clone(), a.can_reply, a.app.clone(), a.worker_name.clone()));
        let more = self.tracker.asks_waiting().saturating_sub(1);
        match front {
            None => if let Some(v) = &mut self.ask {
                // fecha encolhendo antes de sumir
                let at = *v.closing.get_or_insert(now);
                if now.saturating_duration_since(at).as_secs_f32() * 1000.0 >= render::ASK_OUT_MS { self.ask = None; }
                self.dirty = true;
            },
            Some((request, action, detail, can_reply, app, worker_name)) => {
                let since = self.ask.as_ref().filter(|v| v.request == request && v.closing.is_none()).map(|v| v.since);
                if since.is_none() || self.ask.as_ref().is_some_and(|v| v.more != more || v.worker_name != worker_name) {
                    let title = agent::ask_title(&action, can_reply, &app);
                    let title = with_title(&title, &self.settings.user_title);
                    let plan = if worker_name.is_empty() {
                        plan_ask(&self.layout, &title, &action, &detail, can_reply, more, &app)
                    } else {
                        plan_ask_with_worker(&self.layout, &title, &action, &detail, can_reply, more, &app, &worker_name)
                    };
                    if let Some(plan) = plan {
                        // a fila mudou: mantem o movimento do cartao que ja esta aberto
                        let anim = self.ask.take().filter(|_| since.is_some()).map(|v| v.anim).unwrap_or_default();
                        self.ask = Some(AskView { request, more, worker_name, plan, since: since.unwrap_or(now), anim, closing: None, last_frame: now });
                        if let Some(b) = &mut self.bubble {
                            let e = now.saturating_duration_since(b.started).as_secs_f32() * 1000.0;
                            b.total_ms = b.total_ms.min(e + BUBBLE_EXIT_MS);
                        }
                        self.dirty = true;
                        if since.is_none() && !self.settings.visible { self.set_visible(true); }
                    }
                }
            }
        }
        // pose
        if self.dragging.is_none() && !self.animator.has_transient() {
            let focus = self.focus.is_some_and(|f| !f.1);
            let want = self.tracker.reaction(now).or(if focus { Some("focus") } else { None });
            if let Some(r) = want {
                self.walk_to = None;
                self.auto_until = None;
                self.auto_at = now + Duration::from_secs(self.behavior.idle.cooldown_after_agent_sec);
                let anim = self.pet.defs.reactions.get(r).map(|d| d.animation.clone()).unwrap_or_else(|| "idle".into());
                if self.animator.loop_animation() != anim && (now >= self.pose_until || r == "waiting") {
                    self.animator.set_loop(&anim, &self.pet.defs, now);
                    self.pose_until = now + Duration::from_millis(1100);
                    self.dirty = true;
                }
                self.working = true;
            } else if self.working {
                self.working = false;
                self.animator.react("idle", &self.pet.defs, now);
                self.dirty = true;
            }
        }
        if self.tracker.tool_running() {
            if let Some(a) = self.activity.as_mut().filter(|a| a.status == "running") { a.updated = now; }
        }
        // limpa estado de voz caso o subprocesso tenha encerrado ou o cliente externo tenha caido
        if let Some(child) = self.voice.child.as_mut() {
            if let Ok(Some(code)) = child.try_wait() {
                settings::log(&format!("voice bridge exited with {code}"));
                self.voice.child = None;
                self.voice.peer = None;
                if self.voice.status != "off" {
                    self.voice.status = "off".into();
                    self.voice.level = 0.0;
                    self.dirty = true;
                }
            }
        } else if self.voice.status != "off" && now.saturating_duration_since(self.voice.last_seen) > VOICE_STALE_AFTER {
            self.voice.status = "off".into();
            self.voice.level = 0.0;
            self.voice.peer = None;
            self.dirty = true;
        }
        // barra interativa de chamada de voz (estilo dock elegante)
        if self.voice.active() {
            let status = if self.voice.status == "off" { "connecting" } else { self.voice.status.as_str() };
            let working = self.tracker.active() && status != "paused";
            let label = self.voice.bar_label();
            let agent_name = self.settings.voice_agent_name.clone();
            match &mut self.voice_bar {
                Some(bar) => {
                    let prev_key = bar.key.clone();
                    bar.update(&self.layout, status, working, &label, &agent_name);
                    bar.level = self.voice.level;
                    if bar.key != prev_key { self.dirty = true; }
                }
                None => {
                    if let Some(mut bar) = VoiceBar::build(&self.layout, status, working, &label, &agent_name) {
                        bar.level = self.voice.level;
                        self.voice_bar_started = now;
                        self.voice_bar_frame = now;
                        self.voice_bar = Some(bar);
                        self.dirty = true;
                    }
                }
            }
            if let Some(p) = &mut self.pill { p.closing = true; }
        } else if let Some(bar) = &mut self.voice_bar {
            bar.closing = true;
            if bar.gone() {
                self.voice_bar = None;
                self.dirty = true;
            }
        }
        // cartao de confirmacao de troca de chat (auto-fecha apos 20s ou ao encerrar chamada)
        if let Some(sw) = &mut self.voice_switch {
            if !self.voice.active() || now.saturating_duration_since(self.voice_switch_since) >= VOICE_SWITCH_TIMEOUT {
                sw.closing = true;
            }
            if sw.gone() {
                self.voice_switch = None;
                self.dirty = true;
            }
        }
        // barrinha normal (quando nao esta em chamada de voz)
        let mut parts = Vec::new();
        let mut color = (96.0, 169.0, 255.0);
        if !self.voice.active() {
            if self.servers.iter().any(|s| s.up) { color = (88.0, 214.0, 141.0); }
            if let Some((end, pause)) = self.focus {
                parts.push(format!("{} {}", if pause { "pausa" } else { "foco" }, agent::clock(end.saturating_duration_since(now))));
                color = (164.0, 140.0, 250.0);
            }
            if let Some(t) = self.tracker.pill(now) { parts.push(t); color = (246.0, 176.0, 66.0); }
            if self.tracker.ask().is_some() { color = (238.0, 92.0, 92.0); }
            for s in self.servers.iter().filter(|s| s.up) { parts.push(format!("servidor :{}", s.port)); }
            if let Some(t) = self.timers.iter().map(|t| t.0).min() { parts.push(format!("lembrete {}", agent::clock(t.saturating_duration_since(now)))); }
        }
        let text = parts.join("  ·  ");
        let key = format!("{color:?}{text}");
        if text.is_empty() {
            if self.pill.as_ref().is_some_and(Pill::gone) { self.pill = None; self.dirty = true; }
            if let Some(p) = &mut self.pill { p.closing = true; }
        } else if self.pill.as_ref().is_none_or(|p| p.key != key || p.closing) {
            if let Some(strip) = Pill::text_strip(&self.layout, &text) {
                match &mut self.pill {
                    Some(p) => p.update(key, strip, color),
                    None => { self.pill_frame = now; self.pill = Some(Pill::new(key, strip, color)); }
                }
            }
            self.dirty = true;
        }
    }

    fn watch_server(&mut self, port: u16) {
        if port < 80 || self.servers.len() >= 4 || self.servers.iter().any(|s| s.port == port) { return; }
        self.servers.push(Server { port, up: false });
        let tx = self.server_tx.clone();
        std::thread::spawn(move || {
            use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
            let hosts = [IpAddr::V4(Ipv4Addr::LOCALHOST), IpAddr::V6(Ipv6Addr::LOCALHOST)];
            let (mut seen, mut misses) = (false, 0);
            loop {
                if hosts.iter().any(|h| TcpStream::connect_timeout(&SocketAddr::new(*h, port), Duration::from_millis(600)).is_ok()) {
                    misses = 0;
                    if !seen { seen = true; if tx.send((port, true)).is_err() { return; } }
                } else {
                    misses += 1;
                    if misses >= if seen { 2 } else { 10 } { let _ = tx.send((port, false)); return; }
                }
                std::thread::sleep(Duration::from_secs(4));
            }
        });
    }

    fn answer(&mut self, allow: bool) {
        let Some(a) = self.tracker.take_ask() else { return };
        let msg = serde_json::json!({"type": "permission.reply", "request": a.request, "session": a.session, "token": a.token, "decision": if allow { "once" } else { "reject" }});
        let sent = self.udp.as_ref().is_some_and(|s| s.send_to(msg.to_string().as_bytes(), a.from).is_ok());
        settings::log(&format!("permissao respondida no pet: {} ({})", if allow { "permitir" } else { "negar" }, a.action));
        if let Some(v) = &mut self.ask { v.closing = Some(Instant::now()); }
        self.dirty = true;
        self.say(if !sent { "Não consegui responder. Responde lá no OpenCode." } else if allow { "Valeu! Pode deixar." } else { "Tá bom, não vou fazer isso." });
    }

    fn open_app(&mut self, app: &str) {
        let hwnd = if app == "Claude Code" { self.claude } else { self.opencode };
        unsafe {
            if hwnd.is_null() || IsWindow(hwnd) == 0 {
                self.say(&format!("Ainda não sei qual é a janela do {app}. Manda um pedido por lá que eu aprendo."));
                return;
            }
            if IsIconic(hwnd) != 0 { ShowWindow(hwnd, SW_RESTORE); }
            SetForegroundWindow(hwnd);
        }
    }

    /// Janela do agente mais provavel: a do pedido na tela ou a ultima que trabalhou.
    fn agent_app(&self) -> String {
        if let Some(a) = self.tracker.ask() { return a.app.clone(); }
        if let Some(a) = self.tracker.app() { return a; }
        if self.opencode.is_null() && !self.claude.is_null() { "Claude Code".into() } else { "OpenCode".into() }
    }

    fn toggle_claude(&mut self) {
        let Some(path) = claude::settings_path() else { return };
        let on = !claude::enabled(&path);
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let line = match claude::set_enabled(&path, &exe, on) {
            Ok(()) if on => "Pronto! Agora eu acompanho o Claude Code também, só lendo.".to_string(),
            Ok(()) => "Beleza, parei de acompanhar o Claude Code.".to_string(),
            Err(e) => format!("Não deu: {e}."),
        };
        settings::log(&format!("claude code: {line}"));
        self.say(&line);
    }

    fn send_voice_control(&self, payload: serde_json::Value) -> bool {
        let Some(peer) = self.voice.peer else { return false };
        self.udp.as_ref().is_some_and(|s| s.send_to(payload.to_string().as_bytes(), peer).is_ok())
    }

    fn open_voice_settings(&mut self, page: usize) -> bool {
        let input = ui::VoiceSettingsInput {
            user_title: self.settings.user_title.clone(),
            agent_name: self.settings.voice_agent_name.clone(),
            voice_name: self.settings.voice_name.clone(),
            voice_model: self.settings.voice_model.clone(),
            voice_style: self.settings.voice_style.clone(),
            voice_custom_style: self.settings.voice_custom_style.clone(),
            wake_phrase: self.settings.voice_wake_phrase.clone(),
            api_key_masked: settings::load_voice_api_key().map(|k| settings::mask_api_key(&k)),
        };
        let Some(out) = ui::show_voice_settings(self.hwnd, &self.pet, input, self.dpi_scale, page) else {
            return false;
        };
        let persona_changed = out.user_title != self.settings.user_title
            || out.agent_name != self.settings.voice_agent_name
            || out.voice_style != self.settings.voice_style
            || out.voice_custom_style != self.settings.voice_custom_style
            || out.wake_phrase != self.settings.voice_wake_phrase;
        let voice_changed = out.voice_name != self.settings.voice_name;
        let model_changed = out.voice_model != self.settings.voice_model;

        self.settings.user_title = out.user_title.clone();
        self.settings.voice_agent_name = out.agent_name.clone();
        self.settings.voice_name = out.voice_name.clone();
        self.settings.voice_model = out.voice_model.clone();
        self.settings.voice_style = out.voice_style.clone();
        self.settings.voice_custom_style = out.voice_custom_style.clone();
        self.settings.voice_wake_phrase = out.wake_phrase.clone();
        settings::save(&self.settings);

        if let Some(key) = out.new_api_key {
            if let Err(e) = settings::save_voice_api_key(&key) {
                settings::log(&format!("voice API key save failed: {e}"));
                self.say("Não consegui salvar a API Key.");
                return false;
            }
            settings::log("voice API key saved to voice.env");
        }
        if self.voice.active() {
            if persona_changed {
                let _ = self.send_voice_control(serde_json::json!({
                    "type": "voice.control",
                    "action": "set_persona",
                    "user_title": self.settings.user_title,
                    "agent_name": self.settings.voice_agent_name,
                    "voice_style": self.settings.voice_style,
                    "voice_custom_style": self.settings.voice_custom_style,
                    "wake_phrase": self.settings.voice_wake_phrase,
                }));
            }
            if voice_changed {
                let _ = self.send_voice_control(serde_json::json!({
                    "type": "voice.control",
                    "action": "set_voice",
                    "voice": self.settings.voice_name,
                }));
            }
            if model_changed {
                let _ = self.send_voice_control(serde_json::json!({
                    "type": "voice.control",
                    "action": "set_model",
                    "model": self.settings.voice_model,
                }));
            }
        }
        self.say(&format!("Configurações salvas! ({}, voz {})", self.settings.voice_agent_name, self.settings.voice_name));
        self.dirty = true;
        true
    }

    fn start_voice(&mut self) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        if self.voice.active() { return Ok(()); }
        let has_key = settings::load_voice_api_key().is_some()
            || std::env::var("GEMINI_API_KEY").ok().is_some_and(|k| !k.trim().is_empty());
        if !has_key && !self.open_voice_settings(0) {
            return Err("Configure a GEMINI_API_KEY primeiro.".into());
        }
        let Some((python, script)) = find_voice_bridge() else {
            let msg = "Ponte de voz (voice/voice_call.py) não encontrada.";
            self.say(msg);
            return Err(msg.into());
        };
        let log_dir = settings::data_dir();
        let _ = std::fs::create_dir_all(&log_dir);
        let log_file = std::fs::OpenOptions::new().create(true).append(true).open(log_dir.join("voice.log")).ok();
        let mut cmd = std::process::Command::new(&python);
        cmd.arg("-u")
            .arg(&script)
            .arg("--voice")
            .arg(&self.settings.voice_name)
            .arg("--agent-name")
            .arg(&self.settings.voice_agent_name)
            .env("PYTHONUNBUFFERED", "1")
            .creation_flags(CREATE_NO_WINDOW);
        if !self.voice.session_id.trim().is_empty() {
            cmd.arg("--session").arg(self.voice.session_id.trim());
        }
        if !self.settings.voice_model.trim().is_empty() {
            cmd.arg("--model").arg(self.settings.voice_model.trim());
        }
        if let Some(parent) = script.parent() {
            cmd.current_dir(parent);
        }
        if let Some(f) = log_file {
            if let Ok(f2) = f.try_clone() { cmd.stdout(f2); }
            cmd.stderr(f);
        }
        match cmd.spawn() {
            Ok(child) => {
                settings::log(&format!("voice bridge started (pid={}, voice={})", child.id(), self.settings.voice_name));
                self.voice.child = Some(child);
                self.voice.status = "connecting".into();
                self.voice.last_seen = Instant::now();
                self.say("Ligando chamada de voz com o OpenCode...");
                self.dirty = true;
                Ok(())
            }
            Err(e) => {
                let msg = format!("Não consegui iniciar a chamada de voz: {e}");
                settings::log(&msg);
                self.say("Não consegui iniciar a ponte de voz. Confira o Python/venv.");
                Err(msg)
            }
        }
    }

    fn stop_voice(&mut self, announce: bool) {
        let _ = self.send_voice_control(serde_json::json!({"type": "voice.control", "action": "stop"}));
        if let Some(mut child) = self.voice.child.take() {
            // Da ate 900ms para tocar call_off.wav e limpar a instrucao da sessao no OpenCode antes de matar
            for _ in 0..36 {
                if child.try_wait().ok().flatten().is_some() { break; }
                std::thread::sleep(Duration::from_millis(25));
            }
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        self.voice.peer = None;
        self.voice.status = "off".into();
        self.voice.level = 0.0;
        self.voice.pause_until = None;
        self.voice.wake_only = false;
        self.voice_switch = None;
        self.declined_switch_session.clear();
        self.dirty = true;
        if announce { self.say("Chamada de voz encerrada."); }
    }

    fn pause_voice(&mut self, minutes: u32) {
        if !self.voice.active() { return; }
        let _ = self.send_voice_control(serde_json::json!({
            "type": "voice.control",
            "action": "pause",
            "minutes": minutes,
        }));
        self.voice.status = "paused".into();
        self.voice.level = 0.0;
        if minutes > 0 {
            let now_s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            self.voice.pause_until = Some(now_s + minutes as u64 * 60);
        } else {
            self.voice.pause_until = Some(0);
        }
        self.dirty = true;
    }

    fn snooze_voice(&mut self, add_minutes: u32) {
        if !self.voice.active() { return; }
        let _ = self.send_voice_control(serde_json::json!({
            "type": "voice.control",
            "action": "snooze",
            "minutes": add_minutes,
        }));
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let base = self.voice.pause_until.filter(|&u| u > now_s).unwrap_or(now_s);
        self.voice.pause_until = Some(base + add_minutes as u64 * 60);
        self.voice.status = "paused".into();
        self.dirty = true;
    }

    fn resume_voice(&mut self) {
        if !self.voice.active() { return; }
        let _ = self.send_voice_control(serde_json::json!({
            "type": "voice.control",
            "action": "resume",
        }));
        self.voice.pause_until = None;
        self.voice.status = "connecting".into();
        self.dirty = true;
    }

    fn select_voice_session(&mut self, session_id: &str, title: &str, project: &str) {
        self.voice.session_id = session_id.to_string();
        self.voice.session_title = title.to_string();
        self.voice.project = project.to_string();
        self.voice.pinned = true;
        self.declined_switch_session.clear();
        if let Some(sw) = &mut self.voice_switch { sw.closing = true; }
        if self.voice.active() {
            let _ = self.send_voice_control(serde_json::json!({
                "type": "voice.control",
                "action": "set_session",
                "session": session_id
            }));
        } else {
            self.say(&format!("Chamada vinculada ao chat: {title}"));
        }
        self.dirty = true;
    }

    fn toggle_voice_mute(&mut self) {
        if !self.voice.active() { return; }
        let _ = self.send_voice_control(serde_json::json!({"type": "voice.control", "action": "toggle_mute"}));
    }

    fn toggle_voice_wake_only(&mut self) {
        if !self.voice.active() { return; }
        let next = !self.voice.wake_only;
        self.voice.wake_only = next;
        let _ = self.send_voice_control(serde_json::json!({
            "type": "voice.control",
            "action": "set_wake_only",
            "enabled": next,
        }));
        self.dirty = true;
    }

    fn set_voice_name(&mut self, name: &str) {
        if !VOICES.iter().any(|(id, _)| *id == name) { return; }
        self.settings.voice_name = name.to_string();
        settings::save(&self.settings);
        if self.voice.active() {
            let _ = self.send_voice_control(serde_json::json!({"type": "voice.control", "action": "set_voice", "voice": name}));
            self.say(&format!("Trocando minha voz para {name}!"));
        } else {
            self.say(&format!("Voz {name} selecionada pra próxima chamada."));
        }
    }

    fn set_voice_model(&mut self, model: &str, label: &str) {
        self.settings.voice_model = model.to_string();
        settings::save(&self.settings);
        if self.voice.active() {
            let _ = self.send_voice_control(serde_json::json!({"type": "voice.control", "action": "set_model", "model": model}));
            self.say(&format!("Trocando para {label}!"));
        } else {
            self.say(&format!("Modelo {label} selecionado."));
        }
    }

    fn start_focus(&mut self, minutes: u64, now: Instant) {
        self.focus = Some((now + Duration::from_secs(minutes * 60), false));
        self.say(&format!("Modo foco ligado: {minutes} minutos. Tô junto!"));
    }

    fn add_reminder(&mut self, minutes: u64, text: &str, now: Instant) {
        if self.timers.len() >= 8 { return; }
        let text = sanitize_speech(text);
        let line = if text.is_empty() { format!("Passaram {minutes} minutos, como você pediu.") } else { format!("Lembrete: {text}") };
        self.timers.push((now + Duration::from_secs(minutes * 60), line));
        self.say(&format!("Combinado, te aviso em {minutes} minutos."));
    }

    fn switch_pet(&mut self, id: &str, greet: bool) -> Result<String, String> {
        let id = id.trim();
        if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') {
            return Err("id de pet invalido".to_string());
        }
        let pet = load_pet(id)?;
        let name = pet.display_name.clone();
        self.pet = pet;
        self.settings.pet_id = id.to_string();
        self.walk_to = None;
        settings::save(&self.settings);
        let now = Instant::now();
        self.animator = Animator::new(&self.pet.defs, now);
        self.bubble = None;
        self.glance_until = None;
        self.next_glance_at = now + Duration::from_millis(self.behavior.idle.glance_start_delay_ms);
        self.auto_until = None;
        self.auto_at = now + Duration::from_secs(self.behavior.idle.first_action_delay_sec);
        self.last_cell = None;
        self.last_bubble = None;
        self.last_activity = None;
        self.last_team = None;
        self.activity = None;
        self.team = None;
        self.bubble_queue.clear();
        self.dirty = true;
        settings::log(&format!("switched pet -> {id} ({name})"));
        if greet {
            let msg = self.pet.defs.greeting(&name);
            self.say(&msg);
            self.animator.react("waving", &self.pet.defs, now);
        }
        Ok(name)
    }

    fn show_bubble(&mut self, clean: &str, urgent: bool) {
        if clean.is_empty() { return; }
        let display: String = with_title(clean, &self.settings.user_title).chars().take(128).collect();
        settings::log("speech bubble displayed");
        if self.settings.bubble && self.ask.as_ref().is_none_or(|v| v.closing.is_some()) {
            if let Some(plan) = plan_bubble(&self.layout, &display) {
                let now = Instant::now();
                let anim_end = BUBBLE_TYPE_DELAY_MS + plan.reveal_ms + 80.0;
                let total = anim_end + BUBBLE_HOLD_MS + display.chars().count() as f32 * 32.0 + BUBBLE_EXIT_MS;
                self.bubble = Some(BubbleState { text: display, urgent, plan, started: now, last_frame: now, total_ms: total, anim_end_ms: anim_end + 350.0, size: BubbleAnim::default() });
                self.dirty = true;
            }
        }
    }

    fn say(&mut self, text: &str) {
        let clean = sanitize_speech(text);
        if clean.is_empty() { return; }
        if !self.settings.bubble {
            self.show_bubble(&clean, true);
            return;
        }
        let asking = self.ask.as_ref().is_some_and(|v| v.closing.is_none());
        let active_urgent = self.bubble.as_ref().map(|b| b.urgent);
        if enqueue_bubble(&mut self.bubble_queue, active_urgent, asking, clean.clone(), true, true) == QueueAction::ShowNow {
            self.show_bubble(&clean, true);
        }
    }

    fn say_queued(&mut self, text: &str, urgent: bool) {
        let clean = sanitize_speech(text);
        if clean.is_empty() { return; }
        if !self.settings.bubble {
            self.show_bubble(&clean, urgent);
            return;
        }
        let asking = self.ask.as_ref().is_some_and(|v| v.closing.is_none());
        let active_urgent = self.bubble.as_ref().map(|b| b.urgent);
        if enqueue_bubble(&mut self.bubble_queue, active_urgent, asking, clean.clone(), urgent, false) == QueueAction::ShowNow {
            self.show_bubble(&clean, urgent);
        }
    }

    fn core_screen_x(&self) -> i32 {
        self.win_x + self.layout.core_x
    }

    fn desired_side_wing(&self) -> SideWing {
        let r = work_area();
        let pet_center_x = self.win_x + self.layout.core_x + self.layout.core_w / 2;
        if pet_center_x >= (r.left + r.right) / 2 { SideWing::Left } else { SideWing::Right }
    }

    /// Expande ou recolhe a ala lateral das pills mantendo o pet no MESMO pixel da tela.
    fn set_side_wing(&mut self, side: SideWing) {
        if self.layout.side == side { return; }
        let old_core_x = self.layout.core_x;
        let new_layout = Layout::with_side(self.settings.scale, self.dpi_scale, side);
        self.win_x += old_core_x - new_layout.core_x;
        self.layout = new_layout;
        self.canvas = Canvas::new(new_layout.win_w as usize, new_layout.win_h as usize);
        self.pos_dirty = true;
        self.dirty = true;
    }

    fn tick_team(&mut self, now: Instant, cursor_local: Option<(i32, i32)>) {
        let hovered_row = if self.dragging.is_none() {
            cursor_local.and_then(|(lx, ly)| {
                self.team.as_ref()
                    .filter(|t| t.closing_at.is_none())
                    .and_then(|t| t.plan.as_ref())
                    .and_then(|p| p.hovered_index(&self.layout, lx, ly))
            })
        } else {
            None
        };
        let over_team = self.dragging.is_none()
            && cursor_local.is_some_and(|(lx, ly)| {
                self.team.as_ref()
                    .filter(|t| t.closing_at.is_none())
                    .and_then(|t| t.plan.as_ref())
                    .is_some_and(|p| p.contains(&self.layout, lx, ly))
            });

        let mut want_expanded = false;
        if let Some(t) = self.team.as_mut() {
            if t.closing_at.is_none() {
                if over_team {
                    t.hover_left_at = None;
                    want_expanded = true;
                } else if t.expanded {
                    let left_at = *t.hover_left_at.get_or_insert(now);
                    if now.saturating_duration_since(left_at) < TEAM_COLLAPSE_DEBOUNCE {
                        want_expanded = true;
                    } else {
                        t.expanded = false;
                        t.hover_left_at = None;
                    }
                }
            }
        }

        let max_rows = if want_expanded { 6 } else { 4 };
        match self.tracker.team_view(now, max_rows) {
            Some(view) => {
                let desired_side = self.desired_side_wing();
                let side_changed = self.layout.side != desired_side;
                if side_changed {
                    self.set_side_wing(desired_side);
                }
                // modo equipe ativo: suprime cartao de acao unica para nunca colidirem
                if self.activity.is_some() {
                    self.activity = None;
                    self.dirty = true;
                }
                let is_expanded = want_expanded && (view.total > 4 || view.rows.len() > 4);
                let spec = team_card_spec(&view, hovered_row);
                let sig = format!("{:?}:{spec:?}", self.layout.side);
                let pulse_sig = team_pulse_sig(&view);
                let continuous_anim = team_has_continuous_anim(&view);

                match self.team.as_mut() {
                    Some(t) => {
                        let was_closing = t.closing_at.take().is_some();
                        t.updated = now;
                        t.continuous_anim = continuous_anim;
                        t.expanded = is_expanded;
                        if !is_expanded { t.hover_left_at = None; }
                        if t.pulse_sig != pulse_sig || was_closing {
                            t.pulse_sig = pulse_sig;
                            t.pulse_at = now;
                            self.dirty = true;
                        }
                        if t.sig != sig || t.plan.is_none() || side_changed {
                            t.plan = render::plan_team(&self.layout, &spec);
                            t.sig = sig;
                            self.dirty = true;
                        }
                    }
                    None => {
                        let plan = render::plan_team(&self.layout, &spec);
                        let (init_w, init_h) = plan.as_ref().map_or((160.0 * self.layout.ui, 30.0 * self.layout.ui), |p| (p.w as f32, p.h as f32));
                        self.team = Some(TeamState {
                            plan,
                            sig,
                            pulse_sig,
                            continuous_anim,
                            started: now,
                            updated: now,
                            closing_at: None,
                            pulse_at: now,
                            size: BubbleAnim { cur_w: init_w, cur_h: init_h, ..Default::default() },
                            last_frame: now,
                            expanded: is_expanded,
                            hover_left_at: None,
                        });
                        self.dirty = true;
                    }
                }
            }
            None => {
                if let Some(t) = self.team.as_mut() {
                    t.expanded = false;
                    t.hover_left_at = None;
                    let at = *t.closing_at.get_or_insert(now);
                    if now.saturating_duration_since(at).as_secs_f32() * 1000.0 >= ACTIVITY_OUT_MS {
                        self.team = None;
                        self.set_side_wing(SideWing::None);
                    }
                    self.dirty = true;
                } else if self.layout.side != SideWing::None {
                    self.set_side_wing(SideWing::None);
                }
            }
        }
    }

    fn present(&mut self, cell: (u32, u32)) {
        let now = Instant::now();
        self.last_present = now;
        self.canvas.clear();
        if !self.canvas.blit_cell(&self.pet, cell.0, cell.1, &self.layout) {
            settings::log(&format!("invalid sprite cell ({}, {}), falling back to idle", cell.0, cell.1));
            self.canvas.blit_cell(&self.pet, 0, 0, &self.layout);
        }
        let act_remaining = self.activity.as_ref().map_or(0.0, |a| {
            ACTIVITY_HOLD_MS + ACTIVITY_OUT_MS - now.saturating_duration_since(a.updated).as_secs_f32() * 1000.0
        });
        let team_remaining = self.team.as_ref().map_or(0.0, |t| t.remaining_ms(now));
        let asking = self.ask.as_ref().is_some_and(|v| v.closing.is_none());
        if let Some(a) = &self.activity {
            let dt = (now.saturating_duration_since(a.last_frame).as_secs_f32() * 1000.0).min(120.0);
            self.act_show = (self.act_show + dt / if asking { -ACTIVITY_OUT_MS } else { ACTIVITY_OUT_MS }).clamp(0.0, 1.0);
        } else {
            self.act_show = if asking { 0.0 } else { 1.0 };
        }
        let act_remaining = if self.act_show < 1.0 { act_remaining.min(self.act_show * ACTIVITY_OUT_MS) } else { act_remaining };
        let act_visible = act_remaining > 0.0;
        let team_visible = team_remaining > 0.0;
        let mut reserve = 0i32;
        if let Some(t) = self.team.as_mut() {
            let dt = now.saturating_duration_since(t.last_frame).as_secs_f32() * 1000.0;
            t.last_frame = now;
            if let Some(pl) = &t.plan {
                let dt = dt.clamp(0.0, 120.0);
                render::spring(&mut t.size.cur_w, &mut t.size.vel_w, pl.w as f32, dt, 20.0, 0.78);
                render::spring(&mut t.size.cur_h, &mut t.size.vel_h, pl.h as f32, dt, 18.0, 0.74);
            }
            // Pills laterais NAO reservam espaco acima do pet: topo fica 100% livre para falas!
        }
        if let Some(a) = self.activity.as_mut() {
            let dt = now.saturating_duration_since(a.last_frame).as_secs_f32() * 1000.0;
            a.last_frame = now;
            if let Some(pl) = &a.plan {
                let dt = dt.clamp(0.0, 120.0);
                render::spring(&mut a.size.cur_w, &mut a.size.vel_w, pl.w as f32, dt, 20.0, 0.78);
                render::spring(&mut a.size.cur_h, &mut a.size.vel_h, pl.h as f32, dt, 18.0, 0.74);
            }
            if act_visible && !team_visible {
                let gone = (act_remaining / ACTIVITY_OUT_MS * 1.7).clamp(0.0, 1.0);
                reserve = ((a.size.cur_h + 10.0 * self.layout.ui) * gone * gone * (3.0 - 2.0 * gone)).round() as i32;
            }
        }
        let ms = |from: Instant| now.saturating_duration_since(from).as_secs_f32() * 1000.0;
        if let Some(p) = &mut self.pill { self.canvas.draw_pill(&self.layout, p, ms(self.pill_frame)); }
        self.pill_frame = now;
        if let Some(bar) = &mut self.voice_bar {
            let cursor = (self.last_cursor.x - self.win_x, self.last_cursor.y - self.win_y);
            let dt = ms(self.voice_bar_frame);
            self.voice_bar_frame = now;
            self.canvas.draw_voice_bar(&self.layout, bar, ms(self.voice_bar_started), dt, cursor, self.pressed_voice.is_some());
        }
        let mut shown_bubble: Option<String> = None;
        if let Some(b) = self.bubble.as_mut() {
            let elapsed = now.saturating_duration_since(b.started).as_secs_f32() * 1000.0;
            let dt = now.saturating_duration_since(b.last_frame).as_secs_f32() * 1000.0;
            b.last_frame = now;
            self.canvas.draw_bubble_anim(&self.layout, &b.plan, elapsed, b.total_ms - elapsed, dt, &mut b.size, reserve);
            shown_bubble = Some(b.text.clone());
        }
        if let Some(t) = &self.team {
            if team_visible {
                if let Some(plan) = &t.plan {
                    let elapsed = now.saturating_duration_since(t.started).as_secs_f32() * 1000.0;
                    let pulse_age = now.saturating_duration_since(t.pulse_at).as_secs_f32() * 1000.0;
                    self.canvas.draw_team(&self.layout, plan, elapsed, team_remaining, t.size.cur_w, t.size.cur_h, pulse_age);
                }
            }
        } else if let Some(a) = &self.activity {
            if act_visible && self.voice_switch.is_none() {
                if let Some(plan) = &a.plan {
                    let elapsed = now.saturating_duration_since(a.started).as_secs_f32() * 1000.0;
                    let status_age = now.saturating_duration_since(a.status_changed).as_secs_f32() * 1000.0;
                    self.canvas.draw_activity(&self.layout, plan, elapsed, act_remaining, a.size.cur_w, a.size.cur_h, status_age);
                }
            }
        }
        if let Some(v) = &mut self.ask {
            let cursor = (self.last_cursor.x - self.win_x, self.last_cursor.y - self.win_y);
            let dt = ms(v.last_frame);
            v.last_frame = now;
            self.canvas.draw_ask(&self.layout, &v.plan, &mut v.anim, ms(v.since), dt, cursor, self.dragging.is_some(), v.closing.map(ms));
        } else if let Some(sw) = &mut self.voice_switch {
            let cursor = (self.last_cursor.x - self.win_x, self.last_cursor.y - self.win_y);
            let dt = ms(self.voice_switch_frame);
            self.voice_switch_frame = now;
            self.canvas.draw_voice_switch(&self.layout, sw, dt, cursor, self.pressed_switch.is_some());
        }
        let dst_pos = if self.pos_dirty { self.pos_dirty = false; Some((self.win_x, self.win_y)) } else { None };
        self.surface.present_at(self.hwnd, &self.canvas, dst_pos);
        self.last_cell = Some(cell);
        self.last_bubble = shown_bubble;
        self.last_activity = self.activity.as_ref().map(|a| a.signature());
        self.last_team = self.team.as_ref().map(|t| t.sig.clone());
        self.dirty = false;
    }

    fn poll_udp(&mut self) {
        let Some(sock) = self.udp.clone() else { return };
        let mut buf = [0u8; 4096];
        for _ in 0..64 {
            match sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    let reply = match std::str::from_utf8(&buf[..n]).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) {
                        Some(v) => self.handle_command(&v, src),
                        None => serde_json::json!({"ok": false, "error": "invalid json"}),
                    };
                    let _ = sock.send_to(reply.to_string().as_bytes(), src);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn handle_command(&mut self, v: &serde_json::Value, src: std::net::SocketAddr) -> serde_json::Value {
        let cmd = v.get("cmd").and_then(|c| c.as_str()).unwrap_or("");
        let now = Instant::now();
        match cmd {
            "task" => {
                if v.get("foreground").and_then(|b| b.as_bool()).unwrap_or(false) {
                    let fg = unsafe { GetForegroundWindow() };
                    if !fg.is_null() && fg != self.hwnd {
                        if v.get("app").and_then(|a| a.as_str()) == Some("Claude Code") { self.claude = fg; } else { self.opencode = fg; }
                    }
                }
                let outs = self.tracker.handle(v, src, now);
                self.apply(outs, now);
                serde_json::json!({"ok": true})
            }
            "server" => {
                if let Some(port) = v.get("port").and_then(|p| p.as_u64()).and_then(|p| u16::try_from(p).ok()) { self.watch_server(port); }
                serde_json::json!({"ok": true})
            }
            "voice" => {
                if let Some(action) = v.get("action").and_then(|a| a.as_str()) {
                    return match action {
                        "start" => match self.start_voice() {
                            Ok(()) => serde_json::json!({"ok": true, "status": self.voice.status}),
                            Err(e) => serde_json::json!({"ok": false, "error": e}),
                        },
                        "stop" => { self.stop_voice(true); serde_json::json!({"ok": true, "status": "off"}) }
                        "toggle" => {
                            if self.voice.active() {
                                self.stop_voice(true);
                                serde_json::json!({"ok": true, "status": "off"})
                            } else {
                                match self.start_voice() {
                                    Ok(()) => serde_json::json!({"ok": true, "status": self.voice.status}),
                                    Err(e) => serde_json::json!({"ok": false, "error": e}),
                                }
                            }
                        }
                        "mute" => {
                            self.toggle_voice_mute();
                            serde_json::json!({"ok": true, "status": self.voice.status})
                        }
                        "status" => serde_json::json!({
                            "ok": true,
                            "active": self.voice.active(),
                            "status": self.voice.status,
                            "voice_name": self.settings.voice_name,
                            "session": self.voice.session_id,
                            "session_title": self.voice.session_title,
                            "pinned": self.voice.pinned,
                            "project": self.voice.project,
                            "api_key_configured": settings::load_voice_api_key().is_some(),
                        }),
                        "key" => {
                            let k = v.get("key").and_then(|x| x.as_str()).unwrap_or("");
                            match settings::save_voice_api_key(k) {
                                Ok(()) => {
                                    self.say("API Key do modo voz salva!");
                                    serde_json::json!({"ok": true, "masked": settings::mask_api_key(k)})
                                }
                                Err(e) => serde_json::json!({"ok": false, "error": e}),
                            }
                        }
                        other => serde_json::json!({"ok": false, "error": format!("acao de voz desconhecida: {other}")}),
                    };
                }
                let event = v.get("event").and_then(|e| e.as_str()).unwrap_or("");
                match event {
                    "state" => {
                        let st = v.get("state").and_then(|s| s.as_str()).unwrap_or("off");
                        self.voice.last_seen = now;
                        if st == "off" {
                            self.voice.peer = None;
                            self.voice.status = "off".into();
                            self.voice.level = 0.0;
                            self.voice.pause_until = None;
                            self.voice.wake_only = false;
                        } else {
                            self.voice.peer = Some(src);
                            self.voice.status = st.to_string();
                            if st == "paused" {
                                if let Some(pu) = v.get("pause_until").and_then(|x| x.as_u64()) {
                                    self.voice.pause_until = Some(pu);
                                }
                            } else {
                                self.voice.pause_until = None;
                            }
                        }
                        if let Some(wo) = v.get("wake_only").and_then(|b| b.as_bool()) {
                            self.voice.wake_only = wo;
                        }
                        if let Some(lvl) = v.get("level").and_then(|x| x.as_f64()) {
                            self.voice.level = (lvl as f32).clamp(0.0, 1.0);
                        }
                        if let Some(sid) = v.get("session").and_then(|s| s.as_str()) {
                            if !sid.is_empty() { self.voice.session_id = sid.to_string(); }
                        }
                        if let Some(title) = v.get("session_title").and_then(|t| t.as_str()) {
                            if !title.is_empty() { self.voice.session_title = title.to_string(); }
                        }
                        if let Some(pin) = v.get("pinned").and_then(|b| b.as_bool()) {
                            self.voice.pinned = pin;
                        }
                        if let Some(p) = v.get("project").and_then(|p| p.as_str()) {
                            self.voice.project = p.to_string();
                        }
                        if let Some(r) = v.get("reaction").and_then(|r| r.as_str()) {
                            if !self.tracker.active() && self.pet.defs.has_reaction(r) {
                                self.react_with_variant(r, now, false);
                            }
                        }
                        self.dirty = true;
                        serde_json::json!({"ok": true})
                    }
                    "sessions" => {
                        self.voice.last_seen = now;
                        self.voice.peer = Some(src);
                        if let Some(arr) = v.get("sessions").and_then(|a| a.as_array()) {
                            let mut list = Vec::new();
                            for item in arr.iter().take(8) {
                                let id = item.get("id").and_then(|s| s.as_str()).unwrap_or("").trim();
                                let title = item.get("title").and_then(|s| s.as_str()).unwrap_or("").trim();
                                let project = item.get("project").and_then(|s| s.as_str()).unwrap_or("").trim();
                                if !id.is_empty() {
                                    list.push(VoiceSessionEntry {
                                        id: id.to_string(),
                                        title: if title.is_empty() { id.chars().take(12).collect() } else { title.to_string() },
                                        project: project.to_string(),
                                    });
                                }
                            }
                            if !list.is_empty() { self.voice.sessions = list; }
                        }
                        if let Some(act) = v.get("active").and_then(|s| s.as_str()) {
                            if !act.is_empty() { self.voice.session_id = act.to_string(); }
                        }
                        if let Some(pin) = v.get("pinned").and_then(|b| b.as_bool()) {
                            self.voice.pinned = pin;
                        }
                        serde_json::json!({"ok": true})
                    }
                    "opencode_viewed" => {
                        let sid = v.get("session").and_then(|s| s.as_str()).unwrap_or("").trim();
                        let title = v.get("title").and_then(|s| s.as_str()).unwrap_or("").trim();
                        let project = v.get("project").and_then(|s| s.as_str()).unwrap_or("").trim();
                        if !sid.is_empty() {
                            // Antes da chamada comecar, lembra qual chat esta aberto no OpenCode.
                            // Durante uma chamada ativa, NUNCA troca sozinho: usa switch_offer para confirmar.
                            if !self.voice.active() && !self.voice.pinned {
                                self.voice.session_id = sid.to_string();
                                if !title.is_empty() { self.voice.session_title = title.to_string(); }
                                if !project.is_empty() { self.voice.project = project.to_string(); }
                            }
                            let label = if title.is_empty() { sid.chars().take(12).collect::<String>() } else { title.to_string() };
                            self.voice.sessions.retain(|s| s.id != sid);
                            self.voice.sessions.insert(0, VoiceSessionEntry { id: sid.to_string(), title: label, project: project.to_string() });
                            self.voice.sessions.truncate(8);
                        }
                        serde_json::json!({"ok": true})
                    }
                    "switch_offer" => {
                        let sid = v.get("session").and_then(|s| s.as_str()).unwrap_or("").trim();
                        let title = v.get("title").and_then(|s| s.as_str()).unwrap_or("").trim();
                        let project = v.get("project").and_then(|s| s.as_str()).unwrap_or("").trim();
                        if self.voice.active() && !sid.is_empty() && sid != self.voice.session_id && sid != self.declined_switch_session {
                            let label = if title.is_empty() { sid.chars().take(16).collect::<String>() } else { title.to_string() };
                            if let Some(card) = VoiceSwitchCard::build(&self.layout, sid, &label, project) {
                                self.voice_switch = Some(card);
                                self.voice_switch_since = now;
                                self.voice_switch_frame = now;
                                self.dirty = true;
                            }
                        }
                        serde_json::json!({"ok": true})
                    }
                    "switch_cancel" => {
                        self.declined_switch_session.clear();
                        if let Some(sw) = &mut self.voice_switch {
                            sw.closing = true;
                            self.dirty = true;
                        }
                        serde_json::json!({"ok": true})
                    }
                    "error" => {
                        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("Erro na chamada de voz.");
                        self.voice.status = "off".into();
                        self.voice.level = 0.0;
                        self.voice.peer = None;
                        self.say(msg);
                        self.dirty = true;
                        serde_json::json!({"ok": true})
                    }
                    "level" => {
                        self.voice.last_seen = now;
                        self.voice.peer = Some(src);
                        if let Some(lvl) = v.get("level").and_then(|x| x.as_f64()) {
                            self.voice.level = (lvl as f32).clamp(0.0, 1.0);
                            if let Some(bar) = &mut self.voice_bar { bar.level = self.voice.level; }
                        }
                        serde_json::json!({"ok": true})
                    }
                    _ => serde_json::json!({"ok": false, "error": "evento de voz invalido"}),
                }
            }
            "remind" => match v.get("minutes").and_then(|m| m.as_u64()).filter(|m| (1..=1440).contains(m)) {
                Some(m) => { self.add_reminder(m, v.get("text").and_then(|t| t.as_str()).unwrap_or(""), now); serde_json::json!({"ok": true}) }
                None => serde_json::json!({"ok": false, "error": "minutos entre 1 e 1440"}),
            },
            "focus" => {
                match v.get("minutes").and_then(|m| m.as_u64()).unwrap_or(25).min(240) {
                    0 => self.focus = None,
                    m => self.start_focus(m, now),
                }
                serde_json::json!({"ok": true})
            }
            "highlight" => {
                let message = v.get("message").and_then(|m| m.as_str()).unwrap_or("").trim();
                let mood = v.get("mood").and_then(|m| m.as_str()).unwrap_or("progress").trim();
                if message.is_empty() {
                    return serde_json::json!({"ok": false, "error": "mensagem vazia"});
                }
                if !self.voice.active() {
                    return serde_json::json!({"ok": true, "spoken": false, "reason": "voice_inactive"});
                }
                // Destaques MCP sem sessão são identificados pelo evento session.tool.called do Rune.
                let sid = if v.get("local").and_then(|v| v.as_bool()) == Some(true) {
                    self.voice.session_id.as_str()
                } else {
                    v.get("session").and_then(|v| v.as_str()).unwrap_or("")
                };
                if sid.is_empty() || sid != self.voice.session_id || self.voice.status == "paused" {
                    return serde_json::json!({"ok": true, "spoken": false, "reason": "session_not_active"});
                }
                let sent = self.send_voice_control(serde_json::json!({
                    "type": "voice.control",
                    "action": "highlight",
                    "session": sid,
                    "message": message,
                    "mood": mood,
                }));
                let reaction = match mood {
                    "good_news" | "done" => "celebrating",
                    "problem" => "error",
                    "question" => "idea",
                    _ => "success",
                };
                if !self.tracker.active() && self.pet.defs.has_reaction(reaction) {
                    self.react_with_variant(reaction, now, false);
                }
                settings::log(&format!("voice highlight ({mood}, sent={sent})"));
                serde_json::json!({"ok": true, "spoken": sent})
            }
            "say" => {
                let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("");
                if let Some(r) = v.get("reaction").and_then(|r| r.as_str()) {
                    if self.pet.defs.has_reaction(r) {
                        self.react_with_variant(r, now, false);
                    }
                }
                self.tracker.note_agent_say(now);
                self.say(text);
                serde_json::json!({"ok": true})
            }
            "react" => {
                let name = v.get("reaction").and_then(|r| r.as_str()).unwrap_or("");
                if self.pet.defs.has_reaction(name) {
                    let speak = v.get("speak").and_then(|b| b.as_bool()).unwrap_or(false);
                    self.react_with_variant(name, now, speak);
                    settings::log(&format!("react: {name}{}", if speak { " (speak)" } else { "" }));
                    serde_json::json!({"ok": true})
                } else {
                    serde_json::json!({"ok": false, "error": format!("reaction desconhecida: {name}")})
                }
            }
            "status" => {
                let mood = self.life.mood(&self.behavior.life);
                serde_json::json!({
                    "ok": true,
                    "app": "GoPets",
                    "version": env!("CARGO_PKG_VERSION"),
                    "pet": self.pet.id,
                    "display_name": self.pet.display_name,
                    "visible": self.settings.visible,
                    "state": self.animator.loop_animation(),
                    "x": self.win_x,
                    "y": self.win_y,
                    "scale": self.settings.scale,
                    "gaze": self.settings.gaze,
                    "user_title": self.settings.user_title,
                    "life": {
                        "energy": (self.life.energy * 100.0).round() / 100.0,
                        "curiosity": (self.life.curiosity * 100.0).round() / 100.0,
                        "affection": (self.life.affection * 100.0).round() / 100.0,
                        "mood": mood,
                        "naps": self.life.naps,
                    },
                    "activity": self.activity.as_ref().map(|a| serde_json::json!({"kind": a.kind, "name": a.name, "count": a.count, "status": a.status})),
                    "task_active": self.tracker.active(),
                    "team_mode": self.tracker.team_mode(now),
                    "waiting_for_user": self.tracker.ask().is_some(),
                    "servers": self.servers.iter().filter(|s| s.up).map(|s| s.port).collect::<Vec<_>>(),
                    "voice_active": self.voice.active(),
                    "voice": {
                        "active": self.voice.active(),
                        "status": self.voice.status,
                        "voice_name": self.settings.voice_name,
                        "session": self.voice.session_id,
                        "session_title": self.voice.session_title,
                        "pinned": self.voice.pinned,
                        "project": self.voice.project,
                    },
                })
            }
            "use" => {
                let id = v.get("pet").and_then(|p| p.as_str()).unwrap_or("");
                match self.switch_pet(id, true) {
                    Ok(name) => serde_json::json!({"ok": true, "pet": id, "display_name": name}),
                    Err(e) => serde_json::json!({"ok": false, "error": e}),
                }
            }
            "activity" => {
                let kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("edit").to_ascii_lowercase();
                let status = match v.get("status").and_then(|s| s.as_str()) {
                    Some("ok") => "ok",
                    Some("error") => "error",
                    _ => "running",
                }.to_string();
                let mut names: Vec<String> = Vec::new();
                if let Some(arr) = v.get("files").and_then(|f| f.as_array()) {
                    for item in arr.iter().take(12) {
                        if let Some(raw) = item.as_str() {
                            let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
                            let clean: String = base.chars().filter(|c| !c.is_control()).take(28).collect();
                            if !clean.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&clean)) {
                                names.push(clean);
                            }
                        }
                    }
                }
                if names.is_empty() && (kind == "edit" || kind == "read") && status == "running" {
                    return serde_json::json!({"ok": false, "error": "sem arquivos"});
                }
                self.set_card(&kind, names.last().map(String::as_str).unwrap_or(""), names.len().max(1), &status, now);
                self.dirty = true;
                serde_json::json!({"ok": true})
            }
            "title" => {
                let raw = v.get("title").and_then(|t| t.as_str()).unwrap_or("");
                let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(24).collect();
                self.settings.user_title = clean.clone();
                settings::save(&self.settings);
                settings::log("user title updated");
                serde_json::json!({"ok": true, "user_title": clean})
            }
            "show" => { if !self.settings.visible { self.set_visible(true); } serde_json::json!({"ok": true}) }
            "hide" => { if self.settings.visible { self.set_visible(false); } serde_json::json!({"ok": true}) }
            "scale" => {
                if let Some(s) = v.get("value").and_then(|s| s.as_f64()) {
                    let s = (s as f32).clamp(0.5, 2.5);
                    self.set_scale(s);
                    serde_json::json!({"ok": true, "scale": self.settings.scale})
                } else {
                    serde_json::json!({"ok": false, "error": "missing value"})
                }
            }
            "quit" => {
                self.quit_requested = true;
                unsafe { PostQuitMessage(0) };
                serde_json::json!({"ok": true})
            }
            _ => serde_json::json!({"ok": false, "error": format!("comando desconhecido: {cmd}")}),
        }
    }

    fn tick(&mut self) {
        self.poll_udp();
        let now = Instant::now();
        // mini-vida: atualiza necessidades e persiste de tempos em tempos
        let dt_s = now.saturating_duration_since(self.life_last_tick).as_secs_f32();
        self.life_last_tick = now;
        let agent_active = now < self.agent_active_until || self.tracker.active();
        self.life.tick(dt_s, agent_active, &self.behavior.life);
        if now >= self.life_save_at {
            life::save(&self.life);
            self.life_save_at = now + Duration::from_secs(self.behavior.life.save_interval_sec.max(5));
        }
        let mut bubble_done = false;
        if let Some(b) = &self.bubble {
            let elapsed = now.saturating_duration_since(b.started).as_secs_f32() * 1000.0;
            if elapsed > b.total_ms { bubble_done = true; }
        }
        if bubble_done {
            self.bubble = None;
            self.dirty = true;
        }
        let mut activity_done = false;
        if let Some(a) = &self.activity {
            let since_update = now.saturating_duration_since(a.updated).as_secs_f32() * 1000.0;
            if since_update >= ACTIVITY_HOLD_MS + ACTIVITY_OUT_MS { activity_done = true; }
        }
        if activity_done {
            self.activity = None;
            self.dirty = true;
        }
        let mut pt = POINT { x: 0, y: 0 };
        let have = unsafe { GetCursorPos(&mut pt) } != 0;
        if have && (pt.x != self.last_cursor.x || pt.y != self.last_cursor.y) {
            self.last_cursor = pt;
            self.last_cursor_move = now;
        }

        // timeout do agente: se o plugin nao mandar mais nada, volta ao idle para a vida seguir
        self.tick_agent(now);
        let cursor_local = if have { Some((pt.x - self.win_x, pt.y - self.win_y)) } else { None };
        self.tick_team(now, cursor_local);
        if self.bubble.is_none() && self.ask.as_ref().is_none_or(|v| v.closing.is_some()) {
            if let Some((text, urgent)) = self.bubble_queue.pop_front() {
                self.show_bubble(&text, urgent);
            }
        }
        if !self.working && self.walk_to.is_none() && now >= self.agent_active_until && self.dragging.is_none() && self.auto_until.is_none() && !self.animator.is_idle() {
            self.animator.react("idle", &self.pet.defs, now);
            self.dirty = true;
        }

        if !self.working { self.auto_act(now); }
        let hovered = have && self.canvas.alpha_at(pt.x - self.win_x, pt.y - self.win_y) > 24;
        self.step_walk(now, dt_s, hovered);

        // idle cursor gaze (V2 pets only)
        let mut use_gaze = false;
        if have
            && self.settings.gaze
            && self.pet.has_gaze()
            && self.dragging.is_none()
            && self.animator.is_idle()
            && !self.animator.has_transient()
        {
            let recent = now.saturating_duration_since(self.last_cursor_move) < Duration::from_millis(1200);
            if recent {
                let (ax, ay) = self.gaze_anchor_screen();
                let dx = (pt.x - ax) as f32;
                let dy = (pt.y - ay) as f32;
                let dead = 24.0 * self.layout.render_scale;
                if dx * dx + dy * dy >= dead * dead {
                    self.gaze_index = gaze_index(dx, dy);
                    use_gaze = true;
                }
            }
        }

        // hit-test click-through over transparent pixels
        if have && self.dragging.is_none() {
            let lx = pt.x - self.win_x;
            let ly = pt.y - self.win_y;
            let inside = lx >= 0 && ly >= 0 && lx < self.layout.win_w && ly < self.layout.win_h;
            let opaque = inside && self.canvas.alpha_at(lx, ly) > 24;
            self.set_click_through(!opaque);
        }

        // quando ocioso, olha em volta sozinho de vez em quando
        let idle_loop = self.dragging.is_none()
            && self.animator.is_idle()
            && !self.animator.has_transient();
        if idle_loop && self.pet.has_gaze() && self.settings.gaze && !use_gaze {
            let gmin = self.behavior.idle.glance_gap_ms_min;
            let gspan = self.behavior.idle.glance_gap_ms_max.saturating_sub(gmin).max(1);
            let dmin = self.behavior.idle.glance_ms_min;
            let dspan = self.behavior.idle.glance_ms_max.saturating_sub(dmin).max(1);
            match self.glance_until {
                Some(until) if now >= until => {
                    self.glance_until = None;
                    let wait = gmin + (self.rng_next() % gspan);
                    self.next_glance_at = now + Duration::from_millis(wait);
                }
                None if now >= self.next_glance_at => {
                    self.auto_glance_index = (self.rng_next() % 16) as u8;
                    let dur = dmin + (self.rng_next() % dspan);
                    self.glance_until = Some(now + Duration::from_millis(dur));
                }
                _ => {}
            }
        } else if !idle_loop {
            self.glance_until = None;
        }
        let auto_glance = idle_loop && self.glance_until.map_or(false, |u| now < u);
        let cell = if use_gaze {
            self.pet.gaze(self.gaze_index, self.animator.phase(now))
        } else if auto_glance {
            self.pet.gaze(self.auto_glance_index, self.animator.phase(now))
        } else {
            self.animator.current_cell(now)
        };
        let bubble_text = self.bubble.as_ref().map(|b| b.text.clone());
        let bub_anim = self.bubble.as_ref().map_or(false, |b| {
            let elapsed = now.saturating_duration_since(b.started).as_secs_f32() * 1000.0;
            elapsed < b.anim_end_ms || elapsed > b.total_ms - BUBBLE_EXIT_MS - 25.0
        });
        let act_sig = self.activity.as_ref().map(|a| a.signature());
        let act_anim = self.activity.as_ref().map_or(false, |a| a.anim_active(now));
        let team_sig = self.team.as_ref().map(|t| t.sig.clone());
        let team_anim = self.team.as_ref().map_or(false, |t| t.anim_active(now));
        // movimentos continuos e lentos (tracinho girando, pedido parado) nao precisam de todos os quadros
        let asked = self.ask.as_ref().is_some_and(|v| v.closing.is_some() || now.saturating_duration_since(v.since).as_millis() < 2200 || v.anim.moving());
        let spinning = self.activity.as_ref().is_some_and(|a| a.status == "running")
            || self.team.as_ref().is_some_and(|t| t.continuous_anim && t.closing_at.is_none())
            || self.voice_bar.is_some()
            || self.voice_switch.is_some()
            || self.ask.is_some();
        let slow = spinning && now.saturating_duration_since(self.last_present).as_millis() >= if self.voice_bar.is_some() { 35 } else if self.ask.is_some() { 90 } else { 45 };
        let card_unhiding = (self.activity.is_some() || self.team.is_some()) && self.act_show < 1.0 && self.ask.as_ref().is_none_or(|v| v.closing.is_some());
        let ask_anim = asked || slow || card_unhiding || self.pill.as_ref().is_some_and(|p| p.moving(self.layout.ui));
        if self.dirty || ask_anim || self.last_cell != Some(cell) || self.last_bubble != bubble_text || self.last_activity != act_sig || self.last_team != team_sig || bub_anim || act_anim || team_anim {
            self.present(cell);
        }
    }

    /// Posicao do clique dentro da janela, como veio na mensagem do mouse.
    fn click_pos(lparam: LPARAM) -> (i32, i32) { ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32) }

    fn on_lbutton_down(&mut self, lparam: LPARAM) {
        let pt = current_cursor();
        unsafe { SetCapture(self.hwnd) };
        self.walk_to = None;
        let (lx, ly) = Self::click_pos(lparam);
        let ready = |v: &&AskView| v.closing.is_none() && v.since.elapsed() >= ASK_ARM && v.plan.contains(&self.layout, lx, ly);
        self.pressed_ask = self.ask.as_ref().filter(ready).map(|v| v.request.clone());
        self.pressed_voice = self.voice_bar.as_ref().filter(|b| !b.closing).and_then(|b| b.hit(&self.layout, lx, ly));
        if self.pressed_voice.is_some() {
            self.set_click_through(false);
            self.dirty = true;
            return;
        }
        self.pressed_switch = if self.ask.is_none() {
            self.voice_switch.as_ref().filter(|sw| !sw.closing && sw.contains(&self.layout, lx, ly)).and_then(|sw| sw.hit(&self.layout, lx, ly))
        } else {
            None
        };
        if self.pressed_switch.is_some() {
            self.set_click_through(false);
            self.dirty = true;
            return;
        }
        self.dragging = Some(DragState { press_cursor: pt, press_win: (self.win_x, self.win_y), moved: false });
        self.set_click_through(false);
    }

    fn on_mouse_move(&mut self) {
        if self.dragging.is_none() { return; }
        let pt = current_cursor();
        let now = Instant::now();
        let (mut new_pos, mut anim_state) = (None, None);
        if let Some(d) = &mut self.dragging {
            let dx = pt.x - d.press_cursor.x;
            let dy = pt.y - d.press_cursor.y;
            if !d.moved && dx.abs() + dy.abs() >= 4 {
                d.moved = true;
            }
            if d.moved {
                let nx = d.press_win.0 + dx;
                let ny = d.press_win.1 + dy;
                new_pos = Some((nx, ny));
                anim_state = Some("dragging");
            }
        }
        if let Some((nx, ny)) = new_pos {
            if nx != self.win_x || ny != self.win_y {
                self.win_x = nx;
                self.win_y = ny;
                unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE) };
                self.dirty = true;
            }
        }
        if let Some(st) = anim_state {
            let anim = self.pet.defs.reactions.get(st).map(|d| d.animation.clone()).unwrap_or_else(|| "idle".into());
            if self.animator.loop_animation() != anim { self.animator.set_loop(&anim, &self.pet.defs, now); }
        }
    }

    fn on_lbutton_up(&mut self, lparam: LPARAM) {
        unsafe { ReleaseCapture() };
        if let Some(btn) = self.pressed_voice.take() {
            let (lx, ly) = Self::click_pos(lparam);
            if self.voice_bar.as_ref().is_some_and(|b| !b.closing && b.hit(&self.layout, lx, ly) == Some(btn)) {
                match btn {
                    VoiceButton::Mic => self.toggle_voice_mute(),
                    VoiceButton::Pause => self.pause_voice(5),
                    VoiceButton::End => self.stop_voice(true),
                    VoiceButton::Resume => self.resume_voice(),
                    VoiceButton::Snooze => self.snooze_voice(5),
                }
            }
            self.dirty = true;
            return;
        }
        if let Some(btn) = self.pressed_switch.take() {
            let (lx, ly) = Self::click_pos(lparam);
            let matched = self.voice_switch.as_ref().filter(|sw| !sw.closing && sw.hit(&self.layout, lx, ly) == Some(btn))
                .map(|sw| (sw.session_id.clone(), sw.chat_title.clone(), sw.project.clone()));
            if let Some((sid, title, proj)) = matched {
                match btn {
                    VoiceSwitchButton::Switch => self.select_voice_session(&sid, &title, &proj),
                    VoiceSwitchButton::Keep => {
                        self.declined_switch_session = sid;
                        if let Some(sw) = &mut self.voice_switch { sw.closing = true; }
                    }
                }
            }
            self.dirty = true;
            return;
        }
        let Some(d) = self.dragging.take() else { return };
        let now = Instant::now();
        if d.moved {
            let pt = current_cursor();
            let nx = d.press_win.0 + (pt.x - d.press_cursor.x);
            let ny = d.press_win.1 + (pt.y - d.press_cursor.y);
            if nx != self.win_x || ny != self.win_y {
                self.win_x = nx;
                self.win_y = ny;
                unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE) };
            }
            let core_x = self.core_screen_x();
            self.settings.x = Some(core_x);
            self.settings.y = Some(self.win_y);
            self.home_x = core_x;
            settings::save(&self.settings);
            self.animator.react("idle", &self.pet.defs, now);
        } else {
            let (lx, ly) = Self::click_pos(lparam);
            if let Some(v) = &self.ask {
                if v.closing.is_none() && v.plan.contains(&self.layout, lx, ly) {
                    // so vale se apertou e soltou no mesmo pedido
                    if self.pressed_ask.as_deref() == Some(v.request.as_str()) {
                        match v.plan.hit(&self.layout, lx, ly) {
                            Some(AskButton::Allow) => self.answer(true),
                            Some(AskButton::Deny) => self.answer(false),
                            Some(AskButton::Open) => {
                                let app = self.agent_app();
                                self.open_app(&app);
                                // avisos sem resposta pelo pet somem depois de vistos
                                if self.tracker.ask().is_some_and(|a| !a.can_reply && a.app == "Claude Code") { self.tracker.take_ask(); }
                            }
                            None => {}
                        }
                    }
                    return;
                }
            }
            let double = now.saturating_duration_since(self.last_click) < Duration::from_millis(400);
            self.last_click = now;
            if double { let app = self.agent_app(); self.open_app(&app); return; }
            self.behavior.life.click.apply(&mut self.life);
            if let Some(t) = self.tracker.progress(now) {
                self.say(&t);
            } else {
                let lines = behavior::life_lines("click");
                let i = self.rng_next() as usize % lines.len().max(1);
                self.say(lines.get(i).copied().unwrap_or("Oi!"));
                let r = if self.rng_next() % 2 == 0 { "love" } else { "waving" };
                self.animator.react(r, &self.pet.defs, now);
                self.auto_until = None;
            }
        }
        self.dirty = true;
    }

    fn on_capture_changed(&mut self) {
        if let Some(d) = self.dragging.take() {
            if d.moved {
                let core_x = self.core_screen_x();
                self.home_x = core_x;
                self.settings.x = Some(core_x);
                self.settings.y = Some(self.win_y);
                settings::save(&self.settings);
            }
            self.animator.react("idle", &self.pet.defs, Instant::now());
            self.dirty = true;
        }
    }

    fn on_rbutton_up(&mut self) {
        let cmd = self.show_context_menu();
        self.handle_menu(cmd);
    }

    fn on_tray(&mut self, lparam: LPARAM) {
        let ev = (lparam as u32) & 0xFFFF;
        match ev {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                if !self.settings.visible {
                    self.set_visible(true);
                } else {
                    unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
                    unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) };
                }
                let msg = self.pet.defs.greeting(&self.pet.display_name);
                self.say(&msg);
                self.animator.react("waving", &self.pet.defs, Instant::now());
                self.dirty = true;
            }
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                let cmd = self.show_context_menu();
                self.handle_menu(cmd);
            }
            _ => {}
        }
    }

    fn show_context_menu(&mut self) -> u32 {
        use ui::{MenuAccent, MenuEntry};
        let now = Instant::now();
        let mut entries: Vec<MenuEntry> = Vec::new();
        let act = |id: u32, label: &str, badge: Option<String>, accent: MenuAccent, checked: bool, enabled: bool, mic_icon: bool| MenuEntry::Action {
            id,
            label: label.to_string(),
            badge,
            accent,
            checked,
            enabled,
            mic_icon,
        };

        let active_model_short = match self.settings.voice_model.trim() {
            "gemini-live-1" => "Live 1",
            "gemini-3.1-flash-live-preview" => "3.1 Flash",
            "gemini-3.8-live" => "3.8 Live",
            "gemini-2.5-flash-native-audio-preview-12-2025" => "2.5 Audio",
            _ => "Gemini 4",
        };
        if self.voice.active() {
            if self.voice.status == "paused" {
                entries.push(act(135, "Retomar chamada de voz", None, MenuAccent::Primary, false, true, true));
                entries.push(act(136, "Adiar silêncio (+5 min)", None, MenuAccent::Neutral, false, true, false));
                entries.push(act(90, "Encerrar chamada de voz", None, MenuAccent::Danger, false, true, false));
            } else {
                entries.push(act(90, "Encerrar chamada de voz", None, MenuAccent::Danger, false, true, false));
                let mute_label = if self.voice.status == "muted" { "Ativar microfone" } else { "Silenciar microfone" };
                entries.push(act(91, mute_label, None, MenuAccent::Neutral, false, true, true));
                entries.push(act(137, "Só responder pelo nome", None, MenuAccent::Neutral, self.voice.wake_only, true, false));
                let pause_items = vec![
                    act(130, "5 minutos", None, MenuAccent::Neutral, false, true, false),
                    act(131, "10 minutos", None, MenuAccent::Neutral, false, true, false),
                    act(132, "15 minutos", None, MenuAccent::Neutral, false, true, false),
                    act(133, "30 minutos", None, MenuAccent::Neutral, false, true, false),
                    MenuEntry::Separator,
                    act(138, "Até o agente terminar", None, MenuAccent::Neutral, false, true, false),
                    act(134, "Até eu retomar", None, MenuAccent::Neutral, false, true, false),
                ];
                entries.push(MenuEntry::Submenu { label: "Ficar em silêncio".into(), badge: Some("pausa API".into()), items: pause_items });
            }
        } else {
            entries.push(act(90, "Ligar chamada de voz", Some(active_model_short.into()), MenuAccent::Primary, false, true, true));
        }

        let voice_badge = if settings::load_voice_api_key().is_some() {
            Some(self.settings.voice_name.clone())
        } else {
            Some("Falta Key".into())
        };
        entries.push(act(98, "Configurações de Voz...", voice_badge, MenuAccent::Neutral, false, true, false));

        entries.push(act(139, "Conversa e memória...", None, MenuAccent::Neutral, false, true, false));

        let chat_items: Vec<MenuEntry> = if self.voice.sessions.is_empty() {
            vec![act(0, "Abra um chat no OpenCode", None, MenuAccent::Neutral, false, false, false)]
        } else {
            self.voice
                .sessions
                .iter()
                .take(8)
                .enumerate()
                .map(|(i, s)| {
                    let short: String = s.title.chars().take(34).collect();
                    let b = if s.project.is_empty() { None } else { Some(s.project.clone()) };
                    act(111 + i as u32, &short, b, MenuAccent::Neutral, self.voice.session_id == s.id, true, false)
                })
                .collect()
        };
        let cur_chat_badge = if self.voice.session_title.is_empty() {
            None
        } else {
            Some(self.voice.session_title.chars().take(16).collect())
        };
        entries.push(MenuEntry::Submenu { label: "Chat da chamada".into(), badge: cur_chat_badge, items: chat_items });
        entries.push(MenuEntry::Separator);

        if self.tracker.active() {
            entries.push(act(4, "Como está a tarefa?", None, MenuAccent::Neutral, false, true, false));
        }
        entries.push(act(2, "Ir para o OpenCode", None, MenuAccent::Neutral, false, true, false));
        let follows = claude::settings_path().is_some_and(|p| claude::enabled(&p));
        if follows {
            entries.push(act(8, "Ir para o Claude Code", None, MenuAccent::Neutral, false, true, false));
        }
        for (i, s) in self.servers.iter().enumerate().filter(|(_, s)| s.up) {
            entries.push(act(80 + i as u32, &format!("Abrir localhost:{}", s.port), Some("online".into()), MenuAccent::Success, false, true, false));
        }
        entries.push(act(3, "Resumo de hoje", None, MenuAccent::Neutral, false, true, false));
        entries.push(MenuEntry::Separator);

        let mut focus_items = vec![
            act(5, "25 minutos", None, MenuAccent::Neutral, false, true, false),
            act(6, "50 minutos", None, MenuAccent::Neutral, false, true, false),
        ];
        if self.focus.is_some() {
            focus_items.push(MenuEntry::Separator);
            focus_items.push(act(7, "Encerrar foco", None, MenuAccent::Danger, false, true, false));
        }
        entries.push(MenuEntry::Submenu { label: "Modo foco".into(), badge: None, items: focus_items });

        let mut rem_items: Vec<MenuEntry> = REMINDERS
            .iter()
            .enumerate()
            .map(|(i, m)| act(60 + i as u32, &format!("Em {m} minutos"), None, MenuAccent::Neutral, false, true, false))
            .collect();
        if !self.timers.is_empty() {
            rem_items.push(MenuEntry::Separator);
            for (at, _) in &self.timers {
                rem_items.push(act(0, &format!("Faltam {}", agent::clock(at.saturating_duration_since(now))), None, MenuAccent::Neutral, false, false, false));
            }
            rem_items.push(act(64, "Cancelar lembretes", None, MenuAccent::Danger, false, true, false));
        }
        entries.push(MenuEntry::Submenu { label: "Me lembrar".into(), badge: None, items: rem_items });

        let mut pref_items: Vec<MenuEntry> = Vec::new();
        for (i, (id, label)) in TALK.iter().enumerate() {
            pref_items.push(act(70 + i as u32, label, None, MenuAccent::Neutral, self.settings.talk == *id, true, false));
        }
        pref_items.push(MenuEntry::Separator);
        pref_items.push(act(73, "Som nos avisos", None, MenuAccent::Neutral, self.settings.sound, true, false));
        pref_items.push(act(74, "Passear pela tela", None, MenuAccent::Neutral, self.settings.walk, true, false));
        pref_items.push(act(20, "Olhar para o cursor", None, MenuAccent::Neutral, self.settings.gaze, true, false));
        pref_items.push(act(75, "Acompanhar o Claude Code", None, MenuAccent::Neutral, follows, true, false));
        entries.push(MenuEntry::Submenu { label: "Preferências".into(), badge: None, items: pref_items });

        let pets = list_installed_pets();
        self.menu_pets = pets.iter().map(|(id, _)| id.clone()).collect();
        if pets.len() > 1 {
            let pet_items = pets
                .iter()
                .take(20)
                .enumerate()
                .map(|(i, (id, name))| act(40 + i as u32, name, Some(id.clone()), MenuAccent::Neutral, *id == self.settings.pet_id, true, false))
                .collect();
            entries.push(MenuEntry::Submenu { label: "Pet".into(), badge: Some(self.pet.display_name.clone()), items: pet_items });
        }

        let scale_labels = ["Pequeno", "Normal", "Grande", "Enorme", "Gigante"];
        let scale_items = SCALES
            .iter()
            .enumerate()
            .map(|(i, val)| {
                let pct = format!("{}%", (val * 100.0).round() as i32);
                act(10 + i as u32, scale_labels[i], Some(pct), MenuAccent::Neutral, (self.settings.scale - val).abs() < 0.005, true, false)
            })
            .collect();
        let cur_pct = format!("{}%", (self.settings.scale * 100.0).round() as i32);
        entries.push(MenuEntry::Submenu { label: "Tamanho".into(), badge: Some(cur_pct), items: scale_items });

        entries.push(MenuEntry::Separator);
        let vis_label = if self.settings.visible { "Ocultar pet" } else { "Mostrar pet" };
        entries.push(act(30, vis_label, None, MenuAccent::Neutral, false, true, false));
        entries.push(act(99, "Sair do GoPets", None, MenuAccent::Neutral, false, true, false));

        let pt = current_cursor();
        let sub_tag = if self.settings.voice_agent_name.trim().is_empty() {
            self.pet.display_name.as_str()
        } else {
            self.settings.voice_agent_name.as_str()
        };
        ui::show_glass_menu(self.hwnd, &self.pet, "GoPets", sub_tag, entries, (pt.x, pt.y), self.dpi_scale)
    }

    fn handle_menu(&mut self, cmd: u32) {
        match cmd {
            90 => {
                if self.voice.active() { self.stop_voice(true); } else { let _ = self.start_voice(); }
            }
            91 => self.toggle_voice_mute(),
            140..=151 => {
                let idx = (cmd - 140) as usize;
                if let Some((id, _)) = VOICES.get(idx) {
                    self.set_voice_name(id);
                }
            }
            98 => { self.open_voice_settings(0); }
            111..=118 => {
                let idx = (cmd - 111) as usize;
                if let Some(entry) = self.voice.sessions.get(idx).cloned() {
                    self.select_voice_session(&entry.id, &entry.title, &entry.project);
                }
            }
            120..=124 => {
                let idx = (cmd - 120) as usize;
                if let Some((id, label)) = VOICE_MODELS.get(idx) {
                    self.set_voice_model(id, label);
                }
            }
            130 => self.pause_voice(5),
            131 => self.pause_voice(10),
            132 => self.pause_voice(15),
            133 => self.pause_voice(30),
            134 => self.pause_voice(0),
            135 => self.resume_voice(),
            136 => self.snooze_voice(5),
            137 => self.toggle_voice_wake_only(),
            138 => {
                let _ = self.send_voice_control(serde_json::json!({"type": "voice.control", "action": "pause_task"}));
            }
            139 => { self.open_voice_settings(1); }
            2 => self.open_app("OpenCode"),
            8 => self.open_app("Claude Code"),
            75 => self.toggle_claude(),
            3 => { let l = self.stats.line(); self.say(&l); }
            4 => if let Some(t) = self.tracker.progress(Instant::now()) { self.say(&t); },
            5 | 6 => self.start_focus(if cmd == 5 { 25 } else { 50 }, Instant::now()),
            7 => { self.focus = None; self.say("Foco encerrado."); }
            60..=63 => self.add_reminder(REMINDERS[(cmd - 60) as usize], "", Instant::now()),
            64 => { self.timers.clear(); self.say("Lembretes cancelados."); }
            70..=72 => { self.settings.talk = TALK[(cmd - 70) as usize].0.to_string(); settings::save(&self.settings); }
            73 => { self.settings.sound = !self.settings.sound; settings::save(&self.settings); }
            74 => { self.settings.walk = !self.settings.walk; self.walk_to = None; settings::save(&self.settings); }
            80..=83 => if let Some(s) = self.servers.get((cmd - 80) as usize) {
                let (verb, url) = (wide("open"), wide(&format!("http://localhost:{}", s.port)));
                unsafe { ShellExecuteW(ptr::null_mut(), verb.as_ptr(), url.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL) };
            },
            10..=14 => {
                let s = SCALES[(cmd - 10) as usize];
                self.set_scale(s);
            }
            40..=59 => {
                let idx = (cmd - 40) as usize;
                if let Some(id) = self.menu_pets.get(idx).cloned() {
                    if id != self.settings.pet_id {
                        if let Err(e) = self.switch_pet(&id, true) {
                            settings::log(&format!("switch pet failed: {e}"));
                        }
                    }
                }
            }
            20 => {
                self.settings.gaze = !self.settings.gaze;
                settings::save(&self.settings);
                self.dirty = true;
            }
            30 => {
                let v = !self.settings.visible;
                self.set_visible(v);
            }
            99 => {
                self.quit_requested = true;
                unsafe { PostQuitMessage(0) };
            }
            _ => {}
        }
    }

    fn set_visible(&mut self, visible: bool) {
        self.settings.visible = visible;
        if visible {
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
            unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, self.win_x, self.win_y, self.layout.win_w, self.layout.win_h, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
            self.dirty = true;
            self.tick();
        } else {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        settings::save(&self.settings);
    }

    fn set_scale(&mut self, scale: f32) {
        if (self.settings.scale - scale).abs() < 0.005 { return; }
        let center_x = self.win_x + self.layout.core_x + self.layout.core_w / 2;
        let bottom = self.win_y + self.layout.win_h;
        self.settings.scale = scale;
        let layout = Layout::new(scale, self.dpi_scale);
        let mut nx = center_x - layout.core_w / 2;
        let mut ny = bottom - layout.win_h;
        clamp_to_work(&mut nx, &mut ny, layout.win_w, layout.win_h);
        self.layout = layout;
        self.canvas = Canvas::new(layout.win_w as usize, layout.win_h as usize);
        self.win_x = nx;
        self.home_x = nx;
        self.pos_dirty = false;
        self.walk_to = None;
        self.ask = None;
        self.pill = None;
        self.voice_bar = None;
        self.voice_switch = None;
        self.bubble = None;
        self.win_y = ny;
        self.settings.x = Some(nx);
        self.settings.y = Some(ny);
        unsafe {
            SetWindowPos(self.hwnd, HWND_TOPMOST, nx, ny, layout.win_w, layout.win_h, SWP_NOACTIVATE);
        }
        self.last_cell = None;
        self.last_bubble = None;
        self.last_activity = None;
        self.last_team = None;
        self.activity = None;
        self.team = None;
        self.dirty = true;
        settings::save(&self.settings);
        self.tick();
    }

    fn shutdown(&mut self) {
        self.stop_voice(false);
        unsafe {
            KillTimer(self.hwnd, TIMER_TICK);
            Shell_NotifyIconW(NIM_DELETE, &self.tray);
            DestroyWindow(self.hwnd);
            if !self.hicon.is_null() {
                DestroyIcon(self.hicon);
            }
        }
        self.surface.destroy();
        life::save(&self.life);
        self.settings.x = Some(self.home_x);
        self.settings.y = Some(self.win_y);
        settings::save(&self.settings);
    }
}

fn current_cursor() -> POINT {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut pt) };
    pt
}

/// Icone da bandeja: o proprio pet ativo.
unsafe fn make_tray_icon(pet: &PetPackage) -> HICON {
    let n = 32i32;
    let mut px = vec![0u8; (n * n * 4) as usize];
    if let Some(cell) = pet.cell(0, 0) {
        let square = image::imageops::crop_imm(&cell, 8, 24, 176, 176).to_image();
        let small = image::imageops::resize(&square, n as u32, n as u32, image::imageops::FilterType::Lanczos3);
        for (d, p) in px.chunks_exact_mut(4).zip(small.pixels()) { d.copy_from_slice(&[p[2], p[1], p[0], p[3]]); }
    }
    let screen = GetDC(ptr::null_mut());
    let dc = CreateCompatibleDC(screen);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: n,
            biHeight: -n,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [RGBQUAD { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbReserved: 0 }],
    };
    let mut bits: *mut c_void = ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        DeleteDC(dc);
        ReleaseDC(ptr::null_mut(), screen);
        return LoadIconW(ptr::null_mut(), IDI_APPLICATION);
    }
    let old = SelectObject(dc, bmp);
    // premultiply
    let dst = std::slice::from_raw_parts_mut(bits as *mut u8, px.len());
    for i in (0..px.len()).step_by(4) {
        let a = px[i + 3] as u32;
        dst[i] = (px[i] as u32 * a / 255) as u8;
        dst[i + 1] = (px[i + 1] as u32 * a / 255) as u8;
        dst[i + 2] = (px[i + 2] as u32 * a / 255) as u8;
        dst[i + 3] = a as u8;
    }
    SelectObject(dc, old);
    let mask = CreateBitmap(n, n, 1, 1, ptr::null());
    let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: bmp };
    let icon = CreateIconIndirect(&ii);
    DeleteObject(bmp);
    if !mask.is_null() { DeleteObject(mask); }
    DeleteDC(dc);
    ReleaseDC(ptr::null_mut(), screen);
    if icon.is_null() { LoadIconW(ptr::null_mut(), IDI_APPLICATION) } else { icon }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn print_usage() {
    println!("GoPets {} - pet de desktop em Rust puro (Win32, sem Chromium)\n", env!("CARGO_PKG_VERSION"));
    println!("Uso:");
    println!("  gopets                        inicia o app (ou use sem argumentos)");
    println!("  gopets say <texto> [--reaction <r>]   mostra um balão de fala");
    println!("  gopets react <reaction>       {}", pet::builtin_defs().reaction_names().join("|"));
    println!("  gopets status                 estado atual (JSON)");
    println!("  gopets show | hide            mostra/oculta o pet");
    println!("  gopets scale <0.5..2.5>       muda o tamanho");
    println!("  gopets title \"<vocativo>\"      como o pet te chama (ex.: Alex; vazio limpa)");
    println!("  gopets activity <edit|read|search|command|test|build|install|server> [arquivos...]   mostra o chip de atividade (teste)");
    println!("  gopets remind <min> [texto]   te avisa depois de alguns minutos");
    println!("  gopets focus [min]            modo foco (0 encerra)");
    println!("  gopets claude <on|off|status> acompanha o Claude Code (só leitura, sem gastar tokens)");
    println!("  gopets voice check-panel                 verifica a lista de modelos do Rune sem alterar preferências");
    println!("  gopets voice <start|stop|mute|status|key <CHAVE>>  controla a chamada de voz e API Key");
    println!("  gopets highlight <texto> [--mood good_news|progress|problem|done|question]");
    println!("  gopets pets                   lista os pets instalados");
    println!("  gopets use <pet-id>           troca o pet ativo na hora");
    println!("  gopets mcp                    servidor MCP (stdio) para agentes");
    println!("  gopets quit                   encerra o app");
}

fn mcp_call_tool(name: &str, args: &serde_json::Value, defs: &pet::EngineDefs) -> Result<String, String> {
    static RECENT_SAYS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut pending_say: Option<String> = None;
    let payload = match name {
        "gopets_status" => serde_json::json!({"cmd": "status"}),
        "gopets_react" => {
            let reaction = args.get("reaction").and_then(|r| r.as_str()).ok_or_else(|| "campo 'reaction' obrigatorio".to_string())?;
            if !defs.has_reaction(reaction) {
                return Err(format!("reaction desconhecida: {reaction}. Disponiveis: {}", defs.reaction_names().join(", ")));
            }
            serde_json::json!({"cmd": "react", "reaction": reaction})
        }
        "gopets_say" => {
            let message = args.get("message").and_then(|m| m.as_str()).ok_or_else(|| "campo 'message' obrigatorio".to_string())?;
            let clean: String = message.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
            if clean.is_empty() { return Err("mensagem vazia".to_string()); }
            // anti-papagaio: recusa mensagens identicas as ultimas enviadas via MCP (so registra se o envio der certo)
            {
                let recent = RECENT_SAYS.lock().unwrap_or_else(|e| e.into_inner());
                let norm = clean.to_lowercase();
                if recent.iter().any(|m| m.to_lowercase() == norm) {
                    return Err(format!("Mensagem repetida (\"{clean}\"). Personalize com o contexto do que voce acabou de fazer, ex.: 'Terminei a build release do GoPets' ou 'O teste de gaze passou'. Nao repita frases genericas."));
                }
            }
            pending_say = Some(clean.clone());
            let mut v = serde_json::json!({"cmd": "say", "text": clean});
            if let Some(r) = args.get("reaction").and_then(|r| r.as_str()) {
                if !defs.has_reaction(r) {
                    return Err(format!("reaction desconhecida: {r}. Disponiveis: {}", defs.reaction_names().join(", ")));
                }
                v["reaction"] = serde_json::Value::String(r.to_string());
            }
            v
        }
        "gopets_highlight" => {
            let message = args.get("message").and_then(|m| m.as_str()).ok_or_else(|| "campo 'message' obrigatorio".to_string())?;
            let clean: String = message.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
            if clean.is_empty() { return Err("mensagem vazia".to_string()); }
            let mood = args.get("mood").and_then(|m| m.as_str()).unwrap_or("progress");
            if !matches!(mood, "good_news" | "progress" | "problem" | "done" | "question") {
                return Err(format!("mood desconhecido: {mood}. Use: good_news, progress, problem, done ou question."));
            }
            serde_json::json!({"cmd": "highlight", "message": clean, "mood": mood, "session": args.get("session")})
        }
        other => return Err(format!("ferramenta desconhecida: {other}")),
    };
    match cli_request(payload) {
        Some(reply) => {
            let ok = reply.get("ok").and_then(|o| o.as_bool()).unwrap_or(false);
            let text = serde_json::to_string(&reply).unwrap_or_else(|_| "{\"ok\":false}".to_string());
            if ok {
                if let Some(msg) = pending_say {
                    let mut recent = RECENT_SAYS.lock().unwrap_or_else(|e| e.into_inner());
                    if recent.len() >= 8 { recent.remove(0); }
                    recent.push(msg);
                }
                Ok(text)
            } else { Err(text) }
        }
        None => Err("GoPets nao esta rodando (sem resposta em 127.0.0.1:49873).".to_string()),
    }
}

fn run_mcp_server() -> i32 {
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let defs = load_pet(&settings::load().pet_id).map(|p| p.defs).unwrap_or_else(|_| pet::builtin_defs());
    let reactions = defs.reaction_names();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() { continue; }
        let Ok(req) = serde_json::from_str::<serde_json::Value>(line) else {
            let _ = writeln!(out, "{}", serde_json::json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}));
            let _ = out.flush();
            continue;
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(serde_json::Value::Null);
        if id.is_none() {
            continue; // notification (initialized, cancelled, ...)
        }
        let result = match method {
            "initialize" => {
                let proto = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18");
                serde_json::json!({
                    "protocolVersion": proto,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "gopets", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "GoPets e um pet de desktop visivel para o usuario. Use as ferramentas como canal de status com contexto: gopets_status para checar disponibilidade, estado e se o modo voz esta ativo (voice_active); gopets_react para reacoes visuais (idle, thinking, working, editing, running, testing, waiting, waving, success, error, celebrating, love, studying, sleeping, bug, idea, coffee, deploy); gopets_say para baloes visuais curtos (ate 140 chars) em pt-BR; e gopets_highlight EXCLUSIVAMENTE para marcos importantes falados quando o modo voz estiver ativo (ex.: concluiu uma das entregas maiores e ja esta partindo pra proxima, encontrou a causa raiz de um bug, todos os testes passaram). Em gopets_highlight, passe o mood adequado (good_news, progress, problem, done, question) — o agente de voz reescreve com entonacao natural; nunca narre leituras rotineiras de arquivos, e se o modo voz estiver desligado, gopets_highlight e ignorado silenciosamente. Em fluxos com orquestrador e subagentes no OpenCode, APENAS o agente principal/orquestrador deve chamar gopets_say e gopets_highlight; subagentes devem ficar silenciosos no GoPets. Nunca inclua codigo, logs, segredos, URLs ou caminhos completos de arquivo."
                })
            }
            "ping" => serde_json::json!({}),
            "tools/list" => serde_json::json!({
                "tools": [
                    {
                        "name": "gopets_status",
                        "description": "Verifica se o app GoPets esta rodando, o estado atual do pet e se o modo voz esta ativo (voice_active).",
                        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
                    },
                    {
                        "name": "gopets_react",
                        "description": "Define uma reacao visual no pet sem balao de fala. Use para refletir o momento: thinking ao investigar, working ao editar/executar, testing ao rodar testes, waiting ao aguardar algo, success ao concluir, error ao falhar; extras: love, studying, sleeping, bug, idea, coffee, deploy.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"reaction": {"type": "string", "enum": reactions.clone()}},
                            "required": ["reaction"],
                            "additionalProperties": false
                        }
                    },
                    {
                        "name": "gopets_say",
                        "description": "Mostra um balao de fala curto no pet (ate 140 caracteres) e opcionalmente uma reacao. Use em marcos do trabalho com uma mensagem personalizada e variada em pt-BR contando o que acabou de acontecer, citando o assunto real. Em fluxos com orquestrador e subagentes (OpenCode), APENAS o agente principal/orquestrador deve chamar gopets_say; subagentes NAO devem chamar gopets_say. Nunca inclua codigo, logs, segredos, URLs ou caminhos de arquivo.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "message": {"type": "string", "minLength": 1, "maxLength": 140},
                                "reaction": {"type": "string", "enum": reactions.clone()}
                            },
                            "required": ["message"],
                            "additionalProperties": false
                        }
                    },
                    {
                        "name": "gopets_highlight",
                        "description": "Envia um destaque (highlight) em tempo real para o Geodo falar com entonacao natural APENAS quando o modo voz (voice_active=true) estiver ligado. Use somente em marcos reais durante tarefas maiores (ex.: concluiu uma parte importante e esta partindo para a proxima, achou a causa raiz de um bug, os testes passaram/falharam). Nunca narre cada passo interno ou leitura de arquivo. Quando o modo voz esta desligado, esta tool nao faz nada e retorna spoken=false. Apenas o agente principal/orquestrador deve chama-la.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "message": {"type": "string", "minLength": 1, "maxLength": 200},
                                "session": {"type": "string", "description": "ID do chat informado na instrucao de voz ativa."},
                                "mood": {"type": "string", "enum": ["good_news", "progress", "problem", "done", "question"]}
                            },
                            "required": ["message"],
                            "additionalProperties": false
                        }
                    }
                ]
            }),
            "tools/call" => {
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| serde_json::json!({}));
                match mcp_call_tool(name, &args, &defs) {
                    Ok(text) => serde_json::json!({"content": [{"type": "text", "text": text}], "isError": false}),
                    Err(text) => serde_json::json!({"content": [{"type": "text", "text": text}], "isError": true}),
                }
            }
            other => {
                let resp = serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("Method not found: {other}")}});
                let _ = writeln!(out, "{resp}");
                let _ = out.flush();
                continue;
            }
        };
        let resp = serde_json::json!({"jsonrpc": "2.0", "id": id.unwrap(), "result": result});
        let _ = writeln!(out, "{resp}");
        let _ = out.flush();
    }
    0
}

fn cli_request(payload: serde_json::Value) -> Option<serde_json::Value> {
    let sock = UdpSocket::bind("127.0.0.1:0").ok()?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(900)));
    let data = payload.to_string();
    if let Err(e) = sock.send_to(data.as_bytes(), UDP_ADDR) {
        eprintln!("GoPets: falha ao enviar comando: {e}");
        return None;
    }
    let mut buf = [0u8; 4096];
    match sock.recv_from(&mut buf) {
        Ok((n, _)) => serde_json::from_slice(&buf[..n]).ok(),
        Err(e) => {
            eprintln!("GoPets: sem resposta ({e}) - o app está rodando?");
            None
        }
    }
}

fn list_installed_pets() -> Vec<(String, String)> {
    let mut found: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for base in pet_dirs() {
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() { continue; }
            let Some(id) = path.file_name().and_then(|n| n.to_str()).map(|s| s.to_string()) else { continue };
            if found.contains_key(&id) || !path.join("pet.json").is_file() { continue; }
            let name = std::fs::read_to_string(path.join("pet.json")).ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v.get("displayName").and_then(|d| d.as_str()).map(|s| s.to_string()))
                .unwrap_or_else(|| id.clone());
            found.insert(id, name);
        }
    }
    found.into_iter().collect()
}

fn cmd_pets() -> i32 {
    let pets = list_installed_pets();
    let current = cli_request(serde_json::json!({"cmd": "status"}))
        .and_then(|r| r.get("pet").and_then(|p| p.as_str()).map(|s| s.to_string()));
    if pets.is_empty() {
        println!("nenhum pet instalado em {:?}", pet_dirs());
        return 1;
    }
    for (id, name) in &pets {
        let marker = if current.as_deref() == Some(id.as_str()) { "*" } else { " " };
        println!("{marker} {id} - {name}");
    }
    0
}

fn run_cli(args: &[String]) -> i32 {
    let cmd = args[0].as_str();
    match cmd {
        "--help" | "-h" | "help" => { print_usage(); return 0; }
        "--version" | "-V" | "version" => { println!("gopets {}", env!("CARGO_PKG_VERSION")); return 0; }
        _ => {}
    }
    let payload = match cmd {
        "highlight" => {
            let mut text_parts: Vec<String> = Vec::new();
            let mut mood = "progress".to_string();
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                if a == "--mood" || a == "-m" {
                    if let Some(m) = it.next() { mood = m.clone(); }
                } else {
                    text_parts.push(a.clone());
                }
            }
            let msg = text_parts.join(" ");
            if msg.trim().is_empty() { eprintln!("uso: gopets highlight <texto> [--mood good_news|progress|problem|done|question]"); return 2; }
            serde_json::json!({"cmd": "highlight", "message": msg, "mood": mood, "local": true})
        }
        "say" => {
            let mut text_parts: Vec<String> = Vec::new();
            let mut reaction: Option<String> = None;
            let mut it = args[1..].iter();
            while let Some(a) = it.next() {
                if a == "--reaction" || a == "-r" {
                    reaction = it.next().cloned();
                } else {
                    text_parts.push(a.clone());
                }
            }
            let text = text_parts.join(" ");
            if text.trim().is_empty() { eprintln!("uso: gopets say <texto> [--reaction <r>]"); return 2; }
            let mut v = serde_json::json!({"cmd": "say", "text": text});
            if let Some(r) = reaction { v["reaction"] = serde_json::Value::String(r); }
            v
        }
        "react" => {
            let Some(r) = args.get(1) else { eprintln!("uso: gopets react <reaction> [--speak]"); return 2; };
            let mut v = serde_json::json!({"cmd": "react", "reaction": r});
            if args.iter().skip(2).any(|a| a == "--speak") { v["speak"] = serde_json::Value::Bool(true); }
            v
        }
        "pets" => { return cmd_pets(); }
        "claude" => {
            let Some(path) = claude::settings_path() else { eprintln!("pasta do Claude Code não encontrada"); return 1; };
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let done = match args.get(1).map(String::as_str) {
                Some("on") => claude::set_enabled(&path, &exe, true),
                Some("off") => claude::set_enabled(&path, &exe, false),
                Some("status") | None => Ok(()),
                _ => { eprintln!("uso: gopets claude <on|off|status>"); return 2; }
            };
            if let Err(e) = done { eprintln!("erro: {e}"); return 1; }
            println!("acompanhar o Claude Code: {} ({})", if claude::enabled(&path) { "ligado" } else { "desligado" }, path.display());
            return 0;
        }
        "use" => {
            let Some(id) = args.get(1) else { eprintln!("uso: gopets use <pet-id>"); return 2; };
            serde_json::json!({"cmd": "use", "pet": id})
        }
        "title" => {
            let title = args[1..].join(" ");
            serde_json::json!({"cmd": "title", "title": title})
        }
        "activity" => {
            let kind = args.get(1).cloned().unwrap_or_else(|| "edit".to_string());
            let mut files: Vec<String> = Vec::new();
            let mut status: Option<String> = None;
            let mut it = args.iter().skip(2);
            while let Some(a) = it.next() {
                if a == "--status" { status = it.next().cloned(); } else { files.push(a.clone()); }
            }
            let mut v = serde_json::json!({"cmd": "activity", "kind": kind, "files": files});
            if let Some(s) = status { v["status"] = serde_json::Value::String(s); }
            v
        }
        "remind" => {
            let Some(m) = args.get(1).and_then(|s| s.parse::<u64>().ok()) else { eprintln!("uso: gopets remind <minutos> [texto]"); return 2; };
            serde_json::json!({"cmd": "remind", "minutes": m, "text": args[2..].join(" ")})
        }
        "focus" => serde_json::json!({"cmd": "focus", "minutes": args.get(1).and_then(|s| s.parse::<u64>().ok()).unwrap_or(25)}),
        "voice" => {
            let action = args.get(1).map(String::as_str).unwrap_or("status");
            if action == "check-panel" {
                return match ui::check_voice_catalog() {
                    Ok(report) => { println!("{report}"); 0 }
                    Err(error) => { eprintln!("{error}"); 1 }
                };
            }
            if action == "key" {
                let Some(k) = args.get(2) else {
                    eprintln!("uso: gopets voice key <GEMINI_API_KEY>");
                    return 2;
                };
                match settings::save_voice_api_key(k) {
                    Ok(()) => {
                        println!("{{\"ok\":true,\"masked\":\"{}\"}}", settings::mask_api_key(k));
                        return 0;
                    }
                    Err(e) => {
                        eprintln!("erro ao salvar API Key: {e}");
                        return 1;
                    }
                }
            }
            if !matches!(action, "start" | "stop" | "toggle" | "mute" | "status") {
                eprintln!("uso: gopets voice <start|stop|toggle|mute|status|key <CHAVE>>");
                return 2;
            }
            serde_json::json!({"cmd": "voice", "action": action})
        }
        "status" | "show" | "hide" | "quit" => serde_json::json!({"cmd": cmd}),
        "scale" => {
            let Some(s) = args.get(1).and_then(|s| s.parse::<f64>().ok()) else { eprintln!("uso: gopets scale <0.5..2.5>"); return 2; };
            serde_json::json!({"cmd": "scale", "value": s})
        }
        other => { eprintln!("comando desconhecido: {other}\n"); print_usage(); return 2; }
    };
    match cli_request(payload) {
        Some(reply) => {
            let ok = reply.get("ok").and_then(|o| o.as_bool()).unwrap_or(false);
            println!("{}", serde_json::to_string(&reply).unwrap_or_default());
            if ok { 0 } else { 1 }
        }
        None => 1,
    }
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        settings::log(&format!("PANIC: {info}"));
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        if args[0] == "hook" {
            std::process::exit(claude::run_hook(UDP_ADDR));
        }
        if args[0] == "mcp" {
            std::process::exit(run_mcp_server());
        }
        std::process::exit(run_cli(&args));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut dpi = GetDpiForSystem();
        if dpi == 0 { dpi = 96; }
        let dpi_scale = dpi as f32 / 96.0;

        // single instance
        let mutex_name = wide("Local\\GoPets_SingleInstance");
        let mutex = CreateMutexW(ptr::null(), 0, mutex_name.as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            if !mutex.is_null() { CloseHandle(mutex); }
            return;
        }

        let settings = settings::load();
        settings::log(&format!("starting gopets v{} dpi_scale={dpi_scale}", env!("CARGO_PKG_VERSION")));

        let load_started = Instant::now();
        let mut settings = settings;
        let first = load_pet(&settings.pet_id).or_else(|e| {
            // o pet escolhido saiu da pasta: usa o primeiro que estiver instalado
            settings::log(&format!("pet '{}' indisponivel: {e}", settings.pet_id));
            let ids: Vec<String> = list_installed_pets().into_iter().map(|p| p.0).collect();
            ids.iter().find_map(|id| load_pet(id).ok()).ok_or(e)
        });
        if let Ok(p) = &first { settings.pet_id = p.id.clone(); }
        let pet = match first {
            Ok(p) => p,
            Err(e) => {
                settings::log(&format!("failed to load pet '{}': {e}", settings.pet_id));
                if !mutex.is_null() { CloseHandle(mutex); }
                return;
            }
        };
        settings::log(&format!("loaded pet {} ({}) v{} in {} ms ({} variants)", pet.id, pet.display_name, pet.version, load_started.elapsed().as_millis(), pet.variants.len()));

        let behavior = behavior::load();
        let life_state = life::load(&behavior.life);
        let layout0 = Layout::new(settings.scale, dpi_scale);
        let mut win_x;
        let mut win_y;
        match (settings.x, settings.y) {
            (Some(x), Some(y)) => { win_x = x; win_y = y; }
            _ => {
                let r = work_area();
                win_x = r.right - layout0.win_w - (16.0 * dpi_scale) as i32;
                win_y = r.bottom - layout0.win_h;
            }
        }
        clamp_to_work(&mut win_x, &mut win_y, layout0.win_w, layout0.win_h);

        let hinst = GetModuleHandleW(ptr::null());
        let hcursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        let class_w = wide(CLASS_NAME);
        let title_w = wide(WINDOW_TITLE);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: ptr::null_mut(),
            hCursor: hcursor,
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_w.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            settings::log("RegisterClassExW failed");
            if !mutex.is_null() { CloseHandle(mutex); }
            return;
        }
        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        let hwnd = CreateWindowExW(ex_style, class_w.as_ptr(), title_w.as_ptr(), WS_POPUP, win_x, win_y, layout0.win_w, layout0.win_h, ptr::null_mut(), ptr::null_mut(), hinst, ptr::null());
        if hwnd.is_null() {
            settings::log("CreateWindowExW failed");
            if !mutex.is_null() { CloseHandle(mutex); }
            return;
        }
        let visible = settings.visible;
        let mut app = match App::new(hwnd, settings, pet, dpi_scale, win_x, win_y, behavior, life_state) {
            Some(a) => a,
            None => {
                settings::log("App::new failed");
                if !mutex.is_null() { CloseHandle(mutex); }
                return;
            }
        };
        if visible {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            ShowWindow(hwnd, SW_HIDE);
        }
        SetTimer(hwnd, TIMER_TICK, 15, None);

        let mut msg: MSG = zeroed();
        loop {
            let r = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
            if r <= 0 { break; }
            if msg.hwnd == hwnd {
                match msg.message {
                    WM_TIMER => {
                        if msg.wParam == TIMER_TICK { app.tick(); }
                        continue;
                    }
                    WM_LBUTTONDOWN => { app.on_lbutton_down(msg.lParam); continue; }
                    WM_MOUSEMOVE => { app.on_mouse_move(); continue; }
                    WM_LBUTTONUP => { app.on_lbutton_up(msg.lParam); continue; }
                    WM_RBUTTONUP => { app.on_rbutton_up(); continue; }
                    WM_CAPTURECHANGED => { app.on_capture_changed(); continue; }
                    m if m == WM_TRAY => { app.on_tray(msg.lParam); continue; }
                    _ => {}
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if app.quit_requested { break; }
        }
        app.shutdown();
        if !mutex.is_null() { CloseHandle(mutex); }
        settings::log("bye");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_card_spec_titles_and_mappings() {
        let base = agent::TeamView {
            active: 3,
            done_ok: 1,
            done_err: 0,
            total: 4,
            dots: vec![agent::DotState::Active, agent::DotState::Ok, agent::DotState::Error, agent::DotState::Waiting],
            rows: vec![
                agent::TeamRow { id: "w1".into(), name: "Testes".into(), detail: "rodando".into(), tool_kind: "test".into(), phase: agent::WorkerPhase::Working },
                agent::TeamRow { id: "w2".into(), name: "Build".into(), detail: "entrou".into(), tool_kind: String::new(), phase: agent::WorkerPhase::Entering },
            ],
            footer: "+1 ativo · 1 ✓".into(),
            inter_wave: false,
            header_status: "running",
        };
        let spec = team_card_spec(&base, None);
        assert_eq!(spec.title, "Equipe · 3 ativos");
        assert_eq!(spec.done_count, 1);
        assert_eq!(spec.total_count, 4);
        assert_eq!(spec.dots, vec![render::TeamDot::Active, render::TeamDot::Ok, render::TeamDot::Error, render::TeamDot::Waiting]);
        assert_eq!(spec.rows[0].kind, render::TeamRowKind::Working);
        assert_eq!(spec.rows[0].icon, "test");
        assert_eq!(spec.rows[1].kind, render::TeamRowKind::Entering);
        assert_eq!(spec.rows[1].icon, "delegate");

        let one = agent::TeamView { active: 1, ..base.clone() };
        assert_eq!(team_card_spec(&one, None).title, "Equipe · 1 ativo");

        let waiting = agent::TeamView { header_status: "waiting", ..base.clone() };
        assert_eq!(team_card_spec(&waiting, None).title, "Equipe · aguardando");

        let inter_wave = agent::TeamView { active: 0, inter_wave: true, header_status: "running", ..base };
        assert_eq!(team_card_spec(&inter_wave, None).title, "Equipe concluiu");
    }

    #[test]
    fn bubble_queue_priority_and_bounds() {
        let mut q = VecDeque::new();
        // non-urgent shows immediately when idle
        assert_eq!(enqueue_bubble(&mut q, None, false, "lendo".into(), false, false), QueueAction::ShowNow);
        // non-urgent queues when a bubble is active (up to 3)
        assert_eq!(enqueue_bubble(&mut q, Some(false), false, "c1".into(), false, false), QueueAction::Queued);
        assert_eq!(enqueue_bubble(&mut q, Some(false), false, "c2".into(), false, false), QueueAction::Queued);
        assert_eq!(enqueue_bubble(&mut q, Some(false), false, "c3".into(), false, false), QueueAction::Queued);
        assert_eq!(enqueue_bubble(&mut q, Some(false), false, "c4".into(), false, false), QueueAction::Dropped);
        assert_eq!(q.len(), 3);

        // urgent gopets_say preempts non-urgent active bubble and clears stale non-urgent queue
        assert_eq!(enqueue_bubble(&mut q, Some(false), false, "Terminei o PR!".into(), true, true), QueueAction::ShowNow);
        assert!(q.is_empty());

        // non-urgent never overwrites an active urgent bubble
        assert_eq!(enqueue_bubble(&mut q, Some(true), false, "chatter".into(), false, false), QueueAction::Queued);
        assert_eq!(q.len(), 1);

        // urgent automated alert waits behind an active urgent gopets_say bubble, while still clearing non-urgent chatter
        assert_eq!(enqueue_bubble(&mut q, Some(true), false, "Erro nos testes".into(), true, false), QueueAction::Queued);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0], ("Erro nos testes".to_string(), true));

        // when AskView is open, urgent speech queues instead of showing immediately
        assert_eq!(enqueue_bubble(&mut q, None, true, "Resumo final".into(), true, true), QueueAction::Queued);
        assert_eq!(q.len(), 2);
    }
}
