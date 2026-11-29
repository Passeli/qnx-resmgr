//! Keeps a driver running: starts the command, and when it ends for any
//! reason, starts it again after a short pause. On QNX a driver is an ordinary
//! process, so a crashed one takes nothing else down; this brings it back, and
//! its path with it.
//!
//! supervise [--pause-ms <ms>] [--max-restarts <n>] -- <command> [args...]
//!
//! Logs each start and each end, with the exit status or signal, to stderr.
//! Stops when the restarts reach the limit (unlimited by default).

use std::process::{Command, exit};
use std::thread::sleep;
use std::time::{Duration, Instant};

fn main() {
    let usage = || -> ! {
        eprintln!("usage: supervise [--pause-ms <ms>] [--max-restarts <n>] -- <command> [args...]");
        exit(2);
    };
    let mut args = std::env::args().skip(1);
    let (mut pause, mut max_restarts) = (Duration::from_millis(100), u64::MAX);
    let mut command = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--pause-ms" => pause = Duration::from_millis(args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage())),
            "--max-restarts" => max_restarts = args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            "--" => {
                command.extend(args.by_ref());
                break;
            }
            _ => usage(),
        }
    }
    let Some((program, rest)) = command.split_first() else { usage() };

    let mut restarts = 0u64;
    loop {
        let started = Instant::now();
        let mut child = match Command::new(program).args(rest).spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("supervise: cannot start {program}: {e}");
                exit(1);
            }
        };
        eprintln!("supervise: started {program} as pid {} (restarts {restarts})", child.id());
        let status = match child.wait() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("supervise: waiting for {program}: {e}");
                exit(1);
            }
        };
        eprintln!("supervise: {program} ended after {:.1} s: {status}", started.elapsed().as_secs_f64());
        if restarts == max_restarts {
            eprintln!("supervise: {restarts} restarts, the limit; stopping");
            exit(1);
        }
        restarts += 1;
        sleep(pause);
    }
}
