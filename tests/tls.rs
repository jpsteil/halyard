//! Self-signed systems must be refused until their exact certificate is pinned.
use halyard::net::{connect, Error};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use std::io::{Read, Write};
use std::sync::Arc;

#[allow(deprecated)]
fn server() -> u16 {
    let k = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(k.signing_key.serialize_der()));
    let cfg = Arc::new(rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![k.cert.der().clone()], key).unwrap());
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || for s in l.incoming().flatten() {
        let mut t = rustls::StreamOwned::new(rustls::ServerConnection::new(cfg.clone()).unwrap(), s);
        let _ = t.write_all(b"hello").and_then(|_| t.flush());
        let _ = t.read(&mut [0; 1]);
    });
    port
}

#[test]
fn self_signed_needs_the_right_pin() {
    let port = server();
    let Err(Error::Untrusted { fingerprint, .. }) = connect("localhost", port, Some("")) else { panic!("accepted an unknown certificate") };
    assert_eq!(fingerprint.len(), 95);
    let wrong = fingerprint.replacen(&fingerprint[..2], if &fingerprint[..2] == "00" { "01" } else { "00" }, 1);
    assert!(matches!(connect("localhost", port, Some(&wrong)), Err(Error::Untrusted { .. })));
    let mut s = connect("localhost", port, Some(&fingerprint)).unwrap();
    let mut b = [0; 5];
    s.read_exact(&mut b).unwrap();
    assert_eq!(&b, b"hello");
}

#[test]
fn refusal_explains_tls() {
    // Bind then drop, so the port is known to be closed.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let text = |tls| connect("127.0.0.1", port, tls).err().unwrap().to_string();
    assert!(text(Some("")).contains("Encrypt with TLS"));
    assert!(!text(None).contains("TLS"));
}

#[test]
fn notices_that_the_other_side_has_closed() {
    let port = server();
    let Err(Error::Untrusted { fingerprint, .. }) = connect("localhost", port, Some("")) else { panic!("accepted an unknown certificate") };
    let mut s = connect("localhost", port, Some(&fingerprint)).unwrap();
    // Looking neither waits nor loses what has come already.
    assert!(!s.ended());
    let mut b = [0; 5];
    s.read_exact(&mut b).unwrap();
    assert!(&b == b"hello" && !s.ended());
    // The server hangs up once it gets this.
    s.write_all(b"x").and_then(|_| s.flush()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !s.ended() { assert!(std::time::Instant::now() < until, "never noticed"); std::thread::sleep(std::time::Duration::from_millis(5)); }
}
