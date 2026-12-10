//! The demonstration sensor: a small temperature sensor's register map on
//! SPI, and a simulated device that answers to it. It stands in for a real
//! sensor; a real driver is another type over the same [`SpiBus`]. A
//! transfer's first byte is the register, bit 7 set for a read, as on the
//! ICM-42688.
//!
//! | Register | Bytes | Meaning |
//! |---|---|---|
//! | 0x00 | 1 | identity, reads 0x5a |
//! | 0x01 | 2 | temperature, signed, high byte first, in 1/256 °C |
//! | 0x10 | 1 | control: bit 0 starts measuring |

use crate::spi::{SimSpiRegisters, SpiBus};
use std::io;

pub const REG_ID: u8 = 0x00;
pub const ID: u8 = 0x5a;
pub const REG_TEMP: u8 = 0x01;
pub const REG_CTRL: u8 = 0x10;
pub const CTRL_ENABLE: u8 = 0x01;

pub struct DemoSensor<B> {
    bus: B,
}

impl<B: SpiBus> DemoSensor<B> {
    /// Checks the identity register and starts measuring. Nothing is written
    /// to a device whose identity is wrong.
    pub fn open(bus: B) -> io::Result<Self> {
        let mut s = DemoSensor { bus };
        let mut id = [0u8; 1];
        s.read(REG_ID, &mut id)?;
        if id[0] != ID {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("identity {:#04x}, expected {ID:#04x}", id[0])));
        }
        s.bus.transfer(&mut [REG_CTRL, CTRL_ENABLE])?;
        Ok(s)
    }

    /// The temperature, both bytes in one transfer.
    pub fn millicelsius(&mut self) -> io::Result<i32> {
        let mut b = [0u8; 2];
        self.read(REG_TEMP, &mut b)?;
        Ok(i32::from(i16::from_be_bytes(b)) * 1000 / 256)
    }

    /// The registers from `reg` on, in one transfer.
    fn read(&mut self, reg: u8, out: &mut [u8]) -> io::Result<()> {
        let mut buf = vec![0u8; 1 + out.len()];
        buf[0] = 0x80 | reg;
        self.bus.transfer(&mut buf)?;
        out.copy_from_slice(&buf[1..]);
        Ok(())
    }
}

/// One reading as the served file shows it.
pub fn reading_line(millicelsius: i32) -> String {
    format!("temperature_mC {millicelsius}\n")
}

/// A command a client writes to the served file.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// `offset_mC <n>`: a calibration offset added to every later reading.
    Offset(i32),
}

/// Parses one written command. A trailing newline, as `echo` adds, is allowed;
/// anything else that is not a command is refused with InvalidInput.
pub fn parse_command(data: &[u8]) -> io::Result<Command> {
    let bad = || io::Error::new(io::ErrorKind::InvalidInput, "expected `offset_mC <integer>`");
    let text = std::str::from_utf8(data).map_err(|_| bad())?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let value = text.strip_prefix("offset_mC ").ok_or_else(bad)?;
    value.parse().map(Command::Offset).map_err(|_| bad())
}

/// A simulated device with this register map. It reads 0 until started; then
/// each read steps the temperature by 0.25 °C from 20.00 °C up to 25.00 °C and
/// back down, over and over.
pub fn simulated() -> SimSpiRegisters {
    let mut regs = [0u8; 128];
    regs[usize::from(REG_ID)] = ID;
    let mut step = 0;
    SimSpiRegisters::new(regs).before_read(move |r| {
        if r[usize::from(REG_CTRL)] & CTRL_ENABLE == 0 {
            return;
        }
        let t = step % 40;
        step += 1;
        let quarters = if t <= 20 { t } else { 40 - t };
        let raw = i16::try_from(20 * 256 + quarters * 64).expect("20 to 25 °C fits in 16 bits");
        let at = usize::from(REG_TEMP);
        r[at..at + 2].copy_from_slice(&raw.to_be_bytes());
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_simulated_device_steps_up_and_back() {
        let mut s = DemoSensor::open(simulated()).unwrap();
        let got: Vec<i32> = (0..42).map(|_| s.millicelsius().unwrap()).collect();
        assert_eq!(got[0], 20000);
        assert_eq!(got[1], 20250);
        assert_eq!(got[20], 25000);
        assert_eq!(got[21], 24750);
        assert_eq!(got[40], 20000);
        assert_eq!(got[41], 20250);
    }

    #[test]
    fn a_wrong_identity_is_refused() {
        let mut regs = [0u8; 128];
        regs[usize::from(REG_ID)] = 0x11;
        let mut sim = SimSpiRegisters::new(regs);
        let err = DemoSensor::open(&mut sim).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(err.to_string(), "identity 0x11, expected 0x5a");
        // nothing was written: the control register is untouched
        assert_eq!(sim.regs[usize::from(REG_CTRL)], 0);
    }

    #[test]
    fn no_device_is_an_error_not_a_reading() {
        // a bus with nothing on it reads 0, which is no identity
        assert!(DemoSensor::open(SimSpiRegisters::new([0; 128])).is_err());
    }

    #[test]
    fn open_starts_measuring() {
        let mut sim = simulated();
        // before open the device reads 0
        let mut buf = [0x80 | REG_TEMP, 0xff, 0xff];
        sim.transfer(&mut buf).unwrap();
        assert_eq!(buf[1..], [0, 0]);
        let mut s = DemoSensor::open(&mut sim).unwrap();
        assert_eq!(s.millicelsius().unwrap(), 20000);
    }

    #[test]
    fn an_offset_command_parses_with_or_without_a_newline() {
        assert_eq!(parse_command(b"offset_mC -500\n").unwrap(), Command::Offset(-500));
        assert_eq!(parse_command(b"offset_mC 1250").unwrap(), Command::Offset(1250));
    }

    #[test]
    fn anything_else_is_refused_as_invalid_input() {
        for bad in [&b"offset_mC"[..], b"offset_mC x", b"offset_mC 1 2", b"gain 2", b"", b"\xff", b"offset_mC 99999999999"] {
            assert_eq!(parse_command(bad).unwrap_err().kind(), io::ErrorKind::InvalidInput, "{bad:?}");
        }
    }

    #[test]
    fn the_line_names_its_unit() {
        assert_eq!(reading_line(-1250), "temperature_mC -1250\n");
    }
}
