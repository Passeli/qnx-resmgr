//! The TDK ICM-42688 6-axis IMU over SPI (mode 0 or 3, up to 24 MHz):
//! temperature, acceleration and rotation rate.
//!
//! A sample is one burst: a single transfer reads all 14 data registers. The
//! sensor could update them during the burst, so a sample is read until two
//! bursts in a row agree. When they do, no update landed in either burst.
//!
//! A sampled driver uses the part's FIFO instead ([`Icm42688::start_fifo`],
//! [`Icm42688::read_fifo`]): the part queues every sample at its output rate,
//! up to 2 KiB, and the driver empties the queue a few times a second. Each
//! 16-byte entry holds one sample's acceleration and rotation and a 16-bit
//! timestamp of the part's clock, so a sample the FIFO dropped shows as a
//! longer step ([`Timeline`]). The FIFO's registers and entry layout follow
//! PX4's ICM-42688-P driver and were checked on the board: 118,557 entries in
//! 60 s at 2 kHz and 8 MHz, every one in bounds at rest. That board's clock
//! ran 1.2% slow against the Raspberry Pi's: 1976 samples a second at 2 kHz.
//!
//! The identity register reads 0x47. A part that reads anything else, or a
//! different value each time, may be stuck in a bad state. The board this was
//! brought up on read 0x4c and gave wrong bursts until the Raspberry Pi was
//! rebooted. Cutting only the part's power wire did not restart it, probably
//! because it drew power through its signal pins.
//!
//! | Register | Meaning |
//! |---|---|
//! | 0x11 | DEVICE_CONFIG: 0x01 resets the part |
//! | 0x1d–0x1e | temperature: raw / 132.48 + 25 °C |
//! | 0x1f–0x24 | acceleration x, y, z, high byte first; ±16 g = ±32768 |
//! | 0x25–0x2a | rotation x, y, z, high byte first; ±2000 °/s = ±32768 |
//! | 0x4e | PWR_MGMT0: 0x0f turns both sensors on in low-noise mode |
//! | 0x4f, 0x50 | GYRO_CONFIG0, ACCEL_CONFIG0: full scale and output rate |
//! | 0x75 | WHO_AM_I |

use crate::spi::{SpiBus, read_registers};
use std::io;

pub const REG_DEVICE_CONFIG: u8 = 0x11;
pub const SOFT_RESET: u8 = 0x01;
pub const REG_TEMP_DATA1: u8 = 0x1d;
pub const REG_PWR_MGMT0: u8 = 0x4e;
pub const REG_WHO_AM_I: u8 = 0x75;
pub const PWR_ACCEL_GYRO_LOW_NOISE: u8 = 0x0f;
pub const REG_GYRO_CONFIG0: u8 = 0x4f;
pub const REG_ACCEL_CONFIG0: u8 = 0x50;
/// The data registers a sample reads, from [`REG_TEMP_DATA1`]: temperature,
/// then acceleration and rotation on x, y and z, two bytes each.
pub const DATA_LEN: usize = 14;
/// The bursts read after the first, until one equals the burst before it.
pub const READ_TRIES: u32 = 8;
/// The output rates the driver offers, in Hz, with their GYRO_CONFIG0 and
/// ACCEL_CONFIG0 codes (full-scale bits 0), slowest first; the power-on code
/// is 0x06, 1 kHz.
pub const RATES: [(u32, u8); 7] = [(25, 0x0a), (50, 0x09), (100, 0x08), (200, 0x07), (500, 0x0f), (1000, 0x06), (2000, 0x05)];

/// The code of an output rate the driver offers.
pub fn rate_code(hz: u32) -> Option<u8> {
    RATES.iter().find(|&&(r, _)| r == hz).map(|&(_, code)| code)
}

