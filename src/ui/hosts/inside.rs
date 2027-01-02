//! Looking for text inside the SPOOL files in the list. Where the system has an SQL service for it, it
//! searches a few files at a time. Otherwise, and for files the service can't read, each is fetched
//! whole. That has a connection of its own: what's found can be read meanwhile.
use super::*;
use crate::host::spool;
use std::collections::HashMap;
use std::sync::mpsc::TryRecvError;

/// Ask before searching more files than this.
const MANY: usize = 100;
/// The system searches this many files at once, or fewer with more pages than this. It's long enough to be
/// worth asking, and short enough to see how it's going and to stop it.
const BATCH: usize = 20;
const PAGES: u32 = 500;

pub(super) enum Seen { /// How many matches, and whether only the start of the file was searched.
    Matches(usize, bool), /// Not text.
    Skipped, Failed }
pub(super) enum Step { File(String, Seen), /// Why it ended early, if it did.
    Over(Option<String>) }

#[derive(Default)]
pub(super) struct Inside { /// Waiting for a yes, as there are many.
    ask: Option<Vec<Spooled>>, run: Option<Run>, /// Files in the list that weren't searched.
    left: usize }
/// One search, going on or finished.
struct Run { text: String, total: usize, done: usize, /// How often it's in each file searched.
    seen: HashMap<String, usize>, skipped: usize, failed: usize, cut: usize, going: bool, why: Option<String>, stop: Arc<Stopper>, got: Receiver<Step> }
impl Drop for Run { fn drop(&mut self) { self.stop.stop(); } }

/// What a search needs to run on a thread of its own.
pub(super) struct Job { files: Vec<Spooled>, text: String, stop: Arc<Stopper>, tx: Sender<Step> }
impl Job {
    pub(super) fn start(self, login: (Login, Arc<Grant>, u8), ctx: Context) {
        std::thread::spawn(move || {
            let why = self.search(login, &ctx).err().map(|e| e.to_string());
            let _ = self.tx.send(Step::Over(why));
            ctx.request_repaint();
        });
    }
    fn stopped(&self) -> bool { self.stop.flag.load(Ordering::SeqCst) }
    fn holds(&self, s: std::io::Result<TcpStream>) { *self.stop.sock.lock().unwrap_or_else(|e| e.into_inner()) = s.ok(); }
    fn search(&self, login: (Login, Arc<Grant>, u8), ctx: &Context) -> Result<(), Error> {
        // Whatever is wrong with SQL, the files can still be fetched.
        let mut db = if spool::plain(&self.text) { login.1.using(|| Database::connect(&login.0, login.2)).ok() } else { None };
        let (mut link, mut rest) = (None, &self.files[..]);
        while !rest.is_empty() {
            let mut pages = 0;
            let n = rest.iter().take(BATCH).take_while(|f| { pages += f.pages; pages <= PAGES }).count().max(1);
            let (now, later) = rest.split_at(n);
            rest = later;
            let mut left = now.to_vec();
            if let Some(d) = &mut db {
                self.holds(d.socket());
                if self.stopped() { return Ok(()); }
                let (text, other): (Vec<_>, Vec<_>) = left.into_iter().partition(Spooled::readable);
                left = other;
                match if text.is_empty() { Ok(vec![]) } else { spool::search(d, &text, &self.text) } {
                    Ok(v) => for (f, n) in text.into_iter().zip(v) {
                        let Some(n) = n else { left.push(f); continue };
                        if self.tx.send(Step::File(key(&f), Seen::Matches(n, false))).is_err() { return Ok(()); }
                    },
                    Err(_) => { db = None; left.extend(text); }
                }
                ctx.request_repaint();
            }
            if self.stopped() || !self.fetch(&left, &mut link, &login, ctx)? { return Ok(()); }
        }
        Ok(())
    }
    /// Search these here. `false` if it was stopped.
    fn fetch(&self, files: &[Spooled], link: &mut Option<Spool>, (l, g, level): &(Login, Arc<Grant>, u8), ctx: &Context) -> Result<bool, Error> {
        if let Some(s) = link { self.holds(s.socket()); }
        for f in files {
            let mut again = true;
            let seen = loop {
                if self.stopped() { return Ok(false); }
                if !f.readable() { break Seen::Skipped; }
                if link.is_none() {
                    let s = g.using(|| Spool::connect(l, *level))?;
                    self.holds(s.socket());
                    *link = Some(s);
                    // Stop may have come before there was anything to close.
                    continue;
                }
                match link.as_mut().unwrap().pages(f) {
                    Ok((p, cut)) => break Seen::Matches(find::hits(&p, &self.text).len(), cut),
                    // It may have been deleted since, or belong to someone else. The others can still be searched.
                    Err(Error::Host(_)) => break Seen::Failed,
                    Err(Error::Protocol(_)) => { *link = None; break Seen::Failed; }
                    Err(e) => { *link = None; if self.stopped() { return Ok(false); } if !e.cut() || !std::mem::take(&mut again) { return Err(e); } }
                }
            };
            if self.tx.send(Step::File(key(f), seen)).is_err() { return Ok(false); }
            ctx.request_repaint();
        }
        Ok(true)
    }
}
/// The same for a file whatever its status.
fn key(f: &Spooled) -> String { format!("{} {} {}", title(f), f.date, f.time) }

