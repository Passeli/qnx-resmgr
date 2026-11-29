//! Serves one read-only file, `/dev/hello` by default, whose content is a
//! fixed message. Registering a path needs the path-space ability, so it runs
//! as root.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::server::Server;

    struct Hello;
    impl Resource for Hello {
        fn content(&mut self) -> std::io::Result<Vec<u8>> {
            Ok(b"Hello from a QNX resource manager written in Rust\n".to_vec())
        }
    }

    let path = std::env::args().nth(1).unwrap_or_else(|| "/dev/hello".to_owned());
    let run = || -> std::io::Result<std::convert::Infallible> {
        let mut server = Server::new()?;
        server.attach(&path, Hello)?;
        eprintln!("hello: serving {path}");
        server.run()
    };
    // run() only ever returns an error
    let Err(e) = run();
    eprintln!("hello: {path}: {e}");
    std::process::exit(1);
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("hello: a resource manager runs on QNX only");
    std::process::exit(2);
}
