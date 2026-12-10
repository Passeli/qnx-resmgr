//! Serves an ICM-42688 IMU as a file, `/dev/imu0` by default. A read from the
//! start gives one line,
//! `temp_c <t> accel_g <x> <y> <z> gyro_dps <x> <y> <z>`.
//!
//! imu [--spi /dev/io-spi/spi0/dev0] [--hz 1000000] [options] [path]
//!     the sensor on a QNX io-spi device, at that SPI clock. On the Pi 5,
//!     QNX's SPI driver splits a transfer when it is held up, as it is while
//!     other processes start; the slower the clock, the longer a hold-up it
//!     survives. Under that load at 2 kHz, 1 MHz lost 0 of 40,000 samples and
//!     8 MHz more than a third. A misread entry is refused, not served.
//! imu --sim [options] [path]
//!     a simulated sensor at rest: no hardware needed.
//!
//! Options:
//! - `--print`: print five samples and exit instead of serving.
//! - `--rate-hz <n>`: the sensor takes n samples a second, n one of 25, 50,
//!   100, 200, 500, 1000 or 2000, and queues every one in its FIFO. A timer
//!   empties the FIFO up to 100 times a second (n times, if fewer). A read
//!   gives the latest sample, a client in `poll` or `select` wakes when new
//!   ones arrive, `DCMD_IMU_BATCH` gives every sample with its number and
//!   time, and `<path>-stats` gives the timer's deadline record. Without
//!   `--rate-hz`, each read takes a fresh sample.
//! - `--access <mode>[:<uid>:<gid>]`: the path's mode, owner and group.
//! - `--fault-injection`: a written `panic` panics inside the request; the
//!   client's write fails with EIO, and the driver goes on serving. A written
//!   `sensor_reset` resets the sensor as a loss of power would; sampled, the
//!   driver sees its FIFO stay empty and sets the sensor up again.
//!
//! Writing `zero_gyro` makes the mean rotation rate the gyroscope's bias,
//! taken off every later sample: sampled, over the samples of the next half
//! second, so the timer is never held up; otherwise over 16 fresh samples at
//! once. Write it with the board still. `reset_gyro` clears the bias. A
//! restarted driver starts with none. The path also answers the devctl
//! commands `DCMD_IMU_SAMPLE` and, sampled, `DCMD_IMU_BATCH` and
//! `DCMD_SENSOR_STATS` of [`qnx_resmgr::proto`].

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
                a.rate = Some(it.next().and_then(|v| v.parse().ok()).filter(|&n| icm42688::rate_code(n).is_some()).unwrap_or_else(|| usage()))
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
        "usage: imu [--spi <io-spi device>] [--hz <clock>] [--sim] [--print] [--rate-hz 25|50|100|200|500|1000|2000] [--access <mode>[:<uid>:<gid>]] [--fault-injection] [path]"
    );
    exit(2);
}

