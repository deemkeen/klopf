//! Which account is at the other end of a local connection.
//!
//! Every page carries the API token, so the server answers only to the account the daemon
//! runs as ([`Peer::Same`]). A connection does not say who opened it, but the system knows
//! whose socket the other end is:
//!
//! - Linux: `/proc/net/tcp` and `tcp6` list every TCP socket with its addresses and its uid.
//! - macOS: libproc lists the sockets of the processes that run with our uid.
//!
//! Both ends are compared with address and port, never the ports alone: 127.0.0.1 and ::1
//! count their ports apart, so another account could take the port on 127.0.0.1 that a
//! browser of ours has on ::1. Only a socket that can still receive counts. While it exists,
//! nobody else can have the same pair of addresses.
//!
//! All unsafe code of Klopf is in [`sys`] below.

use std::{
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::Arc,
    time::Duration,
};

use axum::{
    extract::{ConnectInfo, Request, connect_info::Connected},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
    serve::{IncomingStream, Listener},
};
use tokio::sync::OnceCell;

use super::text;

/// Who opened a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// The account the daemon runs as.
    Same,
    /// Another account, root included, or a socket that is gone.
    Other,
    /// The system did not say.
    Unknown,
}

/// Answers who opened an accepted connection, from the peer's address and ours. Tests put
/// their own in its place.
#[derive(Clone)]
pub struct Lookup(Arc<dyn Fn(SocketAddr, SocketAddr) -> Peer + Send + Sync>);

impl Lookup {
    pub fn new(f: impl Fn(SocketAddr, SocketAddr) -> Peer + Send + Sync + 'static) -> Lookup {
        Lookup(Arc::new(f))
    }
}

impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lookup")
    }
}

impl Default for Lookup {
    /// Asks the system.
    fn default() -> Lookup {
        Lookup::new(lookup)
    }
}

/// Who opened the accepted connection from `peer` to `ours`. Takes up to some milliseconds:
/// not for the async executor.
pub fn lookup(peer: SocketAddr, ours: SocketAddr) -> Peer {
    // The system's lists change while they are read, so a socket can be missed once.
    match system(peer, ours) {
        Peer::Same => Peer::Same,
        _ => system(peer, ours),
    }
}

#[cfg(target_os = "linux")]
fn system(peer: SocketAddr, ours: SocketAddr) -> Peer {
    proc_net::find(std::path::Path::new("/proc/net"), peer, ours, sys::euid())
}

