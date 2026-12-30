//! What differs between Linux and Windows: the clock, folders and file names.
use std::path::PathBuf;

/// Say why the app can't open. On Linux the error printed at exit is enough.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn alert(_: &str) {}
/// An app opened from Finder has no console either. The text is passed as an argument, so it can't run as script.
#[cfg(target_os = "macos")]
pub fn alert(text: &str) {
    let script = ["-e", "on run a", "-e", "display dialog (item 1 of a) with title \"Halyard\" buttons {\"OK\"} default button 1 with icon stop", "-e", "end run", "--"];
    let _ = std::process::Command::new("/usr/bin/osascript").args(script).arg(text).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
}
/// There is no console here, so without this a failed start shows nothing.
#[cfg(windows)]
pub fn alert(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // Safe: both strings are null-terminated and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Halyard").as_ptr(), MB_OK | MB_ICONERROR) };
}

/// Whether only X11 windows get this desktop's own title bar. Not on enlarged
/// screens, where X11 windows can be blurred.
#[cfg(target_os = "linux")]
pub fn title_bar_needs_x11() -> bool {
    use wayland_client::{Connection, Dispatch, QueueHandle, protocol::{wl_output::{self, WlOutput}, wl_registry::{self, WlRegistry}}};
    #[derive(Default)]
    struct Seen { draws: bool, enlarged: bool }
    impl Dispatch<WlRegistry, ()> for Seen {
        fn event(s: &mut Seen, r: &WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Seen>) {
            if let wl_registry::Event::Global { name, interface, version } = e {
                s.draws |= interface == "zxdg_decoration_manager_v1";
                if interface == "wl_output" { r.bind::<WlOutput, _, _>(name, version.min(2), q, ()); }
            }
        }
    }
    impl Dispatch<WlOutput, ()> for Seen {
        fn event(s: &mut Seen, _: &WlOutput, e: wl_output::Event, _: &(), _: &Connection, _: &QueueHandle<Seen>) { if let wl_output::Event::Scale { factor } = e { s.enlarged |= factor > 1; } }
    }
    if std::env::var_os("DISPLAY").is_none_or(|d| d.is_empty()) { return false; }
    let look = || -> Option<Seen> {
        let c = Connection::connect_to_env().ok()?;
        let (mut q, mut s) = (c.new_event_queue(), Seen::default());
        c.display().get_registry(&q.handle(), ());
        // The first answer lists the screens, the second describes them.
        for _ in 0..2 { q.roundtrip(&mut s).ok()?; }
        Some(s)
    };
    look().is_some_and(|s| !s.draws && !s.enlarged)
}

/// Keep passwords out of the files a crash can leave behind.
#[cfg(not(windows))]
pub fn no_crash_dumps() {
    // One byte is too small for a dump file, and tells Linux not to start a crash reporter either.
    let l = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
    // Safe: the call only reads `l`.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &l) };
}
/// Write to the command window Halyard was started from. Windows doesn't give
/// apps with windows of their own one.
#[cfg(windows)]
pub fn use_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // Safe: this takes no pointers, and failing only means there's no such window.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}
#[cfg(not(windows))]
pub fn use_console() {}

/// Reports leave out the heap. An administrator can still ask Windows for full dumps.
#[cfg(windows)]
pub fn no_crash_dumps() {
    use windows_sys::Win32::System::ErrorReporting::{WerSetFlags, WER_FAULT_REPORTING_FLAG_NOHEAP};
    // Safe: this only sets a flag for this program.
    unsafe { WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) };
}

/// Say so when Halyard crashes, rather than just closing.
pub fn report_crashes() {
    if !cfg!(any(windows, target_os = "macos")) { return; }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        usual(p);
        // One message is enough, however many threads go down with it.
        static SHOWN: std::sync::Once = std::sync::Once::new();
        let what = p.payload_as_str().unwrap_or("unknown error");
        let place = p.location().map_or(String::new(), |l| format!("\n{}:{}", l.file(), l.line()));
        let text = format!("Halyard ran into a problem and may need to close.\n\n{what}{place}\n\nVersion {}", env!("CARGO_PKG_VERSION"));
        // On its own thread, so the box doesn't run the crashed window's events.
        SHOWN.call_once(|| { let _ = std::thread::Builder::new().spawn(move || alert(&text)).map(|t| t.join()); });
    }));
}

