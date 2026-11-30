//! The smallest useful driver: `/dev/counter` counts the reads it has served,
//! and a write of a number sets the count. Run as root on QNX:
//!
//! ```sh
//! ./counter &
//! cat /dev/counter          # 1
//! cat /dev/counter          # 2
//! echo 100 > /dev/counter
//! cat /dev/counter          # 101
//! echo x > /dev/counter     # write error: Invalid argument
//! ```

#[cfg(target_os = "qnx")]
fn main() -> std::io::Result<()> {
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::server::Server;
    use std::io;

    struct Counter(u64);

    impl Resource for Counter {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            self.0 += 1;
            Ok(format!("{}\n", self.0).into_bytes())
        }
        fn writable(&self) -> bool {
            true
        }
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            let text = std::str::from_utf8(data).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
            self.0 = text.trim().parse().map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
            Ok(())
        }
    }

    let mut server = Server::new()?;
    server.attach("/dev/counter", Counter(0))?;
    match server.run()? {}
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("counter: a QNX resource manager, so it runs on QNX only");
    std::process::exit(2);
}
