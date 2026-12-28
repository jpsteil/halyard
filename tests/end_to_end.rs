use halyard::host::{auth, files::Files, secret::Secret, spool::{Action, Spool}, Login};
use halyard::term::{session::{Options, Session, Status}, stream::Aid};
use halyard::host::spool::{newest_first, Spooled};
use std::time::{Duration, Instant};

fn wait(s: &Session, what: &str, ok: impl Fn(&halyard::term::session::Shared) -> bool) {
    let t = Instant::now();
    while !ok(&s.lock()) {
        if t.elapsed() > Duration::from_secs(5) { let st = s.lock().status.clone(); panic!("timed out: {what}; status {st:?}"); }
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn login(user: &str) -> Login {
    let d = halyard::demo::start().unwrap();
    Login { host: "127.0.0.1".into(), user: user.into(), secret: std::sync::Arc::new(Secret::typed("demo-only".to_string())), tls: false, pin: String::new(), ports: d.ports, level: None }
}

#[test]
fn terminal_sign_on_navigate_and_error() {
    let d = halyard::demo::start().unwrap();
    let s = Session::start(Options { host: "127.0.0.1".into(), port: d.telnet, wide: true, ..Default::default() }, || {});
    wait(&s, "sign-on", |x| !x.display.screen.locked && x.display.screen.row_text(0).contains("Sign On"));
    { let g = s.lock(); assert_eq!((g.system.as_str(), g.device.as_str()), ("DEMO", "HALYARD1")); }
    { let mut g = s.lock(); for c in "jim".chars() { g.display.screen.type_char(c).unwrap(); } }
    assert!(s.press(Aid::Enter));
    wait(&s, "menu", |x| !x.display.screen.locked && x.display.screen.row_text(0).contains("Main Menu"));
    assert!(s.lock().display.screen.row_text(1).contains("JIM"));
    s.press(Aid::F(9));
    wait(&s, "error", |x| x.display.screen.error.is_some());
    s.lock().display.reset();
    s.lock().display.screen.type_char('1').unwrap();
    s.press(Aid::Enter);
    wait(&s, "orders", |x| x.display.screen.row_text(0).contains("Work with Orders"));
}
#[test]
fn unreachable_host_reports_closed() {
    let s = Session::start(Options { host: "127.0.0.1".into(), port: 1, ..Default::default() }, || {});
    wait(&s, "closed", |x| matches!(x.status, Status::Closed(_)));
}
#[test]
fn files_browse_and_read() {
    let l = login("demo");
    let info = auth::sign_on(&l).unwrap();
    assert_eq!((info.version.as_str(), info.password_level), ("V7R5M0", 3));
    let mut f = Files::connect(&l, 3).unwrap();
    let v = f.list("/home/demo").unwrap();
    assert_eq!(v.iter().map(|e| (e.name.as_str(), e.directory)).collect::<Vec<_>>(), [("exports", true), ("notes.txt", false), ("orders.csv", false)]);
    let mut got = vec![];
    f.read("/home/demo/notes.txt", None, |b| { got.extend_from_slice(b); Ok(true) }).unwrap();
    assert_eq!(got.len() as u64, v[1].size);
    assert_eq!(f.list("/nope").unwrap_err().to_string(), "File or folder not found");
    assert!(f.list("/tmp").unwrap().is_empty());
}
#[test]
fn spool_list_preview_and_manage() {
    let l = login("demo");
    let mut s = Spool::connect(&l, 3).unwrap();
    let v = all(&mut s, "*CURRENT").unwrap();
    assert_eq!((v.len(), v[0].name.as_str(), v[0].pages, v[0].date.as_str()), (3, "ORDERRPT", 3, "2026-12-28"));
    let (p, cut) = s.pages(&v[0]).unwrap();
    assert!(!cut);
    assert_eq!(p.len(), 3);
    assert!(p[1].contains("Page    2"));
    s.act(&v[0], Action::Hold).unwrap();
    assert_eq!(all(&mut s, "*CURRENT").unwrap()[0].status, "*HELD");
}
#[test]
fn bad_password_is_explained() {
    assert_eq!(auth::sign_on(&login("wrong")).unwrap_err().to_string(), "Incorrect password");
}

#[test]
fn a_downgraded_server_gets_no_proof() {
    use halyard::{host::packet::{Packet, SIGNON}, net::Error};
    use std::io::Read;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let rest = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        Packet::receive(&mut s).unwrap();
        Packet::new(SIGNON, 0xF003, &[0; 4]).section(0x1103, &[7; 8]).section(0x1119, &[0]).send(&mut s).unwrap();
        let mut v = vec![];
        let _ = s.read_to_end(&mut v);
        v
    });
    let mut who = login("demo");
    (who.ports.signon, who.level) = (port, Some(3));
    assert!(matches!(auth::sign_on(&who), Err(Error::Weaker { was: 3, now: 0 })));
    assert!(rest.join().unwrap().is_empty());
}