pub const REG_FIFO_CONFIG: u8 = 0x16;
/// FIFO_MODE 0b11: when full, the FIFO drops new samples until it is read.
pub const FIFO_STOP_ON_FULL: u8 = 0xc0;
/// FIFO_COUNTH, then FIFO_COUNTL: the bytes queued, high byte first.
pub const REG_FIFO_COUNTH: u8 = 0x2e;
pub const REG_FIFO_DATA: u8 = 0x30;
pub const REG_SIGNAL_PATH_RESET: u8 = 0x4b;
pub const FIFO_FLUSH: u8 = 0x02;
pub const REG_FIFO_CONFIG1: u8 = 0x5f;
/// FIFO_TEMP_EN, FIFO_GYRO_EN and FIFO_ACCEL_EN: 16-byte entries.
pub const FIFO_ACCEL_GYRO_TEMP: u8 = 0x07;
pub const FIFO_ENTRY: usize = 16;
/// An entry's first byte, its two rate-change bits masked off: accel, gyro and
/// an ODR timestamp in it.
pub const FIFO_HEADER: u8 = 0x68;
pub const FIFO_HEADER_MASK: u8 = 0xfc;
/// A count this high means the FIFO filled, and samples after it were dropped.
pub const FIFO_FULL: usize = 2032;
/// Whole entries a transfer reads: io-spi takes 256 bytes, one of them the
/// register.
pub const FIFO_READ: usize = 15 * FIFO_ENTRY;
/// The part's clock counts in steps of 32/30 µs, so one sample period at `hz`
/// is 937 500 / `hz` steps: 468.75 at 2 kHz.
pub const STAMP_STEPS_PER_SECOND: f64 = 937_500.0;
/// The identity register's value on an ICM-42688-P.
pub const ID: u8 = 0x47;

/// Counts per g at the power-on full scale, ±16 g.
pub const ACCEL_LSB_PER_G: f32 = 2048.0;
/// Counts per °/s at the power-on full scale, ±2000 °/s.
pub const GYRO_LSB_PER_DPS: f32 = 16.4;

/// One sample, in physical units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub temp_c: f32,
    pub accel_g: [f32; 3],
    pub gyro_dps: [f32; 3],
}

impl Sample {
    /// The line a read of the served file gives.
    pub fn line(&self) -> String {
        let [ax, ay, az] = self.accel_g;
        let [gx, gy, gz] = self.gyro_dps;
        format!("temp_c {:.2} accel_g {ax:.4} {ay:.4} {az:.4} gyro_dps {gx:.2} {gy:.2} {gz:.2}\n", self.temp_c)
    }
}

pub struct Icm42688<B> {
    bus: B,
    id: u8,
}

