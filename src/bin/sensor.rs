//! Serves the demonstration sensor's temperature as a file, `/dev/sensor0` by
//! default: a read from the start gives one line, `temperature_mC <n>`.
//! Writing `offset_mC <n>` to it sets a calibration offset added to later
//! readings; any other write is refused with EINVAL.
//!
//! sensor --sim [--rate-hz <n>] [--print] [path]
//!     the simulated device: no hardware needed. `--print` prints one reading
//!     and exits instead of serving, on any host.
//! sensor --bus /dev/i2c1 [--addr 0x48] [--rate-hz <n>] [--print] [path]
//!     a device on a QNX I2C master.
//!
//! Without `--rate-hz` the device is read when a client reads. With it, a
//! timer samples it n times a second; a read gives the latest sample, a client
//! in `poll` or `select` wakes on each new one, and `<path>-stats` gives the
//! sampler's deadline record: `period_us`, `ticks`, `missed`, `late_min_us`,
//! `late_max_us`, `late_mean_us`.

#[cfg(target_os = "qnx")]
use qnx_resmgr::content::Resource;
use qnx_resmgr::i2c::{I2cBus, SimBus};
use qnx_resmgr::sensor::{self, DemoSensor};
use std::io;
use std::process::exit;

type Sensor = DemoSensor<Box<dyn I2cBus>>;

/// Applies a written calibration offset.
#[cfg(target_os = "qnx")]
fn apply(offset: &mut i32, data: &[u8]) -> io::Result<()> {
    match sensor::parse_command(data)? {
        sensor::Command::Offset(mc) => *offset = mc,
    }
    Ok(())
}

/// Reads the device when a client reads.
#[cfg(target_os = "qnx")]
struct OnRead {
    sensor: Sensor,
    offset: i32,
}

#[cfg(target_os = "qnx")]
impl Resource for OnRead {
    fn content(&mut self) -> io::Result<Vec<u8>> {
        Ok(sensor::reading_line(self.sensor.millicelsius()?.saturating_add(self.offset)).into_bytes())
    }
    fn writable(&self) -> bool {
        true
    }
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        apply(&mut self.offset, data)
    }
}

fn usage() -> ! {
    eprintln!("usage: sensor (--sim | --bus <i2c device> [--addr <7-bit address>]) [--rate-hz <n>] [--print] [path]");
    exit(2);
}

fn parse_addr(s: &str) -> Option<u8> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    u8::from_str_radix(s, 16).ok()
}

fn open_bus(sim: bool, bus: Option<&str>) -> io::Result<Box<dyn I2cBus>> {
    if sim {
        return Ok(Box::new(SimBus::default().with(sensor::ADDRESS, sensor::simulated())));
    }
    let Some(path) = bus else { usage() };
    #[cfg(target_os = "qnx")]
    {
        Ok(Box::new(qnx_resmgr::i2c::QnxI2c::open(path)?))
    }
    #[cfg(not(target_os = "qnx"))]
    {
        Err(io::Error::new(io::ErrorKind::Unsupported, format!("{path}: an I2C master is reached on QNX only; use --sim")))
    }
}

fn main() {
    let (mut sim, mut print, mut bus, mut addr, mut rate, mut path) = (false, false, None, sensor::ADDRESS, None, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sim" => sim = true,
            "--print" => print = true,
            "--bus" => bus = Some(args.next().unwrap_or_else(|| usage())),
            "--addr" => addr = args.next().as_deref().and_then(parse_addr).unwrap_or_else(|| usage()),
            "--rate-hz" => {
                rate = Some(args.next().and_then(|s| s.parse::<u32>().ok()).filter(|&n| (1..=10_000).contains(&n)).unwrap_or_else(|| usage()))
            }
            _ if a.starts_with("--") => usage(),
            _ if path.is_none() => path = Some(a),
            _ => usage(),
        }
    }
    if sim == bus.is_some() {
        usage();
    }
    let path = path.unwrap_or_else(|| "/dev/sensor0".to_owned());

    let open = || -> io::Result<Sensor> { DemoSensor::open(open_bus(sim, bus.as_deref())?, addr) };
    let mut sensor = open().unwrap_or_else(|e| {
        eprintln!("sensor: {e}");
        exit(1);
    });

    if print {
        match sensor.millicelsius() {
            Ok(mc) => print!("{}", sensor::reading_line(mc)),
            Err(e) => {
                eprintln!("sensor: {e}");
                exit(1);
            }
        }
        return;
    }
    serve(&path, sensor, rate);
}

#[cfg(target_os = "qnx")]
fn serve(path: &str, sensor: Sensor, rate: Option<u32>) {
    let run = || -> io::Result<std::convert::Infallible> {
        let mut server = qnx_resmgr::server::Server::new()?;
        match rate {
            None => server.attach(path, OnRead { sensor, offset: 0 })?,
            Some(hz) => sampled::attach(&mut server, path, sensor, hz)?,
        }
        eprintln!("sensor: serving {path}{}", rate.map(|hz| format!(" at {hz} Hz")).unwrap_or_default());
        server.run()
    };
    // run() only ever returns an error
    let Err(e) = run();
    eprintln!("sensor: {path}: {e}");
    exit(1);
}

#[cfg(target_os = "qnx")]
mod sampled {
    use super::{Sensor, apply};
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::pace::DeadlineStats;
    use qnx_resmgr::sensor;
    use qnx_resmgr::server::Server;
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;
    use std::time::Duration;

    /// What the sampler last saw. The server has one thread, so the tick and
    /// the paths share it without a lock.
    #[derive(Default)]
    struct Shared {
        latest: Option<Result<i32, String>>,
        offset: i32,
        stats: DeadlineStats,
    }

    struct Latest(Rc<RefCell<Shared>>);

    impl Resource for Latest {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            let s = self.0.borrow();
            match &s.latest {
                None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                Some(Ok(mc)) => Ok(sensor::reading_line(mc.saturating_add(s.offset)).into_bytes()),
                Some(Err(e)) => Err(io::Error::other(e.clone())),
            }
        }
        fn writable(&self) -> bool {
            true
        }
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            apply(&mut self.0.borrow_mut().offset, data)
        }
    }

    struct Stats(Rc<RefCell<Shared>>);

    impl Resource for Stats {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(self.0.borrow().stats.line().into_bytes())
        }
    }

    pub fn attach(server: &mut Server, path: &str, mut sensor: Sensor, hz: u32) -> io::Result<()> {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let live = server.attach_live(path, Latest(shared.clone()))?;
        server.attach(&format!("{path}-stats"), Stats(shared.clone()))?;
        server.every(Duration::from_secs(1) / hz, move |tick| {
            let reading = sensor.millicelsius().map_err(|e| e.to_string());
            let mut s = shared.borrow_mut();
            s.latest = Some(reading);
            s.stats = tick.stats;
            drop(s);
            live.changed();
        })
    }
}

#[cfg(not(target_os = "qnx"))]
fn serve(_path: &str, _sensor: Sensor, _rate: Option<u32>) {
    eprintln!("sensor: serving a path needs QNX; --print gives one reading here");
    exit(2);
}
