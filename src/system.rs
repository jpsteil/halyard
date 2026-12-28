//! What differs between Linux and Windows: the clock, folders, paper and file names.
use std::path::PathBuf;

/// Say why the app can't open. On Linux the error printed at exit is enough.
#[cfg(not(windows))]
pub fn alert(_: &str) {}
/// There is no console here, so without this a failed start shows nothing.
#[cfg(windows)]
pub fn alert(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // Safe: both strings are null-terminated and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Halyard").as_ptr(), MB_OK | MB_ICONERROR) };
}

/// Keep passwords out of the files a crash can leave behind.
#[cfg(not(windows))]
pub fn no_crash_dumps() {
    // One byte is too small for a dump file, and tells Linux not to start a crash reporter either.
    let l = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
    // Safe: the call only reads `l`.
    unsafe { libc::setrlimit(libc::RLIMIT_CORE, &l) };
}
/// Reports leave out the heap. An administrator can still ask Windows for full dumps.
#[cfg(windows)]
pub fn no_crash_dumps() {
    use windows_sys::Win32::System::ErrorReporting::{WerSetFlags, WER_FAULT_REPORTING_FLAG_NOHEAP};
    // Safe: this only sets a flag for this program.
    unsafe { WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) };
}

/// Say so when Halyard crashes, rather than just closing.
pub fn report_crashes() {
    if !cfg!(windows) { return; }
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

/// Whether people here use US Letter paper rather than A4.
#[cfg(not(windows))]
pub fn letter_paper() -> bool {
    let get = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
    letter_locale(&get("LC_ALL").or_else(|| get("LC_PAPER")).or_else(|| get("LANG")).unwrap_or_default())
}
#[cfg(any(not(windows), test))]
fn letter_locale(locale: &str) -> bool {
    let country = locale.split(['.', '@']).next().and_then(|l| l.split_once('_')).map_or("", |l| l.1);
    matches!(country, "US" | "CA" | "MX" | "PH" | "CL" | "CO" | "VE" | "PR")
}
#[cfg(windows)]
pub fn letter_paper() -> bool {
    use windows_sys::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IPAPERSIZE};
    let mut b = [0u16; 8];
    // Safe: a null name means the user's own region, and the length is the buffer's.
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), LOCALE_IPAPERSIZE, b.as_mut_ptr(), b.len() as i32) };
    // 1 is Letter, 5 Legal, 8 A3 and 9 A4.
    n > 1 && matches!(b[0], 0x31 | 0x35) && b[1] == 0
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
fn clean(name: &str, windows: bool) -> String {
    let bad = |c: char| c == '/' || c.is_control() || windows && matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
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
            ("report. ", "report. ", "report"), ("con.log", "con.log", "_con.log"), ("LPT1", "LPT1", "_LPT1"), ("console.log", "console.log", "console.log"), ("COM10", "COM10", "COM10"),
        ] { assert_eq!((clean(name, false).as_str(), clean(name, true).as_str()), (linux, windows), "{name}"); }
    }
    #[test]
    fn paper_follows_the_country() { assert!(letter_locale("en_US.UTF-8") && letter_locale("es_MX") && !letter_locale("en_GB.UTF-8") && !letter_locale("de_DE@euro") && !letter_locale("C") && !letter_locale("")); }
    #[test]
    fn the_clock_looks_right() {
        let (d, t) = now();
        assert!(d.len() == 10 && d.as_str() > "2026-01-01" && t.len() == 8, "{d} {t}");
    }
}