impl<B: SpiBus> Icm42688<B> {
    /// Checks the identity register, resets the part to its power-on state
    /// (1 kHz output) and turns the accelerometer and gyroscope on. The first
    /// sample is ready about 50 ms later.
    pub fn open(bus: B) -> io::Result<Self> {
        let mut dev = Icm42688 { bus, id: 0 };
        dev.id = dev.read_reg(REG_WHO_AM_I)?;
        if dev.id != ID {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "identity {:#04x}, expected {ID:#04x} (if this part read {ID:#04x} before, it may be stuck: restart it by rebooting the Pi)",
                    dev.id
                ),
            ));
        }
        // from the power-on state, whatever an earlier user of the part set
        dev.soft_reset()?;
        dev.power_on()?;
        Ok(dev)
    }

    /// Resets the part as a loss of power would: every register to its
    /// power-on value, the sensors off. The part takes no access for 1 ms.
    pub fn soft_reset(&mut self) -> io::Result<()> {
        self.write_reg(REG_DEVICE_CONFIG, SOFT_RESET)?;
        std::thread::sleep(std::time::Duration::from_millis(2));
        Ok(())
    }

    /// Turns the accelerometer and gyroscope on in low-noise mode, then
    /// waits out the 200 µs in which the part takes no register writes.
    pub fn power_on(&mut self) -> io::Result<()> {
        self.write_reg(REG_PWR_MGMT0, PWR_ACCEL_GYRO_LOW_NOISE)?;
        std::thread::sleep(std::time::Duration::from_millis(1));
        Ok(())
    }

    /// What the identity register read.
    pub fn id(&self) -> u8 {
        self.id
    }

    pub fn read_reg(&mut self, reg: u8) -> io::Result<u8> {
        let mut b = [0u8; 1];
        read_registers(&mut self.bus, reg, &mut b)?;
        Ok(b[0])
    }

    pub fn write_reg(&mut self, reg: u8, value: u8) -> io::Result<()> {
        self.bus.transfer(&mut [reg & 0x7f, value])
    }

    /// Sets both sensors' output rate, one of [`RATES`], at the full scales
    /// the counts assume.
    pub fn set_rate(&mut self, hz: u32) -> io::Result<()> {
        let code = rate_code(hz)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{hz} Hz is not an output rate this driver offers")))?;
        self.write_reg(REG_GYRO_CONFIG0, code)?;
        self.write_reg(REG_ACCEL_CONFIG0, code)
    }

    /// Sets the output rate and queues every sample in the part's FIFO, to
    /// be emptied with [`Icm42688::read_fifo`] before it fills: at 2 kHz it
    /// holds 64 ms. The sensors must be on.
    pub fn start_fifo(&mut self, hz: u32) -> io::Result<()> {
        self.set_rate(hz)?;
        self.write_reg(REG_FIFO_CONFIG1, FIFO_ACCEL_GYRO_TEMP)?;
        self.write_reg(REG_FIFO_CONFIG, FIFO_STOP_ON_FULL)?;
        self.flush_fifo()
    }

    pub fn flush_fifo(&mut self) -> io::Result<()> {
        self.write_reg(REG_SIGNAL_PATH_RESET, FIFO_FLUSH)
    }

    /// Every whole entry the FIFO holds, oldest first, and the temperature
    /// register's reading for them all: the FIFO's own temperature byte is
    /// coarse. An entry with the wrong header means the reads lost their
    /// place; the FIFO is flushed so the next read starts on an entry.
    pub fn read_fifo(&mut self) -> io::Result<FifoRead> {
        let mut c = [0u8; 2];
        read_registers(&mut self.bus, REG_FIFO_COUNTH, &mut c)?;
        let count = usize::from(u16::from_be_bytes(c));
        let mut left = count - count % FIFO_ENTRY;
        let mut entries = Vec::with_capacity(left / FIFO_ENTRY);
        let mut buf = [0u8; FIFO_READ];
        while left > 0 {
            let n = left.min(FIFO_READ);
            read_registers(&mut self.bus, REG_FIFO_DATA, &mut buf[..n])?;
            for e in buf[..n].chunks_exact(FIFO_ENTRY) {
                if e[0] & FIFO_HEADER_MASK != FIFO_HEADER {
                    self.flush_fifo()?;
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("a FIFO entry's header read {:#04x}, expected {FIFO_HEADER:#04x}; the FIFO was flushed", e[0]),
                    ));
                }
                entries.push(FifoEntry::parse(e));
            }
            left -= n;
        }
        let temp_c = if entries.is_empty() { None } else { Some(self.temperature()?) };
        Ok(FifoRead { entries, temp_c, full: count >= FIFO_FULL })
    }

    /// The temperature register in °C, read until two reads agree.
    pub fn temperature(&mut self) -> io::Result<f32> {
        let mut read = || -> io::Result<[u8; 2]> {
            let mut b = [0u8; 2];
            read_registers(&mut self.bus, REG_TEMP_DATA1, &mut b)?;
            Ok(b)
        };
        let mut last = read()?;
        for _ in 0..READ_TRIES {
            let t = read()?;
            if t == last {
                return Ok(f32::from(i16::from_be_bytes(t)) / 132.48 + 25.0);
            }
            last = t;
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "the temperature kept changing between reads"))
    }

    /// The data registers, in one burst.
    pub fn read_data(&mut self) -> io::Result<[u8; DATA_LEN]> {
        let mut data = [0u8; DATA_LEN];
        read_registers(&mut self.bus, REG_TEMP_DATA1, &mut data)?;
        Ok(data)
    }

    /// A sample whose burst equals the burst before it: no update landed in
    /// either, so no value is torn between an old and a new reading.
    pub fn sample(&mut self) -> io::Result<Sample> {
        let mut last = self.read_data()?;
        for _ in 0..READ_TRIES {
            let data = self.read_data()?;
            if data == last {
                return Ok(Sample::from_data(&data));
            }
            last = data;
        }
        Err(io::Error::new(io::ErrorKind::TimedOut, "the data registers kept changing between bursts"))
    }
}