#[test]
fn everyone_includes_other_users() {
    let mut s = Spool::connect(&login("demo"), 3).unwrap();
    assert!(all(&mut s, "*CURRENT").unwrap().iter().all(|f| f.user == "DEMO"));
    assert!(all(&mut s, "*ALL").unwrap().iter().any(|f| f.user == "OPERATOR"));
}

fn all(s: &mut Spool, user: &str) -> halyard::net::Result<Vec<Spooled>> {
    let mut v = vec![];
    assert!(s.list(user, |b| { v.extend(b); true })?);
    newest_first(&mut v);
    Ok(v)
}
#[test]
fn long_lists_arrive_in_batches_and_can_stop() {
    let l = login("demo");
    let mut s = Spool::connect(&l, 3).unwrap();
    let (t, mut first, mut batches, mut n) = (Instant::now(), None, 0, 0);
    assert!(s.list("*ALL", |b| { first.get_or_insert(t.elapsed()); batches += 1; n += b.len(); true }).unwrap());
    assert_eq!(n, 1504);
    assert!(batches > 3 && first.unwrap() < t.elapsed() / 2, "{batches} batches, first after {first:?}");
    assert!(!s.list("*ALL", |_| false).unwrap());
    // Shutting the socket from elsewhere ends a wait at once.
    let mut s = Spool::connect(&l, 3).unwrap();
    let sock = s.socket().unwrap();
    let t = Instant::now();
    assert!(s.list("*ALL", |_| { let _ = sock.shutdown(std::net::Shutdown::Both); true }).is_err());
    assert!(t.elapsed() < Duration::from_secs(1));
}

