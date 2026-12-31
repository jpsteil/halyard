//! TCP and TLS connections, with fingerprint pinning for self-signed systems.
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The certificate isn't trusted; the user may choose to pin it.
    Untrusted { fingerprint: String, reason: String },
    Protocol(String),
    /// The system answered with a failure.
    Host(String),
    /// The system turned down the user or password.
    Refused(String),
    /// The system wants a weaker password scheme than it used before, so
    /// nothing was sent. These are password levels.
    Weaker { was: u8, now: u8 },
}
impl Error {
    /// The other side closed the connection, rather than not answering.
    pub fn cut(&self) -> bool { use io::ErrorKind::*; matches!(self, Error::Io(e) if matches!(e.kind(), UnexpectedEof | ConnectionReset | ConnectionAborted | BrokenPipe)) }
}
impl From<io::Error> for Error { fn from(e: io::Error) -> Self { Error::Io(e) } }
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Io(_) if self.cut() => f.write_str("The system closed the connection"),
            Error::Io(e) => write!(f, "{e}"),
            Error::Untrusted { reason, .. } => write!(f, "Certificate not trusted: {reason}"),
            Error::Protocol(s) => write!(f, "Unexpected response: {s}"),
            Error::Host(s) | Error::Refused(s) => f.write_str(s),
            Error::Weaker { was, now } => write!(f, "The system asked for password level {now}, weaker than the {was} it used before"),
        }
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;

pub enum Stream { Plain(TcpStream), Tls(Box<StreamOwned<ClientConnection, TcpStream>>) }

impl Stream {
    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        match self { Stream::Plain(s) => s.set_read_timeout(t), Stream::Tls(s) => s.sock.set_read_timeout(t) }
    }
}
impl Stream {
    /// A second handle to the socket, for shutting it down from another thread.
    pub fn socket(&self) -> io::Result<TcpStream> {
        match self { Stream::Plain(s) => s.try_clone(), Stream::Tls(s) => s.sock.try_clone() }
    }
    /// Whether the system has closed this, as it does when it restarts. Only for a connection on
    /// which nothing is under way: what's asked next would be lost, but nothing has been yet.
    pub fn ended(&mut self) -> bool {
        let wait = |s: &mut Stream, on: bool| match s { Stream::Plain(s) => s.set_nonblocking(!on), Stream::Tls(s) => s.sock.set_nonblocking(!on) }.is_ok();
        let quiet = |e: io::Error| matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted);
        if !wait(self, false) { return true; }
        let gone = match self {
            Stream::Plain(s) => s.peek(&mut [0]).map_or_else(|e| !quiet(e), |n| n == 0),
            // TLS may have something of its own to say first
            Stream::Tls(s) => loop {
                match s.conn.read_tls(&mut s.sock) {
                    Ok(0) => break true,
                    Ok(_) => if s.conn.process_new_packets().map_or(true, |s| s.peer_has_closed()) { break true },
                    Err(e) => break !quiet(e),
                }
            },
        };
        !wait(self, true) || gone
    }
}
impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { match self { Stream::Plain(s) => s.read(b), Stream::Tls(s) => s.read(b) } }
}
impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { match self { Stream::Plain(s) => s.write(b), Stream::Tls(s) => s.write(b) } }
    fn flush(&mut self) -> io::Result<()> { match self { Stream::Plain(s) => s.flush(), Stream::Tls(s) => s.flush() } }
}

/// `None` for plain TCP; `Some(pin)` for TLS, where `pin` is an accepted
/// SHA-256 certificate fingerprint (empty to require normal validation).
pub type Tls<'a> = Option<&'a str>;

pub fn connect(host: &str, port: u16, tls: Tls) -> Result<Stream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, format!("Couldn't find {host}"));
    let mut sock = None;
    for a in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
            Ok(s) => { sock = Some(s); break; }
            Err(e) => last = e,
        }
    }
    let mut sock = sock.ok_or_else(|| unreachable(host, port, tls.is_some(), last))?;
    sock.set_nodelay(true)?;
    let Some(pin) = tls else { return Ok(Stream::Plain(sock)); };
    sock.set_read_timeout(Some(Duration::from_secs(15)))?;
    let rejected = Arc::new(Mutex::new(None));
    #[allow(deprecated)] // ring needs no C toolchain beyond cc; IBM i has no post-quantum suites yet
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let inner = rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build().map_err(|e| Error::Protocol(e.to_string()))?;
    let verifier = Pinning { inner, pin: pin.to_string(), rejected: rejected.clone() };
    let cfg = ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions()
        .map_err(|e| Error::Protocol(e.to_string()))?
        .dangerous().with_custom_certificate_verifier(Arc::new(verifier)).with_no_client_auth();
    let name = ServerName::try_from(host.to_string()).map_err(|e| Error::Protocol(e.to_string()))?;
    let mut conn = ClientConnection::new(Arc::new(cfg), name).map_err(|e| Error::Protocol(e.to_string()))?;
    while conn.is_handshaking() {
        if let Err(e) = conn.complete_io(&mut sock) {
            if let Some((fingerprint, reason)) = rejected.lock().unwrap().take() { return Err(Error::Untrusted { fingerprint, reason }); }
            return Err(e.into());
        }
    }
    sock.set_read_timeout(None)?;
    Ok(Stream::Tls(Box::new(StreamOwned::new(conn, sock))))
}

/// Explain a failed connection in terms the user can act on.
fn unreachable(host: &str, port: u16, tls: bool, e: io::Error) -> Error {
    match e.kind() {
        io::ErrorKind::ConnectionRefused if tls => Error::Host(format!(
            "{host} isn't accepting TLS connections on port {port}. If TLS isn't set up on the system, turn off \"Encrypt with TLS\" in Settings.")),
        io::ErrorKind::ConnectionRefused => Error::Host(format!("{host} isn't accepting connections on port {port}. Check the port and that the server is started.")),
        io::ErrorKind::TimedOut => Error::Host(format!("{host} didn't answer on port {port}. Check your network or VPN.")),
        _ => Error::Io(e),
    }
}

/// Normal web PKI validation, falling back to an exact fingerprint match.
#[derive(Debug)]
struct Pinning { inner: Arc<rustls::client::WebPkiServerVerifier>, pin: String, rejected: Arc<Mutex<Option<(String, String)>>> }

impl ServerCertVerifier for Pinning {
    fn verify_server_cert(&self, cert: &CertificateDer, chain: &[CertificateDer], name: &ServerName, ocsp: &[u8], now: UnixTime)
        -> std::result::Result<ServerCertVerified, rustls::Error> {
        self.inner.verify_server_cert(cert, chain, name, ocsp, now).or_else(|e| {
            let fp: Vec<String> = Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect();
            let fp = fp.join(":");
            if fp == self.pin { return Ok(ServerCertVerified::assertion()); }
            *self.rejected.lock().unwrap() = Some((fp, e.to_string()));
            Err(e)
        })
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer, d: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.inner.supported_verify_schemes() }
}
