//! SPI: a bus trait, a simulated register device for testing without
//! hardware, and (on QNX) the bus behind an io-spi device such as
//! `/dev/io-spi/spi0/dev0`.

use std::io;

/// A full-duplex SPI device: one transfer selects the device, clocks `buf`
/// out and replaces it with the bytes clocked in, then deselects it.
pub trait SpiBus {
    fn transfer(&mut self, buf: &mut [u8]) -> io::Result<()>;
}

impl<B: SpiBus + ?Sized> SpiBus for Box<B> {
    fn transfer(&mut self, buf: &mut [u8]) -> io::Result<()> {
        (**self).transfer(buf)
    }
}

impl<B: SpiBus + ?Sized> SpiBus for &mut B {
    fn transfer(&mut self, buf: &mut [u8]) -> io::Result<()> {
        (**self).transfer(buf)
    }
}

/// A simulated device with the register protocol most SPI sensors use: the
/// first byte is the register, bit 7 set for a read; a read answers each
/// following byte with the next register, a write stores the following bytes
/// from that register on. `before_read` runs before each read transfer, so a
/// test can move the data the way a running sensor does.
type BeforeRead = Box<dyn FnMut(&mut [u8; 128])>;

pub struct SimSpiRegisters {
    pub regs: [u8; 128],
    before_read: Option<BeforeRead>,
    transfers: usize,
}

impl SimSpiRegisters {
    pub fn new(regs: [u8; 128]) -> Self {
        SimSpiRegisters { regs, before_read: None, transfers: 0 }
    }

    pub fn before_read(mut self, f: impl FnMut(&mut [u8; 128]) + 'static) -> Self {
        self.before_read = Some(Box::new(f));
        self
    }

    pub fn transfers(&self) -> usize {
        self.transfers
    }
}

impl SpiBus for SimSpiRegisters {
    fn transfer(&mut self, buf: &mut [u8]) -> io::Result<()> {
        self.transfers += 1;
        let Some((first, rest)) = buf.split_first_mut() else { return Ok(()) };
        let cmd = std::mem::take(first);
        let reg = usize::from(cmd & 0x7f);
        if cmd & 0x80 != 0 {
            if let Some(f) = self.before_read.as_mut() {
                f(&mut self.regs);
            }
            for (i, b) in rest.iter_mut().enumerate() {
                *b = self.regs[(reg + i) % 128];
            }
        } else {
            for (i, b) in rest.iter().enumerate() {
                self.regs[(reg + i) % 128] = *b;
            }
        }
        Ok(())
    }
}

/// The SPI mode: clock polarity and phase, as modes 0 to 3 number them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Mode0,
    Mode1,
    Mode2,
    Mode3,
}

#[cfg(target_os = "qnx")]
pub use qnx::QnxSpi;

#[cfg(target_os = "qnx")]
mod qnx {
    use super::{Mode, SpiBus};
    use crate::sys;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::ptr::null_mut;

    /// The longest transfer one exchange carries.
    const MAX_TRANSFER: usize = 256;

    /// An io-spi device (`/dev/io-spi/spi0/dev0` and the like), driven
    /// through its devctl commands with 8-bit words, MSB first.
    pub struct QnxSpi {
        file: File,
    }

    impl QnxSpi {
        pub fn open(path: &str, mode: Mode, clock_hz: u32) -> io::Result<Self> {
            let file = OpenOptions::new().read(true).write(true).open(path)?;
            let bits = match mode {
                Mode::Mode0 => 0,
                Mode::Mode1 => sys::SPI_MODE_CPHA_1,
                Mode::Mode2 => sys::SPI_MODE_CPOL_1,
                Mode::Mode3 => sys::SPI_MODE_CPOL_1 | sys::SPI_MODE_CPHA_1,
            };
            let mut cfg = sys::SpiCfg { mode: sys::SPI_MODE_WORD_WIDTH_8 | sys::SPI_MODE_BODER_MSB | bits, clock_rate: clock_hz };
            let rc = unsafe {
                sys::devctl(file.as_raw_fd(), sys::DCMD_SPI_SET_CONFIG, (&raw mut cfg).cast(), size_of::<sys::SpiCfg>(), null_mut())
            };
            if rc != sys::EOK {
                return Err(io::Error::from_raw_os_error(rc));
            }
            Ok(QnxSpi { file })
        }
    }

    impl SpiBus for QnxSpi {
        fn transfer(&mut self, buf: &mut [u8]) -> io::Result<()> {
            if buf.len() > MAX_TRANSFER {
                return Err(io::Error::from(io::ErrorKind::InvalidInput));
            }
            let head = size_of::<sys::SpiXchng>();
            let mut msg = vec![0u8; head + buf.len()];
            let header = sys::SpiXchng { nbytes: buf.len() as u32 };
            unsafe { msg.as_mut_ptr().cast::<sys::SpiXchng>().write_unaligned(header) };
            msg[head..].copy_from_slice(buf);
            let rc = unsafe { sys::devctl(self.file.as_raw_fd(), sys::DCMD_SPI_DATA_XCHNG, msg.as_mut_ptr().cast(), msg.len(), null_mut()) };
            if rc != sys::EOK {
                return Err(io::Error::from_raw_os_error(rc));
            }
            buf.copy_from_slice(&msg[head..]);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_answers_from_the_register_on() {
        let mut r = [0u8; 128];
        for (i, b) in r.iter_mut().enumerate() {
            *b = i as u8;
        }
        let mut dev = SimSpiRegisters::new(r);
        let mut buf = [0x80 | 0x10, 0, 0, 0];
        dev.transfer(&mut buf).unwrap();
        assert_eq!(buf, [0, 0x10, 0x11, 0x12]);
    }

    #[test]
    fn a_write_stores_from_the_register_on() {
        let mut dev = SimSpiRegisters::new([0u8; 128]);
        dev.transfer(&mut [0x20, 7, 8]).unwrap();
        assert_eq!(&dev.regs[0x20..0x23], &[7, 8, 0]);
        assert_eq!(dev.transfers(), 1);
    }
}
