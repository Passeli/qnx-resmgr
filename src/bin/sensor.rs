//! Serves the demonstration sensor's temperature as a file, `/dev/sensor0` by
//! default: a read from the start gives one line, `temperature_mC <n>`.
//! Writing `offset_mC <n>` to it sets a calibration offset added to later
//! readings; any other write is refused with EINVAL.
//!
//! sensor --sim [--rate-hz <n>] [--print] [path]
//!     the simulated device: no hardware needed. `--print` prints one reading
//!     and exits instead of serving, on any host.
//! sensor --spi <io-spi device> [--hz 1000000] [--rate-hz <n>] [--print] [path]
//!     a device with this register map on a QNX io-spi device, in SPI mode 0.
//!     No such part has been wired: only the simulated device is checked. Do
//!     not give it the IMU's device; the identity check refuses it before
//!     anything is written, but it is no place to test.
//!
//! Without `--rate-hz` the device is read when a client reads. With it, a
//! timer samples it n times a second; a read gives the latest sample, a client
//! in `poll` or `select` wakes on each new one, and `<path>-stats` gives the
//! sampler's deadline record: `period_us`, `ticks`, `missed`, `late_min_us`,
//! `late_max_us`, `late_mean_us`.
//!
//! The same path answers the devctl commands of [`qnx_resmgr::proto`]: the
//! reading as a structure, the offset, and (sampled) the deadline record.
//!
//! `--access 664:0:<gid>` serves the path with that mode, owner and group, so
//! a group of calibration tools may write the offset and everyone else only
//! read; by default it is root's to write (0644).
//!
//! `--fault-injection` makes a written `panic` panic inside the request: the
//! client's write fails with EIO, and the driver goes on serving.

#[cfg(target_os = "qnx")]
use qnx_resmgr::content::Resource;
use qnx_resmgr::access::Access;
use qnx_resmgr::spi::SpiBus;
use qnx_resmgr::sensor::{self, DemoSensor};
use std::io;
use std::process::exit;

type Sensor = DemoSensor<Box<dyn SpiBus>>;

/// `--fault-injection`: a write of `panic` panics inside the request, to show
/// the server answers it with EIO and goes on.
static FAULTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Applies a written calibration offset.
#[cfg(target_os = "qnx")]
fn apply(offset: &mut i32, data: &[u8]) -> io::Result<()> {
    if FAULTS.load(std::sync::atomic::Ordering::Relaxed) && data.strip_suffix(b"\n").unwrap_or(data) == b"panic" {
        panic!("fault injection: a panic inside a write request");
    }
    match sensor::parse_command(data)? {
        sensor::Command::Offset(mc) => *offset = mc,
    }
    Ok(())
}

/// The offset `DCMD_SENSOR_SET_OFFSET` carries, or InvalidInput.
#[cfg(target_os = "qnx")]
fn offset_of(input: &[u8]) -> io::Result<i32> {
    qnx_resmgr::proto::decode_offset(input).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

/// Reads the device when a client reads.
#[cfg(target_os = "qnx")]
struct OnRead {
    sensor: Sensor,
    offset: i32,
    reads: u64,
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
    fn devctl(&mut self, dcmd: i32, input: &[u8]) -> io::Result<Vec<u8>> {
        use qnx_resmgr::proto::{self, Reading};
        match dcmd {
            proto::DCMD_SENSOR_READING => {
                let mc = self.sensor.millicelsius()?;
                self.reads += 1;
                Ok(Reading { millicelsius: mc.saturating_add(self.offset), offset_mc: self.offset, sequence: self.reads }.encode())
            }
            proto::DCMD_SENSOR_SET_OFFSET => {
                self.offset = offset_of(input)?;
                Ok(Vec::new())
            }
            _ => Err(io::Error::from(io::ErrorKind::Unsupported)),
        }
    }
}

fn usage() -> ! {
    eprintln!(
        "usage: sensor (--sim | --spi <io-spi device> [--hz <clock>]) [--rate-hz <n>] [--access <mode>[:<uid>:<gid>]] [--fault-injection] [--print] [path]"
    );
    exit(2);
}

fn open_bus(sim: bool, spi: Option<&str>, hz: u32) -> io::Result<Box<dyn SpiBus>> {
    if sim {
        return Ok(Box::new(sensor::simulated()));
    }
    let Some(path) = spi else { usage() };
    #[cfg(target_os = "qnx")]
    {
        use qnx_resmgr::spi::{Mode, QnxSpi};
        Ok(Box::new(QnxSpi::open(path, Mode::Mode0, hz)?))
    }
    #[cfg(not(target_os = "qnx"))]
    {
        let _ = hz;
        Err(io::Error::new(io::ErrorKind::Unsupported, format!("{path}: an SPI device is reached on QNX only; use --sim")))
    }
}

fn main() {
    let (mut sim, mut print, mut spi, mut hz, mut rate, mut path) = (false, false, None, 1_000_000, None, None);
    let mut access = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sim" => sim = true,
            "--print" => print = true,
            "--access" => access = Some(args.next().and_then(|s| Access::parse(&s).ok()).unwrap_or_else(|| usage())),
            "--fault-injection" => FAULTS.store(true, std::sync::atomic::Ordering::Relaxed),
            "--spi" => spi = Some(args.next().unwrap_or_else(|| usage())),
            "--hz" => hz = args.next().and_then(|s| s.parse().ok()).unwrap_or_else(|| usage()),
            "--rate-hz" => {
                rate = Some(args.next().and_then(|s| s.parse::<u32>().ok()).filter(|&n| (1..=10_000).contains(&n)).unwrap_or_else(|| usage()))
            }
            _ if a.starts_with("--") => usage(),
            _ if path.is_none() => path = Some(a),
            _ => usage(),
        }
    }
    if sim == spi.is_some() {
        usage();
    }
    let path = path.unwrap_or_else(|| "/dev/sensor0".to_owned());

    let open = || -> io::Result<Sensor> { DemoSensor::open(open_bus(sim, spi.as_deref(), hz)?) };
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
    serve(&path, sensor, rate, access);
}

