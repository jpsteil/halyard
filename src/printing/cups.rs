//! Printing on Linux: make a PDF and hand it to CUPS with `lp` and `lpstat`.
use super::Printers;
use crate::pdf::{self, Paper};
use std::io::Write;
use std::process::{Command, Stdio};

fn run(c: &mut Command, input: &[u8]) -> Result<String, String> {
    let mut child = c.env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "Printing needs CUPS, which isn't installed on this computer".to_string(),
        _ => format!("Couldn't start printing: {e}"),
    })?;
    let sent = child.stdin.take().map_or(Ok(()), |mut i| i.write_all(input));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if e.is_empty() { "The print system refused the request".into() } else { e });
    }
    sent.map_err(|e| format!("The print system stopped reading: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn printers() -> Result<Printers, String> {
    let list = run(Command::new("lpstat").arg("-e"), b"")?;
    // Having no default is normal, and some versions report it as a failure.
    let default = run(Command::new("lpstat").arg("-d"), b"").unwrap_or_default();
    Ok(parse(&list, &default))
}
fn parse(list: &str, default: &str) -> Printers {
    let mut names: Vec<String> = list.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    names.sort_by_key(|n| n.to_lowercase());
    let default = default.split_once("destination: ").map(|d| d.1.trim().to_string()).filter(|d| names.contains(d));
    Printers { names, default }
}

pub fn print(printer: &str, copies: u32, title: &str, pages: &[String], paper: Paper) -> Result<(), String> {
    run(Command::new("lp").args(["-d", printer, "-n", &copies.to_string(), "-t", title, "-o", &format!("media={}", paper.name())]), &pdf::render(title, pages, paper)).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_printer_lists() {
        let p = parse("office\nBack_Room\n\n", "system default destination: office\n");
        assert_eq!((p.names, p.default.as_deref()), (vec!["Back_Room".to_string(), "office".into()], Some("office")));
        assert_eq!(parse("a\n", "no system default destination\n").default, None);
    }
}
