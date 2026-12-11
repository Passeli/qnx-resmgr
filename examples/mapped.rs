//! Serves `/dev/mapped` (or the path given): a mapped path whose page a
//! thread stores over and over, each store an `ImuSample` with every 32-bit
//! word the store's count. Between stores it spins for a varying few hundred
//! nanoseconds at most: back to back, the page is nearly always mid-store and
//! readers mostly give up; this way they get through and still race stores. A reader that ever copies a record whose
//! words differ has read half of one store and half of another:
//! `tests/pi/mmap-check.sh` reads it from C and from Rust, from other
//! processes, and finds none.
//!
//! A read of the path gives the count, as text.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::proto::ImuSample;
    use qnx_resmgr::server::Server;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Count(Arc<AtomicU32>);
    impl Resource for Count {
        fn content(&mut self) -> std::io::Result<Vec<u8>> {
            Ok(format!("{}\n", self.0.load(Ordering::Relaxed)).into_bytes())
        }
    }

    let path = std::env::args().nth(1).unwrap_or_else(|| "/dev/mapped".to_owned());
    let count = Arc::new(AtomicU32::new(0));
    let serve = || -> std::io::Result<std::convert::Infallible> {
        let mut server = Server::new()?;
        let (_live, mut page) = server.attach_mapped::<_, ImuSample>(&path, Count(Arc::clone(&count)))?;
        let shown = Arc::clone(&count);
        std::thread::spawn(move || {
            for k in 1u32.. {
                let i = k as i32;
                page.store(&ImuSample {
                    temp_mc: i,
                    accel_ug: [i; 3],
                    gyro_mdps: [i; 3],
                    reserved: k,
                    sequence: u64::from(k) << 32 | u64::from(k),
                });
                shown.store(k, Ordering::Relaxed);
                for _ in 0..k % 128 {
                    std::hint::spin_loop();
                }
            }
        });
        eprintln!("mapped: serving {path}");
        server.run()
    };
    let Err(e) = serve();
    eprintln!("mapped: {path}: {e}");
    std::process::exit(1);
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("mapped: a resource manager runs on QNX only");
    std::process::exit(2);
}