#[cfg(target_os = "macos")]
fn system(peer: SocketAddr, ours: SocketAddr) -> Peer {
    let Some(pids) = sys::pids_of(sys::euid()) else { return Peer::Unknown };
    // A process that ended meanwhile has no sockets any more: nothing to find there.
    let found = pids.into_iter().any(|pid| {
        sys::sockets_of(pid)
            .into_iter()
            .filter_map(|fd| sys::tcp_socket(pid, fd))
            .any(|s| s.receives && s.local == plain(peer) && s.remote == plain(ours))
    });
    if found { Peer::Same } else { Peer::Other }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn system(_: SocketAddr, _: SocketAddr) -> Peer {
    Peer::Unknown
}

/// The address without scope and flow, and an IPv4 address inside IPv6 (`::ffff:127.0.0.1`)
/// as the IPv4 address it is: a program may open an IPv6 socket to reach 127.0.0.1.
#[cfg_attr(not(any(test, target_os = "linux", target_os = "macos")), allow(dead_code))]
fn plain(a: SocketAddr) -> SocketAddr {
    SocketAddr::new(a.ip().to_canonical(), a.port())
}

/// Linux: the tables under `/proc/net`. Built on every system for the tests.
#[cfg(any(test, target_os = "linux"))]
mod proc_net {
    use super::*;

    /// One row: the socket's own address, the other end, its state, its account and its inode.
    #[derive(Debug, PartialEq, Eq)]
    pub struct Row {
        pub local: SocketAddr,
        pub remote: SocketAddr,
        pub state: u8,
        pub uid: u32,
        pub inode: u64,
    }

    impl Row {
        /// ESTABLISHED, FIN_WAIT1, FIN_WAIT2, CLOSE_WAIT, LAST_ACK and CLOSING, and a program
        /// still has the socket. A closed one that the system only winds down has inode 0
        /// and uid 0, which must not pass for root.
        pub fn receives(&self) -> bool {
            matches!(self.state, 0x01 | 0x04 | 0x05 | 0x08 | 0x09 | 0x0B) && self.inode != 0
        }
    }

    /// Who has the socket from `peer` to `ours`, by the tables in `dir`.
    pub fn find(dir: &std::path::Path, peer: SocketAddr, ours: SocketAddr, euid: u32) -> Peer {
        let (peer, ours) = (plain(peer), plain(ours));
        // A connection to 127.0.0.1 is in `tcp`, or in `tcp6` if the program opened an IPv6
        // socket for it. `tcp6` is not there on a system without IPv6.
        let tables: &[&str] = if peer.is_ipv4() { &["tcp", "tcp6"] } else { &["tcp6"] };
        for (i, name) in tables.iter().enumerate() {
            let table = match std::fs::read_to_string(dir.join(name)) {
                Ok(t) => t,
                Err(e) if i > 0 && e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Peer::Unknown,
            };
            let mut rows = table.lines().skip(1).filter_map(parse);
            if let Some(row) = rows.find(|r| r.receives() && r.local == peer && r.remote == ours) {
                return if row.uid == euid { Peer::Same } else { Peer::Other };
            }
        }
        Peer::Other
    }

    /// `  0: 0100007F:1D85 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000 …`
    pub fn parse(line: &str) -> Option<Row> {
        let mut f = line.split_ascii_whitespace();
        let (local, remote, state) = (f.nth(1)?, f.next()?, f.next()?);
        // After the state: the queues, the timer and the retransmits.
        let uid = f.nth(3)?;
        let inode = f.nth(1)?;
        Some(Row {
            local: address(local)?,
            remote: address(remote)?,
            state: u8::from_str_radix(state, 16).ok()?,
            uid: uid.parse().ok()?,
            inode: inode.parse().ok()?,
        })
    }

    /// `0100007F:1D85`: the address in words of 32 bits as this processor keeps them, the
    /// port as a plain number.
    fn address(s: &str) -> Option<SocketAddr> {
        let (ip, port) = s.split_once(':')?;
        let port = u16::from_str_radix(port, 16).ok()?;
        let word = |i: usize| u32::from_str_radix(ip.get(i * 8..i * 8 + 8)?, 16).ok().map(u32::to_ne_bytes);
        let ip = match ip.len() {
            8 => IpAddr::from(word(0)?),
            32 => {
                let mut b = [0u8; 16];
                for i in 0..4 {
                    b[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
                }
                IpAddr::from(b)
            }
            _ => return None,
        };
        Some(plain(SocketAddr::new(ip, port)))
    }
}

/// The calls into the system, and all unsafe code of Klopf. Each function checks what it
/// gets back and returns plain values.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod sys {
    /// The account this process acts as.
    pub fn euid() -> u32 {
        // SAFETY: geteuid takes nothing, touches no memory of ours and cannot fail.
        unsafe { libc::geteuid() }
    }

    #[cfg(target_os = "macos")]
    pub use mac::{pids_of, sockets_of, tcp_socket};

    #[cfg(target_os = "macos")]
    mod mac {
        use super::super::*;
        use libc::{c_int, c_void};

        // From <sys/proc_info.h>, where the libc crate has no name for them. The places in
        // `struct socket_fdinfo` are the same on arm64 and x86_64. If a future macOS moved
        // them, the self-test at the start would notice.
        const PROC_UID_ONLY: u32 = 4;
        const PROC_PIDFDSOCKETINFO: c_int = 3;
        const SOCKET_FDINFO_SIZE: usize = 792;
        const SOI_KIND: usize = 256;
        const SOCKINFO_TCP: i32 = 2;
        const INSI_FPORT: usize = 264;
        const INSI_LPORT: usize = 268;
        const INSI_VFLAG: usize = 288;
        const INI_IPV4: u8 = 1;
        const INSI_FADDR: usize = 296;
        const INSI_LADDR: usize = 312;
        const TCPSI_STATE: usize = 344;

        /// A TCP socket of a process.
        pub struct Socket {
            pub local: SocketAddr,
            pub remote: SocketAddr,
            /// Connected, and not yet past the point where it can receive.
            pub receives: bool,
        }

        /// Calls `fill` with a buffer until what it returns, in bytes, leaves room for at
        /// least one more entry, so that nothing was cut off. `None` if it fails.
        fn list<T: Clone>(zero: T, start: usize, fill: impl Fn(*mut c_void, c_int) -> c_int) -> Option<Vec<T>> {
            let size = size_of::<T>();
            let mut buf = vec![zero; start];
            loop {
                let got = fill(buf.as_mut_ptr().cast(), c_int::try_from(buf.len() * size).ok()?);
                let n = usize::try_from(got).ok().filter(|n| *n > 0)? / size;
                if n < buf.len() {
                    buf.truncate(n);
                    return Some(buf);
                }
                buf.resize(buf.len() * 2, buf[0].clone());
            }
        }

        /// The processes whose effective user is `uid`.
        pub fn pids_of(uid: u32) -> Option<Vec<c_int>> {
            list(0, 1024, |buf, len| {
                // SAFETY: `buf` points to `len` writable bytes of a Vec<c_int> that lives
                // through the call. The kernel writes at most `len` bytes of pid_t, which is
                // c_int, and returns how many. Every bit pattern is a valid c_int.
                unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, buf, len) }
            })
        }

        /// The file descriptors of a process that are sockets. Empty if the process ended.
        pub fn sockets_of(pid: c_int) -> Vec<c_int> {
            let fds = list(libc::proc_fdinfo { proc_fd: 0, proc_fdtype: 0 }, 256, |buf, len| {
                // SAFETY: `buf` points to `len` writable bytes of a Vec<proc_fdinfo> that
                // lives through the call. For PROC_PIDLISTFDS the kernel writes whole
                // proc_fdinfo values, at most `len` bytes, and returns how many. The struct
                // is two integers, for which every bit pattern is valid.
                unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, buf, len) }
            });
            let sockets = fds.unwrap_or_default().into_iter();
            sockets.filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32).map(|f| f.proc_fd).collect()
        }

        /// The TCP socket behind a file descriptor, or `None` if it is another kind or gone.
        pub fn tcp_socket(pid: c_int, fd: c_int) -> Option<Socket> {
            let mut buf = [0u8; SOCKET_FDINFO_SIZE];
            // SAFETY: `buf` has exactly the size passed, and the kernel writes at most that
            // many bytes into it. It is read below as bytes, never as a C struct.
            let got = unsafe {
                libc::proc_pidfdinfo(pid, fd, PROC_PIDFDSOCKETINFO, buf.as_mut_ptr().cast(), buf.len() as c_int)
            };
            if usize::try_from(got) != Ok(buf.len()) {
                return None;
            }
            let int = |at: usize| i32::from_ne_bytes(buf[at..at + 4].try_into().expect("4 bytes"));
            if int(SOI_KIND) != SOCKINFO_TCP {
                return None;
            }
            // A port is 16 bits in network order, kept in an int.
            let port = |at: usize| u16::from_be(int(at) as u16);
            let addr = |at: usize| {
                let b: [u8; 16] = buf[at..at + 16].try_into().expect("16 bytes");
                if buf[INSI_VFLAG] & INI_IPV4 != 0 {
                    // `struct in4in6_addr`: 12 bytes of padding, then the address.
                    IpAddr::from([b[12], b[13], b[14], b[15]])
                } else {
                    IpAddr::from(b)
                }
            };
            Some(Socket {
                local: plain(SocketAddr::new(addr(INSI_LADDR), port(INSI_LPORT))),
                remote: plain(SocketAddr::new(addr(INSI_FADDR), port(INSI_FPORT))),
                // TSI_S_ESTABLISHED to TSI_S_FIN_WAIT_2: not CLOSED, LISTEN, the SYN states
                // or TIME_WAIT.
                receives: (4..=9).contains(&int(TCPSI_STATE)),
            })
        }
    }
}

