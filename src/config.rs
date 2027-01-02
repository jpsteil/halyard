//! Saved systems and preferences. Passwords are never written here.
use crate::host::Ports;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    pub name: String, pub host: String, pub port: u16, pub tls: bool, pub user: String, pub device: String, pub wide: bool,
    /// The keyboard type its terminals say they have, which decides their characters; empty is US English.
    pub keyboard: String,
    /// Sign terminals on with the sign-on the other tabs share.
    pub sign_on: bool,
    /// Ask before running SQL that changes data.
    pub production: bool,
    /// Certificate fingerprint the user chose to trust.
    pub pin: String,
    /// The password level this system used last; a weaker one needs the user's say-so.
    pub level: Option<u8>,
    /// A theme for while its tabs are showing; empty for the usual one.
    pub theme: String,
    /// How its terminals look, once chosen in its settings.
    pub look: Option<Look>,
    /// The colour of the dot on its connected tabs, if not the theme's green.
    pub dot: Option<u32>,
    /// Libraries AI tools may change. They can't use the system at all if neither these nor folders are named.
    pub ai: Vec<String>,
    /// IFS folders AI tools may use without asking.
    pub ai_folders: Vec<String>,
    /// The port SSH uses; 0 for the usual one.
    pub ssh_port: u16,
    /// The SSH server's key, once the user has accepted it.
    pub ssh_key: String,
    /// Hold on to the password in memory while signed on, as SSH can't use the scrambled form.
    pub keep_password: bool,
    /// Ports of the system that SSH brings to this computer.
    pub forwards: Vec<Forward>,
    /// The port of its web console, once it has been opened. Kept, as the browser remembers things by it.
    pub web_port: u16,
    #[serde(skip)]
    pub ports: Option<Ports>,
}
impl Default for System {
    fn default() -> Self { System { name: String::new(), host: String::new(), port: 992, tls: true, user: String::new(), device: String::new(), wide: true, keyboard: String::new(), sign_on: false, production: false, pin: String::new(), level: None, theme: String::new(), look: None, dot: None, ai: vec![], ai_folders: vec![], ssh_port: 0, ssh_key: String::new(), keep_password: false, forwards: vec![], web_port: 0, ports: None } }
}
impl System {
    pub fn title(&self) -> &str { if self.name.is_empty() { &self.host } else { &self.name } }
    /// Whether AI tools may use it at all. They never can if it's a production system.
    pub fn for_ai(&self) -> bool { !self.production && !(self.ai.is_empty() && self.ai_folders.is_empty()) }
    /// The port to use for SSH. PUB400, the public system, has its own.
    pub fn ssh(&self) -> u16 { if self.ssh_port > 0 { self.ssh_port } else if self.host.trim().eq_ignore_ascii_case("pub400.com") { 2222 } else { 22 } }
    /// Whether an open tab was started from this saved system.
    pub fn same_entry(&self, o: &System) -> bool { (&self.name, &self.host, self.port) == (&o.name, &o.host, o.port) }
    pub fn host_ports(&self) -> Ports { self.ports.unwrap_or_else(|| Ports::standard(self.tls)) }
}

/// A port on this computer that leads to one on the system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forward { pub here: u16, pub there: u16 }
impl Forward {
    /// Where a browser finds it. By number, as the name `localhost` can also lead to another program.
    pub fn address(&self) -> String { format!("{}://127.0.0.1:{}", if self.there % 1000 == 443 { "https" } else { "http" }, self.here) }
    /// The port to use here if none is given. The low ones aren't for everyone to use.
    pub fn usual(there: u16) -> u16 { if there < 1024 { there + 8000 } else { there } }
}

/// The shape of the terminal's cursor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cursor { #[default] Bar, Block, Underline }

/// How terminals look.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look { /// One of `theme::SCREENS`; empty means the first.
    pub colors: String, /// Used by "Custom": background, then the seven display colours.
    pub custom: Option<[u32; 8]>, /// Used by "Custom": input fields, their lines and the cursor. Worked out from the others if missing.
    pub surface: Option<[u32; 3]>, /// Largest text size; 0 fits the window.
    pub size: f32, pub cursor: Cursor }

