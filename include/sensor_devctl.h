/* The sensor driver's devctl interface, for C clients. The Rust side is
 * src/proto.rs; tests/layout/probe.c includes this header, and the layout
 * check on the target requires the two to agree.
 *
 *   int fd = open("/dev/sensor0", O_RDONLY);
 *   sensor_reading_t r;
 *   int err = devctl(fd, DCMD_SENSOR_READING, &r, sizeof r, NULL);
 */
#ifndef SENSOR_DEVCTL_H
#define SENSOR_DEVCTL_H

#include <devctl.h>
#include <stdint.h>

typedef struct {
    int32_t  millicelsius;  /* the temperature with the offset applied */
    int32_t  offset_mc;     /* the calibration offset in it */
    uint64_t sequence;      /* the tick index for a sampled sensor, a count of reads otherwise */
} sensor_reading_t;

typedef struct {
    uint32_t period_us;
    uint32_t missed;        /* ticks a whole period or more late */
    uint64_t ticks;
    uint32_t late_min_us;
    uint32_t late_max_us;
    uint32_t late_mean_us;
    uint32_t reserved;
} sensor_stats_t;

typedef struct {
    int32_t  temp_mc;       /* the temperature in m°C */
    int32_t  accel_ug[3];   /* acceleration x, y, z in µg */
    int32_t  gyro_mdps[3];  /* rotation rate x, y, z in m°/s, the gyroscope's bias taken off */
    uint32_t reserved;
    uint64_t sequence;      /* sampled: the sample's number (it skips samples the FIFO dropped); a count of reads otherwise */
} imu_sample_t;

typedef struct {
    int32_t  temp_mc;
    int32_t  accel_ug[3];
    int32_t  gyro_mdps[3];  /* the gyroscope's bias taken off */
    uint32_t reserved;
    uint64_t sequence;      /* the sample's number, from 1; it skips samples the FIFO dropped */
    uint64_t time_us;       /* when the part took it, in µs of its own clock since the driver's first sample */
} imu_record_t;

#define IMU_BATCH_MAX 40

/* Send the number of the last sample you have in after (0 for none); get up
 * to IMU_BATCH_MAX samples numbered after it, oldest first. lost counts the
 * numbers between after and the last record with no record. */
typedef struct {
    uint64_t     after;
    uint32_t     count;
    uint32_t     lost;
    imu_record_t records[IMU_BATCH_MAX];
} imu_batch_t;

#define DCMD_SENSOR_READING     __DIOF(_DCMD_MISC, 0x50, sensor_reading_t)
#define DCMD_SENSOR_SET_OFFSET  __DIOT(_DCMD_MISC, 0x51, int32_t)
#define DCMD_SENSOR_STATS       __DIOF(_DCMD_MISC, 0x52, sensor_stats_t)  /* a sampled sensor only */
#define DCMD_IMU_SAMPLE         __DIOF(_DCMD_MISC, 0x53, imu_sample_t)    /* the IMU driver */
#define DCMD_IMU_BATCH          __DIOTF(_DCMD_MISC, 0x54, imu_batch_t)    /* the IMU driver, sampled */

#endif