/// What one read of the FIFO gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FifoRead {
    pub entries: Vec<FifoEntry>,
    /// The temperature register when there were entries.
    pub temp_c: Option<f32>,
    /// The FIFO had filled: samples after the last entry were dropped.
    pub full: bool,
}

/// One FIFO entry: raw counts and the part's 16-bit timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoEntry {
    pub accel: [i16; 3],
    pub gyro: [i16; 3],
    pub stamp: u16,
}

impl FifoEntry {
    /// An entry's 16 bytes: header, acceleration and rotation x, y, z high
    /// byte first, the temperature byte, the timestamp high byte first.
    pub fn parse(e: &[u8]) -> FifoEntry {
        let v = |i: usize| i16::from_be_bytes([e[i], e[i + 1]]);
        FifoEntry { accel: [v(1), v(3), v(5)], gyro: [v(7), v(9), v(11)], stamp: u16::from_be_bytes([e[14], e[15]]) }
    }

    pub fn sample(&self, temp_c: f32) -> Sample {
        Sample {
            temp_c,
            accel_g: self.accel.map(|v| f32::from(v) / ACCEL_LSB_PER_G),
            gyro_dps: self.gyro.map(|v| f32::from(v) / GYRO_LSB_PER_DPS),
        }
    }
}

/// Numbers the FIFO's samples by their place in the part's schedule. The
/// timestamp steps by one sample period per entry. The FIFO drops samples
/// only once it is full, so a longer step is a gap only after a full read;
/// any other step means the entry was not read whole, and is refused. The
/// 16-bit timestamp wraps every 70 ms or so: a gap longer than that is
/// undercounted.
#[derive(Clone, Debug)]
pub struct Timeline {
    steps_per_sample: f64,
    last: Option<u16>,
    steps: u64,
    sequence: u64,
}

impl Timeline {
    pub fn new(hz: u32) -> Self {
        Timeline { steps_per_sample: STAMP_STEPS_PER_SECOND / f64::from(hz.max(1)), last: None, steps: 0, sequence: 0 }
    }

    /// The next entry's number, from 1, and its time in µs of the part's
    /// clock since the first entry. `gap` says samples may be missing before
    /// it: the FIFO had filled. Without it, a step other than one sample
    /// period is an error, and nothing is counted.
    pub fn add(&mut self, stamp: u16, gap: bool) -> io::Result<(u64, u64)> {
        match self.last {
            None => self.sequence += 1,
            Some(last) => {
                let d = stamp.wrapping_sub(last);
                let periods = (f64::from(d) / self.steps_per_sample).round() as u64;
                if periods == 0 || (periods > 1 && !gap) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("a FIFO entry's timestamp stepped {d}, {periods} sample periods, with the FIFO never full"),
                    ));
                }
                self.steps += u64::from(d);
                self.sequence += periods;
            }
        }
        self.last = Some(stamp);
        Ok((self.sequence, self.steps * 16 / 15))
    }

    /// The part restarted its clock (it was reset and set up again): the next
    /// entry takes the next number and the time goes on from the last.
    pub fn restart(&mut self) {
        self.last = None;
    }
}

impl Sample {
    /// The sample the data registers hold.
    pub fn from_data(data: &[u8; DATA_LEN]) -> Sample {
        let mut raw = [0i16; 7];
        for (v, b) in raw.iter_mut().zip(data.chunks_exact(2)) {
            *v = i16::from_be_bytes([b[0], b[1]]);
        }
        let f = |v: i16| f32::from(v);
        Sample {
            temp_c: f(raw[0]) / 132.48 + 25.0,
            accel_g: [f(raw[1]) / ACCEL_LSB_PER_G, f(raw[2]) / ACCEL_LSB_PER_G, f(raw[3]) / ACCEL_LSB_PER_G],
            gyro_dps: [f(raw[4]) / GYRO_LSB_PER_DPS, f(raw[5]) / GYRO_LSB_PER_DPS, f(raw[6]) / GYRO_LSB_PER_DPS],
        }
    }