/// The current local time as (date, time).
pub fn now() -> (String, String) {
    let (y, mo, d, h, mi, s) = clock();
    (format!("{y}-{mo:02}-{d:02}"), format!("{h:02}:{mi:02}:{s:02}"))
}

#[cfg(not(windows))]
fn clock() -> (i32, i32, i32, i32, i32, i32) {
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    // Safe: both pointers are to live locals of the right type.
    unsafe { libc::localtime_r(&s, &mut t) };
    (t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec)
}
#[cfg(windows)]
fn clock() -> (i32, i32, i32, i32, i32, i32) {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    // Safe: the pointer is to a live local of the right type.
    unsafe { GetLocalTime(&mut t) };
    (t.wYear.into(), t.wMonth.into(), t.wDay.into(), t.wHour.into(), t.wMinute.into(), t.wSecond.into())
}

/// Whether the desktop asks for light windows, where the window system itself
/// doesn't say. Windows does say, so this only matters on Linux.
#[cfg(windows)]
pub fn prefers_light() -> bool { false }
#[cfg(not(windows))]
pub fn prefers_light() -> bool {
    let out = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "color-scheme"]).stderr(std::process::Stdio::null()).output();
    out.is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).contains("prefer-dark"))
}

/// Close the settings folder to other users, along with the files that older
/// versions left readable. On Windows the user's profile already does this.
pub fn protect_settings() {
    #[cfg(unix)]
    if let Some(d) = settings_folder() { protect(&d); }
}
#[cfg(unix)]
fn protect(folder: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    // The folder comes first: the window's place is written there by eframe, which doesn't restrict it.
    let _ = make_private(folder);
    for f in ["config.json", "window.ron", "queries.json", "sql-log.json"] {
        let p = folder.join(f);
        if p.is_file() { let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)); }
    }
}
/// Make sure a folder exists and only its owner can open it.
fn make_private(folder: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?; }
    Ok(())
}
/// Replace a settings file in one step. Only the owner may read it, since it
/// can name systems and users, and hold statements and macros.
pub fn write_private(p: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = p.parent().filter(|d| !d.exists()) { make_private(d)?; }
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); }
    let mut f = o.open(&tmp)?;
    // The mode above applies only to a new file.
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; f.set_permissions(std::fs::Permissions::from_mode(0o600))?; }
    f.write_all(data)?;
    drop(f);
    std::fs::rename(tmp, p)
}

/// Open a file, folder or web page with the program this computer uses for its kind.
#[cfg(test)]
pub fn open(_: &std::path::Path) -> std::io::Result<()> { Ok(()) }
#[cfg(not(any(windows, test)))]
pub fn open(p: &std::path::Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let s = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(p).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    if s.success() { Ok(()) } else { Err(std::io::Error::other("no program here opens it")) }
}
#[cfg(all(windows, not(test)))]
pub fn open(p: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let p: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    // Safe: the path is null-terminated and outlives the call; the rest may be null.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), p.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    // Up to 32 is an error.
    if r as usize > 32 { Ok(()) } else { Err(std::io::Error::other("no program here opens it")) }
}

/// Where settings, saved queries and the query log live.
#[cfg(not(windows))]
pub fn settings_folder() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".config")))?;
    Some(base.join("halyard"))
}
/// This is inside the user's own profile, which other users can't read.
#[cfg(windows)]
pub fn settings_folder() -> Option<PathBuf> { std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(|d| PathBuf::from(d).join("Halyard")) }

