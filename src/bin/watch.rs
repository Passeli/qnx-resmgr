//! A client: waits in `poll` for each new reading of a live path and prints
//! it with the time since start.
//!
//! watch [--count <n>] [--timeout-ms <ms>] <path>
//!
//! Exits 0 after n readings (10 by default), each different from the one
//! before. Exits 1 if `poll` waits longer than the timeout (2000 ms by
//! default), or if a wake-up brings the same reading again: either means the
//! server did not wake the client for a new sample.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::sys;
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom};
    use std::os::fd::AsRawFd;
    use std::process::exit;
    use std::time::Instant;

    let usage = || -> ! {
        eprintln!("usage: watch [--count <n>] [--timeout-ms <ms>] <path>");
        exit(2);
    };
    let (mut count, mut timeout_ms, mut path) = (10u32, 2000i32, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--count" => count = args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            "--timeout-ms" => timeout_ms = args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            _ if a.starts_with("--") => usage(),
            _ if path.is_none() => path = Some(a),
            _ => usage(),
        }
    }
    let Some(path) = path else { usage() };
    let mut file = File::open(&path).unwrap_or_else(|e| {
        eprintln!("watch: {path}: {e}");
        exit(1);
    });

    let start = Instant::now();
    let mut last = String::new();
    for i in 1..=count {
        let mut pfd = sys::PollFd { fd: file.as_raw_fd(), events: sys::POLLIN, revents: 0 };
        let n = unsafe { sys::poll(&mut pfd, 1, timeout_ms) };
        if n < 0 {
            eprintln!("watch: poll: {}", std::io::Error::last_os_error());
            exit(1);
        }
        if n == 0 {
            eprintln!("watch: no new reading within {timeout_ms} ms (after {} readings)", i - 1);
            exit(1);
        }
        let mut line = String::new();
        let read = file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_string(&mut line));
        if let Err(e) = read {
            eprintln!("watch: read: {e}");
            exit(1);
        }
        let line = line.trim_end().to_owned();
        println!("{:>8.3} ms  {line}", start.elapsed().as_secs_f64() * 1000.0);
        if line == last {
            eprintln!("watch: woken with the same reading again: {line}");
            exit(1);
        }
        last = line;
    }
    println!("watch: {count} readings in {:.1} ms, each new", start.elapsed().as_secs_f64() * 1000.0);
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("watch: it polls a QNX resource manager, so it runs on QNX only");
    std::process::exit(2);
}
