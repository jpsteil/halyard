//! The one copy of a sign-on that Halyard keeps, in memory that isn't swapped
//! to disk and is wiped when the last tab using it lets go.
use super::auth;
use crate::net::{Error, Result};
use std::alloc::{alloc_zeroed, dealloc, handle_alloc_error, Layout};
use std::sync::Mutex;
use zeroize::{Zeroize, Zeroizing};

/// Bytes on pages of their own, so locking and wiping touch nothing else.
struct Locked { p: *mut u8, len: usize, layout: Layout }
// Safe: the memory belongs to this value alone and only changes when it's dropped.
unsafe impl Send for Locked {}
unsafe impl Sync for Locked {}
impl Locked {
    fn new(b: &[u8]) -> Locked {
        let page = page_size();
        let layout = Layout::from_size_align(b.len().max(1).next_multiple_of(page), page).expect("pages are a valid layout");
        // Safe: the layout isn't empty, null is ruled out, and `b` fits.
        let p = unsafe {
            let p = alloc_zeroed(layout);
            if p.is_null() { handle_alloc_error(layout) }
            protect(p, layout.size());
            std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
            p
        };
        Locked { p, len: b.len(), layout }
    }
    // Safe: `p` holds `len` bytes for as long as this value lives.
    fn get(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.p, self.len) } }
}
impl Drop for Locked {
    fn drop(&mut self) {
        // Safe: this is the last use of memory that `new` allocated with this layout.
        unsafe {
            std::slice::from_raw_parts_mut(self.p, self.layout.size()).zeroize();
            release(self.p, self.layout.size());
            dealloc(self.p, self.layout);
        }
    }
}
// Locking can be refused, by a limit for instance. Signing on matters more, so go on without it.
#[cfg(not(windows))]
fn page_size() -> usize { usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok().filter(|n| n.is_power_of_two()).unwrap_or(4096) }
#[cfg(not(windows))]
unsafe fn protect(p: *mut u8, n: usize) { unsafe { libc::mlock(p.cast(), n); #[cfg(target_os = "linux")] libc::madvise(p.cast(), n, libc::MADV_DONTDUMP); } }
#[cfg(not(windows))]
unsafe fn release(p: *mut u8, n: usize) { unsafe { #[cfg(target_os = "linux")] libc::madvise(p.cast(), n, libc::MADV_DODUMP); libc::munlock(p.cast(), n); } }
#[cfg(windows)]
fn page_size() -> usize { 4096 }
#[cfg(windows)]
unsafe fn protect(p: *mut u8, n: usize) { unsafe { windows_sys::Win32::System::Memory::VirtualLock(p.cast(), n); } }
#[cfg(windows)]
unsafe fn release(p: *mut u8, n: usize) { unsafe { windows_sys::Win32::System::Memory::VirtualUnlock(p.cast(), n); } }

enum State { /// As typed, until a system says which scheme it uses.
    Typed(Locked), /// Only what that scheme needs: it can sign on, but isn't the password.
    Kept(u8, Locked) }

/// A password on its way to becoming a sign-on for one user.
pub struct Secret(Mutex<State>, /// The password itself, if something needs it: SSH can't use the scrambled form.
    Mutex<Option<Locked>>);
impl Secret {
    /// Takes the text and wipes it.
    pub fn typed(password: impl Into<Zeroizing<String>>) -> Secret { let p = password.into(); Secret(Mutex::new(State::Typed(Locked::new(p.as_bytes()))), Mutex::new(None)) }
    /// Hold on to the password as well, until `forget`. Only right after typing.
    pub fn keeping(self) -> Secret { if let State::Typed(p) = &*self.state() { *self.kept() = Some(Locked::new(p.get())); } self }
    fn kept(&self) -> std::sync::MutexGuard<'_, Option<Locked>> { self.1.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn plain(&self) -> Option<Zeroizing<String>> { self.kept().as_ref().and_then(|p| std::str::from_utf8(p.get()).ok().map(|s| Zeroizing::new(s.into()))) }
    pub fn forget(&self) { *self.kept() = None; }
    /// Whether this could be a password. Always so once it has been used.
    pub fn plausible(&self) -> bool {
        match &*self.state() { State::Typed(p) => std::str::from_utf8(p.get()).is_ok_and(|s| (1..=128).contains(&s.chars().count())), State::Kept(..) => true }
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> { self.0.lock().unwrap_or_else(|e| e.into_inner()) }
    /// Work with the scrambled form for a scheme. The first use wipes the password.
    pub fn with<T>(&self, scheme: u8, user: &str, f: impl FnOnce(&[u8]) -> T) -> Result<T> {
        let mut s = self.state();
        if let State::Typed(p) = &*s {
            let token = auth::token(scheme, user, std::str::from_utf8(p.get()).unwrap_or_default());
            let kept = Locked::new(&token);
            *s = State::Kept(scheme, kept);
        }
        match &*s {
            State::Kept(k, t) if *k == scheme => Ok(f(t.get())),
            // Refused, so that no tab goes on trying this sign-on.
            _ => Err(Error::Refused("The system's password level changed. Type your password again".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_password_goes_after_its_first_use() {
        let s = Secret::typed("Purple7Fox".to_string());
        assert!(s.plausible() && matches!(&*s.state(), State::Typed(p) if p.get() == b"Purple7Fox"));
        let first = s.with(1, "JIM", <[u8]>::to_vec).unwrap();
        assert!(matches!(&*s.state(), State::Kept(1, t) if t.get() == first && first.len() == 20));
        assert_eq!(s.with(1, "JIM", <[u8]>::to_vec).unwrap(), first);
        // Another scheme can't be served without the password.
        assert!(matches!(s.with(0, "JIM", <[u8]>::to_vec), Err(Error::Refused(_))) && s.plausible());
    }
    #[test]
    fn the_password_stays_only_if_asked() {
        let s = Secret::typed("Purple7Fox".to_string());
        assert!(s.plain().is_none());
        let s = s.keeping();
        s.with(1, "JIM", |_| ()).unwrap();
        assert_eq!(s.plain().unwrap().as_str(), "Purple7Fox");
        s.forget();
        assert!(s.plain().is_none() && s.with(1, "JIM", |_| ()).is_ok());
    }
    #[test]
    fn odd_lengths() {
        assert!(!Secret::typed(String::new()).plausible());
        assert!(Secret::typed("é".repeat(128)).plausible() && !Secret::typed("é".repeat(9000)).plausible());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn the_page_is_locked_and_left_out_of_dumps() {
        let l = Locked::new(b"x");
        let maps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let at = l.p as usize;
        let mut flags = None;
        let mut inside = false;
        for line in maps.lines() {
            if let Some((a, b)) = line.split(' ').next().and_then(|r| r.split_once('-')) { if let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16)) { inside = (a..b).contains(&at); } }
            if inside && line.starts_with("VmFlags:") { flags = Some(line.to_string()); }
        }
        let flags = flags.unwrap();
        assert!(flags.contains(" lo") && flags.contains(" dd"), "{flags}");
    }
}