/// What terminal keys do, and how terminals look on a system whose own look was never set.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings { #[serde(flatten)] pub look: Look, pub keys: crate::ui::keys::Map, pub macros: Vec<crate::ui::macros::Macro> }

/// Tabs that open together.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSet { pub name: String, pub tabs: Vec<SavedTab>, /// Open when Halyard starts.
    pub start: bool }
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedTab { pub system: String, pub host: String, pub port: u16, /// "5250", "spool", "files", "source", "sql" or "ssh".
    pub tool: String }
impl SavedTab {
    /// The saved system this meant, even if it was renamed since.
    pub fn find<'a>(&self, all: &'a [System]) -> Option<&'a System> {
        let host = |s: &&System| s.host == self.host;
        all.iter().filter(host).find(|s| s.name == self.system && s.port == self.port).or_else(|| all.iter().filter(host).find(|s| s.name == self.system || s.port == self.port)).or_else(|| all.iter().find(host))
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config { pub systems: Vec<System>, /// One of `theme::THEMES`.
    pub theme: String, /// What version 0.1.0 used, still written for it.
    pub light: bool, pub terminal: TerminalSettings, pub sets: Vec<SessionSet>, pub api: Api, /// Never look for a newer version.
    pub skip_updates: bool, /// Open tabs, folders, files and members with two clicks, not one.
    pub double_click: bool, /// Close 5250 sessions that are in use without asking.
    pub close_unasked: bool, /// Don't show the outline beside RPG and DDS source.
    pub no_outline: bool, #[serde(skip)] pub temporary: bool }

/// The REST API, for other programs on this computer.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Api { pub on: bool, pub port: u16, pub token: String, /// Let AI tools in, by a token of their own.
    pub ai: bool, pub ai_token: String }
impl Default for Api { fn default() -> Self { Api { on: false, port: crate::api::PORT, token: String::new(), ai: false, ai_token: String::new() } } }

pub use crate::system::settings_folder as folder;
pub fn file() -> Option<PathBuf> { folder().map(|d| d.join("config.json")) }
impl Config {
    pub fn load() -> Result<Config, String> {
        let Some(p) = file().filter(|p| p.exists()) else { return Ok(Config::default()) };
        let s = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        serde_json::from_str(&s).map(Config::upgraded).map_err(|e| format!("{}: {e}", p.display()))
    }
    fn upgraded(mut self) -> Config {
        if self.theme.is_empty() { self.theme = if self.light { "Light" } else { "Dark" }.into(); }
        self
    }
    /// The saved system a tab was opened from.
    fn entry(&self, s: &System) -> Option<&System> { self.systems.iter().find(|x| x.same_entry(s)) }
    pub fn look(&self, s: &System) -> &Look { self.entry(s).and_then(|x| x.look.as_ref()).unwrap_or(&self.terminal.look) }
    pub fn dot(&self, s: &System) -> Option<u32> { self.entry(s)?.dot }
    pub fn theme(&self, s: Option<&System>) -> &str { s.and_then(|s| self.entry(s)).map(|x| x.theme.as_str()).filter(|t| !t.is_empty()).unwrap_or(&self.theme) }
    pub fn save(&self) -> Result<(), String> {
        if self.temporary { return Ok(()); }
        let p = file().ok_or("No home folder")?;
        let write = || crate::system::write_private(&p, &serde_json::to_vec_pretty(self)?);
        write().map_err(|e| format!("Couldn't save settings: {e}"))
    }
}

