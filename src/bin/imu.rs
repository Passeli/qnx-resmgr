//! Serves an ICM-42688 IMU as a file, `/dev/imu0` by default. A read from the
//! start gives one line,
//! `temp_c <t> accel_g <x> <y> <z> gyro_dps <x> <y> <z>`.
//!
//! imu [--spi /dev/io-spi/spi0/dev0] [--hz 1000000] [options] [path]
//!     the sensor on a QNX io-spi device.
//! imu --sim [options] [path]
//!     a simulated sensor at rest: no hardware needed.
//!
//! Options:
//! - `--print`: print five samples and exit instead of serving.
//! - `--rate-hz <n>`: a timer samples the sensor n times a second. A read gives
//!   the latest sample, a client in `poll` or `select` wakes on each new one,
//!   and `<path>-stats` gives the sampler's deadline record. The sensor's own
//!   output rate is set to the lowest at least 2n. Without it, each read takes
//!   a fresh sample.
//! - `--access <mode>[:<uid>:<gid>]`: the path's mode, owner and group.
//! - `--fault-injection`: a written `panic` panics inside the request; the
//!   client's write fails with EIO, and the driver goes on serving. A written
//!   `sensor_reset` resets the sensor as a loss of power would; sampled, the
//!   driver sees its output stop and turns it on again.
//!
//! Writing `zero_gyro` makes the mean rotation rate the gyroscope's bias,
//! taken off every later sample: sampled, over the next 50 ticks, so the
//! timer is never held up; otherwise over 16 fresh samples at once. Write it
//! with the board still. `reset_gyro` clears the bias. A restarted driver
//! starts with none. The path also answers the devctl commands
//! `DCMD_IMU_SAMPLE` and, sampled, `DCMD_SENSOR_STATS` of
//! [`qnx_resmgr::proto`].

use qnx_resmgr::access::Access;
use qnx_resmgr::icm42688::{self, Icm42688};
use qnx_resmgr::spi::SpiBus;
use std::io;
use std::process::exit;

type Imu = Icm42688<Box<dyn SpiBus>>;

// Off QNX only --print runs, so the serving options go unread.
#[cfg_attr(not(target_os = "qnx"), allow(dead_code))]
struct Args {
    spi: String,
    hz: u32,
    sim: bool,
    print: bool,
    rate: Option<u32>,
    access: Option<Access>,
    faults: bool,
    path: String,
}

fn args() -> Args {
    let mut a = Args {
        spi: "/dev/io-spi/spi0/dev0".into(),
        hz: 1_000_000,
        sim: false,
        print: false,
        rate: None,
        access: None,
        faults: false,
        path: "/dev/imu0".into(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--spi" => a.spi = it.next().unwrap_or_else(|| usage()),
            "--hz" => a.hz = it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage()),
            "--sim" => a.sim = true,
            "--print" => a.print = true,
            "--rate-hz" => {
                a.rate = Some(it.next().and_then(|v| v.parse().ok()).filter(|n| (1..=1000).contains(n)).unwrap_or_else(|| usage()))
            }
            "--access" => a.access = Some(it.next().and_then(|s| Access::parse(&s).ok()).unwrap_or_else(|| usage())),
            "--fault-injection" => a.faults = true,
            p if !p.starts_with('-') => a.path = p.into(),
            _ => usage(),
        }
    }
    a
}

fn usage() -> ! {
    eprintln!(
        "usage: imu [--spi <io-spi device>] [--hz <clock>] [--sim] [--print] [--rate-hz <1-1000>] [--access <mode>[:<uid>:<gid>]] [--fault-injection] [path]"
    );
    exit(2);
}

fn bus(a: &Args) -> io::Result<Box<dyn SpiBus>> {
    if a.sim {
        return Ok(Box::new(icm42688::simulated(0x47)));
    }
    #[cfg(target_os = "qnx")]
    {
        use qnx_resmgr::spi::{Mode, QnxSpi};
        Ok(Box::new(QnxSpi::open(&a.spi, Mode::Mode0, a.hz)?))
    }
    #[cfg(not(target_os = "qnx"))]
    Err(io::Error::new(io::ErrorKind::Unsupported, "an SPI device needs QNX; use --sim"))
}

