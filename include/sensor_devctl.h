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

#define DCMD_SENSOR_READING     __DIOF(_DCMD_MISC, 0x50, sensor_reading_t)
#define DCMD_SENSOR_SET_OFFSET  __DIOT(_DCMD_MISC, 0x51, int32_t)
#define DCMD_SENSOR_STATS       __DIOF(_DCMD_MISC, 0x52, sensor_stats_t)  /* a sampled sensor only */

#endif