// ---------- the self-test ----------

/// Whether the lookup works for connections to `listener`: connects to it from here and
/// looks itself up. The connection is closed unused, and the server later finds it empty.
pub(super) fn self_test(listener: SocketAddr, lookup: &Lookup) -> bool {
    let test = |to: SocketAddr| {
        let conn = TcpStream::connect_timeout(&to, Duration::from_secs(2)).ok()?;
        Some((lookup.0)(conn.local_addr().ok()?, to) == Peer::Same)
    };
    test(listener).unwrap_or_else(|| {
        // The listener takes no connection, for example because others fill its queue. That
        // says nothing about the lookup, and must not switch the check off: ask at a
        // listener nobody knows.
        let own = TcpListener::bind((listener.ip(), 0)).and_then(|l| Ok((l.local_addr()?, l)));
        own.is_ok_and(|(to, _open)| test(to).unwrap_or(false))
    })
}

// ---------- the check of each connection ----------

/// A listener whose connections know who opened them.
pub(super) struct Checked {
    pub inner: tokio::net::TcpListener,
    /// `None` if the self-test failed: everyone is served.
    pub lookup: Option<Lookup>,
}

/// The other end of a connection. The lookup runs once, at the first request.
#[derive(Debug, Clone)]
pub(super) struct Caller {
    addresses: Option<(SocketAddr, SocketAddr)>,
    lookup: Option<Lookup>,
    peer: Arc<OnceCell<Peer>>,
}

