//! The sensor's devctl interface: typed commands beside the text file, for
//! clients that want a reading as a structure and not a line to parse. The
//! same commands are declared for C in `include/sensor_devctl.h`; the layout
//! check compares the two on the target. This part has no QNX calls, so it is
//! tested on any host.
//!
//! | Command | Direction | Data |
//! |---|---|---|
//! | `DCMD_SENSOR_READING` | from the driver | [`Reading`] |
//! | `DCMD_SENSOR_SET_OFFSET` | to the driver | `i32`, the calibration offset in m°C |
//! | `DCMD_SENSOR_STATS` | from the driver | [`Stats`] (a sampled sensor only) |

use crate::pace::DeadlineStats;

const DEVDIR_TO: u32 = 0x8000_0000;
const DEVDIR_FROM: u32 = 0x4000_0000;
/// `_DCMD_MISC`.
const CLASS: u32 = 0x05;

/// `__DIOF` and `__DIOT`: the data size, class and command packed with the
/// direction bits.
const fn dcmd(dir: u32, cmd: u32, size: usize) -> i32 {
    (((size as u32) << 16) + (CLASS << 8) + cmd + dir).cast_signed()
}

/// Whether a command carries data to the driver.
pub const fn sends_data(dcmd: i32) -> bool {
    dcmd.cast_unsigned() & DEVDIR_TO != 0
}

/// `sensor_reading_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// The temperature with the offset applied.
    pub millicelsius: i32,
    /// The calibration offset in it.
    pub offset_mc: i32,
    /// Which sample this is: the tick index for a sampled sensor, a count of
    /// reads otherwise.
    pub sequence: u64,
}

/// `sensor_stats_t`: the sampler's deadline record.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub period_us: u32,
    pub missed: u32,
    pub ticks: u64,
    pub late_min_us: u32,
    pub late_max_us: u32,
    pub late_mean_us: u32,
    pub reserved: u32,
}

const _: () = assert!(size_of::<Reading>() == 16 && size_of::<Stats>() == 32);

pub const DCMD_SENSOR_READING: i32 = dcmd(DEVDIR_FROM, 0x50, size_of::<Reading>());
pub const DCMD_SENSOR_SET_OFFSET: i32 = dcmd(DEVDIR_TO, 0x51, size_of::<i32>());
pub const DCMD_SENSOR_STATS: i32 = dcmd(DEVDIR_FROM, 0x52, size_of::<Stats>());

fn take<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    b[at..at + N].try_into().expect("the caller checked the length")
}

impl Reading {
    /// The bytes of the C structure, in this machine's byte order.
    pub fn encode(&self) -> Vec<u8> {
        [&self.millicelsius.to_ne_bytes()[..], &self.offset_mc.to_ne_bytes(), &self.sequence.to_ne_bytes()].concat()
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        (b.len() == size_of::<Self>()).then(|| Reading {
            millicelsius: i32::from_ne_bytes(take(b, 0)),
            offset_mc: i32::from_ne_bytes(take(b, 4)),
            sequence: u64::from_ne_bytes(take(b, 8)),
        })
    }
}

impl Stats {
    pub fn of(s: &DeadlineStats) -> Self {
        let us = |d: std::time::Duration| u32::try_from(d.as_micros()).unwrap_or(u32::MAX);
        Stats {
            period_us: us(s.period),
            missed: u32::try_from(s.missed).unwrap_or(u32::MAX),
            ticks: s.ticks,
            late_min_us: us(s.late_min),
            late_max_us: us(s.late_max),
            late_mean_us: us(s.late_mean()),
            reserved: 0,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        [
            &self.period_us.to_ne_bytes()[..],
            &self.missed.to_ne_bytes(),
            &self.ticks.to_ne_bytes(),
            &self.late_min_us.to_ne_bytes(),
            &self.late_max_us.to_ne_bytes(),
            &self.late_mean_us.to_ne_bytes(),
            &self.reserved.to_ne_bytes(),
        ]
        .concat()
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        (b.len() == size_of::<Self>()).then(|| Stats {
            period_us: u32::from_ne_bytes(take(b, 0)),
            missed: u32::from_ne_bytes(take(b, 4)),
            ticks: u64::from_ne_bytes(take(b, 8)),
            late_min_us: u32::from_ne_bytes(take(b, 16)),
            late_max_us: u32::from_ne_bytes(take(b, 20)),
            late_mean_us: u32::from_ne_bytes(take(b, 24)),
            reserved: u32::from_ne_bytes(take(b, 28)),
        })
    }
}

/// The offset `DCMD_SENSOR_SET_OFFSET` carries.
pub fn decode_offset(b: &[u8]) -> Option<i32> {
    (b.len() == size_of::<i32>()).then(|| i32::from_ne_bytes(take(b, 0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pace::Pace;
    use std::time::{Duration, Instant};

    /// The bytes of `v` as they lie in memory: what a C client sees.
    fn memory_of<T: Copy>(v: &T) -> Vec<u8> {
        let p = (v as *const T).cast::<u8>();
        (0..size_of::<T>()).map(|i| unsafe { *p.add(i) }).collect()
    }

    #[test]
    fn a_reading_encodes_as_its_c_structure() {
        let r = Reading { millicelsius: -79_250, offset_mc: -100_000, sequence: 0x0102_0304_0506_0708 };
        assert_eq!(r.encode(), memory_of(&r));
        assert_eq!(Reading::decode(&r.encode()), Some(r));
    }

    #[test]
    fn stats_encode_as_their_c_structure() {
        let s = Stats { period_us: 10_000, missed: 1, ticks: 65, late_min_us: 253, late_max_us: 310, late_mean_us: 258, reserved: 0 };
        assert_eq!(s.encode(), memory_of(&s));
        assert_eq!(Stats::decode(&s.encode()), Some(s));
    }

    #[test]
    fn wrong_lengths_do_not_decode() {
        assert_eq!(Reading::decode(&[0; 15]), None);
        assert_eq!(Stats::decode(&[0; 33]), None);
        assert_eq!(decode_offset(&[0; 3]), None);
        assert_eq!(decode_offset(&(-5i32).to_ne_bytes()), Some(-5));
    }

    #[test]
    fn the_commands_pack_size_class_number_and_direction() {
        assert_eq!(DCMD_SENSOR_READING.cast_unsigned(), 0x4010_0550);
        assert_eq!(DCMD_SENSOR_SET_OFFSET.cast_unsigned(), 0x8004_0551);
        assert_eq!(DCMD_SENSOR_STATS.cast_unsigned(), 0x4020_0552);
        assert!(sends_data(DCMD_SENSOR_SET_OFFSET));
        assert!(!sends_data(DCMD_SENSOR_READING) && !sends_data(DCMD_SENSOR_STATS));
    }

    #[test]
    fn stats_from_the_deadline_record() {
        let t0 = Instant::now();
        let mut p = Pace::new(Duration::from_millis(10), t0);
        p.tick(t0 + Duration::from_micros(10_300));
        p.tick(t0 + Duration::from_micros(30_100));
        let s = Stats::of(&p.stats());
        assert_eq!((s.period_us, s.ticks, s.missed), (10_000, 2, 1));
        assert_eq!((s.late_min_us, s.late_max_us, s.late_mean_us), (300, 10_100, 5_200));
    }
}