pub fn downloads_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    let d = known_downloads().unwrap_or_else(|| home.join("Downloads"));
    if d.is_dir() { d } else { home }
}
#[cfg(not(windows))]
fn known_downloads() -> Option<PathBuf> { None }
/// Companies often move this folder, so ask rather than assume.
#[cfg(windows)]
fn known_downloads() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath}};
    let mut p: *mut u16 = std::ptr::null_mut();
    // Safe: on success `p` is a null-terminated string that we must free, and
    // freeing null after a failure is allowed.
    unsafe {
        let ok = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut p) == 0 && !p.is_null();
        let r = ok.then(|| { let n = (0..).take_while(|&i| *p.add(i) != 0).count(); PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, n))) });
        CoTaskMemFree(p as _);
        r
    }
}

/// A name from the IBM i made safe to save under here.
pub fn file_name(name: &str) -> String { clean(name, cfg!(windows)) }
/// Characters that show as nothing, or that reverse the text after them, and
/// so can make a program's name look like a document's.
fn unseen(c: char) -> bool {
    matches!(c, '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{2800}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E0FFF}')
}
fn clean(name: &str, windows: bool) -> String {
    let bad = |c: char| c == '/' || c.is_control() || unseen(c) || windows && matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
    let mut s: String = name.chars().map(|c| if bad(c) { '_' } else { c }).collect();
    if windows {
        s.truncate(s.trim_end_matches(['.', ' ']).len());
        // Windows keeps these names for devices, whatever the extension.
        let stem = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
        let port = |p: &str| stem.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')));
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || port("COM") || port("LPT") { s.insert(0, '_'); }
    }
    if s.trim_matches('.').is_empty() { "download".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_safe_on_both_systems() {
        for (name, linux, windows) in [
            ("../../etc/passwd", ".._.._etc_passwd", ".._.._etc_passwd"), ("..", "download", "download"), ("", "download", "download"),
            ("a:b*c?.txt", "a:b*c?.txt", "a_b_c_.txt"), ("..\\..\\x", "..\\..\\x", ".._.._x"), ("C:\\x", "C:\\x", "C__x"),
            ("report. ", "report. ", "report"), ("con.log", "con.log", "_con.log"), ("LPT1", "LPT1", "_LPT1"), ("invoice\u{202E}fdp.exe", "invoice_fdp.exe", "invoice_fdp.exe"), ("a\u{200B}.pdf\u{FEFF}", "a_.pdf_", "a_.pdf_"), ("Résumé 報告.pdf", "Résumé 報告.pdf", "Résumé 報告.pdf"), ("console.log", "console.log", "console.log"), ("COM10", "COM10", "COM10"),
        ] { assert_eq!((clean(name, false).as_str(), clean(name, true).as_str()), (linux, windows), "{name}"); }
    }
    #[cfg(unix)]
    #[test]
    fn settings_are_closed_to_others() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("halyard-private-{}", std::process::id()));
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let open = |p: &std::path::Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        // As older versions left them.
        std::fs::create_dir_all(&d).unwrap();
        open(&d, 0o775);
        for f in ["config.json", "window.ron"] { std::fs::write(d.join(f), "old").unwrap(); open(&d.join(f), 0o664); }
        protect(&d);
        assert_eq!((mode(&d), mode(&d.join("config.json")), mode(&d.join("window.ron"))), (0o700, 0o600, 0o600));
        // A new version replaces the file and stays private.
        open(&d.join("config.json"), 0o664);
        write_private(&d.join("config.json"), b"new").unwrap();
        assert_eq!((mode(&d.join("config.json")), std::fs::read(d.join("config.json")).unwrap().as_slice()), (0o600, &b"new"[..]));
        write_private(&d.join("made/x.json"), b"").unwrap();
        assert_eq!((mode(&d.join("made")), mode(&d.join("made/x.json"))), (0o700, 0o600));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn the_clock_looks_right() {
        let (d, t) = now();
        assert!(d.len() == 10 && d.as_str() > "2026-01-01" && t.len() == 8, "{d} {t}");
    }
}