impl Caller {
    async fn peer(&self) -> Peer {
        let Some(lookup) = self.lookup.clone() else { return Peer::Same };
        let Some((peer, ours)) = self.addresses else { return Peer::Unknown };
        let look = || async move {
            let start = std::time::Instant::now();
            let found = tokio::task::spawn_blocking(move || (lookup.0)(peer, ours)).await.unwrap_or(Peer::Unknown);
            tracing::debug!("connection from {peer}: {found:?}, looked up in {:?}", start.elapsed());
            if found != Peer::Same {
                // Once only: others must not be able to fill the log.
                static TOLD: std::sync::Once = std::sync::Once::new();
                TOLD.call_once(|| {
                    tracing::warn!("refused a connection from {peer}: {found:?}. Further ones are not logged.");
                });
            }
            found
        };
        *self.peer.get_or_init(look).await
    }
}

impl Listener for Checked {
    type Io = tokio::net::TcpStream;
    type Addr = Caller;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let (io, peer) = Listener::accept(&mut self.inner).await;
        let caller = Caller {
            addresses: io.local_addr().ok().map(|ours| (peer, ours)),
            lookup: self.lookup.clone(),
            peer: Default::default(),
        };
        (io, caller)
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(Caller { addresses: None, lookup: self.lookup.clone(), peer: Default::default() })
    }
}

impl Connected<IncomingStream<'_, Checked>> for Caller {
    fn connect_info(stream: IncomingStream<'_, Checked>) -> Caller {
        stream.remote_addr().clone()
    }
}

