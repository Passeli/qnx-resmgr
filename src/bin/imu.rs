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
//!   time, and `<path>-stats` gives the timer's deadline record. A client may
//!   also map the path read-only (`imu_shared_t` in C) and copy the latest
//!   sample from memory, updated each time the timer empties the FIFO. Without
//!   `--rate-hz`, each read takes a fresh sample.
//! - `--sampler-priority <n>`: the priority of the thread that empties the
//!   FIFO, 1 to 254; 50 by default, above the clients' usual 10, so busy
//!   clients do not hold it up. Its SPI requests run at this priority too,
//!   in QNX's SPI driver, so it must also be above the work a client makes
//!   other servers do: a client started at 30 has the SD card's driver load
//!   its program at 30, and with the sampler at 20 that held up QNX's SPI
//!   driver mid-read for up to 336 µs, long enough to split the read.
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

type Imu = Icm42688<Box<dyn SpiBus + Send>>;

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
    sampler_priority: u8,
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
        sampler_priority: 50,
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
            "--sampler-priority" => {
                a.sampler_priority = it.next().and_then(|v| v.parse().ok()).filter(|&n| n >= 1).unwrap_or_else(|| usage())
            }
            p if !p.starts_with('-') => a.path = p.into(),
            _ => usage(),
        }
    }
    a
}

fn usage() -> ! {
    eprintln!(
        "usage: imu [--spi <io-spi device>] [--hz <clock>] [--sim] [--print] [--rate-hz 25|50|100|200|500|1000|2000] [--sampler-priority <1-254>] [--access <mode>[:<uid>:<gid>]] [--fault-injection] [path]"
    );
    exit(2);
}