fn bus(a: &Args) -> io::Result<Box<dyn SpiBus>> {
    if a.sim {
        return Ok(Box::new(icm42688::SimIcm42688::new(icm42688::ID).in_real_time()));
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
    use qnx_resmgr::history::History;
    use qnx_resmgr::icm42688::{self, BiasAverage, Command, Sample, Timeline};
    use qnx_resmgr::pace::DeadlineStats;
    use qnx_resmgr::proto::{self, IMU_BATCH_MAX, ImuBatch, ImuRecord, ImuSample};
    use qnx_resmgr::server::Server;
    use std::cell::RefCell;
    use std::io;
    use std::rc::Rc;
    use std::time::Duration;

    /// How often the timer empties the FIFO at most.
    const DRAIN_HZ: u32 = 100;
    /// Fresh reads a `zero_gyro` averages when not sampled; sampled, it takes
    /// the samples of the next half second.
    const ZERO_READS: u32 = 16;
    /// The ticks in a row with an empty FIFO that mark a stopped sensor.
    const FROZEN_TICKS: u32 = 3;
    /// The seconds of samples kept for `DCMD_IMU_BATCH`.
    const HISTORY_SECONDS: u32 = 2;

    /// The driver's state. The server has one thread, so the timer's tick
    /// and the paths share it without a lock.
    struct State {
        imu: Imu,
        /// The sensor's output rate when a timer empties its FIFO.
        rate: Option<u32>,
        /// The latest sample, before the bias comes off.
        latest: Option<Result<Sample, String>>,
        bias: [f32; 3],
        /// A `zero_gyro` the samples are still averaging.
        zeroing: Option<BiasAverage>,
        /// The latest sample's number when sampled, a count of reads otherwise.
        sequence: u64,
        timeline: Timeline,
        /// Every recent sample, before the bias, with its time in µs.
        history: History<(Sample, u64)>,
        stats: DeadlineStats,
        /// The ticks whose read of the sensor failed.
        read_errors: u64,
        /// The ticks that found the FIFO full.
        fills: u64,
        /// The last read found the FIFO full: samples may be missing before
        /// the next entry.
        was_full: bool,
        /// The ticks in a row that found the FIFO empty.
        empty: u32,
        faults: bool,
    }

    impl State {
        /// The sample a read gives, before the bias: the latest one when
        /// sampled, a fresh one otherwise.
        fn raw(&mut self) -> io::Result<Sample> {
            if self.rate.is_none() {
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

        /// A failed tick keeps the last good sample for the readers; only a
        /// driver with none serves the error.
        fn failed(&mut self, tick: u64, e: &io::Error) {
            self.read_errors += 1;
            eprintln!("imu: tick {tick}: {e} ({} failed reads so far)", self.read_errors);
            if !matches!(self.latest, Some(Ok(_))) {
                self.latest = Some(Err(e.to_string()));
            }
        }

        /// Empties the FIFO; true when samples came. A running sensor queues
        /// at least one sample per tick, so FROZEN_TICKS empty ticks in a row
        /// mean it stopped: a part that reset (a brief loss of power, say)
        /// comes back with its sensors and its FIFO off. It is set up again.
        fn drain(&mut self, tick: u64, rate: u32) -> bool {
            let read = match self.imu.read_fifo() {
                Ok(read) => read,
                Err(e) => {
                    // a misread FIFO was flushed: samples are missing before the next entry
                    self.was_full = true;
                    self.failed(tick, &e);
                    return false;
                }
            };
            let Some(temp_c) = read.temp_c else {
                self.empty += 1;
                if self.empty >= FROZEN_TICKS {
                    self.empty = 0;
                    if let Err(e) = self.restart(tick, rate) {
                        self.failed(tick, &e);
                    }
                }
                return false;
            };
            self.empty = 0;
            if read.full {
                self.fills += 1;
                eprintln!("imu: tick {tick}: the FIFO had filled, and samples were dropped ({} times so far)", self.fills);
            }
            let mut gap = std::mem::replace(&mut self.was_full, read.full);
            let mut came = false;
            for e in &read.entries {
                let (number, time_us) = match self.timeline.add(e.stamp, gap) {
                    Ok(at) => at,
                    Err(e) => {
                        // the entries from here on were not read whole
                        let flushed = self.imu.flush_fifo();
                        self.failed(tick, &io::Error::new(e.kind(), format!("{e}; the rest of the read was dropped and the FIFO flushed")));
                        if let Err(f) = flushed {
                            self.failed(tick, &f);
                        }
                        self.was_full = true;
                        return came;
                    }
                };
                gap = false;
                came = true;
                let raw = e.sample(temp_c);
                if let Some(bias) = self.zeroing.as_mut().and_then(|avg| avg.add(raw.gyro_dps)) {
                    self.bias = bias;
                    self.zeroing = None;
                }
                self.history.push(number, (raw, time_us));
                self.latest = Some(Ok(raw));
                self.sequence = number;
            }
            came
        }

        fn restart(&mut self, tick: u64, rate: u32) -> io::Result<()> {
            let pwr = self.imu.read_reg(icm42688::REG_PWR_MGMT0)?;
            eprintln!(
                "imu: tick {tick}: the sensor's output has not changed for {FROZEN_TICKS} ticks (its FIFO is empty, PWR_MGMT0 reads {pwr:#04x}); turning it on again"
            );
            self.imu.power_on()?;
            self.imu.start_fifo(rate)?;
            self.timeline.restart();
            Ok(())
        }

        /// The samples after `after`, bias off, as `DCMD_IMU_BATCH` gives them.
        fn batch(&self, after: u64) -> ImuBatch {
            let (got, lost) = self.history.after(after, IMU_BATCH_MAX);
            let mut b = ImuBatch::asking(after);
            b.count = got.len() as u32;
            b.lost = u32::try_from(lost).unwrap_or(u32::MAX);
            for (r, (number, (raw, time_us))) in b.records.iter_mut().zip(got) {
                *r = ImuRecord::of(&raw.less_bias(self.bias), number, time_us);
            }
            b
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
                Command::ZeroGyro => match s.rate {
                    Some(rate) => s.zeroing = Some(BiasAverage::new(rate / 2)),
                    None => {
                        let mut avg = BiasAverage::new(ZERO_READS);
                        loop {
                            if let Some(bias) = avg.add(s.imu.sample()?.gyro_dps) {
                                s.bias = bias;
                                break;
                            }
                        }
                    }
                },
                Command::ResetGyro => {
                    s.bias = [0.0; 3];
                    s.zeroing = None;
                }
            }
            Ok(())
        }
        fn devctl(&mut self, dcmd: i32, input: &[u8]) -> io::Result<Vec<u8>> {
            let mut s = self.0.borrow_mut();
            let sampled = s.rate.is_some();
            match dcmd {
                proto::DCMD_IMU_SAMPLE => {
                    let sample = s.sample()?;
                    Ok(ImuSample::of(&sample, s.sequence).encode())
                }
                proto::DCMD_IMU_BATCH if sampled => {
                    let asked = ImuBatch::decode(input).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
                    Ok(s.batch(asked.after).encode())
                }
                proto::DCMD_SENSOR_STATS if sampled => Ok(proto::Stats::of(&s.stats).encode()),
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
        if let Some(rate) = a.rate
            && let Err(e) = imu.start_fifo(rate)
        {
            eprintln!("imu: starting the FIFO at {rate} Hz: {e}");
            std::process::exit(1);
        }
        let access = a.access.unwrap_or(Access::default_for(true));
        let rate = a.rate.unwrap_or(1);
        let state = Rc::new(RefCell::new(State {
            imu,
            rate: a.rate,
            latest: None,
            bias: [0.0; 3],
            zeroing: None,
            sequence: 0,
            timeline: Timeline::new(rate),
            history: History::new((HISTORY_SECONDS * rate) as usize),
            stats: DeadlineStats::default(),
            read_errors: 0,
            fills: 0,
            was_full: false,
            empty: 0,
            faults: a.faults,
        }));
        let path = a.path.as_str();
        let serve = || -> io::Result<std::convert::Infallible> {
            let mut server = Server::new()?;
            let mut note = String::new();
            match a.rate {
                None => server.attach_with(path, ImuPath(state.clone()), access)?,
                Some(rate) => {
                    let live = server.attach_live_with(path, ImuPath(state.clone()), access)?;
                    server.attach(&format!("{path}-stats"), StatsPath(state.clone()))?;
                    let drain_hz = rate.min(DRAIN_HZ);
                    let shared = state.clone();
                    server.every(Duration::from_secs(1) / drain_hz, move |tick| {
                        let mut s = shared.borrow_mut();
                        s.stats = tick.stats;
                        let came = s.drain(tick.index, rate);
                        drop(s);
                        if came {
                            live.changed();
                        }
                    })?;
                    note = format!(": every sample at {rate} Hz through the FIFO, emptied {drain_hz} times a second");
                }
            }
            eprintln!("imu: serving {path} (identity {id:#04x}){note}");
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