    /// The sample with a gyroscope bias taken off.
    pub fn less_bias(mut self, bias: [f32; 3]) -> Sample {
        for (g, b) in self.gyro_dps.iter_mut().zip(bias) {
            *g -= b;
        }
        self
    }
}

/// The gyroscope's bias as the mean of `want` samples: one sample's noise
/// would stay in the bias otherwise.
#[derive(Clone, Copy, Debug)]
pub struct BiasAverage {
    sum: [f32; 3],
    n: u32,
    want: u32,
}

impl BiasAverage {
    pub fn new(want: u32) -> Self {
        BiasAverage { sum: [0.0; 3], n: 0, want: want.max(1) }
    }

    /// Adds one sample's rotation rate; the mean once `want` are in.
    pub fn add(&mut self, gyro_dps: [f32; 3]) -> Option<[f32; 3]> {
        for (s, g) in self.sum.iter_mut().zip(gyro_dps) {
            *s += g;
        }
        self.n += 1;
        (self.n >= self.want).then(|| self.sum.map(|s| s / self.n as f32))
    }
}

/// A command a client writes to the served file.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// `zero_gyro`: the mean rotation rate over the next samples becomes the
    /// gyroscope's bias, taken off every later sample. Write it with the
    /// board still.
    ZeroGyro,
    /// `reset_gyro`: no bias.
    ResetGyro,
}

/// Parses one written command. A trailing newline, as `echo` adds, is
/// allowed; anything else is refused with InvalidInput.
pub fn parse_command(data: &[u8]) -> io::Result<Command> {
    match data.strip_suffix(b"\n").unwrap_or(data) {
        b"zero_gyro" => Ok(Command::ZeroGyro),
        b"reset_gyro" => Ok(Command::ResetGyro),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "expected `zero_gyro` or `reset_gyro`")),
    }
}

/// A simulated ICM-42688 at rest, lying flat: 1 g on z, no rotation, 25 °C.
pub fn simulated(id: u8) -> crate::spi::SimSpiRegisters {
    let mut r = [0u8; 128];
    r[usize::from(REG_WHO_AM_I)] = id;
    r[0x23..0x25].copy_from_slice(&2048i16.to_be_bytes());
    crate::spi::SimSpiRegisters::new(r)
}

/// A simulated ICM-42688 with a FIFO: [`simulated`]'s registers, and FIFO
/// entries made at the configured rate, by [`SimIcm42688::make`] or, with
/// [`SimIcm42688::in_real_time`], as time passes. It lies flat and still.
pub struct SimIcm42688 {
    pub regs: crate::spi::SimSpiRegisters,
    fifo: std::collections::VecDeque<u8>,
    steps: f64,
    clock: Option<(std::time::Instant, u64)>,
    /// Every register write, in order.
    pub writes: Vec<(u8, u8)>,
}

impl SimIcm42688 {
    pub fn new(id: u8) -> Self {
        SimIcm42688 { regs: simulated(id), fifo: Default::default(), steps: 0.0, clock: None, writes: Vec::new() }
    }

    pub fn in_real_time(mut self) -> Self {
        self.clock = Some((std::time::Instant::now(), 0));
        self
    }

    fn reg(&self, r: u8) -> u8 {
        self.regs.regs[usize::from(r)]
    }

    /// The output rate while the sensors are on and the FIFO takes samples.
    fn queuing_at(&self) -> Option<u32> {
        let on = self.reg(REG_PWR_MGMT0) == PWR_ACCEL_GYRO_LOW_NOISE
            && self.reg(REG_FIFO_CONFIG1) == FIFO_ACCEL_GYRO_TEMP
            && self.reg(REG_FIFO_CONFIG) == FIFO_STOP_ON_FULL;
        let code = self.reg(REG_GYRO_CONFIG0) & 0x0f;
        RATES.iter().find(|&&(_, c)| c == code).filter(|_| on).map(|&(hz, _)| hz)
    }

