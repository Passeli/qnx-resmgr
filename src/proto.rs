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
//! | `DCMD_IMU_SAMPLE` | from the driver | [`ImuSample`] (the IMU driver) |
//! | `DCMD_IMU_BATCH` | both ways | [`ImuBatch`] (the IMU driver, sampled) |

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

/// `imu_sample_t`: one IMU sample in integer units.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImuSample {
    /// The temperature in m°C.
    pub temp_mc: i32,
    /// Acceleration x, y, z in µg.
    pub accel_ug: [i32; 3],
    /// Rotation rate x, y, z in m°/s, with the gyroscope's bias taken off.
    pub gyro_mdps: [i32; 3],
    pub reserved: u32,
    /// Which sample this is: for a sampled IMU, its number in the part's
    /// schedule (it skips samples the FIFO dropped); a count of reads
    /// otherwise.
    pub sequence: u64,
}

/// `imu_record_t`: one sample of a sampled IMU, as a batch carries it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImuRecord {
    pub temp_mc: i32,
    pub accel_ug: [i32; 3],
    /// With the gyroscope's bias taken off.
    pub gyro_mdps: [i32; 3],
    pub reserved: u32,
    /// The sample's number in the part's schedule, from 1; it skips samples
    /// the FIFO dropped.
    pub sequence: u64,
    /// When the part took it, in µs of the part's own clock since the
    /// driver's first sample. That clock may run a percent or two off.
    pub time_us: u64,
}

/// The records one `DCMD_IMU_BATCH` carries at most.
pub const IMU_BATCH_MAX: usize = 40;

/// `imu_batch_t`: the client sends `after`, the number of the last sample it
/// has (0 for none), and gets up to [`IMU_BATCH_MAX`] samples numbered after
/// it, oldest first. `lost` counts the numbers between `after` and the last
/// record with no record: samples the driver no longer kept, or the part's
/// FIFO dropped.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImuBatch {
    pub after: u64,
    pub count: u32,
    pub lost: u32,
    pub records: [ImuRecord; IMU_BATCH_MAX],
}

const _: () = assert!(size_of::<Reading>() == 16 && size_of::<Stats>() == 32 && size_of::<ImuSample>() == 40);
const _: () = assert!(size_of::<ImuRecord>() == 48 && size_of::<ImuBatch>() == 16 + 48 * IMU_BATCH_MAX);

pub const DCMD_SENSOR_READING: i32 = dcmd(DEVDIR_FROM, 0x50, size_of::<Reading>());
pub const DCMD_SENSOR_SET_OFFSET: i32 = dcmd(DEVDIR_TO, 0x51, size_of::<i32>());
pub const DCMD_SENSOR_STATS: i32 = dcmd(DEVDIR_FROM, 0x52, size_of::<Stats>());
pub const DCMD_IMU_SAMPLE: i32 = dcmd(DEVDIR_FROM, 0x53, size_of::<ImuSample>());
pub const DCMD_IMU_BATCH: i32 = dcmd(DEVDIR_TO | DEVDIR_FROM, 0x54, size_of::<ImuBatch>());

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

impl ImuSample {
    /// A sample in physical units, rounded to the integer units.
    pub fn of(s: &crate::icm42688::Sample, sequence: u64) -> Self {
        let r = |v: f32, scale: f32| (v * scale).round() as i32;
        ImuSample {
            temp_mc: r(s.temp_c, 1000.0),
            accel_ug: s.accel_g.map(|v| r(v, 1e6)),
            gyro_mdps: s.gyro_dps.map(|v| r(v, 1000.0)),
            reserved: 0,
            sequence,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(size_of::<Self>());
        b.extend_from_slice(&self.temp_mc.to_ne_bytes());
        for v in self.accel_ug.iter().chain(&self.gyro_mdps) {
            b.extend_from_slice(&v.to_ne_bytes());
        }
        b.extend_from_slice(&self.reserved.to_ne_bytes());
        b.extend_from_slice(&self.sequence.to_ne_bytes());
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        (b.len() == size_of::<Self>()).then(|| {
            let i = |at: usize| i32::from_ne_bytes(take(b, at));
            ImuSample {
                temp_mc: i(0),
                accel_ug: [i(4), i(8), i(12)],
                gyro_mdps: [i(16), i(20), i(24)],
                reserved: u32::from_ne_bytes(take(b, 28)),
                sequence: u64::from_ne_bytes(take(b, 32)),
            }
        })
    }
}

impl ImuRecord {
    pub fn of(s: &crate::icm42688::Sample, sequence: u64, time_us: u64) -> Self {
        let i = ImuSample::of(s, sequence);
        ImuRecord { temp_mc: i.temp_mc, accel_ug: i.accel_ug, gyro_mdps: i.gyro_mdps, reserved: 0, sequence, time_us }
    }

