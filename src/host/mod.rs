//! IBM i host servers: sign-on, database (SQL), file (IFS) and network print (spooled files).
pub mod auth;
pub mod command;
pub mod database;
pub mod files;
pub mod packet;
pub mod scs;
pub mod spool;

/// Where and how to reach a system's host servers. The password stays in memory only.
#[derive(Clone)]
pub struct Login { pub host: String, pub user: String, pub password: String, pub tls: bool, pub pin: String, pub ports: Ports }

#[derive(Clone, Copy)]
pub struct Ports { pub signon: u16, pub file: u16, pub print: u16, pub database: u16 }
impl Ports {
    pub fn standard(tls: bool) -> Self {
        let b = if tls { 9470 } else { 8470 };
        Ports { signon: b + 6, file: b + 3, print: b + 4, database: b + 1 }
    }
}