fn main() {
    let a = args();
    let mut imu = match bus(&a).and_then(Icm42688::open) {
        Ok(imu) => imu,
        Err(e) => {
            eprintln!("imu: {}: {e}", if a.sim { "simulated sensor" } else { &a.spi });
            exit(1);
        }
    };
    if a.print {
        std::thread::sleep(std::time::Duration::from_millis(50));
        for _ in 0..5 {
            match imu.sample() {
                // a reader of the output that went away ends the run quietly
                Ok(s) => {
                    use std::io::Write;
                    if write!(io::stdout(), "{}", s.line()).is_err() {
                        exit(0);
                    }
                }
                Err(e) => {
                    eprintln!("imu: {e}");
                    exit(1);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        return;
    }
    serve::run(imu, a);
}

#[cfg(target_os = "qnx")]
mod serve {
    use super::{Args, Imu};
    use qnx_resmgr::access::Access;
    use qnx_resmgr::content::Resource;
    use qnx_resmgr::icm42688::{self, BiasAverage, Command, Sample};
    use qnx_resmgr::pace::DeadlineStats;
    use qnx_resmgr::proto::{self, ImuSample};
    use qnx_resmgr::server::Server;
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;
    use std::time::Duration;

    /// The samples a `zero_gyro` averages: ticks when sampled, fresh reads
    /// otherwise.
    const ZERO_TICKS: u32 = 50;
    const ZERO_READS: u32 = 16;
    /// The ticks in a row with one reading that mark a stopped sensor.
    const FROZEN_TICKS: u32 = 3;

    /// The driver's state. The server has one thread, so the sampler's tick
    /// and the paths share it without a lock.
    struct State {
        imu: Imu,
        /// Set when a timer samples; each read then gives the latest sample.
        sampled: bool,
        /// The latest sample, before the bias comes off.
        latest: Option<Result<Sample, String>>,
        bias: [f32; 3],
        /// A `zero_gyro` the sampler's ticks are still averaging.
        zeroing: Option<BiasAverage>,
        /// The tick that took `latest` when sampled, a count of reads otherwise.
        sequence: u64,
        stats: DeadlineStats,
        /// The ticks whose read of the sensor failed.
        read_errors: u64,
        /// The last sampled reading, and the ticks since that gave it again.
        previous: Option<Sample>,
        unchanged: u32,
        faults: bool,
    }

    impl State {
        /// The sample a read gives, before the bias: the latest one when
        /// sampled, a fresh one otherwise.
        fn raw(&mut self) -> io::Result<Sample> {
            if !self.sampled {
                self.sequence += 1;
                return self.imu.sample();
            }
            match &self.latest {
                None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                Some(Ok(s)) => Ok(*s),
                Some(Err(e)) => Err(io::Error::other(e.clone())),
            }
        }

        fn sample(&mut self) -> io::Result<Sample> {
            Ok(self.raw()?.less_bias(self.bias))
        }

        /// Passes a sampled reading on unless the sensor has stopped: its
        /// output rate is at least twice the sampling, and noise moves the
        /// low bits of every update, so a running sensor never gives the same
        /// reading on FROZEN_TICKS ticks in a row. A part that reset (a
        /// brief loss of power, say) comes back with its sensors off; it is
        /// turned on again and its rate set again.
        fn watch_frozen(&mut self, raw: Sample, tick: u64, hz: u32) -> io::Result<Sample> {
            if self.previous != Some(raw) {
                self.previous = Some(raw);
                self.unchanged = 0;
                return Ok(raw);
            }
            self.unchanged += 1;
            if self.unchanged >= FROZEN_TICKS {
                self.unchanged = 0;
                let pwr = self.imu.read_reg(icm42688::REG_PWR_MGMT0)?;
                eprintln!("imu: tick {tick}: the sensor's output has not changed for {FROZEN_TICKS} ticks (PWR_MGMT0 reads {pwr:#04x}); turning it on again");
                self.imu.power_on()?;
                self.imu.set_rate_for(hz)?;
            }
            Err(io::Error::other("the sensor's output did not change since the last tick"))
        }
    }

    struct ImuPath(Rc<RefCell<State>>);

    impl Resource for ImuPath {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(self.0.borrow_mut().sample()?.line().into_bytes())
        }
        fn writable(&self) -> bool {
            true
        }
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            let mut s = self.0.borrow_mut();
            if s.faults && data.strip_suffix(b"\n").unwrap_or(data) == b"panic" {
                panic!("fault injection: a panic inside a write request");
            }
            if s.faults && data.strip_suffix(b"\n").unwrap_or(data) == b"sensor_reset" {
                return s.imu.soft_reset();
            }
            match icm42688::parse_command(data)? {
                Command::ZeroGyro if s.sampled => s.zeroing = Some(BiasAverage::new(ZERO_TICKS)),
                Command::ZeroGyro => {
                    let mut avg = BiasAverage::new(ZERO_READS);
                    loop {
                        if let Some(bias) = avg.add(s.imu.sample()?.gyro_dps) {
                            s.bias = bias;
                            break;
                        }
                    }
                }
                Command::ResetGyro => {
                    s.bias = [0.0; 3];
                    s.zeroing = None;
                }
            }
            Ok(())
        }
        fn devctl(&mut self, dcmd: i32, _input: &[u8]) -> io::Result<Vec<u8>> {
            let mut s = self.0.borrow_mut();
            match dcmd {
                proto::DCMD_IMU_SAMPLE => {
                    let sample = s.sample()?;
                    Ok(ImuSample::of(&sample, s.sequence).encode())
                }
                proto::DCMD_SENSOR_STATS if s.sampled => Ok(proto::Stats::of(&s.stats).encode()),
                _ => Err(io::Error::from(io::ErrorKind::Unsupported)),
            }
        }
    }

    struct StatsPath(Rc<RefCell<State>>);

    impl Resource for StatsPath {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(self.0.borrow().stats.line().into_bytes())
        }
    }

    pub fn run(mut imu: Imu, a: Args) {
        let id = imu.id();
        let odr = match a.rate.map(|hz| imu.set_rate_for(hz)).transpose() {
            Ok(odr) => odr,
            Err(e) => {
                eprintln!("imu: setting the output rate: {e}");
                std::process::exit(1);
            }
        };
        let access = a.access.unwrap_or(Access::default_for(true));
        let state = Rc::new(RefCell::new(State {
            imu,
            sampled: a.rate.is_some(),
            latest: None,
            bias: [0.0; 3],
            zeroing: None,
            sequence: 0,
            stats: DeadlineStats::default(),
            read_errors: 0,
            previous: None,
            unchanged: 0,
            faults: a.faults,
        }));
        let path = a.path.as_str();
        let serve = || -> io::Result<std::convert::Infallible> {
            let mut server = Server::new()?;
            match a.rate {
                None => server.attach_with(path, ImuPath(state.clone()), access)?,
                Some(hz) => {
                    let live = server.attach_live_with(path, ImuPath(state.clone()), access)?;
                    server.attach(&format!("{path}-stats"), StatsPath(state.clone()))?;
                    let shared = state.clone();
                    server.every(Duration::from_secs(1) / hz, move |tick| {
                        let mut guard = shared.borrow_mut();
                        let s = &mut *guard;
                        s.stats = tick.stats;
                        let raw = match s.imu.sample().and_then(|raw| s.watch_frozen(raw, tick.index, hz)) {
                            Ok(raw) => raw,
                            Err(e) => {
                                // A failed read keeps the last good sample for the
                                // readers; only a driver with none serves the error.
                                s.read_errors += 1;
                                eprintln!("imu: tick {}: {e} ({} failed reads so far)", tick.index, s.read_errors);
                                if !matches!(s.latest, Some(Ok(_))) {
                                    s.latest = Some(Err(e.to_string()));
                                }
                                return;
                            }
                        };
                        if let Some(bias) = s.zeroing.as_mut().and_then(|avg| avg.add(raw.gyro_dps)) {
                            s.bias = bias;
                            s.zeroing = None;
                        }
                        s.latest = Some(Ok(raw));
                        s.sequence = tick.index;
                        drop(guard);
                        live.changed();
                    })?;
                }
            }
            let at = a.rate.zip(odr).map(|(hz, odr)| format!(" at {hz} Hz, the sensor's output at {odr} Hz"));
            eprintln!("imu: serving {path} (identity {id:#04x}){}", at.unwrap_or_default());
            server.run()
        };
        // serve() only ever returns an error
        let Err(e) = serve();
        eprintln!("imu: {path}: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "qnx"))]
mod serve {
    pub fn run(_: super::Imu, _: super::Args) {
        eprintln!("imu: serving needs QNX; use --print");
        std::process::exit(2);
    }
}