impl Run {
    fn poll(&mut self) {
        loop {
            let s = match self.got.try_recv() { Ok(s) => s, Err(TryRecvError::Empty) => return, Err(TryRecvError::Disconnected) => { self.going = false; return; } };
            // What was on its way when Stop was pressed still counts, but the closed connection is no news.
            match s {
                Step::File(k, seen) => {
                    self.done += 1;
                    let n = match seen { Seen::Matches(n, cut) => { self.cut += cut as usize; n } Seen::Skipped => { self.skipped += 1; 0 } Seen::Failed => { self.failed += 1; 0 } };
                    self.seen.insert(k, n);
                }
                Step::Over(why) => { if self.going { self.why = why; } self.going = false; }
            }
        }
    }
    fn found(&self) -> usize { self.seen.values().filter(|n| **n > 0).count() }
    fn says(&self) -> String {
        let found = format!("Found in {}", count(self.found() as u64, "file"));
        if self.going { return format!("Searched {} of {}. {found} so far.", commas(self.done as u64), commas(self.total as u64)); }
        let mut s = if self.done < self.total { format!("Stopped after {} of {}. {found}.", commas(self.done as u64), count(self.total as u64, "file")) } else { format!("{found}, of {} searched.", commas(self.total as u64)) };
        for (n, one, more) in [(self.skipped, "isn't text, so it was skipped", "aren't text, so they were skipped"), (self.failed, "couldn't be read", "couldn't be read"), (self.cut, "was too big to search whole", "were too big to search whole")] {
            if n > 0 { s += &format!(" {} {}.", commas(n as u64), if n == 1 { one } else { more }); }
        }
        s
    }
}

