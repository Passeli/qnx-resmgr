//! I2C: a bus trait, the register access most sensors use over it, a
//! simulated bus for testing without hardware, and (on QNX) the bus behind
//! an I2C master driver such as `/dev/i2c1`.

use std::collections::BTreeMap;
use std::io;

/// An I2C bus master. Addresses are 7-bit.
pub trait I2cBus {
    /// Writes `write` to the device at `addr`, then reads `read.len()` bytes
    /// from it in the same transaction (a repeated start, no stop between).
    fn write_read(&mut self, addr: u8, write: &[u8], read: &mut [u8]) -> io::Result<()>;

    /// Writes `data` to the device at `addr`, ending with a stop.
    fn write(&mut self, addr: u8, data: &[u8]) -> io::Result<()>;
}

impl<B: I2cBus + ?Sized> I2cBus for Box<B> {
    fn write_read(&mut self, addr: u8, write: &[u8], read: &mut [u8]) -> io::Result<()> {
        (**self).write_read(addr, write, read)
    }
    fn write(&mut self, addr: u8, data: &[u8]) -> io::Result<()> {
        (**self).write(addr, data)
    }
}

impl<B: I2cBus + ?Sized> I2cBus for &mut B {
    fn write_read(&mut self, addr: u8, write: &[u8], read: &mut [u8]) -> io::Result<()> {
        (**self).write_read(addr, write, read)
    }
    fn write(&mut self, addr: u8, data: &[u8]) -> io::Result<()> {
        (**self).write(addr, data)
    }
}

/// A device whose registers are read by writing the register number and then
/// reading, and written by sending the register number followed by the data.
pub struct RegisterDevice<B> {
    bus: B,
    addr: u8,
}

impl<B: I2cBus> RegisterDevice<B> {
    pub fn new(bus: B, addr: u8) -> io::Result<Self> {
        if addr > 0x7f {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{addr:#04x} is not a 7-bit address")));
        }
        Ok(RegisterDevice { bus, addr })
    }

    pub fn read(&mut self, reg: u8, buf: &mut [u8]) -> io::Result<()> {
        self.bus.write_read(self.addr, &[reg], buf)
    }

    pub fn write(&mut self, reg: u8, data: &[u8]) -> io::Result<()> {
        let mut msg = Vec::with_capacity(1 + data.len());
        msg.push(reg);
        msg.extend_from_slice(data);
        self.bus.write(self.addr, &msg)
    }

    pub fn read_u8(&mut self, reg: u8) -> io::Result<u8> {
        let mut b = [0u8; 1];
        self.read(reg, &mut b)?;
        Ok(b[0])
    }

    /// Two registers from `reg`, high byte first, as a signed value.
    pub fn read_be_i16(&mut self, reg: u8) -> io::Result<i16> {
        let mut b = [0u8; 2];
        self.read(reg, &mut b)?;
        Ok(i16::from_be_bytes(b))
    }

    pub fn bus_mut(&mut self) -> &mut B {
        &mut self.bus
    }
}

/// A device on a [`SimBus`].
pub trait SimDevice {
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    fn read(&mut self, buf: &mut [u8]) -> io::Result<()>;
}

/// A bus of simulated devices. An address with no device fails as a real
/// bus does when nothing acknowledges it.
#[derive(Default)]
pub struct SimBus {
    devices: BTreeMap<u8, Box<dyn SimDevice>>,
    transfers: usize,
}

impl SimBus {
    pub fn with(mut self, addr: u8, device: impl SimDevice + 'static) -> Self {
        self.devices.insert(addr, Box::new(device));
        self
    }

    /// How many transactions the bus has carried.
    pub fn transfers(&self) -> usize {
        self.transfers
    }

    fn device(&mut self, addr: u8) -> io::Result<&mut Box<dyn SimDevice>> {
        self.transfers += 1;
        self.devices.get_mut(&addr).ok_or_else(|| io::Error::other(format!("no device acknowledged address {addr:#04x}")))
    }
}

impl I2cBus for SimBus {
    fn write_read(&mut self, addr: u8, write: &[u8], read: &mut [u8]) -> io::Result<()> {
        let dev = self.device(addr)?;
        if !write.is_empty() {
            dev.write(write)?;
        }
        dev.read(read)
    }

    fn write(&mut self, addr: u8, data: &[u8]) -> io::Result<()> {
        self.device(addr)?.write(data)
    }
}

type BeforeRead = Box<dyn FnMut(&mut [u8; 256])>;

/// A simulated register file of 256 bytes with an auto-incrementing register
/// pointer: a write sets the pointer from its first byte and stores the rest
/// from there; a read returns bytes from the pointer on. `before_read` runs
/// ahead of every read, so a model can update its registers as a real
/// device's measurement would.
pub struct SimRegisters {
    pub regs: [u8; 256],
    pointer: u8,
    before_read: Option<BeforeRead>,
}

impl SimRegisters {
    pub fn new(regs: [u8; 256]) -> Self {
        SimRegisters { regs, pointer: 0, before_read: None }
    }

    pub fn before_read(mut self, f: impl FnMut(&mut [u8; 256]) + 'static) -> Self {
        self.before_read = Some(Box::new(f));
        self
    }
}

impl SimDevice for SimRegisters {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let Some((&reg, rest)) = data.split_first() else {
            return Ok(());
        };
        self.pointer = reg;
        for &b in rest {
            self.regs[usize::from(self.pointer)] = b;
            self.pointer = self.pointer.wrapping_add(1);
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<()> {
        if let Some(f) = &mut self.before_read {
            f(&mut self.regs);
        }
        for b in buf {
            *b = self.regs[usize::from(self.pointer)];
            self.pointer = self.pointer.wrapping_add(1);
        }
        Ok(())
    }
}

#[cfg(target_os = "qnx")]
pub use qnx::QnxI2c;

#[cfg(target_os = "qnx")]
mod qnx {
    use super::I2cBus;
    use crate::sys;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::ptr::null_mut;