/// The outermost layer: whoever is not our account gets one sentence and nothing else, not
/// even the headers every other answer has.
pub(super) async fn require_same_account(
    ConnectInfo(caller): ConnectInfo<Caller>,
    req: Request,
    next: Next,
) -> Response {
    match caller.peer().await {
        Peer::Same => next.run(req).await,
        Peer::Other => (StatusCode::FORBIDDEN, format!("{}\n", text::OTHER_ACCOUNT)).into_response(),
        // The self-test passed, so the lookup works here and failed this once, for example
        // because too many files are open. Serving would let others in by causing that.
        Peer::Unknown => (StatusCode::SERVICE_UNAVAILABLE, format!("{}\n", text::ACCOUNT_UNKNOWN)).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        proc_net::{Row, find, parse},
        *,
    };

    fn at(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    // Rows as Linux 6.17 prints them, with the port 7557 (0x1D85) of the daemon.
    const HEAD: &str =
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
    const LISTENS: &str = "   0: 0100007F:1D85 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 21033 1 0000000000000000 100 0 0 10 0\n";
    const SERVER_END: &str = "   1: 0100007F:1D85 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 33120 1 0000000000000000 20 4 30 10 -1\n";
    const CLIENT_END: &str = "   2: 0100007F:C350 0100007F:1D85 01 00000000:00000000 02:000007D0 00000000  1000        0 33119 2 0000000000000000 20 4 30 10 -1\n";
    const HEAD6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
    const CLIENT_END6: &str = "   0: 00000000000000000000000001000000:C350 00000000000000000000000001000000:1D85 01 00000000:00000000 00:00000000 00000000  1000        0 33201 1 0000000000000000 20 4 30 10 -1\n";
    const MAPPED: &str = "   1: 0000000000000000FFFF00000100007F:C351 0000000000000000FFFF00000100007F:1D85 01 00000000:00000000 00:00000000 00000000  1000        0 33202 1 0000000000000000 20 4 30 10 -1\n";

    /// A `/proc/net` with these tables.
    fn tables(tcp: Option<String>, tcp6: Option<String>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in [("tcp", tcp), ("tcp6", tcp6)] {
            if let Some(t) = text {
                std::fs::write(dir.path().join(name), t).unwrap();
            }
        }
        dir
    }

    #[test]
    fn rows_of_proc_net_tcp_are_read() {
        let row = Row { local: at("127.0.0.1:50000"), remote: at("127.0.0.1:7557"), state: 1, uid: 1000, inode: 33119 };
        assert_eq!(parse(CLIENT_END), Some(row));
        let row = parse(LISTENS).unwrap();
        assert_eq!((row.local, row.remote, row.state), (at("127.0.0.1:7557"), at("0.0.0.0:0"), 0x0A));
        assert!(!row.receives());
        // An address whose parts differ, so that a wrong byte order shows.
        let row = parse(&CLIENT_END.replace("0100007F:C350", "0A01A8C0:0050")).unwrap();
        assert_eq!(row.local, at("192.168.1.10:80"));
    }

    #[test]
    fn rows_of_proc_net_tcp6_are_read() {
        let row = Row { local: at("[::1]:50000"), remote: at("[::1]:7557"), state: 1, uid: 1000, inode: 33201 };
        assert_eq!(parse(CLIENT_END6), Some(row));
        let row =
            parse(&CLIENT_END6.replacen("00000000000000000000000001000000", "B80D0120000000000000000001020304", 1));
        assert_eq!(row.unwrap().local, at("[2001:db8::403:201]:50000"));
        // An IPv6 socket that reaches an IPv4 address.
        let row = parse(MAPPED).unwrap();
        assert_eq!((row.local, row.remote), (at("127.0.0.1:50001"), at("127.0.0.1:7557")));
    }

    #[test]
    fn what_is_no_row_is_skipped() {
        for line in
            ["", "  sl  local_address rem_address   st", "0: zz:1 0100007F:1D85 01 0:0 0:0 0 1000", "0: 0100007F:C350"]
        {
            assert_eq!(parse(line), None, "{line}");
        }
        assert_eq!(parse(&CLIENT_END.replace("  1000 ", "  root ")), None);
        assert_eq!(parse(&CLIENT_END.replace("0100007F:C350", "01é007F:C350")), None);
    }

    #[test]
    fn the_uid_of_the_clients_row_decides() {
        let (peer, ours) = (at("127.0.0.1:50000"), at("127.0.0.1:7557"));
        let ask = |tcp: String| find(tables(Some(tcp), None).path(), peer, ours, 1000);
        let rest = format!("{HEAD}{LISTENS}{SERVER_END}");
        assert_eq!(ask(format!("{rest}{CLIENT_END}")), Peer::Same);
        // Our own end of the connection is no answer, and neither is no row at all.
        assert_eq!(ask(rest.clone()), Peer::Other);
        for uid in ["  1001 ", "     0 "] {
            assert_eq!(ask(format!("{rest}{}", CLIENT_END.replace("  1000 ", uid))), Peer::Other, "{uid}");
        }
        // A row that is past receiving says nothing about a program.
        let wait = CLIENT_END.replace(" 01 0000", " 06 0000");
        assert_eq!(ask(format!("{rest}{wait}")), Peer::Other);
        // A closed socket in FIN_WAIT2: uid 0 and inode 0, also when Klopf runs as root.
        let gone = CLIENT_END.replace(" 01 0000", " 05 0000").replace("  1000        0 33119", "     0        0 0");
        assert_eq!(find(tables(Some(format!("{rest}{gone}")), None).path(), peer, ours, 0), Peer::Other);
        // Root is no exception, in either direction.
        let dir = tables(Some(format!("{rest}{CLIENT_END}")), None);
        assert_eq!(find(dir.path(), peer, ours, 0), Peer::Other);
    }

    #[test]
    fn both_tables_are_searched_for_ipv4_and_only_tcp6_for_ipv6() {
        let dir = tables(Some(HEAD.into()), Some(format!("{HEAD6}{CLIENT_END6}{MAPPED}")));
        assert_eq!(find(dir.path(), at("[::1]:50000"), at("[::1]:7557"), 1000), Peer::Same);
        assert_eq!(find(dir.path(), at("127.0.0.1:50001"), at("127.0.0.1:7557"), 1000), Peer::Same);
        // Our account has port 50000 on ::1. On 127.0.0.1 it can be anyone's.
        assert_eq!(find(dir.path(), at("127.0.0.1:50000"), at("127.0.0.1:7557"), 1000), Peer::Other);
    }

    #[test]
    fn a_table_that_cannot_be_read_is_unknown() {
        let none = tables(None, None);
        assert_eq!(find(none.path(), at("127.0.0.1:50000"), at("127.0.0.1:7557"), 1000), Peer::Unknown);
        let v4 = tables(Some(HEAD.into()), None);
        assert_eq!(find(v4.path(), at("[::1]:50000"), at("[::1]:7557"), 1000), Peer::Unknown);
    }

    /// A connection to a new listener at `bind`, opened to `to`: the client, the accepted
    /// end, and the two addresses as the server sees them.
    fn connect(bind: &str, to: &str) -> (TcpStream, TcpStream, SocketAddr, SocketAddr) {
        let listener = TcpListener::bind(bind).unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = TcpStream::connect(format!("{to}:{port}")).unwrap();
        let (accepted, peer) = listener.accept().unwrap();
        let ours = accepted.local_addr().unwrap();
        (client, accepted, peer, ours)
    }

    #[test]
    fn the_system_finds_a_connection_of_this_process() {
        for (bind, to) in [("127.0.0.1:0", "127.0.0.1"), ("[::1]:0", "[::1]"), ("127.0.0.1:0", "[::ffff:127.0.0.1]")] {
            let (client, _accepted, peer, ours) = connect(bind, to);
            assert_eq!(lookup(peer, ours), Peer::Same, "{to}");
            // Only this pair of addresses: not another port, and not the other way round.
            assert_eq!(lookup(SocketAddr::new(peer.ip(), 1), ours), Peer::Other, "{to}");
            // A client that has sent everything still waits for the answer.
            client.shutdown(std::net::Shutdown::Write).unwrap();
            assert_eq!(lookup(peer, ours), Peer::Same, "{to}, half closed");
            drop(client);
            assert_eq!(lookup(peer, ours), Peer::Other, "{to}, closed");
        }
    }

    #[test]
    fn the_same_ports_on_the_other_loopback_address_are_not_the_connection() {
        let (_client, _accepted, peer, ours) = connect("[::1]:0", "[::1]");
        let v4 = |a: SocketAddr| SocketAddr::new(IpAddr::from([127, 0, 0, 1]), a.port());
        assert_eq!(lookup(v4(peer), v4(ours)), Peer::Other);
    }

    #[test]
    fn the_self_test_needs_a_lookup_that_finds_it() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        assert!(self_test(addr, &Lookup::default()));
        for p in [Peer::Other, Peer::Unknown] {
            assert!(!self_test(addr, &Lookup::new(move |_, _| p)));
        }
        // A listener that takes no connection does not switch the check off.
        drop(listener);
        assert!(self_test(addr, &Lookup::default()));
    }

    /// `cargo test --release --lib -- --ignored --nocapture how_long`: with `SOCKETS=10000`
    /// that many more sockets are open.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_lookup_takes() {
        let want: usize = std::env::var("SOCKETS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = listener.local_addr().unwrap();
        let open: Vec<_> =
            (0..want / 2).map(|_| (TcpStream::connect(to).unwrap(), listener.accept().unwrap())).collect();
        let (_client, _accepted, peer, ours) = connect("127.0.0.1:0", "127.0.0.1");
        for (what, peer, expect) in
            [("found", peer, Peer::Same), ("not found", SocketAddr::new(peer.ip(), 1), Peer::Other)]
        {
            let mut times: Vec<_> = (0..51)
                .map(|_| {
                    let start = std::time::Instant::now();
                    assert_eq!(lookup(peer, ours), expect);
                    start.elapsed()
                })
                .collect();
            times.sort();
            println!("{} sockets, {what}: median {:?}, longest {:?}", open.len() * 2, times[25], times[50]);
        }
    }
}
