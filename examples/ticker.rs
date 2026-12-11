//! A live path changed from a thread of the driver's own, with no pulse and no
//! lock of the driver's: `/dev/ticker` reads `tick <n>`, and a plain thread
//! counts `n` up and calls `Path::changed` 100 times a second. Run as root on
//! QNX:
//!
//! ```sh
//! ./ticker &
//! ./watch --count 5 /dev/ticker    # wakes for each tick
//! ```

#[cfg(target_os = "qnx")]
fn main() -> std::io::Result<()> {
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::pace::run_every;
    use qnx_resmgr::server::Server;
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    struct Ticks(Arc<AtomicU64>);

    impl Resource for Ticks {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(format!("tick {}\n", self.0.load(Ordering::Relaxed)).into_bytes())
        }
    }

    let path = std::env::args().nth(1).unwrap_or_else(|| "/dev/ticker".into());
    let ticks = Arc::new(AtomicU64::new(0));
    let mut server = Server::new()?;
    let live = server.attach_live(&path, Ticks(Arc::clone(&ticks)))?;
    std::thread::spawn(move || {
        run_every(Duration::from_millis(10), |_| {
            ticks.fetch_add(1, Ordering::Relaxed);
            live.changed();
        })
    });
    match server.run()? {}
}

#[cfg(not(target_os = "qnx"))]
fn main() {}
