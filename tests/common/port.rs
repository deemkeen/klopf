//! A port for a program that a test starts. The system's own free ports (above 32768 on Linux,
//! 49152 on macOS) go to every connection of the other tests too, so one may be taken between
//! choosing and using it. These are below, and a locked file keeps each for one program of
//! tests until it ends.

use std::{
    fs::{self, File},
    net::TcpListener,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

pub fn free() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    static MINE: Mutex<Vec<File>> = Mutex::new(Vec::new());
    let dir = std::env::temp_dir().join("klopf-test-ports");
    fs::create_dir_all(&dir).unwrap();
    for _ in 0..1000 {
        // Each program of tests begins elsewhere.
        let n = std::process::id().wrapping_mul(61).wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed));
        let port = 20_000 + (n % 12_000) as u16;
        let Ok(file) = File::create(dir.join(port.to_string())) else { continue };
        if file.try_lock().is_ok() && TcpListener::bind(("127.0.0.1", port)).is_ok() {
            MINE.lock().unwrap().push(file);
            return port;
        }
    }
    panic!("no free port");
}
