//! The sensor driver's devctl interface from the command line.
//!
//! sensorctl <path> reading        prints `millicelsius <n> offset_mc <n> sequence <n>`
//! sensorctl <path> imu            prints `temp_mc <n> accel_ug <x y z> gyro_mdps <x y z> sequence <n>`
//! sensorctl <path> stats          prints the deadline record (a sampled sensor)
//! sensorctl <path> offset <mc>    sets the calibration offset
//!
//! Exits 1 with the errno's text when the driver refuses a command.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::client::SensorClient;
    use std::process::exit;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = || -> ! {
        eprintln!("usage: sensorctl <path> (reading | imu | stats | offset <millicelsius>)");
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

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("sensorctl: devctl reaches a QNX resource manager, so it runs on QNX only");
    std::process::exit(2);
}
