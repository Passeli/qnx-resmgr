//! The sensor driver's devctl interface from the command line.
//!
//! sensorctl <path> reading        prints `millicelsius <n> offset_mc <n> sequence <n>`
//! sensorctl <path> imu            prints `temp_mc <n> accel_ug <x y z> gyro_mdps <x y z> sequence <n>`
//! sensorctl <path> stats          prints the deadline record (a sampled sensor)
//! sensorctl <path> samples <n>    the next n samples of a sampled IMU, through
//!                                 DCMD_IMU_BATCH, checked and summed up in one line:
//!                                 `samples <n> lost <n> sequence <a>..<b> part_hz <r>
//!                                 wall_hz <r> accel_g <min>..<max>`
//! sensorctl <path> offset <mc>    sets the calibration offset
//! sensorctl <path> time <s> <pause_ms> [imu|batch]
//!                                 times requests for s seconds, pausing
//!                                 pause_ms after each (0: back to back):
//!                                 DCMD_IMU_SAMPLE, or DCMD_IMU_BATCH for the
//!                                 oldest samples kept, the largest reply.
//!                                 Prints `requests <n> us_median <n> us_p99 <n>
//!                                 us_max <n> over_1ms <n>`
//!
//! Exits 1 with the errno's text when the driver refuses a command.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::client::SensorClient;
    use std::process::exit;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = || -> ! {
        eprintln!("usage: sensorctl <path> (reading | imu | stats | offset <millicelsius> | samples <n> | time <s> <pause_ms> [imu|batch])");
        exit(2);
    };
    let (Some(path), Some(what)) = (args.first(), args.get(1)) else { usage() };
    let client = SensorClient::open(path).unwrap_or_else(|e| {
        eprintln!("sensorctl: {path}: {e}");
        exit(1);
    });
    let done = match (what.as_str(), args.get(2)) {
        ("reading", None) => client
            .reading()
            .map(|r| println!("millicelsius {} offset_mc {} sequence {}", r.millicelsius, r.offset_mc, r.sequence)),
        ("imu", None) => client.imu().map(|s| {
            let [ax, ay, az] = s.accel_ug;
            let [gx, gy, gz] = s.gyro_mdps;
            println!("temp_mc {} accel_ug {ax} {ay} {az} gyro_mdps {gx} {gy} {gz} sequence {}", s.temp_mc, s.sequence)
        }),
        ("stats", None) => client.stats().map(|s| {
            println!(
                "period_us {} ticks {} missed {} late_min_us {} late_max_us {} late_mean_us {}",
                s.period_us, s.ticks, s.missed, s.late_min_us, s.late_max_us, s.late_mean_us
            )
        }),
        ("samples", Some(n)) => match n.parse() {
            Ok(n) => samples(&client, n),
            Err(_) => usage(),
        },
        ("time", Some(secs)) => {
            let pause = args.get(3).map(|p| p.parse::<u64>());
            let batch = match args.get(4).map(String::as_str) {
                None | Some("imu") => false,
                Some("batch") => true,
                Some(_) => usage(),
            };
            match (secs.parse::<u64>(), pause) {
                (Ok(secs), Some(Ok(pause))) => time(&client, secs, pause, batch),
                _ => usage(),
            }
        }
        ("offset", Some(mc)) => match mc.parse() {
            Ok(mc) => client.set_offset(mc),
            Err(_) => usage(),
        },
        _ => usage(),
    };
    if let Err(e) = done {
        eprintln!("sensorctl: {path} {what}: {e}");
        exit(1);
    }
}

/// Times one kind of request, sent for `secs` seconds with `pause_ms`
/// between them, and prints how long the driver took to answer.
#[cfg(target_os = "qnx")]
fn time(client: &qnx_resmgr::client::SensorClient, secs: u64, pause_ms: u64, batch: bool) -> std::io::Result<()> {
    use std::time::{Duration, Instant};
    let mut us: Vec<u64> = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        let t = Instant::now();
        if batch {
            client.imu_batch(0)?;
        } else {
            client.imu()?;
        }
        us.push(t.elapsed().as_micros() as u64);
        if pause_ms > 0 {
            std::thread::sleep(Duration::from_millis(pause_ms));
        }
    }
    us.sort_unstable();
    let at = |q: f64| us.get(((us.len().saturating_sub(1)) as f64 * q) as usize).copied().unwrap_or(0);
    let over = us.iter().filter(|&&v| v > 1000).count();
    println!("requests {} us_median {} us_p99 {} us_max {} over_1ms {over}", us.len(), at(0.5), at(0.99), at(1.0));
    Ok(())
}

/// Takes the next `want` samples after the latest, in batches, and checks
/// that each comes once and in order. `part_hz` is the rate by the part's
/// clock, `wall_hz` by this machine's.
#[cfg(target_os = "qnx")]
fn samples(client: &qnx_resmgr::client::SensorClient, want: u64) -> std::io::Result<()> {
    use std::time::{Duration, Instant};
    let mut after = client.imu()?.sequence;
    let start = Instant::now();
    let mut progress = start;
    let (mut got, mut lost, mut first, mut times) = (0u64, 0u64, None, (0u64, 0u64));
    let (mut amin, mut amax) = (f64::MAX, f64::MIN);
    while got < want {
        if progress.elapsed() > Duration::from_secs(2) {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("{got} of {want} samples, then none for 2 s")));
        }
        let b = client.imu_batch(after)?;
        if b.count > 0 {
            progress = Instant::now();
        }
        lost += u64::from(b.lost);
        for r in b.records().iter().take((want - got) as usize) {
            if r.sequence <= after {
                return Err(std::io::Error::other(format!("sample {} came after {after}", r.sequence)));
            }
            after = r.sequence;
            first.get_or_insert(r.sequence);
            if got == 0 {
                times.0 = r.time_us;
            }
            times.1 = r.time_us;
            got += 1;
            let a = r.accel_ug.map(|v| f64::from(v) / 1e6);
            let m = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
            amin = amin.min(m);
            amax = amax.max(m);
        }
        if b.records().len() < qnx_resmgr::proto::IMU_BATCH_MAX {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let first = first.unwrap_or(0);
    let part_s = (times.1 - times.0) as f64 / 1e6;
    let part_hz = if part_s > 0.0 { (after - first) as f64 / part_s } else { 0.0 };
    let wall_hz = got as f64 / start.elapsed().as_secs_f64();
    println!("samples {got} lost {lost} sequence {first}..{after} part_hz {part_hz:.1} wall_hz {wall_hz:.1} accel_g {amin:.3}..{amax:.3}");
    Ok(())
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("sensorctl: devctl reaches a QNX resource manager, so it runs on QNX only");
    std::process::exit(2);
}
