/* A C client of the Rust sensor driver: one reading through devctl, with no
 * Rust on this side, only include/sensor_devctl.h. Prints
 * "millicelsius <n> offset_mc <n> sequence <n>" and exits 0, or prints the
 * errno's text and exits 1. */
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include "sensor_devctl.h"

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "/dev/sensor0";
    int fd = open(path, O_RDONLY);
    if (fd == -1) {
        fprintf(stderr, "c_client: %s: %s\n", path, strerror(errno));
        return 1;
    }
    sensor_reading_t r;
    int err = devctl(fd, DCMD_SENSOR_READING, &r, sizeof r, NULL);
    close(fd);
    if (err != EOK) {
        fprintf(stderr, "c_client: %s: %s\n", path, strerror(err));
        return 1;
    }
    printf("millicelsius %d offset_mc %d sequence %llu\n", (int)r.millicelsius, (int)r.offset_mc,
           (unsigned long long)r.sequence);
    return 0;
}