use halyard::host::database::{Database, Failure, Kind, Outcome, Value};
fn query(d: &mut Database, sql: &str, skip: usize, limit: usize) -> halyard::host::database::Rows {
    match d.run(sql, Kind::Query, skip, limit).unwrap().remove(0) { Outcome::Rows(r) => r, o => panic!("{o:?}") }
}
#[test]
fn sql_reads_every_type() {
    let mut d = Database::connect(&login("demo"), 3).unwrap();
    let r = query(&mut d, "select * from orders", 0, 10);
    assert_eq!((r.rows.len(), r.complete, r.columns.len()), (10, false, 7));
    let show: Vec<_> = r.rows[4].iter().map(|v| v.show().into_owned()).collect();
    assert_eq!(show, ["10004", "Harbour Lane Cafe", "Open", "316.76", "2026-05-05", "2026-05-05 04:04:05.123456", "Déjà vu, line\nsecond"]);
    assert_eq!((&r.rows[5][3], r.rows[0][3].show().as_ref()), (&Value::Null, "-5000.00"));
    let c = &r.columns[3];
    assert_eq!((c.name.as_str(), c.type_name(), c.precision, c.scale, c.nullable(), c.display_size()), ("AMOUNT", "DECIMAL", 9, 2, true, 11));
    assert!(!r.columns[0].nullable());
    let r = query(&mut d, "values(2.5, decfloat(-7.50), x'00')", 0, 10);
    assert_eq!(r.rows[0].iter().map(|v| v.show().into_owned()).collect::<Vec<_>>(), ["2.5", "-7.50", "0001FEFF"]);
}
#[test]
fn sql_pages_and_blocks() {
    let mut d = Database::connect(&login("demo"), 3).unwrap();
    let r = query(&mut d, "select * from orders", 5000, 1000);
    assert_eq!((r.rows.len(), r.complete, r.rows[0][0].show().as_ref()), (432, true, "15000"));
    let all = query(&mut d, "select * from orders", 0, 100_000);
    assert_eq!((all.rows.len(), all.complete, all.rows[5431][0].show().as_ref()), (5432, true, "15431"));
    // Exactly the limit: nothing may follow.
    assert!(query(&mut d, "select * from orders", 0, 5432).complete);
    assert!(!query(&mut d, "select * from orders", 0, 5431).complete);
    let e = query(&mut d, "select * from empty", 0, 10);
    assert_eq!((e.rows.len(), e.complete, e.columns.len()), (0, true, 1));
}
#[test]
fn sql_large_objects_calls_and_counts() {
    let mut d = Database::connect(&login("demo"), 3).unwrap();
    let r = query(&mut d, "select * from customers", 0, 10);
    assert_eq!(r.rows[0][2].show(), "Customer 1: préfère le matin. ");
    assert!(r.rows[1][2].show().contains("(cut: 1048576 of "));
    assert_eq!(r.rows[5][1].show(), "Møller Optik");
    let v = d.run("call p()", Kind::Call, 0, 10).unwrap();
    assert!(matches!(&v[..], [Outcome::Rows(a), Outcome::Rows(b)] if a.rows.len() == 6 && b.rows.is_empty()));
    assert_eq!(d.run("update orders set status = 'x' where order_no < 3", Kind::Other, 0, 0).unwrap(), [Outcome::Changed(3)]);
    assert_eq!(d.run("create table x (a int)", Kind::Other, 0, 0).unwrap(), [Outcome::Done]);
}
#[test]
fn sql_errors_are_explained_and_survivable() {
    let mut d = Database::connect(&login("demo"), 3).unwrap();
    let Err(Failure::Sql(e)) = d.run("select * from nowhere", Kind::Query, 0, 10) else { panic!() };
    assert_eq!(e.to_string(), "NOWHERE in DEMO type *FILE not found. (SQL-204, state 42704)");
    assert!(e.help.starts_with("Cause") && e.help.contains("\nRecovery"));
    assert_eq!(query(&mut d, "select * from empty", 0, 1).rows.len(), 0);
}
#[test]
fn sql_can_be_cancelled() {
    let mut d = Database::connect(&login("demo"), 3).unwrap();
    let c = d.canceller().unwrap();
    let t = Instant::now();
    std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(200)); c.cancel().unwrap(); });
    assert!(matches!(d.run("select * from slow", Kind::Query, 0, 10), Err(Failure::Sql(e)) if e.code == -952));
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(query(&mut d, "select * from customers", 0, 1).rows.len(), 1);
}

#[test]
fn files_of_any_length_are_read_once() {
    let mut f = Files::connect(&login("demo"), 3).unwrap();
    // The last two are a file that grew after it was listed, and one of unknown size.
    for (path, size, listed) in [("/home/demo/orders.csv", 88, Some(88)), ("/home/demo/exports/history.log", 100_000, Some(100_000)), ("/home/demo/exports/history.log", 100_000, Some(32_768)), ("/home/demo/exports/history.log", 100_000, None)] {
        let mut v = vec![];
        // Give up on a loop rather than hang.
        f.read(path, listed, |b| { v.extend_from_slice(b); Ok(v.len() < 1_000_000) }).unwrap();
        assert_eq!(v.len(), size, "{path}");
        if size == 100_000 { assert!(v.starts_with(b"line00000\n") && v.ends_with(b"line09999\n")); }
    }
}
#[test]
fn a_file_that_never_ends_is_an_error() {
    let mut f = Files::connect(&login("demo"), 3).unwrap();
    for size in [Some(43), None] {
        let mut n = 0;
        let e = f.read("/home/demo/exports/stuck.log", size, |b| { n += b.len(); Ok(n < 1_000_000) }).unwrap_err();
        assert!(e.to_string().contains("from the beginning") && n == 43, "{e} after {n} bytes");
    }
    // The connection is still usable.
    assert_eq!(f.list("/home/demo").unwrap().len(), 3);
}

