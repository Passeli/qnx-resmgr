/* A C client of the Rust drivers through devctl, with no Rust on this side,
 * only include/sensor_devctl.h.
 *   c_client [path]        the sensor: "millicelsius <n> offset_mc <n> sequence <n>"
 *   c_client <path> imu    the IMU: "temp_mc <n> accel_ug <x y z> gyro_mdps <x y z> sequence <n>"
 *   c_client <path> batch  a sampled IMU's latest samples, as a client starting up asks for them:
 *                          "count <n> lost <n> first <seq> last <seq> span_us <us> accel_z_ug <z of the last>"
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
    int batch = argc > 2 && strcmp(argv[2], "batch") == 0;
    int fd = open(path, O_RDONLY);
    if (fd == -1) {
        fprintf(stderr, "c_client: %s: %s\n", path, strerror(errno));
        return 1;
    }
    if (batch) {
        /* the latest sample's number, then the samples after the one 40 before it */
        imu_sample_t s;
        int err = devctl(fd, DCMD_IMU_SAMPLE, &s, sizeof s, NULL);
        static imu_batch_t b;
        b.after = s.sequence > IMU_BATCH_MAX ? s.sequence - IMU_BATCH_MAX : 0;
        if (err == EOK)
            err = devctl(fd, DCMD_IMU_BATCH, &b, sizeof b, NULL);
        close(fd);
        if (err != EOK) {
            fprintf(stderr, "c_client: %s: %s\n", path, strerror(err));
            return 1;
        }
        if (b.count == 0 || b.count > IMU_BATCH_MAX) {
            fprintf(stderr, "c_client: %s: a batch of %u records\n", path, (unsigned)b.count);
            return 1;
        }
        const imu_record_t *f = &b.records[0], *l = &b.records[b.count - 1];
        printf("count %u lost %u first %llu last %llu span_us %llu accel_z_ug %d\n", (unsigned)b.count, (unsigned)b.lost,
               (unsigned long long)f->sequence, (unsigned long long)l->sequence,
               (unsigned long long)(l->time_us - f->time_us), (int)l->accel_ug[2]);
        return 0;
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
