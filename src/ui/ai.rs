//! AI tools, over the Model Context Protocol. They read and write source in the
//! libraries named for them; anything that reaches further is put to the user first.
use super::remote::{Pending, Wait, OPENING, RUNNING};
use super::{macros::{hidden_anywhere, Macro, Step}, signon::Grant, theme::{self, palette}, App, Gate};
use crate::api::{Answer, Call};
use crate::config::System;
use crate::host::{assist::{self, Work}, compile, database::Database, download::{self, Wanted}, files::Files, ifs, source::{bad_name, Member}};
use crate::{history::{Kept, Sets}, mcp::{self, Asked, Form}, net::Error, sql};
use eframe::egui::*;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// AI tools give up on a call after a minute, so one that takes longer is answered
/// before then with a number to ask about it by.
const PATIENCE: Duration = Duration::from_secs(50);
/// How long to keep a connection that isn't being used.
const IDLE: Duration = Duration::from_secs(60);
type Jobs = Arc<Mutex<HashMap<u64, Receiver<Answer>>>>;
type Args = Map<String, Value>;

/// What can be agreed to until Halyard closes, a system at a time.
#[derive(Clone, Copy, PartialEq)]
enum Act { Sql, Command, Compile, Terminal, Shell, Upload, Download }
impl Act {
    fn words(self) -> (&'static str, &'static str) {
        match self { Act::Sql => ("Run this SQL?", "SQL"), Act::Command => ("Run this command?", "commands"), Act::Compile => ("Compile with this command?", "compile commands"), Act::Terminal => ("Open a 5250 session?", "5250 sessions"),
            Act::Shell => ("Run this shell command?", "shell commands"), Act::Upload => ("Copy these files?", "copying from this computer"), Act::Download => ("Copy these to this computer?", "copying to this computer") }
    }
}
struct Question { system: String, act: Act, /// The folder here it's about, which is all that's agreed to.
    folder: Option<PathBuf>, text: String, work: Option<Work>, reply: Sender<Answer>, since: Option<Instant>, always: bool }
impl Question {
    /// What it's about, on one line. A list of files is left out.
    fn said(&self) -> String { let t = if matches!(self.act, Act::Upload | Act::Download) { self.text.lines().next().unwrap_or_default() } else { &self.text }; t.split_whitespace().collect::<Vec<_>>().join(" ") }
}
#[derive(Default)]
pub struct Ai { jobs: Jobs, last: u64, asks: VecDeque<Question>, agreed: Vec<(String, Act, Option<PathBuf>)>, /// Questions that had to be looked into first.
    found: Arc<Mutex<Vec<Question>>>, /// What was done, newest first.
    pub log: VecDeque<(Instant, String)>, idle: Arc<Mutex<Option<(Arc<Grant>, Database, Instant)>>> }

/// Send a job's answer on, or its number if it isn't done in time.
fn hold(job: u64, rx: Receiver<Answer>, patience: Duration, jobs: &Jobs, form: &Form, out: &Sender<Answer>) {
    let a = match rx.recv_timeout(patience) {
        Ok(a) => a,
        Err(RecvTimeoutError::Disconnected) => Answer::error(500, "Halyard stopped before finishing this, so check whether it was done"),
        Err(RecvTimeoutError::Timeout) => { jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(job, rx); Answer::Text(format!("Not finished yet: it's still running, or waiting for the user to answer a question in Halyard. Call wait with job {job} for the answer. Don't send it again.")) }
    };
    let _ = out.send(form.tool(a));
}
fn failed(e: Error) -> Answer { Answer::error(409, if matches!(e, Error::Refused(_)) { format!("{e}. Ask the user to sign on again in Halyard") } else { e.to_string() }) }
fn no<T>(why: impl Into<String>) -> Result<T, Answer> { Err(Answer::error(400, why)) }
fn word(a: &Args, k: &str) -> String { a.get(k).and_then(Value::as_str).unwrap_or_default().to_string() }
fn number(a: &Args, k: &str, or: usize) -> usize { a.get(k).and_then(Value::as_u64).map_or(or, |n| n as usize) }
fn named(a: &Args, k: &str, what: &str) -> Result<String, Answer> { let n = word(a, k).trim().to_uppercase(); match bad_name(&n, what) { Some(e) => no(e), None => Ok(n) } }
fn member(a: &Args) -> Result<Member, Answer> { Ok(Member { library: named(a, "library", "library")?, file: named(a, "file", "source file")?, member: named(a, "member", "member")?, kind: String::new() }) }
fn names(a: &Args, k: &str) -> Result<Option<Vec<String>>, Answer> {
    let Some(v) = a.get(k).and_then(Value::as_array) else { return Ok(None) };
    v.iter().map(|n| { let n = n.as_str().unwrap_or_default().trim().to_uppercase(); match bad_name(&n, "library") { Some(e) => no(e), None => Ok(n) } }).collect::<Result<_, _>>().map(Some)
}
/// The steps of send_keys, whose rows and columns count from 1.
fn steps(a: &Args) -> Result<Macro, Answer> {
    let known = super::keys::commands();
    let steps = a["steps"].as_array().into_iter().flatten().map(|s| match (s["type"].as_str(), s["key"].as_str(), s["row"].as_u64(), s["column"].as_u64()) {
        (Some(t), None, None, None) => Ok(Step::Type(t.into())),
        (None, Some(k), None, None) if k != "copy" && known.iter().any(|c| c.0 == k) => Ok(Step::Key(k.into())),
        (None, Some(k), None, None) => no(format!("There's no key named {k}")),
        (None, None, Some(r @ 1..=27), Some(c @ 1..=132)) => Ok(Step::Cursor(r as usize - 1, c as usize - 1)),
        _ => no("Each step has type, or key, or row and column"),
    }).collect::<Result<Vec<_>, _>>()?;
    if steps.is_empty() { return no("Send at least one step"); }
    Ok(Macro { name: "AI steps".into(), steps })
}

