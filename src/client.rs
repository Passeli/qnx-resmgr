//! A client of the sensor driver's devctl interface ([`crate::proto`]): the
//! typed side of `/dev/sensor0`, with no text to parse. [`MappedReader`]
//! reads a mapped path's record from memory.

use crate::mapped::{self, Reader, Record};
use crate::proto::{self, Reading, Stats};
use crate::sys;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::ptr::{NonNull, null_mut};

pub struct SensorClient {
    file: File,
}

impl SensorClient {
    pub fn open(path: &str) -> io::Result<Self> {
        Ok(SensorClient { file: File::open(path)? })
    }

    /// Sends `dcmd` with `buf` as its data, in and out.
    fn call(&self, dcmd: i32, buf: &mut [u8]) -> io::Result<()> {
        let rc = unsafe { sys::devctl(self.file.as_raw_fd(), dcmd, buf.as_mut_ptr().cast(), buf.len(), null_mut()) };
        if rc != sys::EOK {
            return Err(io::Error::from_raw_os_error(rc));
        }
        Ok(())
    }

    pub fn reading(&self) -> io::Result<Reading> {
        let mut buf = [0u8; size_of::<Reading>()];
        self.call(proto::DCMD_SENSOR_READING, &mut buf)?;
        Reading::decode(&buf).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
    }

    pub fn set_offset(&self, millicelsius: i32) -> io::Result<()> {
        self.call(proto::DCMD_SENSOR_SET_OFFSET, &mut millicelsius.to_ne_bytes())
    }

    /// The IMU driver's sample.
    pub fn imu(&self) -> io::Result<proto::ImuSample> {
        let mut buf = [0u8; size_of::<proto::ImuSample>()];
        self.call(proto::DCMD_IMU_SAMPLE, &mut buf)?;
        proto::ImuSample::decode(&buf).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
    }

    /// A sampled IMU driver's samples after `after`, the number of the last
    /// one the client has (0 for none).
    pub fn imu_batch(&self, after: u64) -> io::Result<proto::ImuBatch> {
        let mut buf = proto::ImuBatch::asking(after).encode();
        self.call(proto::DCMD_IMU_BATCH, &mut buf)?;
        proto::ImuBatch::decode(&buf).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
    }

    pub fn stats(&self) -> io::Result<Stats> {
        let mut buf = [0u8; size_of::<Stats>()];
        self.call(proto::DCMD_SENSOR_STATS, &mut buf)?;
        Stats::decode(&buf).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))
    }
}

/// A mapped path's record ([`crate::server::Server::attach_mapped`]), read
/// from memory with no message to the driver. The mapping stays valid if the
/// driver ends; [`Reader::stores`] then stops moving.
pub struct MappedReader<T: Record> {
    base: NonNull<u8>,
    reader: Reader<T>,
}

// SAFETY: the mapping is only read, through the Reader's atomics, and is
// unmapped only on drop.
unsafe impl<T: Record> Send for MappedReader<T> {}
unsafe impl<T: Record> Sync for MappedReader<T> {}

impl<T: Record> MappedReader<T> {
    /// Maps `path` read-only. Fails if the driver refuses the mapping, or if
    /// the page holds another record than `T`.
    pub fn open(path: &str) -> io::Result<Self> {
        let file = File::open(path)?;
        let p = unsafe { sys::mmap(null_mut(), mapped::PAGE, sys::PROT_READ, sys::MAP_SHARED, file.as_raw_fd(), 0) };
        if p == sys::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let Some(base) = NonNull::new(p.cast::<u8>()) else {
            return Err(io::Error::other("mmap gave a null address"));
        };
        // SAFETY: a PAGE-byte read-only mapping, page-aligned, unmapped only on drop
        match unsafe { Reader::new(base) } {
            Some(reader) => Ok(MappedReader { base, reader }),
            None => {
                unsafe { sys::munmap(p, mapped::PAGE) };
                Err(io::Error::new(io::ErrorKind::InvalidData, format!("{path}: the page holds another record")))
            }
        }
    }
}

impl<T: Record> std::ops::Deref for MappedReader<T> {
    type Target = Reader<T>;
    fn deref(&self) -> &Reader<T> {
        &self.reader
    }
}

impl<T: Record> Drop for MappedReader<T> {
    fn drop(&mut self) {
        unsafe { sys::munmap(self.base.as_ptr().cast(), mapped::PAGE) };
    }
}
