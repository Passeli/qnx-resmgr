/* A C client of the Rust drivers through devctl, with no Rust on this side,
 * only include/sensor_devctl.h.
 *   c_client [path]        the sensor: "millicelsius <n> offset_mc <n> sequence <n>"
 *   c_client <path> imu    the IMU: "temp_mc <n> accel_ug <x y z> gyro_mdps <x y z> sequence <n>"
 * Exits 0, or prints the errno's text and exits 1. */
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include "sensor_devctl.h"

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "/dev/sensor0";
    int imu = argc > 2 && strcmp(argv[2], "imu") == 0;
    int fd = open(path, O_RDONLY);
    if (fd == -1) {
        fprintf(stderr, "c_client: %s: %s\n", path, strerror(errno));
        return 1;
    }
    sensor_reading_t r;
    imu_sample_t s;
    int err = imu ? devctl(fd, DCMD_IMU_SAMPLE, &s, sizeof s, NULL) : devctl(fd, DCMD_SENSOR_READING, &r, sizeof r, NULL);
    close(fd);
    if (err != EOK) {
        fprintf(stderr, "c_client: %s: %s\n", path, strerror(err));
        return 1;
    }
    if (imu)
        printf("temp_mc %d accel_ug %d %d %d gyro_mdps %d %d %d sequence %llu\n", (int)s.temp_mc, (int)s.accel_ug[0],
               (int)s.accel_ug[1], (int)s.accel_ug[2], (int)s.gyro_mdps[0], (int)s.gyro_mdps[1], (int)s.gyro_mdps[2],
               (unsigned long long)s.sequence);
    else
        printf("millicelsius %d offset_mc %d sequence %llu\n", (int)r.millicelsius, (int)r.offset_mc,
               (unsigned long long)r.sequence);
    return 0;
}