    fn encode_into(&self, b: &mut Vec<u8>) {
        b.extend_from_slice(&self.temp_mc.to_ne_bytes());
        for v in self.accel_ug.iter().chain(&self.gyro_mdps) {
            b.extend_from_slice(&v.to_ne_bytes());
        }
        b.extend_from_slice(&self.reserved.to_ne_bytes());
        b.extend_from_slice(&self.sequence.to_ne_bytes());
        b.extend_from_slice(&self.time_us.to_ne_bytes());
    }

    fn decode(b: &[u8]) -> Self {
        let i = |at: usize| i32::from_ne_bytes(take(b, at));
        ImuRecord {
            temp_mc: i(0),
            accel_ug: [i(4), i(8), i(12)],
            gyro_mdps: [i(16), i(20), i(24)],
            reserved: u32::from_ne_bytes(take(b, 28)),
            sequence: u64::from_ne_bytes(take(b, 32)),
            time_us: u64::from_ne_bytes(take(b, 40)),
        }
    }
}

impl ImuBatch {
    /// A request for the samples after `after`.
    pub fn asking(after: u64) -> Self {
        ImuBatch { after, count: 0, lost: 0, records: [ImuRecord::default(); IMU_BATCH_MAX] }
    }

    /// The records it carries.
    pub fn records(&self) -> &[ImuRecord] {
        &self.records[..(self.count as usize).min(IMU_BATCH_MAX)]
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(size_of::<Self>());
        b.extend_from_slice(&self.after.to_ne_bytes());
        b.extend_from_slice(&self.count.to_ne_bytes());
        b.extend_from_slice(&self.lost.to_ne_bytes());
        for r in &self.records {
            r.encode_into(&mut b);
        }
        b
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        (b.len() == size_of::<Self>()).then(|| {
            let mut batch = ImuBatch::asking(u64::from_ne_bytes(take(b, 0)));
            batch.count = u32::from_ne_bytes(take(b, 8));
            batch.lost = u32::from_ne_bytes(take(b, 12));
            for (i, r) in batch.records.iter_mut().enumerate() {
                *r = ImuRecord::decode(&b[16 + i * size_of::<ImuRecord>()..]);
            }
            batch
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
    fn an_imu_sample_encodes_as_its_c_structure() {
        let s = ImuSample { temp_mc: 21_940, accel_ug: [-48_800, 23_400, 1_014_200], gyro_mdps: [-980, 0, -240], reserved: 0, sequence: 77 };
        assert_eq!(s.encode(), memory_of(&s));
        assert_eq!(ImuSample::decode(&s.encode()), Some(s));
        assert_eq!(ImuSample::decode(&[0; 39]), None);
    }

    #[test]
    fn an_imu_sample_from_physical_units() {
        let p = crate::icm42688::Sample { temp_c: 21.94, accel_g: [-0.0488, 0.0234, 1.0142], gyro_dps: [-0.98, 0.0, -0.24] };
        let s = ImuSample::of(&p, 5);
        assert_eq!((s.temp_mc, s.accel_ug, s.gyro_mdps, s.sequence), (21_940, [-48_800, 23_400, 1_014_200], [-980, 0, -240], 5));
    }

    #[test]
    fn an_imu_batch_encodes_as_its_c_structure() {
        let mut b = ImuBatch::asking(41);
        b.count = 2;
        b.lost = 1;
        b.records[0] = ImuRecord { temp_mc: 21_000, accel_ug: [1, -2, 1_000_000], gyro_mdps: [3, 4, -5], reserved: 0, sequence: 42, time_us: 500 };
        b.records[1] = ImuRecord { sequence: 44, time_us: 1_500, ..b.records[0] };
        assert_eq!(b.encode(), memory_of(&b));
        let d = ImuBatch::decode(&b.encode()).unwrap();
        assert_eq!(d, b);
        assert_eq!(d.records().iter().map(|r| r.sequence).collect::<Vec<_>>(), vec![42, 44]);
        assert_eq!(ImuBatch::decode(&[0; 100]), None);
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
        assert_eq!(DCMD_IMU_SAMPLE.cast_unsigned(), 0x4028_0553);
        assert_eq!(DCMD_IMU_BATCH.cast_unsigned(), 0xc790_0554);
        assert!(sends_data(DCMD_IMU_BATCH));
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
