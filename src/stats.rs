//! Resumo do dia (stats.json): quantas tarefas, quanto tempo e o que o agente mexeu.
use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    day: String,
    tasks: u32,
    secs: u64,
    files: usize,
    commands: u32,
    errors: u32,
}

fn today() -> String {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

fn path() -> std::path::PathBuf { crate::settings::data_dir().join("stats.json") }

impl Stats {
    pub fn load() -> Self {
        std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn roll(&mut self) {
        let d = today();
        if self.day != d { *self = Self { day: d, ..Default::default() }; }
    }

    pub fn add(&mut self, secs: u64, files: usize, commands: u32, errors: u32) {
        self.roll();
        self.tasks += 1;
        self.secs += secs;
        self.files += files;
        self.commands += commands;
        self.errors += errors;
        if let Ok(j) = serde_json::to_string_pretty(self) { let _ = std::fs::write(path(), j + "\n"); }
    }

    pub fn line(&mut self) -> String {
        self.roll();
        if self.tasks == 0 { return "Hoje ainda não terminei nenhuma tarefa.".into(); }
        let t = if self.tasks == 1 { "1 tarefa".to_string() } else { format!("{} tarefas", self.tasks) };
        format!("Hoje: {t} em {}, {} edições de arquivo, {} comandos e {} erros.", crate::agent::spoken(self.secs), self.files, self.commands, self.errors)
    }
}
