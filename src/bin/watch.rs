//! A client: waits in `poll` for each new reading of a live path and prints
//! it with the time since start.
//!
//! watch [--count <n>] [--timeout-ms <ms>] [--reconnect] <path>
//!
//! Exits 0 after n readings (10 by default), each different from the one
//! before. Exits 1 if no new reading comes within the timeout (2000 ms by
//! default), or if a wake-up brings the same reading again: either means the
//! server did not wake the client for a new sample.
//!
//! With `--reconnect`, a driver that goes away is waited for: the client
//! checks its connection between short polls (a dead server never wakes a
//! poll), reopens the path when it is back, prints how long the readings
//! stopped, and goes on counting. The timeout then bounds each gap.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::sys;
    use std::fs::File;
    use std::io::{self, Read, Seek, SeekFrom};
    use std::os::fd::AsRawFd;
    use std::process::exit;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    // A reader of the output that went away (`watch … | head`) ends the
    // client quietly instead of panicking in println.
    macro_rules! out {
        ($($t:tt)*) => {{
            use std::io::Write;
            if writeln!(io::stdout(), $($t)*).is_err() {
                exit(0);
            }
        }};
    }
    let usage = || -> ! {
        eprintln!("usage: watch [--count <n>] [--timeout-ms <ms>] [--reconnect] <path>");
        exit(2);
    };
    let (mut count, mut timeout_ms, mut reconnect, mut path) = (10u32, 2000u64, false, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--count" => count = args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            "--timeout-ms" => timeout_ms = args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            "--reconnect" => reconnect = true,
            _ if a.starts_with("--") => usage(),
            _ if path.is_none() => path = Some(a),
            _ => usage(),
        }
    }
    let Some(path) = path else { usage() };
    let timeout = Duration::from_millis(timeout_ms);
    let fail = |what: String| -> ! {
        eprintln!("watch: {what}");
        exit(1);
    };

    /// Waits for a new reading on `file`: Ok(true) when one is ready, Ok(false)
    /// when `step` passed without one, Err when the connection is gone.
    fn wait(file: &mut File, step: Duration) -> io::Result<bool> {
        let mut pfd = sys::PollFd { fd: file.as_raw_fd(), events: sys::POLLIN, revents: 0 };
        let ms = i32::try_from(step.as_millis()).unwrap_or(i32::MAX);
        let n = unsafe { sys::poll(&mut pfd, 1, ms) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            // a poll on a dead server's connection only times out: a seek reaches the server
            file.seek(SeekFrom::Start(0))?;
            return Ok(false);
        }
        Ok(true)
    }

    fn read_line(file: &mut File) -> io::Result<String> {
        let mut line = String::new();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_string(&mut line)?;
        Ok(line.trim_end().to_owned())
    }

    let mut file = File::open(&path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let start = Instant::now();
    let step = if reconnect { Duration::from_millis(50) } else { timeout };
    let mut last = String::new();
    let mut i = 0;
    let mut waiting_since = Instant::now();
    let mut gap_from: Option<Instant> = None;
    while i < count {
        let got = wait(&mut file, step).and_then(|ready| if ready { read_line(&mut file).map(Some) } else { Ok(None) });
        match got {
            Ok(Some(line)) => {
                if let Some(from) = gap_from.take() {
                    out!("watch: reconnected; no reading for {:.1} ms", from.elapsed().as_secs_f64() * 1000.0);
                    last.clear();
                }
                i += 1;
                out!("{:>9.3} ms  {line}", start.elapsed().as_secs_f64() * 1000.0);
                if line == last {
                    fail(format!("woken with the same reading again: {line}"));
                }
                last = line;
                waiting_since = Instant::now();
            }
            Ok(None) if waiting_since.elapsed() < timeout => {}
            Ok(None) => fail(format!("no new reading within {timeout_ms} ms (after {i} readings)")),
            Err(e) if !reconnect => fail(format!("{path}: {e}")),
            Err(e) => {
                // the gap runs from the last good reading, not from when the loss was noticed
                let from = *gap_from.get_or_insert(waiting_since);
                out!("watch: {path} went away ({e}); reopening");
                // reopen until the server is back, within the timeout
                loop {
                    if from.elapsed() > timeout {
                        fail(format!("{path} did not come back within {timeout_ms} ms"));
                    }
                    if let Ok(f) = File::open(&path) {
                        file = f;
                        break;
                    }
                    sleep(Duration::from_millis(5));
                }
                waiting_since = Instant::now();
            }
        }
    }
    out!("watch: {count} readings in {:.1} ms, each new", start.elapsed().as_secs_f64() * 1000.0);
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("watch: it polls a QNX resource manager, so it runs on QNX only");
    std::process::exit(2);
}