    /// Makes `n` samples at the output rate: queued while the FIFO has room,
    /// dropped after, their time passing all the same.
    pub fn make(&mut self, n: u64) {
        let Some(hz) = self.queuing_at() else { return };
        for _ in 0..n {
            self.steps += STAMP_STEPS_PER_SECOND / f64::from(hz);
            if self.fifo.len() + FIFO_ENTRY > 2048 {
                continue;
            }
            let stamp = (self.steps as u64 % 65_536) as u16;
            self.fifo.push_back(FIFO_HEADER);
            for v in [0i16, 0, 2048, 0, 0, 0] {
                self.fifo.extend(v.to_be_bytes());
            }
            self.fifo.push_back(0);
            self.fifo.extend(stamp.to_be_bytes());
        }
    }

    fn catch_up(&mut self) {
        let Some(hz) = self.queuing_at() else { return };
        if let Some((start, made)) = self.clock {
            let due = (start.elapsed().as_secs_f64() * f64::from(hz)) as u64;
            self.make(due.saturating_sub(made));
            self.clock = Some((start, due.max(made)));
        }
    }

    pub fn queued(&self) -> usize {
        self.fifo.len()
    }
}

impl SpiBus for SimIcm42688 {
    fn transfer(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let Some(&cmd) = buf.first() else { return Ok(()) };
        let reg = cmd & 0x7f;
        if cmd & 0x80 != 0 {
            match reg {
                REG_FIFO_COUNTH => {
                    self.catch_up();
                    let c = (self.fifo.len() as u16).to_be_bytes();
                    buf[0] = 0;
                    for (i, b) in buf[1..].iter_mut().enumerate() {
                        *b = c.get(i).copied().unwrap_or(0);
                    }
                    return Ok(());
                }
                REG_FIFO_DATA => {
                    buf[0] = 0;
                    for b in &mut buf[1..] {
                        *b = self.fifo.pop_front().unwrap_or(0xff);
                    }
                    return Ok(());
                }
                _ => return self.regs.transfer(buf),
            }
        }
        for (i, &v) in buf[1..].iter().enumerate() {
            self.writes.push((reg + i as u8, v));
        }
        if reg == REG_DEVICE_CONFIG && buf.get(1) == Some(&SOFT_RESET) {
            // every register to its power-on value: sensors off, FIFO off
            for (r, v) in [(REG_PWR_MGMT0, 0), (REG_GYRO_CONFIG0, 0x06), (REG_ACCEL_CONFIG0, 0x06), (REG_FIFO_CONFIG1, 0), (REG_FIFO_CONFIG, 0)] {
                self.regs.regs[usize::from(r)] = v;
            }
            self.fifo.clear();
            return Ok(());
        }
        if reg == REG_SIGNAL_PATH_RESET && buf.get(1).is_some_and(|v| v & FIFO_FLUSH != 0) {
            self.fifo.clear();
            return Ok(());
        }
        self.catch_up();
        self.regs.transfer(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spi::SimSpiRegisters;

    #[test]
    fn open_checks_the_identity_and_powers_on() {
        let mut sim = simulated(0x47);
        let dev = Icm42688::open(&mut sim).unwrap();
        assert_eq!(dev.id(), 0x47);
        assert_eq!(sim.regs[usize::from(REG_PWR_MGMT0)], PWR_ACCEL_GYRO_LOW_NOISE);
        // 0x4c is what the bring-up board read while it was stuck
        for id in [0x4c, 0x12] {
            let e = Icm42688::open(simulated(id)).err().unwrap();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn a_sample_is_in_physical_units() {
        let mut r = [0u8; 128];
        r[usize::from(REG_WHO_AM_I)] = 0x47;
        r[0x1d..0x1f].copy_from_slice(&(-331i16).to_be_bytes()); // 22.5 °C
        r[0x1f..0x21].copy_from_slice(&(-1024i16).to_be_bytes()); // -0.5 g
        r[0x23..0x25].copy_from_slice(&2048i16.to_be_bytes()); // 1 g
        r[0x25..0x27].copy_from_slice(&164i16.to_be_bytes()); // 10 °/s
        let mut dev = Icm42688::open(SimSpiRegisters::new(r)).unwrap();
        let s = dev.sample().unwrap();
        assert!((s.temp_c - 22.5).abs() < 0.01);
        assert_eq!(s.accel_g, [-0.5, 0.0, 1.0]);
        assert!((s.gyro_dps[0] - 10.0).abs() < 1e-4);
        assert_eq!(s.line(), "temp_c 22.50 accel_g -0.5000 0.0000 1.0000 gyro_dps 10.00 0.00 0.00\n");
    }

    #[test]
    fn commands_parse_and_the_bias_comes_off() {
        assert_eq!(parse_command(b"zero_gyro\n").unwrap(), Command::ZeroGyro);
        assert_eq!(parse_command(b"reset_gyro").unwrap(), Command::ResetGyro);
        assert_eq!(parse_command(b"zero").unwrap_err().kind(), io::ErrorKind::InvalidInput);
        let s = Sample { temp_c: 22.0, accel_g: [0.0, 0.0, 1.0], gyro_dps: [-1.0, 0.5, 2.0] };
        assert_eq!(s.less_bias([-1.0, 0.5, 2.0]).gyro_dps, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn the_bias_is_the_mean_once_all_samples_are_in() {
        let mut avg = BiasAverage::new(4);
        assert_eq!(avg.add([-1.0, 0.0, 2.0]), None);
        assert_eq!(avg.add([-0.5, 0.25, 2.0]), None);
        assert_eq!(avg.add([-1.5, -0.25, 2.0]), None);
        assert_eq!(avg.add([-1.0, 0.0, 2.0]), Some([-1.0, 0.0, 2.0]));
        assert_eq!(BiasAverage::new(0).add([3.0, 3.0, 3.0]), Some([3.0, 3.0, 3.0]));
    }

    #[test]
    fn only_the_offered_rates_are_set() {
        assert_eq!(rate_code(100), Some(0x08));
        assert_eq!(rate_code(2000), Some(0x05));
        assert_eq!(rate_code(300), None);
        let mut sim = simulated(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.set_rate(200).unwrap();
        assert_eq!(sim.regs[usize::from(REG_GYRO_CONFIG0)], 0x07);
        assert_eq!(sim.regs[usize::from(REG_ACCEL_CONFIG0)], 0x07);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        assert_eq!(dev.set_rate(300).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn the_fifo_gives_every_sample_in_order() {
        let mut sim = SimIcm42688::new(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.start_fifo(2000).unwrap();
        sim.make(40);
        let mut dev = Icm42688 { bus: &mut sim, id: ID };
        let got = dev.read_fifo().unwrap();
        assert_eq!(got.entries.len(), 40);
        assert!(!got.full);
        let s = got.entries[0].sample(got.temp_c.unwrap());
        assert_eq!(s.accel_g, [0.0, 0.0, 1.0]);
        assert_eq!(s.temp_c, 25.0);
        let mut line = Timeline::new(2000);
        let numbers: Vec<u64> = got.entries.iter().map(|e| line.add(e.stamp, false).unwrap().0).collect();
        assert_eq!(numbers, (1..=40).collect::<Vec<_>>());
        assert!(dev.read_fifo().unwrap().entries.is_empty());
    }

    #[test]
    fn a_full_fifo_says_so_and_the_numbers_skip_what_it_dropped() {
        let mut sim = SimIcm42688::new(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.start_fifo(2000).unwrap();
        sim.make(200); // room for 128
        let mut dev = Icm42688 { bus: &mut sim, id: ID };
        let first = dev.read_fifo().unwrap();
        assert_eq!((first.entries.len(), first.full), (128, true));
        sim.make(5);
        let mut dev = Icm42688 { bus: &mut sim, id: ID };
        let next = dev.read_fifo().unwrap();
        let mut line = Timeline::new(2000);
        let last = first.entries.iter().map(|e| line.add(e.stamp, false).unwrap().0).last().unwrap();
        // the first entry after a full read may follow a gap
        let after: Vec<u64> = next.entries.iter().enumerate().map(|(i, e)| line.add(e.stamp, i == 0 && first.full).unwrap().0).collect();
        assert_eq!(last, 128);
        // 72 made while it was full were dropped: the next is the 201st
        assert_eq!(after, vec![201, 202, 203, 204, 205]);
    }

    #[test]
    fn a_misaligned_fifo_is_flushed() {
        let mut sim = SimIcm42688::new(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.start_fifo(1000).unwrap();
        sim.make(3);
        let mut b = [0x80 | REG_FIFO_DATA, 0];
        sim.transfer(&mut b).unwrap(); // one byte read out of place
        sim.make(1);
        let mut dev = Icm42688 { bus: &mut sim, id: ID };
        assert_eq!(dev.read_fifo().unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(sim.queued(), 0);
    }

    #[test]
    fn the_time_counts_the_parts_clock() {
        let mut line = Timeline::new(2000);
        assert_eq!(line.add(65_000, false).unwrap(), (1, 0));
        // 469 steps of 32/30 µs: 500 µs, across the wrap
        assert_eq!(line.add(65_000u16.wrapping_add(469), false).unwrap(), (2, 500));
        line.restart();
        assert_eq!(line.add(7, false).unwrap(), (3, 500));
    }

    #[test]
    fn a_step_that_is_not_one_period_is_refused_unless_the_fifo_filled() {
        let mut line = Timeline::new(2000);
        line.add(1000, false).unwrap();
        // three periods on, with the FIFO never full: the entry was misread
        assert_eq!(line.add(1000 + 3 * 469, false).unwrap_err().kind(), io::ErrorKind::InvalidData);
        // half a period on: never right
        assert!(line.add(1000 + 230, true).is_err());
        // nothing was counted by the refusals; after a full read, a gap is fine
        assert_eq!(line.add(1000 + 3 * 469, true).unwrap().0, 4);
    }

    #[test]
    fn the_driver_writes_only_these_registers() {
        // INTF_CONFIG0 (0x4c) is not among them: one value of it turns off SPI
        let mut sim = SimIcm42688::new(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.start_fifo(2000).unwrap();
        sim.make(3);
        let mut dev = Icm42688 { bus: &mut sim, id: ID };
        dev.read_fifo().unwrap();
        dev.sample().unwrap();
        dev.soft_reset().unwrap();
        dev.power_on().unwrap();
        let allowed = [REG_DEVICE_CONFIG, REG_PWR_MGMT0, REG_GYRO_CONFIG0, REG_ACCEL_CONFIG0, REG_FIFO_CONFIG, REG_FIFO_CONFIG1, REG_SIGNAL_PATH_RESET];
        assert!(sim.writes.iter().all(|(r, _)| allowed.contains(r)), "{:x?}", sim.writes);
        assert!(sim.writes.contains(&(REG_FIFO_CONFIG, FIFO_STOP_ON_FULL)));
    }

    #[test]
    fn a_soft_reset_and_power_on_write_their_registers() {
        let mut sim = simulated(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.soft_reset().unwrap();
        dev.power_on().unwrap();
        assert_eq!(sim.regs[usize::from(REG_DEVICE_CONFIG)], SOFT_RESET);
        assert_eq!(sim.regs[usize::from(REG_PWR_MGMT0)], PWR_ACCEL_GYRO_LOW_NOISE);
    }

    #[test]
    fn a_still_sample_is_two_bursts() {
        let mut sim = simulated(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        dev.sample().unwrap();
        // identity, reset, power, then two equal bursts
        assert_eq!(sim.transfers(), 3 + 2);
    }

    #[test]
    fn a_sample_that_changes_between_bursts_is_read_again() {
        // The high byte of the temperature moves once, before the second
        // burst (the third read, after the identity and the first burst).
        let mut n = 0;
        let mut sim = simulated(0x47).before_read(move |r| {
            n += 1;
            if n == 3 {
                r[0x1d] = 0x01;
            }
        });
        let mut dev = Icm42688::open(&mut sim).unwrap();
        let s = dev.sample().unwrap();
        assert!((s.temp_c - (256.0 / 132.48 + 25.0)).abs() < 0.01);
        assert_eq!(sim.transfers(), 3 + 3);
    }

    #[test]
    fn a_value_that_never_settles_is_an_error() {
        // The high byte of the temperature moves before every burst.
        let sim = simulated(0x47).before_read(|r| r[0x1d] = r[0x1d].wrapping_add(1));
        let mut dev = Icm42688::open(sim).unwrap();
        assert_eq!(dev.sample().unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
