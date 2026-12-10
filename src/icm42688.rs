//! The TDK ICM-42688 6-axis IMU over SPI (mode 0 or 3, up to 24 MHz):
//! temperature, acceleration and rotation rate.
//!
//! A sample is one burst: a single transfer reads all 14 data registers. The
//! sensor could update them during the burst, so a sample is read until two
//! bursts in a row agree. When they do, no update landed in either burst. A
//! sampler sets the output rate no faster than it needs
//! ([`Icm42688::set_rate_for`]), so fewer updates land between two bursts.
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

use crate::spi::SpiBus;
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
/// The output rate codes of GYRO_CONFIG0 and ACCEL_CONFIG0 (full-scale bits
/// 0) with their rates in Hz, slowest first; the power-on code is 0x06.
pub const ODR_CODES: [(u8, f32); 7] =
    [(0x0a, 25.0), (0x09, 50.0), (0x08, 100.0), (0x07, 200.0), (0x0f, 500.0), (0x06, 1000.0), (0x05, 2000.0)];

/// The code and rate of the lowest output rate at least twice `sample_hz`,
/// the highest for a faster sampling.
pub fn odr_for(sample_hz: u32) -> (u8, f32) {
    let want = 2.0 * sample_hz as f32;
    ODR_CODES.into_iter().find(|&(_, hz)| hz >= want).unwrap_or(ODR_CODES[ODR_CODES.len() - 1])
}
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
        let mut buf = [0x80 | reg, 0];
        self.bus.transfer(&mut buf)?;
        Ok(buf[1])
    }

    pub fn write_reg(&mut self, reg: u8, value: u8) -> io::Result<()> {
        self.bus.transfer(&mut [reg & 0x7f, value])
    }

    /// Sets both sensors' output rate to the lowest one at least twice
    /// `sample_hz`, at the full scales the counts assume: every sample taken
    /// that often is a new one, and fewer updates land between two bursts.
    /// Returns the output rate in Hz.
    pub fn set_rate_for(&mut self, sample_hz: u32) -> io::Result<f32> {
        let (code, odr) = odr_for(sample_hz);
        self.write_reg(REG_GYRO_CONFIG0, code)?;
        self.write_reg(REG_ACCEL_CONFIG0, code)?;
        Ok(odr)
    }

    /// The data registers, in one burst.
    pub fn read_data(&mut self) -> io::Result<[u8; DATA_LEN]> {
        let mut buf = [0u8; DATA_LEN + 1];
        buf[0] = 0x80 | REG_TEMP_DATA1;
        self.bus.transfer(&mut buf)?;
        let mut data = [0u8; DATA_LEN];
        data.copy_from_slice(&buf[1..]);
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
    fn the_output_rate_is_the_lowest_at_least_twice_the_sampling() {
        assert_eq!(odr_for(1), (0x0a, 25.0));
        assert_eq!(odr_for(20), (0x09, 50.0));
        assert_eq!(odr_for(25), (0x09, 50.0));
        assert_eq!(odr_for(26), (0x08, 100.0));
        assert_eq!(odr_for(100), (0x07, 200.0));
        assert_eq!(odr_for(250), (0x0f, 500.0));
        assert_eq!(odr_for(1000), (0x05, 2000.0));
        assert_eq!(odr_for(5000), (0x05, 2000.0));
        let mut sim = simulated(0x47);
        let mut dev = Icm42688::open(&mut sim).unwrap();
        assert_eq!(dev.set_rate_for(100).unwrap(), 200.0);
        assert_eq!(sim.regs[usize::from(REG_GYRO_CONFIG0)], 0x07);
        assert_eq!(sim.regs[usize::from(REG_ACCEL_CONFIG0)], 0x07);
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