impl App {
    /// Deal with a message from an AI tool.
    pub(super) fn mcp(&mut self, c: Call, ctx: &Context) -> Option<Answer> {
        let (form, name, args) = match mcp::read(&c.method, &c.body, &c.mcp) { Asked::Answer(a) => return Some(a), Asked::Tool { form, name, args } => (form, name, args) };
        let ai = &mut self.remote.ai;
        ai.last += 1;
        let (mut job, jobs) = (ai.last, ai.jobs.clone());
        let (reply, mut rx) = channel();
        if name == "wait" {
            job = number(&args, "job", 0) as u64;
            match jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(&job) { Some(r) => rx = r, None => return Some(form.tool(Answer::error(404, "There's no job with that number, or its answer was already given"))) }
        } else {
            match self.tool(&name, &args, reply.clone(), ctx) { Ok(None) => {} Ok(Some(a)) | Err(a) => { let _ = reply.send(a); } }
        }
        std::thread::spawn(move || hold(job, rx, PATIENCE, &jobs, &form, &c.reply));
        None
    }
    fn note(&mut self, what: String) { let l = &mut self.remote.ai.log; l.push_front((Instant::now(), what)); l.truncate(100); }
    /// A system AI tools may use.
    fn open_to_ai(&self, name: &str) -> Result<System, Answer> {
        self.cfg.systems.iter().find(|s| s.title().eq_ignore_ascii_case(name.trim()) && s.for_ai()).cloned()
            .ok_or_else(|| Answer::error(403, format!("{name} isn't open to AI tools. Its user can name libraries or folders for them in the system's settings, unless it's a production system")))
    }
    fn library_sets(&self, s: &System) -> Sets {
        let file = if self.cfg.temporary { None } else { crate::config::folder().map(|d| d.join("library-sets.json")) };
        Kept::<Sets>::open(file, &s.host).map(|k| k.now).unwrap_or_default()
    }
    fn tool(&mut self, name: &str, a: &Args, reply: Sender<Answer>, ctx: &Context) -> Result<Option<Answer>, Answer> {
        if name == "list_systems" {
            let v: Vec<Value> = self.cfg.systems.iter().filter(|s| s.for_ai()).map(|s| { let l = self.library_sets(s); json!({ "name": s.title(), "signed_on_as": self.shared.get(s).map(|g| g.user.to_uppercase()), "libraries_you_may_change": s.ai, "folders_you_may_use": s.ai_folders, "library_sets": l.sets, "set_used_for_compiles": l.compile.filter(|c| !c.is_empty()) }) }).collect();
            return Ok(Some(if v.is_empty() { Answer::Text("No systems are open to AI tools. Their user can open one by naming libraries or folders in its settings in Halyard.".into()) } else { Answer::Json(200, json!(v)) }));
        }
        if a.contains_key("terminal") { return self.ai_terminal(name, a, reply); }
        let s = self.open_to_ai(&word(a, "system"))?;
        let title = s.title().to_string();
        let may = |l: &str| if s.ai.iter().any(|x| x == l) { Ok(()) } else { Err(Answer::error(403, if s.ai.is_empty() { format!("You may not change any library on {title}") } else { format!("You may only change these libraries on {title}: {}", s.ai.join(", ")) })) };
        let path = |a: &Args, k: &str| ifs::allowed(&word(a, k), &s.ai_folders).map_err(|e| Answer::error(403, e));
        let mut ask = None;
        let (work, said) = match name {
            "list_source" => { let p = word(a, "place"); (Work::List(p.clone()), format!("Listed {}", if p.is_empty() { "the library list" } else { &p })) }
            "read_source" => { let m = member(a)?; let t = m.title(); (Work::Read(m, number(a, "from", 1), number(a, "lines", usize::MAX)), format!("Read {t}")) }
            "write_source" => { let m = member(a)?; may(&m.library)?; let t = m.title(); (Work::Write(m, word(a, "text"), a.get("version").and_then(Value::as_str).map(String::from), word(a, "type").trim().to_uppercase(), word(a, "about")), format!("Wrote {t}")) }
            "edit_source" => {
                let m = member(a)?;
                may(&m.library)?;
                let edits = a["edits"].as_array().into_iter().flatten().map(|e| Some((e["old"].as_str()?.to_string(), e["new"].as_str()?.to_string()))).collect::<Option<Vec<_>>>().filter(|e| !e.is_empty()).ok_or_else(|| Answer::error(400, "Each edit needs old and new, both text"))?;
                let t = m.title();
                (Work::Edit(m, edits), format!("Edited {t}"))
            }
            "create_source_file" => {
                let (l, f, width) = (named(a, "library", "library")?, named(a, "file", "source file name")?, number(a, "width", 100));
                may(&l)?;
                if !(1..=32_754).contains(&width) { return no("Lines can be 1 to 32754 characters long"); }
                let t = format!("Created {l}/{f}");
                (Work::NewFile(l, f, width as u16, word(a, "about")), t)
            }
            "compile" => {
                let m = member(a)?;
                let into = if a.contains_key("into") { named(a, "into", "library")? } else { m.library.clone() };
                let own = a.get("command").and_then(Value::as_str).map(|c| c.split_whitespace().collect::<Vec<_>>().join(" "));
                if let Some(c) = &own { let o = compile::makes(c).map_err(|e| Answer::error(400, e))?; may(&o.library)?; ask = Some((Act::Compile, c.clone())); }
                may(&into)?;
                let libraries = match names(a, "libraries")? { Some(v) => v, None => { let l = self.library_sets(&s); l.compile.as_ref().and_then(|c| l.sets.get(c)).cloned().unwrap_or_default() } };
                let t = format!("Compiled {}", m.title());
                (Work::Compile(m, into, own, libraries, a.get("replace") == Some(&Value::Bool(true))), t)
            }
            "run_sql" => {
                let q = word(a, "sql").trim().trim_end_matches(';').to_string();
                if sql::statements(&q).len() != 1 { return no("Send one statement"); }
                if !sql::only_reads(&q) { ask = Some((Act::Sql, q.clone())); }
                let t = if ask.is_some() { format!("Ran SQL: {q}") } else { format!("Queried: {q}") };
                (Work::Sql(q, number(a, "rows", 100).clamp(1, 1000)), t)
            }
            "run_command" => {
                let c = word(a, "command").trim().to_string();
                let libraries = names(a, "libraries")?.unwrap_or_default();
                if c.is_empty() { return no("Send a command"); }
                ask = Some((Act::Command, if libraries.is_empty() { c.clone() } else { format!("{c}\n\nLooking first in {}", libraries.join(", ")) }));
                (Work::Command(c.clone(), libraries), format!("Ran {c}"))
            }
            "list_files" => { let p = path(a, "path")?; let t = format!("Listed {p}"); (Work::ListFiles(p, s.ai_folders.clone()), t) }
            "read_file" => { let p = path(a, "path")?; let t = format!("Read {p}"); (Work::ReadFile(p, s.ai_folders.clone(), number(a, "from", 1), number(a, "lines", usize::MAX)), t) }
            "write_file" => { let p = path(a, "path")?; let t = format!("Wrote {p}"); (Work::WriteFile(p, s.ai_folders.clone(), word(a, "text"), a.get("version").and_then(Value::as_str).map(String::from)), t) }
            "upload_files" => {
                let replace = a.get("replace") == Some(&Value::Bool(true));
                let l = ifs::gather(&word(a, "from"), &path(a, "to")?).map_err(|e| Answer::error(400, e))?;
                ask = Some((Act::Upload, l.describe(replace)));
                (Work::Upload(l, s.ai_folders.clone(), replace), String::new())
            }
            "download_source" | "download_files" => {
                let to = download::place(&word(a, "to")).map_err(|e| Answer::error(400, e))?;
                let w = if name == "download_files" { Wanted::Files(path(a, "from")?, s.ai_folders.clone()) } else {
                    let maybe = |k: &str, what: &str| if a.contains_key(k) { named(a, k, what).map(Some) } else { Ok(None) };
                    let (file, member) = (maybe("file", "source file")?, maybe("member", "member")?);
                    if member.is_some() && file.is_none() { return no("Send the source file the member is in"); }
                    Wanted::Source(named(a, "library", "library")?, file, member, a.get("lowercase") == Some(&Value::Bool(true)))
                };
                self.look(&s, w, to, a.get("replace") == Some(&Value::Bool(true)), reply, ctx)?;
                return Ok(None);
            }
            "run_shell" => {
                let c = word(a, "command").trim().to_string();
                if c.is_empty() || c.contains('\0') { return no("Send a command"); }
                let folder = a.get("folder").and_then(Value::as_str).map(ifs::clean).transpose().map_err(|e| Answer::error(400, e))?;
                ask = Some((Act::Shell, format!("{c}\n\nIn {}", folder.as_deref().unwrap_or("your home folder"))));
                (Work::Shell(c, folder), String::new())
            }
            "open_terminal" => {
                self.signed_on(&s)?;
                let text = "It can then type anything there, as you, and you can watch in its tab.".to_string();
                return Ok(self.ask(Question { system: title, act: Act::Terminal, folder: None, text, work: None, reply, since: None, always: false }, ctx));
            }
            _ => return no("There's no such tool"),
        };
        self.signed_on(&s)?;
        let said = format!("{title}: {}", said.split_whitespace().collect::<Vec<_>>().join(" "));
        Ok(match ask {
            Some((act, text)) => self.ask(Question { system: title, act, folder: None, text, work: Some(work), reply, since: None, always: false }, ctx),
            None => { self.note(said); self.start(&s, work, reply, ctx)?; None }
        })
    }
    fn signed_on(&self, s: &System) -> Result<Arc<Grant>, Answer> { self.shared.get(s).ok_or_else(|| Answer::error(409, format!("Nobody is signed on to {}. Ask the user to sign on in Halyard, by opening Source or SQL there", s.title()))) }
    /// Put something to the user, unless they've agreed to all of its kind.
    fn ask(&mut self, q: Question, ctx: &Context) -> Option<Answer> {
        if self.remote.ai.agreed.iter().any(|(s, a, f)| *s == q.system && *a == q.act && match (f, &q.folder) { (Some(f), Some(to)) => to.starts_with(f), (None, None) => true, _ => false }) { self.go_ahead(q, ctx); return None; }
        self.remote.ai.asks.push_back(q);
        ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(UserAttentionType::Informational));
        ctx.request_repaint();
        None
    }
    fn go_ahead(&mut self, q: Question, ctx: &Context) {
        self.note(format!("{}: {}", q.system, match q.act { Act::Terminal => "Opened a 5250 session".into(), Act::Upload | Act::Download => q.said(), _ => format!("Ran {}", q.said()) }));
        // The settings may have changed while the question was up.
        let r = self.open_to_ai(&q.system).and_then(|s| match q.work {
            Some(w) => self.start(&s, w, q.reply.clone(), ctx),
            None => {
                self.signed_on(&s)?;
                let tab = self.open_remote(s.title(), ctx).map_err(|e| Answer::error(404, e))?;
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) { t.ai = true; }
                self.remote.pending.push(Pending { tab, wait: Wait::Open, until: Instant::now() + OPENING, reply: q.reply.clone() });
                Ok(())
            }
        });
        if let Err(a) = r { let _ = q.reply.send(a); }
    }
    /// Do something on a system with its shared sign-on, without holding up the window.
    fn start(&mut self, s: &System, work: Work, reply: Sender<Answer>, ctx: &Context) -> Result<(), Answer> {
        self.away(s, ctx, move |quick, connect, files| Some((reply, assist::run(work, quick, connect, files).map_or_else(failed, Answer::Text))))
    }
    /// Find what there is to copy to this computer, then ask about it.
    fn look(&mut self, s: &System, w: Wanted, to: PathBuf, replace: bool, reply: Sender<Answer>, ctx: &Context) -> Result<(), Answer> {
        let (system, found, window) = (s.title().to_string(), self.remote.ai.found.clone(), ctx.clone());
        self.away(s, ctx, move |_, connect, files| match download::find(w, to, replace, connect, files) {
            Ok(f) => {
                found.lock().unwrap_or_else(|e| e.into_inner()).push(Question { system, act: Act::Download, folder: Some(f.to.clone()), text: f.describe(), work: Some(Work::Download(f)), reply, since: None, always: false });
                window.request_repaint();
                None
            }
            Err(e) => Some((reply, failed(e))),
        })
    }
    /// Do a job with the shared sign-on. It's given the connection kept for reading, and ways
    /// to make others, and gives back the answer, if there is one yet.
    fn away(&mut self, s: &System, ctx: &Context, job: impl FnOnce(&mut Option<Database>, &dyn Fn() -> Result<Database, Error>, &dyn Fn() -> Result<Files, Error>) -> Option<(Sender<Answer>, Answer)> + Send + 'static) -> Result<(), Answer> {
        let g = self.signed_on(s)?;
        let mut gate = Gate::new(s, false);
        gate.take(&g, s);
        let (login, g) = gate.login(s);
        let (idle, ctx) = (self.remote.ai.idle.clone(), ctx.clone());
        std::thread::spawn(move || {
            let slot = || idle.lock().unwrap_or_else(|e| e.into_inner());
            let mut quick = slot().take().filter(|i| Arc::ptr_eq(&i.0, &g)).map(|i| i.1);
            // A restart of the system has closed it
            if quick.as_mut().is_some_and(Database::ended) { quick = None; }
            let connect = || { let i = g.sign_on(&login)?; g.using(|| Database::connect(&login, i.password_level)) };
            let files = || { let i = g.sign_on(&login)?; g.using(|| Files::connect(&login, i.password_level)) };
            let r = job(&mut quick, &connect, &files);
            if let Some(d) = quick { *slot() = Some((g.clone(), d, Instant::now())); }
            if let Some((to, a)) = r { let _ = to.send(a); }
            ctx.request_repaint_after(IDLE);
        });
        Ok(())
    }
    fn ai_terminal(&mut self, name: &str, a: &Args, reply: Sender<Answer>) -> Result<Option<Answer>, Answer> {
        let id = number(a, "terminal", 0) as u64;
        // Never one the user opened, and no longer if the system has been closed to AI tools.
        let title = self.tabs.iter().find(|t| t.id == id && t.ai).map(|t| t.system().title().to_string()).ok_or_else(|| Answer::error(404, "You have no terminal open with that id"))?;
        if name == "close_terminal" { self.forget(id); self.note(format!("{title}: Closed a 5250 session")); return Ok(Some(Answer::Text("Closed".into()))); }
        self.open_to_ai(&title)?;
        let (look, theme) = { let s = self.tabs.iter().find(|t| t.id == id).map(|t| t.system().clone()).unwrap_or_default(); (self.cfg.look(&s).clone(), self.cfg.theme(Some(&s)).to_string()) };
        let Some(t) = self.terminal(id) else { return no("You have no terminal open with that id") };
        Ok(match name {
            "read_screen" => Some(Answer::Json(200, super::remote::screen(t))),
            "screenshot" => {
                if !t.live() { return no("The terminal isn't connected"); }
                let s = t.screen();
                std::thread::spawn(move || { let _ = reply.send(super::terminal::picture(&s, &look, &theme).map_or_else(|e| Answer::error(500, e), Answer::Png)); });
                None
            }
            _ => {
                let m = steps(a)?;
                // Passwords are the user's to type.
                if hidden_anywhere(&t.screen()) && m.steps.iter().any(|s| matches!(s, Step::Type(_))) { return no("This screen has a hidden field, as for a password. Ask the user to fill it in, in that tab in Halyard"); }
                t.start(&m, vec![]).map_err(|e| Answer::error(409, e))?;
                self.remote.pending.push(Pending { tab: id, wait: Wait::Macro, until: Instant::now() + RUNNING, reply });
                self.note(format!("{title}: 5250: {}", m.describe().replace('\n', ", ")));
                None
            }
        })
    }
    /// Let go of a connection that hasn't been used for a while.
    pub(super) fn rest(&self) { let mut i = self.remote.ai.idle.lock().unwrap_or_else(|e| e.into_inner()); if i.as_ref().is_some_and(|i| i.2.elapsed() >= IDLE) { *i = None; } }

    #[cfg(test)]
    pub(super) fn questions_waiting(&self) -> usize { self.remote.ai.asks.len() }
    /// The question at the front, if any.
    pub(super) fn questions(&mut self, ctx: &Context) {
        let found = std::mem::take(&mut *self.remote.ai.found.lock().unwrap_or_else(|e| e.into_inner()));
        for q in found { self.ask(q, ctx); }
        let Some(mut q) = self.remote.ai.asks.pop_front() else { return };
        let since = *q.since.get_or_insert_with(Instant::now);
        // It can appear under a click meant for something else.
        let ready = since.elapsed() > Duration::from_millis(700);
        if !ready { ctx.request_repaint_after(Duration::from_millis(100)); }
        let (mut yes, mut no) = (false, false);
        let (heading, kind) = q.act.words();
        let m = Modal::new(Id::unique("ai-question")).frame(theme::dialog(ctx)).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(heading);
            ui.label(format!("An AI tool is asking to do this on {}, with your sign-on.", q.system));
            ui.add_space(4.0);
            if q.work.is_some() {
                Frame::new().fill(palette(ctx).bg).corner_radius(6).inner_margin(10).show(ui, |ui| ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| ui.add(Label::new(RichText::new(&q.text).monospace()).wrap())));
            } else { ui.label(&q.text); }
            ui.add_space(4.0);
            ui.checkbox(&mut q.always, match &q.folder { Some(f) => format!("Allow all copying from {} to {} until Halyard closes", q.system, f.display()), None => format!("Allow all {kind} on {} until Halyard closes", q.system) });
            ui.horizontal(|ui| {
                yes = ui.add_enabled(ready, Button::new("Allow")).clicked();
                no = ui.add_enabled(ready, Button::new("Don't allow")).clicked();
                let more = self.remote.ai.asks.len();
                if more > 0 { theme::dim(ui, format!("{more} more waiting")); }
            });
        });
        if yes {
            if q.always { self.remote.ai.agreed.push((q.system.clone(), q.act, q.folder.clone())); }
            self.go_ahead(q, ctx);
        // Esc says no, but a click beside the question says nothing.
        } else if no || ready && m.should_close() && !m.backdrop_response.clicked() {
            self.note(format!("{}: Not allowed: {}", q.system, if q.work.is_some() { q.said() } else { "a 5250 session".into() }));
            let _ = q.reply.send(Answer::error(403, "The user didn't allow this. Don't look for another way to do it: ask them what they want instead"));
        } else { self.remote.ai.asks.push_front(q); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn form() -> Form { match mcp::read("POST", &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "list_systems" } }), &[None, None, None]) { Asked::Tool { form, .. } => form, _ => panic!() } }
    #[test]
    fn a_slow_call_gives_a_number_to_wait_for() {
        let (jobs, f, (tx, rx), (out, got)) = (Jobs::default(), form(), channel(), channel());
        let said = |got: &Receiver<Answer>| match got.recv().unwrap() { Answer::Json(_, v) => v["result"]["content"][0]["text"].as_str().unwrap().to_string(), _ => panic!() };
        hold(7, rx, Duration::from_millis(10), &jobs, &f, &out);
        assert!(said(&got).contains("wait with job 7"));
        tx.send(Answer::Text("made".into())).unwrap();
        let rx = jobs.lock().unwrap().remove(&7).unwrap();
        hold(7, rx, Duration::from_millis(10), &jobs, &f, &out);
        assert_eq!(said(&got), "made");
    }
    #[test]
    fn steps_count_from_one() {
        let a = |v: Value| json!({ "steps": v }).as_object().unwrap().clone();
        assert_eq!(steps(&a(json!([{ "row": 1, "column": 2 }, { "type": "X" }, { "key": "enter" }]))).ok().unwrap().steps, vec![Step::Cursor(0, 1), Step::Type("X".into()), Step::Key("enter".into())]);
        for v in [json!([]), json!([{ "key": "nope" }]), json!([{ "key": "copy" }]), json!([{ "row": 0, "column": 1 }]), json!([{ "type": "a", "key": "enter" }])] { assert!(steps(&a(v)).is_err()); }
    }
}
