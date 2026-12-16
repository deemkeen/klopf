//! A port for a program that a test starts. The system's own free ports (above 32768 on Linux,
//! 49152 on macOS) go to every connection of the other tests too, so one may be taken between
//! choosing and using it. These are below.

use std::{
    net::TcpListener,
    sync::atomic::{AtomicU32, Ordering},
};

pub fn free() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    (0..1000)
        .map(|_| {
            // Each program of tests begins elsewhere.
            let n = std::process::id().wrapping_mul(61).wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
            20_000 + (n % 12_000) as u16
        })
        .find(|port| TcpListener::bind(("127.0.0.1", *port)).is_ok())
        .expect("a free port")
}