#[test]
fn files_can_be_sent_renamed_and_deleted() {
    let mut f = Files::connect(&login("demo"), 3).unwrap();
    // Several blocks and an odd length, then exactly nothing.
    let data: Vec<u8> = (0..100_001u32).map(|i| (i * 7 % 251) as u8).collect();
    let mut seen = vec![];
    assert_eq!(f.write("/home/demo/new.bin", false, 1208, &data[..], |n| seen.push(n)).unwrap(), 100_001);
    assert!(seen.len() > 2 && seen.last() == Some(&100_001));
    let read = |f: &mut Files, p: &str| { let mut v = vec![]; f.read(p, None, |b| { v.extend_from_slice(b); Ok(true) }).unwrap(); v };
    assert!(read(&mut f, "/home/demo/new.bin") == data);
    assert_eq!(f.write("/home/demo/empty.txt", false, 1208, &b""[..], |_| {}).unwrap(), 0);
    // An existing file is only replaced on request.
    assert_eq!(f.write("/home/demo/new.bin", false, 1208, &b"x"[..], |_| {}).unwrap_err().to_string(), "Something with that name already exists");
    assert!(read(&mut f, "/home/demo/new.bin") == data);
    f.write("/home/demo/new.bin", true, 1208, &b"short"[..], |_| {}).unwrap();
    assert_eq!(read(&mut f, "/home/demo/new.bin"), b"short");
    // A new file that fails is cleaned up; a replaced one is reported.
    assert!(f.write("/tmp/full.bin", false, 1208, &data[..], |_| {}).unwrap_err().to_string().contains("only part"));
    assert!(f.list("/tmp").unwrap().is_empty());
    assert!(f.write("/tmp/full.bin", true, 1208, &data[..], |_| {}).unwrap_err().to_string().contains("may be incomplete"));

    f.make_folder("/home/demo/box").unwrap();
    assert!(f.make_folder("/home/demo/box").unwrap_err().to_string().contains("already exists"));
    assert!(f.rename("/home/demo/new.bin", "/home/demo/notes.txt").unwrap_err().to_string().contains("already exists"));
    f.rename("/home/demo/new.bin", "/home/demo/box/moved.bin").unwrap();
    assert!(f.delete_folder("/home/demo/box").unwrap_err().to_string().contains("isn't empty"));
    f.rename("/home/demo/box", "/home/demo/crate").unwrap();
    f.delete_file("/home/demo/crate/moved.bin").unwrap();
    f.delete_folder("/home/demo/crate").unwrap();
    assert_eq!(f.delete_file("/home/demo/crate").unwrap_err().to_string(), "File or folder not found");
    assert_eq!(f.list("/home/demo").unwrap().len(), 4);
}

