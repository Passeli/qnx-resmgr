/* A C client of the Rust drivers through devctl, with no Rust on this side,
 * only include/sensor_devctl.h.
 *   c_client [path]        the sensor: "millicelsius <n> offset_mc <n> sequence <n>"
 *   c_client <path> imu    the IMU: "temp_mc <n> accel_ug <x y z> gyro_mdps <x y z> sequence <n>"
 *   c_client <path> batch  a sampled IMU's latest samples, as a client starting up asks for them:
 *                          "count <n> lost <n> first <seq> last <seq> span_us <us> accel_z_ug <z of the last>"
 *   c_client <path> mapped the IMU's latest sample from its mapped page, no message: as imu
 *   c_client <path> torn <s>
 *                          reads the mapped page for s seconds, checking each copy has
 *                          every word the same, as examples/mapped stores them:
 *                          "reads <n> torn <n> busy <n> first <k> last <k> ns_per_read <n>"
 *   c_client <path> refusals
 *                          tries mappings the driver must refuse, and prints what each got:
 *                          "write <e> mprotect <e> exec <e> two_pages <e> offset <e> write_only_open <e>",
 *                          the last the mmap's through an open for writing only, or open-<e> if that
 *                          open itself failed
 * Exits 0, or prints the errno's text and exits 1. */
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <sys/mman.h>
#include "sensor_devctl.h"

static void print_sample(const imu_sample_t *s) {
    printf("temp_mc %d accel_ug %d %d %d gyro_mdps %d %d %d sequence %llu\n", (int)s->temp_mc, (int)s->accel_ug[0],
           (int)s->accel_ug[1], (int)s->accel_ug[2], (int)s->gyro_mdps[0], (int)s->gyro_mdps[1], (int)s->gyro_mdps[2],
           (unsigned long long)s->sequence);
}

/* The IMU page mapped from fd, its header checked, or NULL. */
static const imu_shared_t *map_imu(const char *path, int fd) {
    const imu_shared_t *p = mmap(NULL, sizeof *p, PROT_READ, MAP_SHARED, fd, 0);
    if (p == MAP_FAILED) {
        fprintf(stderr, "c_client: %s: mmap: %s\n", path, strerror(errno));
        return NULL;
    }
    if (p->magic != IMU_SHARED_MAGIC || p->size != sizeof(imu_sample_t)) {
        fprintf(stderr, "c_client: %s: the page is not an IMU's (magic %#x size %u)\n", path, (unsigned)p->magic,
                (unsigned)p->size);
        return NULL;
    }
    return p;
}

static double now_s(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

static int torn(const imu_shared_t *p, double secs) {
    unsigned long long reads = 0, bad = 0, busy = 0;
    uint32_t first = 0, last = 0;
    double start = now_s(), end = start + secs;
    while (now_s() < end) {
        for (int i = 0; i < 1000; i++) {
            union { imu_sample_t s; uint32_t w[sizeof(imu_sample_t) / 4]; } c;
            if (imu_shared_read(p, &c.s) != 0) {
                busy++;
                continue;
            }
            reads++;
            for (unsigned j = 1; j < sizeof c.w / sizeof c.w[0]; j++)
                if (c.w[j] != c.w[0]) {
                    bad++;
                    break;
                }
            if (c.w[0] < last)
                bad++;
            if (first == 0)
                first = c.w[0];
            last = c.w[0];
        }
    }
    double ns = reads + busy ? (now_s() - start) * 1e9 / (double)(reads + busy) : 0;
    printf("reads %llu torn %llu busy %llu first %u last %u ns_per_read %.0f\n", reads, bad, busy, (unsigned)first,
           (unsigned)last, ns);
    return bad == 0 && reads > 0 ? 0 : 1;
}

static const char *what(int got) {
    switch (got) {
    case 0: return "allowed";
    case EACCES: return "EACCES";
    case ENXIO: return "ENXIO";
    case EPERM: return "EPERM";
    case EINVAL: return "EINVAL";
    case ENOSYS: return "ENOSYS";
    default: return strerror(got);
    }
}

/* errno of a mapping, 0 if it was made (and is undone). */
static int try_map(int fd, size_t len, int prot, off_t off) {
    void *m = mmap(NULL, len, prot, MAP_SHARED, fd, off);
    if (m == MAP_FAILED)
        return errno;
    munmap(m, len);
    return 0;
}

static int refusals(const char *path, int fd) {
    int wr = try_map(fd, 4096, PROT_READ | PROT_WRITE, 0);
    int exec = try_map(fd, 4096, PROT_READ | PROT_EXEC, 0);
    int two = try_map(fd, 8192, PROT_READ, 0);
    int off = try_map(fd, 4096, PROT_READ, 4096);
    int prot = 0;
    void *m = mmap(NULL, 4096, PROT_READ, MAP_SHARED, fd, 0);
    if (m == MAP_FAILED)
        prot = -1;
    else if (mprotect(m, 4096, PROT_READ | PROT_WRITE) == -1)
        prot = errno;
    int wo = open(path, O_WRONLY), wonly, wo_errno = 0;
    if (wo == -1) {
        wonly = wo_errno = errno;
    } else {
        wonly = try_map(wo, 4096, PROT_READ, 0);
        close(wo);
    }
    if (prot == -1) {
        fprintf(stderr, "c_client: %s: a read-only mapping failed: %s\n", path, strerror(errno));
        return 1;
    }
    printf("write %s mprotect %s exec %s two_pages %s offset %s write_only_open %s%s\n", what(wr), what(prot),
           what(exec), what(two), what(off), wo_errno ? "open-" : "", what(wonly));
    return wr && prot && exec && two && off && wonly ? 0 : 1;
}

int main(int argc, char **argv) {
    const char *path = argc > 1 ? argv[1] : "/dev/sensor0";
    int imu = argc > 2 && strcmp(argv[2], "imu") == 0;
    int batch = argc > 2 && strcmp(argv[2], "batch") == 0;
    int fd = open(path, O_RDONLY);
    if (fd == -1) {
        fprintf(stderr, "c_client: %s: %s\n", path, strerror(errno));
        return 1;
    }
    if (argc > 2 && strcmp(argv[2], "refusals") == 0)
        return refusals(path, fd);
    if (argc > 2 && (strcmp(argv[2], "mapped") == 0 || strcmp(argv[2], "torn") == 0)) {
        const imu_shared_t *p = map_imu(path, fd);
        close(fd);
        if (p == NULL)
            return 1;
        if (argv[2][0] == 't')
            return torn(p, argc > 3 ? atof(argv[3]) : 1.0);
        imu_sample_t s;
        int err = imu_shared_read(p, &s);
        if (err != 0) {
            fprintf(stderr, "c_client: %s: %s\n", path, strerror(err));
            return 1;
        }
        print_sample(&s);
        return 0;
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
        print_sample(&s);
    else
        printf("millicelsius %d offset_mc %d sequence %llu\n", (int)r.millicelsius, (int)r.offset_mc,
               (unsigned long long)r.sequence);
    return 0;
}