/// Systems described by the user's existing emulator session files (`.hod`).
pub fn import() -> Vec<System> {
    let Some(home) = std::env::home_dir() else { return vec![] };
    let mut out: Vec<System> = vec![];
    // Windows keeps these under Documents.
    let dirs = [home.join("IBM/iAccessClient/Emulator"), home.join("Documents/IBM/iAccessClient/Emulator")];
    for e in dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| !x.eq_ignore_ascii_case("hod")) { continue; }
        let Ok(b) = std::fs::read(&p) else { continue };
        let name = p.file_stem().unwrap_or_default().to_string_lossy();
        out.extend(parse_session(&String::from_utf8_lossy(&b), &name));
    }
    out
}
fn parse_session(s: &str, name: &str) -> Option<System> {
    let mut in_terminal = false;
    let mut v = System { name: name.to_string(), port: 23, tls: false, wide: false, ..Default::default() };
    for line in s.lines() {
        let line = line.trim();
        if line.starts_with('[') { in_terminal = line == "[Terminal]"; continue; }
        let Some((k, val)) = line.split_once('=').filter(|_| in_terminal) else { continue };
        match k.to_ascii_lowercase().as_str() {
            "host" => v.host = val.to_string(),
            "port" => v.port = val.parse().unwrap_or(23),
            "ssl" => v.tls = val == "true",
            "userid" => v.user = val.to_string(),
            "workstationid" => v.device = val.to_string(),
            "screensize" => v.wide = val == "5",
            _ => {}
        }
    }
    (!v.host.is_empty()).then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn older_settings_still_load() {
        let old = |s: &str| serde_json::from_str::<Config>(s).unwrap().upgraded();
        let c = old(r#"{"systems":[{"name":"A","host":"h"}],"light":true}"#);
        assert_eq!((c.theme.as_str(), c.systems.len(), c.sets.len(), c.terminal.look.size), ("Light", 1, 0, 0.0));
        assert_eq!((old("{}").theme.as_str(), old("{}").skip_updates), ("Dark", false));
        let c = Config { theme: "Plum".into(), terminal: TerminalSettings { look: Look { custom: Some([1; 8]), surface: Some([2; 3]), size: 18.0, cursor: Cursor::Block, ..Default::default() }, ..Default::default() }, ..c };
        assert_eq!(serde_json::to_string(&old(&serde_json::to_string(&c).unwrap())).unwrap(), serde_json::to_string(&c).unwrap());
    }
    #[test]
    fn a_system_can_look_different() {
        // As 0.1.4 wrote it.
        let mut c = serde_json::from_str::<Config>(r#"{"systems":[{"name":"A","host":"h"},{"name":"B","host":"h"}],"theme":"Plum","terminal":{"colors":"Green","size":18.0,"keys":{},"macros":[]}}"#).unwrap();
        assert_eq!((c.terminal.look.colors.as_str(), c.terminal.look.size, c.terminal.look.cursor), ("Green", 18.0, Cursor::Bar));
        c.systems[1].dot = Some(0xFF8800);
        (c.systems[1].theme, c.systems[1].look) = ("Light".into(), Some(Look { colors: "Amber".into(), ..Default::default() }));
        let c: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        let (a, b) = (&c.systems[0], &c.systems[1]);
        assert_eq!((c.look(a).colors.as_str(), c.look(b).colors.as_str()), ("Green", "Amber"));
        assert_eq!((c.theme(Some(a)), c.theme(Some(b)), c.theme(None)), ("Plum", "Light", "Plum"));
        assert_eq!((c.dot(a), c.dot(b)), (None, Some(0xFF8800)));
    }
    #[test]
    fn sets_find_their_systems() {
        let s = |n: &str, h: &str, port| System { name: n.into(), host: h.into(), port, ..Default::default() };
        let all = [s("A", "h", 23), s("B", "h", 992), s("C", "x", 23)];
        let t = |n: &str, h: &str, port| SavedTab { system: n.into(), host: h.into(), port, tool: "sql".into() }.find(&all).map(|s| s.name.clone());
        assert_eq!((t("B", "h", 992), t("New", "h", 992), t("New", "x", 1), t("A", "gone", 23)), (Some("B".into()), Some("B".into()), Some("C".into()), None));
    }
    #[test]
    fn session_file_import() {
        let v = parse_session("[Icon]\nhost=no\n[Terminal]\nhost=sys.example\nport=992\nSSL=true\nscreenSize=5\n[X]\nport=1\n", "work").unwrap();
        assert_eq!((v.name.as_str(), v.host.as_str(), v.port, v.tls, v.wide), ("work", "sys.example", 992, true, true));
        assert!(parse_session("[Terminal]\nport=23\n", "x").is_none());
    }
}
