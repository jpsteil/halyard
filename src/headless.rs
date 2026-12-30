//! Running without a window: one macro from the command line, or the REST API.
use crate::{paint::Offscreen, ui::App};
use eframe::egui::vec2;
use std::{io::BufRead, path::PathBuf, sync::mpsc, time::Duration};

const USAGE: &str = "Halyard without a window

  halyard --headless [--port PORT]
      Serve the REST API until stopped. The token comes from Preferences, or
      from the HALYARD_TOKEN environment variable.

  halyard --headless --system NAME --macro NAME [--hidden] [--screenshot FILE]
      Play a macro in a new terminal, then stop. --hidden reads the values a
      macro leaves out, such as a password, one to a line from standard input.
      --screenshot saves the last screen as a PNG file, replacing any there.

  --demo uses the built-in demo system instead of your own.";

#[derive(Debug, Default, PartialEq)]
struct Options { demo: bool, hidden: bool, port: Option<u16>, system: Option<String>, name: Option<String>, screenshot: Option<PathBuf> }
fn options(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let (mut o, mut args) = (Options::default(), args);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--headless" => {}
            "--demo" => o.demo = true,
            "--hidden" => o.hidden = true,
            "--port" => o.port = Some(value()?.parse().ok().filter(|p| *p > 0).ok_or("--port needs a number from 1 to 65535")?),
            "--system" => o.system = Some(value()?),
            "--macro" => o.name = Some(value()?),
            "--screenshot" => o.screenshot = Some(value()?.into()),
            _ => return Err(format!("There's no option {a}")),
        }
    }
    if o.system.is_some() != o.name.is_some() { return Err("--system and --macro go together".into()); }
    if o.name.is_none() && (o.hidden || o.screenshot.is_some()) { return Err("--hidden and --screenshot need --macro".into()); }
    if o.name.is_some() && o.port.is_some() { return Err("--port is only for the REST API, not --macro".into()); }
    Ok(o)
}

/// Run as the command line asks. Returns the exit code.
pub fn run(args: impl Iterator<Item = String>) -> i32 {
    crate::system::use_console();
    let o = match options(args) { Ok(o) => o, Err(e) => { eprintln!("{e}\n\n{USAGE}"); return 2; } };
    match go(o) { Ok(()) => 0, Err(e) => { eprintln!("{e}"); 1 } }
}
fn go(o: Options) -> Result<(), String> {
    let mut screen = Offscreen::new(vec2(1240.0, 780.0), 1.0);
    let mut app = App::headless(&screen.ctx, o.demo)?;
    if let (Some(system), Some(name)) = (&o.system, &o.name) {
        let hidden = if o.hidden { std::io::stdin().lock().lines().collect::<Result<_, _>>().map_err(|e| e.to_string())? } else { vec![] };
        let png = app.run_macro(system, name, hidden, |a| { a.serve(&screen.ctx); screen.frame(vec![], |ui| a.draw(ui)); std::thread::sleep(Duration::from_millis(20)); })?;
        if let Some(p) = &o.screenshot { std::fs::write(p, png).map_err(|e| format!("Couldn't write {}. {e}", p.display()))?; }
        println!("Played {name}");
        return Ok(());
    }
    app.serve_only(o.port, std::env::var("HALYARD_TOKEN").ok())?;
    let (tx, rx) = mpsc::channel();
    screen.ctx.set_request_repaint_callback(move |i| { let _ = tx.send(i.delay); });
    app.serve(&screen.ctx);
    let port = app.serving()?;
    println!("Halyard's REST API is on http://127.0.0.1:{port}");
    loop {
        app.serve(&screen.ctx);
        screen.frame(vec![], |ui| app.draw(ui));
        // Sleep until something happens, or until the soonest thing that was asked for.
        let mut wait = Duration::from_secs(1);
        while let Ok(d) = rx.try_recv() { wait = wait.min(d); }
        if let Ok(d) = rx.recv_timeout(wait.max(Duration::from_millis(15))) { std::thread::sleep(d.min(Duration::from_millis(15))); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> Result<Options, String> { options(s.split_whitespace().map(String::from)) }
    #[test]
    fn command_line() {
        assert_eq!(parse("--headless --demo --system Demo --macro Orders --hidden --screenshot a.png"), Ok(Options { demo: true, hidden: true, port: None, system: Some("Demo".into()), name: Some("Orders".into()), screenshot: Some("a.png".into()) }));
        assert_eq!(parse("--headless --port 9000").unwrap().port, Some(9000));
        for bad in ["--port 0", "--port", "--macro X", "--hidden", "--what", "--system A --macro B --port 1"] { assert!(parse(bad).is_err(), "{bad}"); }
    }
    #[test]
    fn plays_a_macro_without_a_window() {
        let mut screen = Offscreen::new(vec2(1240.0, 780.0), 1.0);
        let mut app = App::headless(&screen.ctx, true).unwrap();
        let mut frame = |a: &mut App| { a.serve(&screen.ctx); screen.frame(vec![], |ui| a.draw(ui)); std::thread::sleep(Duration::from_millis(5)); };
        let png = app.run_macro("demo", "Show orders", vec!["secret".into()], &mut frame).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert!(app.run_macro("Demo", "Show orders", vec![], &mut frame).unwrap_err().contains("hidden value"));
        assert!(app.run_macro("Demo", "Nothing", vec![], &mut frame).is_err() && app.run_macro("Elsewhere", "Show orders", vec![], &mut frame).is_err());
    }
}