impl HostTab {
    pub(super) fn inside_poll(&mut self) { if let Some(r) = &mut self.inside.run { let was = (r.found(), r.going); r.poll(); self.stale |= (r.found(), r.going) != was; } }
    /// How often the text is in this file, if only files with it are to be listed.
    pub(super) fn inside_hits(&self, f: &Spooled) -> Option<usize> { self.inside.run.as_ref().map(|r| r.seen.get(&key(f)).copied().unwrap_or(0)) }
    pub(super) fn inside_text(&self) -> Option<&str> { self.inside.run.as_ref().map(|r| r.text.as_str()) }
    pub(super) fn inside_none(&self) -> Option<&'static str> { self.inside.run.as_ref().map(|r| if r.going { "Nothing found so far" } else { "No file searched here has that text" }) }
    fn unsearched(&self) -> Vec<Spooled> { self.tally.files.iter().map(|&i| &self.spool[i]).filter(|f| self.inside.run.as_ref().is_none_or(|r| !r.seen.contains_key(&key(f)))).cloned().collect() }
    /// After each new tally.
    pub(super) fn inside_left(&mut self) { self.inside.left = if self.inside.run.as_ref().is_some_and(|r| !r.going) { self.unsearched().len() } else { 0 }; }
    /// Do what the search box asks, and say how that's going.
    pub(super) fn inside_row(&mut self, ui: &mut Ui) {
        let want = self.search.inside().map(str::to_string);
        // The tag was removed, or is for other text now.
        if self.inside.run.is_some() && self.inside_text() != want.as_deref() { (self.inside.run, self.stale) = (None, true); self.retally(); }
        let Some(want) = want else { self.inside.ask = None; return };
        let mut go = self.inside.run.is_none() && self.inside.ask.is_none() && !self.busy && !self.tally.files.is_empty();
        if let Some(r) = &mut self.inside.run {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if r.going {
                    if icons::hinted(ui, true, Icon::Stop, "Stop searching", "Keep what was found so far").clicked() { r.stop.stop(); r.going = false; self.stale = true; }
                    ui.add(Spinner::new().size(14.0));
                } else if self.inside.left > 0 { go = ui.add_enabled(!self.busy, Button::new(format!("Search {} more", commas(self.inside.left as u64)))).on_hover_text("Files in the list that weren't searched").clicked(); }
                ui.add(Label::new(RichText::new(r.says()).color(palette(ui.ctx()).dim)).wrap());
            });
            if let Some(e) = &r.why { ui.add(Label::new(RichText::new(format!("The search ended early. {e}")).color(palette(ui.ctx()).bad)).wrap()); }
        }
        if go {
            let files = self.unsearched();
            if files.len() > MANY { self.inside.ask = Some(files); } else { self.search_inside(files, want); }
        }
        self.inside_question(ui.ctx());
    }
    fn inside_question(&mut self, ctx: &Context) {
        let Some(v) = &self.inside.ask else { return };
        let (mut yes, mut no) = (false, false);
        let m = Modal::new(Id::unique("search-inside")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(format!("Search inside {}?", count(v.len() as u64, "file")));
            ui.add(Label::new(format!("They have {} in all. The system has to read every one, or send it to Halyard if it can't search it, so this can take a long time and keeps the system busy. You can stop at any time and keep what was found.", count(v.iter().map(|f| f.pages as u64).sum(), "page"))).wrap());
            theme::dim(ui, "To search fewer, filter the list first.");
            ui.add_space(8.0);
            ui.horizontal(|ui| { yes = primary(ui, "Search them all").clicked(); no = ui.button("Cancel").clicked(); });
        });
        if yes { if let (Some(v), Some(t)) = (self.inside.ask.take(), self.search.inside().map(str::to_string)) { self.search_inside(v, t); } }
        else if no || m.should_close() {
            self.inside.ask = None;
            // What was found before is kept.
            if self.inside.run.is_none() { self.search.not_inside(); }
        }
    }
    /// Search these, adding to what was found before.
    fn search_inside(&mut self, files: Vec<Spooled>, text: String) {
        let (tx, got) = channel();
        let stop = Arc::new(Stopper::default());
        let r = self.inside.run.get_or_insert_with(|| Run { text: text.clone(), total: 0, done: 0, seen: HashMap::new(), skipped: 0, failed: 0, cut: 0, going: true, why: None, stop: stop.clone(), got: channel().1 });
        (r.total, r.going, r.why, r.stop, r.got) = (r.done + files.len(), true, None, stop.clone(), got);
        self.stale = true;
        self.send(Ask::Inside(Job { files, text, stop, tx }));
    }
    #[cfg(test)]
    pub fn inside(&self) -> Option<(bool, usize, usize, String)> { self.inside.run.as_ref().map(|r| (r.going, r.done, r.found(), r.says())) }
    #[cfg(test)]
    pub fn listed(&self) -> Vec<String> { self.tally.rows.iter().filter_map(|r| if let Row::File(i) = r { Some(self.spool[*i].name.clone()) } else { None }).collect() }
    #[cfg(test)]
    pub fn spool_files(&mut self) -> &mut Vec<Spooled> { self.stale = true; &mut self.spool }
}