#[test]
fn spool_changes_and_printer_messages() {
    use halyard::host::command::{self, Change};
    let l = login("demo");
    let f = all(&mut Spool::connect(&l, 3).unwrap(), "*CURRENT").unwrap().remove(0);
    let mut d = Database::connect(&l, 3).unwrap();
    let to = |q: &str| Change { queue: Change::parse_queue(q).unwrap(), copies: Some(3), ..Default::default() }.command(&f).unwrap();
    command::run(&mut d, &to("qgpl/prt01")).unwrap();
    assert!(command::run(&mut d, &to("nowhere")).unwrap_err().to_string().contains("not found"));
    // Answered inquiries aren't listed.
    let q = ["QPRINT".to_string()];
    let v = command::messages(&mut d, &q).unwrap();
    assert_eq!(v.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), ["00000A40", "00000B80"]);
    assert!(v[1].about(&["QPRINT"]) && !v[0].about(&["QPRINT"]) && v[1].help.starts_with("Cause"));
    assert!(command::run(&mut d, &v[1].answer("Z").unwrap()).is_err());
    command::run(&mut d, &v[1].answer("G").unwrap()).unwrap();
    assert_eq!(command::messages(&mut d, &q).unwrap().len(), 1);
}

#[test]
fn transactions_hold_until_they_end() {
    let (mut a, mut b) = (Database::connect(&login("demo"), 3).unwrap(), Database::connect(&login("demo"), 3).unwrap());
    let rows = |d: &mut Database| query(d, "select * from ledger", 0, 100).rows.len();
    let add = |d: &mut Database| assert_eq!(d.run("insert into ledger values(1)", Kind::Other, 0, 0).unwrap(), [Outcome::Changed(1)]);
    let n = rows(&mut b);
    // At once, by default.
    add(&mut a);
    assert_eq!((rows(&mut a), rows(&mut b)), (n + 1, n + 1));
    a.auto_commit(false).unwrap();
    add(&mut a);
    assert_eq!((rows(&mut a), rows(&mut b)), (n + 2, n + 1));
    a.end(false).unwrap();
    assert_eq!((rows(&mut a), rows(&mut b)), (n + 1, n + 1));
    add(&mut a);
    a.end(true).unwrap();
    assert_eq!((rows(&mut a), rows(&mut b)), (n + 2, n + 2));
    // A connection that goes away takes its changes with it.
    add(&mut a);
    drop(a);
    assert_eq!(rows(&mut b), n + 2);
    // Without a journal nothing can be held back, so the system refuses.
    let old = |d: &mut Database| d.run("update oldfile set id = 2", Kind::Other, 0, 0);
    assert!(old(&mut b).is_ok());
    b.auto_commit(false).unwrap();
    assert!(matches!(old(&mut b), Err(Failure::Sql(e)) if e.code == -7008));
    b.auto_commit(true).unwrap();
    assert!(old(&mut b).is_ok());
}
#[test]
fn sql_catalog_and_cell_edits() {
    use halyard::{edit, ui::schema::What};
    let mut d = Database::connect(&login("demo"), 3).unwrap();
    let first = |r: halyard::host::database::Rows| r.rows.iter().map(|r| r[0].show().into_owned()).collect::<Vec<_>>();
    assert_eq!(first(query(&mut d, &What::Schemas.sql(), 0, 100)), ["DEMOLIB", "QSYS2"]);
    assert_eq!(first(query(&mut d, &What::Tables("DEMOLIB".into()).sql(), 0, 100)).len(), 6);
    let cols = query(&mut d, &What::Columns("DEMOLIB".into(), "ORDERS".into()).sql(), 0, 100);
    assert_eq!(cols.rows[3].iter().map(|v| v.show().into_owned()).collect::<Vec<_>>(), ["AMOUNT", "DECIMAL", "9", "2", "Y", ""]);
    let r = query(&mut d, "select * from orders", 0, 6);
    let (check, update) = edit::change("orders", &r.columns, &r.rows[5], 3, &edit::typed(&r.columns[3], "12.5").unwrap()).unwrap();
    assert!(update.contains("SET AMOUNT = 12.50\nWHERE ORDER_NO = 10005") && update.contains("AMOUNT IS NULL") && update.contains("CHANGED = '2026-06-06 05:05:05.123456'"), "{update}");
    assert_eq!(first(query(&mut d, &check, 0, 1)), ["1"]);
    assert_eq!(d.run(&update, Kind::Other, 0, 0).unwrap(), [Outcome::Changed(1)]);
}