#[cfg(target_os = "qnx")]
fn serve(path: &str, sensor: Sensor, rate: Option<u32>, access: Option<Access>) {
    let run = || -> io::Result<std::convert::Infallible> {
        let mut server = qnx_resmgr::server::Server::new()?;
        match rate {
            None => server.attach_with(path, OnRead { sensor, offset: 0, reads: 0 }, access.unwrap_or(Access::default_for(true)))?,
            Some(hz) => sampled::attach(&mut server, path, sensor, hz, access.unwrap_or(Access::default_for(true)))?,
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
    use super::{Access, Sensor, apply, offset_of};
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::pace::DeadlineStats;
    use qnx_resmgr::proto::{self, Reading};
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
        /// The tick that took `latest`.
        sequence: u64,
        offset: i32,
        stats: DeadlineStats,
    }

    impl Shared {
        fn latest(&self) -> io::Result<i32> {
            match &self.latest {
                None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                Some(Ok(mc)) => Ok(mc.saturating_add(self.offset)),
                Some(Err(e)) => Err(io::Error::other(e.clone())),
            }
        }
    }

    struct Latest(Rc<RefCell<Shared>>);

    impl Resource for Latest {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(sensor::reading_line(self.0.borrow().latest()?).into_bytes())
        }
        fn writable(&self) -> bool {
            true
        }
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            apply(&mut self.0.borrow_mut().offset, data)
        }
        fn devctl(&mut self, dcmd: i32, input: &[u8]) -> io::Result<Vec<u8>> {
            let mut s = self.0.borrow_mut();
            match dcmd {
                proto::DCMD_SENSOR_READING => {
                    Ok(Reading { millicelsius: s.latest()?, offset_mc: s.offset, sequence: s.sequence }.encode())
                }
                proto::DCMD_SENSOR_SET_OFFSET => {
                    s.offset = offset_of(input)?;
                    Ok(Vec::new())
                }
                proto::DCMD_SENSOR_STATS => Ok(proto::Stats::of(&s.stats).encode()),
                _ => Err(io::Error::from(io::ErrorKind::Unsupported)),
            }
        }
    }

    struct Stats(Rc<RefCell<Shared>>);

    impl Resource for Stats {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(self.0.borrow().stats.line().into_bytes())
        }
    }

    pub fn attach(server: &mut Server, path: &str, mut sensor: Sensor, hz: u32, access: Access) -> io::Result<()> {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let live = server.attach_live_with(path, Latest(shared.clone()), access)?;
        server.attach(&format!("{path}-stats"), Stats(shared.clone()))?;
        server.every(Duration::from_secs(1) / hz, move |tick| {
            let reading = sensor.millicelsius().map_err(|e| e.to_string());
            let mut s = shared.borrow_mut();
            s.latest = Some(reading);
            s.sequence = tick.index;
            s.stats = tick.stats;
            drop(s);
            live.changed();
        })
    }
}

#[cfg(not(target_os = "qnx"))]
fn serve(_path: &str, _sensor: Sensor, _rate: Option<u32>, _access: Option<Access>) {
    eprintln!("sensor: serving a path needs QNX; --print gives one reading here");
    exit(2);
}