    /// The bus behind a QNX I2C master driver (`/dev/i2c1` and the like),
    /// driven through its devctl commands.
    pub struct QnxI2c {
        file: File,
    }

    impl QnxI2c {
        pub fn open(path: &str) -> io::Result<Self> {
            Ok(QnxI2c { file: OpenOptions::new().read(true).write(true).open(path)? })
        }

        /// Sends `header` followed by `payload` with `dcmd`, in one buffer of
        /// the header plus `room` bytes, and returns the bytes after the header.
        fn devctl<H: Copy>(&mut self, dcmd: i32, header: H, payload: &[u8], room: usize) -> io::Result<Vec<u8>> {
            let head = size_of::<H>();
            let mut buf = vec![0u8; head + room.max(payload.len())];
            unsafe { buf.as_mut_ptr().cast::<H>().write_unaligned(header) };
            buf[head..head + payload.len()].copy_from_slice(payload);
            let rc = unsafe { sys::devctl(self.file.as_raw_fd(), dcmd, buf.as_mut_ptr().cast(), buf.len(), null_mut()) };
            if rc != sys::EOK {
                return Err(io::Error::from_raw_os_error(rc));
            }
            Ok(buf.split_off(head))
        }
    }

    fn slave(addr: u8) -> sys::I2cAddr {
        sys::I2cAddr { addr: u32::from(addr), fmt: sys::I2C_ADDRFMT_7BIT }
    }

    fn len(n: usize) -> io::Result<u32> {
        u32::try_from(n).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    impl I2cBus for QnxI2c {
        fn write_read(&mut self, addr: u8, write: &[u8], read: &mut [u8]) -> io::Result<()> {
            let header = sys::I2cSendRecv { slave: slave(addr), send_len: len(write.len())?, recv_len: len(read.len())?, stop: 1 };
            let got = self.devctl(sys::DCMD_I2C_SENDRECV, header, write, read.len())?;
            read.copy_from_slice(&got[..read.len()]);
            Ok(())
        }

        fn write(&mut self, addr: u8, data: &[u8]) -> io::Result<()> {
            let header = sys::I2cSend { slave: slave(addr), len: len(data.len())?, stop: 1 };
            self.devctl(sys::DCMD_I2C_SEND, header, data, 0).map(drop)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regs() -> SimRegisters {
        let mut r = [0u8; 256];
        for (i, b) in r.iter_mut().enumerate() {
            *b = i as u8;
        }
        SimRegisters::new(r)
    }

    #[test]
    fn register_reads_start_at_the_register_and_run_on() {
        let mut dev = RegisterDevice::new(SimBus::default().with(0x48, regs()), 0x48).unwrap();
        let mut b = [0u8; 3];
        dev.read(0x10, &mut b).unwrap();
        assert_eq!(b, [0x10, 0x11, 0x12]);
        assert_eq!(dev.read_u8(0xff).unwrap(), 0xff);
        assert_eq!(dev.read_be_i16(0x80).unwrap(), i16::from_be_bytes([0x80, 0x81]));
    }

    #[test]
    fn the_pointer_wraps_past_the_last_register() {
        let mut dev = RegisterDevice::new(SimBus::default().with(0x48, regs()), 0x48).unwrap();
        let mut b = [0u8; 2];
        dev.read(0xff, &mut b).unwrap();
        assert_eq!(b, [0xff, 0x00]);
    }

    #[test]
    fn register_writes_land_from_the_register_on() {
        let mut dev = RegisterDevice::new(SimBus::default().with(0x48, regs()), 0x48).unwrap();
        dev.write(0x20, &[0xaa, 0xbb]).unwrap();
        let mut b = [0u8; 3];
        dev.read(0x1f, &mut b).unwrap();
        assert_eq!(b, [0x1f, 0xaa, 0xbb]);
    }

    #[test]
    fn an_empty_address_fails_like_a_nack() {
        let mut dev = RegisterDevice::new(SimBus::default().with(0x48, regs()), 0x49).unwrap();
        let err = dev.read_u8(0).unwrap_err();
        assert_eq!(err.to_string(), "no device acknowledged address 0x49");
    }

    #[test]
    fn eight_bit_addresses_are_refused() {
        assert_eq!(RegisterDevice::new(SimBus::default(), 0x80).err().unwrap().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_register_read_is_one_transaction() {
        let mut dev = RegisterDevice::new(SimBus::default().with(0x48, regs()), 0x48).unwrap();
        dev.read_be_i16(0).unwrap();
        dev.write(0, &[1]).unwrap();
        assert_eq!(dev.bus_mut().transfers(), 2);
    }

    #[test]
    fn before_read_runs_ahead_of_each_read() {
        let mut n = 0u8;
        let dev = SimRegisters::new([0; 256]).before_read(move |r| {
            n += 1;
            r[0] = n;
        });
        let mut dev = RegisterDevice::new(SimBus::default().with(0x10, dev), 0x10).unwrap();
        assert_eq!(dev.read_u8(0).unwrap(), 1);
        assert_eq!(dev.read_u8(0).unwrap(), 2);
    }
}