fn bus(a: &Args) -> io::Result<Box<dyn SpiBus + Send>> {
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
    use qnx_resmgr::mapped::Writer;
    use qnx_resmgr::icm42688::{self, BiasAverage, Command, Sample, Timeline};
    use qnx_resmgr::pace::{self, DeadlineStats, Tick};
    use qnx_resmgr::proto::{self, IMU_BATCH_MAX, ImuBatch, ImuRecord, ImuSample};
    use qnx_resmgr::server::{self, Server};
    use std::io;
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::Duration;

    /// How often the sampler empties the FIFO at most.
    const DRAIN_HZ: u32 = 100;
    /// Fresh reads a `zero_gyro` averages when not sampled; sampled, it takes
    /// the samples of the next half second.
    const ZERO_READS: u32 = 16;
    /// The ticks in a row with an empty FIFO that mark a stopped sensor.
    const FROZEN_TICKS: u32 = 3;
    /// The seconds of samples kept for `DCMD_IMU_BATCH`.
    const HISTORY_SECONDS: u32 = 2;

    /// What the requests and the sampler share. The sampler takes the lock
    /// only to hand over a tick's samples, never while it reads the sensor,
    /// so a request waits microseconds at most.
    struct Shared {
        /// The latest sample, before the bias comes off.
        latest: Option<Result<Sample, String>>,
        bias: [f32; 3],
        /// A `zero_gyro` the samples are still averaging.
        zeroing: Option<BiasAverage>,
        /// The latest sample's number when sampled, a count of reads otherwise.
        sequence: u64,
        /// Every recent sample, before the bias, with its time in µs.
        history: History<(Sample, u64)>,
        stats: DeadlineStats,
    }

    struct Driver {
        /// The sensor. Sampled, the sampler thread reads it, and a request
        /// touches it only to inject a fault; otherwise each read takes a
        /// fresh sample.
        imu: Mutex<Imu>,
        shared: Mutex<Shared>,
        /// The sensor's output rate when the sampler empties its FIFO.
        rate: Option<u32>,
        faults: bool,
    }

    /// A lock whose holder panicked is still good: each holder leaves the
    /// data whole between statements that could panic.
    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl Driver {
        /// The sample a read gives, bias off, and its number: the latest one
        /// when sampled, a fresh one otherwise.
        fn sample(&self) -> io::Result<(Sample, u64)> {
            if self.rate.is_none() {
                let raw = lock(&self.imu).sample();
                let mut s = lock(&self.shared);
                s.sequence += 1;
                return Ok((raw?.less_bias(s.bias), s.sequence));
            }
            let s = lock(&self.shared);
            match &s.latest {
                None => Err(io::Error::from(io::ErrorKind::WouldBlock)),
                Some(Ok(raw)) => Ok((raw.less_bias(s.bias), s.sequence)),
                Some(Err(e)) => Err(io::Error::other(e.clone())),
            }
        }

        /// The samples after `after`, bias off, as `DCMD_IMU_BATCH` gives them.
        fn batch(&self, after: u64) -> ImuBatch {
            let s = lock(&self.shared);
            let (got, lost) = s.history.after(after, IMU_BATCH_MAX);
            let mut b = ImuBatch::asking(after);
            b.count = got.len() as u32;
            b.lost = u32::try_from(lost).unwrap_or(u32::MAX);
            for (r, (number, (raw, time_us))) in b.records.iter_mut().zip(got) {
                *r = ImuRecord::of(&raw.less_bias(s.bias), number, time_us);
            }
            b
        }
    }

    /// The sampler thread's own state: what it needs to read the FIFO.
    struct Sampler {
        driver: Arc<Driver>,
        rate: u32,
        timeline: Timeline,
        /// The ticks whose read of the sensor failed.
        read_errors: u64,
        /// The ticks that found the FIFO full.
        fills: u64,
        /// The last read found the FIFO full, or was dropped: samples may be
        /// missing before the next entry.
        was_full: bool,
        /// The ticks in a row that found the FIFO empty.
        empty: u32,
        /// The path's mapped page, which gets each tick's latest sample.
        page: Writer<ImuSample>,
    }

    impl Sampler {
        /// Empties the FIFO and hands its samples over; true when any came.
        fn tick(&mut self, tick: &Tick) -> bool {
            let mut came = Vec::new();
            let mut errors = Vec::new();
            {
                let driver = Arc::clone(&self.driver);
                let mut imu = lock(&driver.imu);
                self.drain(&mut imu, tick.index, &mut came, &mut errors);
            }
            let mut s = lock(&self.driver.shared);
            s.stats = tick.stats;
            for &(number, time_us, raw) in &came {
                if let Some(bias) = s.zeroing.as_mut().and_then(|avg| avg.add(raw.gyro_dps)) {
                    s.bias = bias;
                    s.zeroing = None;
                }
                s.history.push(number, (raw, time_us));
                s.latest = Some(Ok(raw));
                s.sequence = number;
            }
            // the sample DCMD_IMU_SAMPLE gives now, for the mapped page
            let newest = came.last().map(|&(number, _, raw)| ImuSample::of(&raw.less_bias(s.bias), number));
            // a failed tick keeps the last good sample for the readers; only
            // a driver with none serves the error
            if let Some(e) = errors.last()
                && !matches!(s.latest, Some(Ok(_)))
            {
                s.latest = Some(Err(e.to_string()));
            }
            drop(s);
            if let Some(newest) = newest {
                self.page.store(&newest);
            }
            for e in errors {
                self.read_errors += 1;
                eprintln!("imu: tick {}: {e} ({} failed reads so far)", tick.index, self.read_errors);
            }
            !came.is_empty()
        }

        /// Reads the FIFO. A running sensor queues at least one sample per
        /// tick, so FROZEN_TICKS empty ticks in a row mean it stopped: a part
        /// that reset (a brief loss of power, say) comes back with its sensors
        /// and its FIFO off. It is set up again.
        fn drain(&mut self, imu: &mut Imu, tick: u64, came: &mut Vec<(u64, u64, Sample)>, errors: &mut Vec<io::Error>) {
            let read = match imu.read_fifo() {
                Ok(read) => read,
                Err(e) => {
                    // a misread FIFO was flushed: samples are missing before the next entry
                    self.was_full = true;
                    errors.push(e);
                    return;
                }
            };
            let Some(temp_c) = read.temp_c else {
                self.empty += 1;
                if self.empty >= FROZEN_TICKS {
                    self.empty = 0;
                    if let Err(e) = self.restart(imu, tick) {
                        errors.push(e);
                    }
                }
                return;
            };
            self.empty = 0;
            if read.full {
                self.fills += 1;
                eprintln!("imu: tick {tick}: the FIFO had filled, and samples were dropped ({} times so far)", self.fills);
            }
            let mut gap = std::mem::replace(&mut self.was_full, read.full);
            for e in &read.entries {
                let (number, time_us) = match self.timeline.add(e.stamp, gap) {
                    Ok(at) => at,
                    Err(e) => {
                        // the entries from here on were not read whole
                        errors.push(io::Error::new(e.kind(), format!("{e}; the rest of the read was dropped and the FIFO flushed")));
                        if let Err(f) = imu.flush_fifo() {
                            errors.push(f);
                        }
                        self.was_full = true;
                        return;
                    }
                };
                gap = false;
                came.push((number, time_us, e.sample(temp_c)));
            }
        }

        fn restart(&mut self, imu: &mut Imu, tick: u64) -> io::Result<()> {
            let pwr = imu.read_reg(icm42688::REG_PWR_MGMT0)?;
            eprintln!(
                "imu: tick {tick}: the sensor's output has not changed for {FROZEN_TICKS} ticks (its FIFO is empty, PWR_MGMT0 reads {pwr:#04x}); turning it on again"
            );
            imu.power_on()?;
            imu.start_fifo(self.rate)?;
            self.timeline.restart();
            Ok(())
        }
    }

    struct ImuPath(Arc<Driver>);

    impl Resource for ImuPath {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(self.0.sample()?.0.line().into_bytes())
        }
        fn writable(&self) -> bool {
            true
        }
        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            let d = &self.0;
            let word = data.strip_suffix(b"\n").unwrap_or(data);
            if d.faults && word == b"panic" {
                panic!("fault injection: a panic inside a write request");
            }
            if d.faults && word == b"sensor_reset" {
                return lock(&d.imu).soft_reset();
            }
            match icm42688::parse_command(data)? {
                Command::ZeroGyro => match d.rate {
                    Some(rate) => lock(&d.shared).zeroing = Some(BiasAverage::new(rate / 2)),
                    None => {
                        let mut avg = BiasAverage::new(ZERO_READS);
                        let mut imu = lock(&d.imu);
                        let bias = loop {
                            if let Some(bias) = avg.add(imu.sample()?.gyro_dps) {
                                break bias;
                            }
                        };
                        lock(&d.shared).bias = bias;
                    }
                },
                Command::ResetGyro => {
                    let mut s = lock(&d.shared);
                    s.bias = [0.0; 3];
                    s.zeroing = None;
                }
            }
            Ok(())
        }
        fn devctl(&mut self, dcmd: i32, input: &[u8]) -> io::Result<Vec<u8>> {
            let d = &self.0;
            let sampled = d.rate.is_some();
            match dcmd {
                proto::DCMD_IMU_SAMPLE => {
                    let (sample, number) = d.sample()?;
                    Ok(ImuSample::of(&sample, number).encode())
                }
                proto::DCMD_IMU_BATCH if sampled => {
                    let asked = ImuBatch::decode(input).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
                    Ok(d.batch(asked.after).encode())
                }
                proto::DCMD_SENSOR_STATS if sampled => Ok(proto::Stats::of(&lock(&d.shared).stats).encode()),
                _ => Err(io::Error::from(io::ErrorKind::Unsupported)),
            }
        }
    }

    struct StatsPath(Arc<Driver>);

    impl Resource for StatsPath {
        fn content(&mut self) -> io::Result<Vec<u8>> {
            Ok(lock(&self.0.shared).stats.line().into_bytes())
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
        let driver = Arc::new(Driver {
            imu: Mutex::new(imu),
            shared: Mutex::new(Shared {
                latest: None,
                bias: [0.0; 3],
                zeroing: None,
                sequence: 0,
                history: History::new((HISTORY_SECONDS * rate) as usize),
                stats: DeadlineStats::default(),
            }),
            rate: a.rate,
            faults: a.faults,
        });
        let path = a.path.as_str();
        let serve = || -> io::Result<std::convert::Infallible> {
            let mut server = Server::new()?;
            let mut note = String::new();
            match a.rate {
                None => server.attach_with(path, ImuPath(Arc::clone(&driver)), access)?,
                Some(rate) => {
                    let (live, page) = server.attach_mapped_with(path, ImuPath(Arc::clone(&driver)), access)?;
                    server.attach(&format!("{path}-stats"), StatsPath(Arc::clone(&driver)))?;
                    // the sampler wakes the clients through the server's thread
                    let waker = server.on_wake(move || live.changed())?;
                    let drain_hz = rate.min(DRAIN_HZ);
                    let mut sampler = Sampler {
                        driver: Arc::clone(&driver),
                        rate,
                        timeline: Timeline::new(rate),
                        read_errors: 0,
                        fills: 0,
                        was_full: false,
                        empty: 0,
                        page,
                    };
                    let priority = a.sampler_priority;
                    std::thread::Builder::new().name("sampler".into()).spawn(move || {
                        if let Err(e) = server::set_thread_priority(priority) {
                            eprintln!("imu: setting the sampler's priority to {priority}: {e}");
                            std::process::exit(1);
                        }
                        pace::run_every(Duration::from_secs(1) / drain_hz, |tick| {
                            if sampler.tick(tick)
                                && let Err(e) = waker.wake()
                            {
                                eprintln!("imu: tick {}: waking the clients: {e}", tick.index);
                            }
                        })
                    })?;
                    note = format!(": every sample at {rate} Hz through the FIFO, emptied {drain_hz} times a second by its own thread at priority {}", a.sampler_priority);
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
