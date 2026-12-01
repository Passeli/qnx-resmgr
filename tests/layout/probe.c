/* Prints the sizes, offsets and constants of the QNX resource-manager API
 * that the Rust declarations in src/sys.rs depend on, one "name value" pair a
 * line. Build it with the SDP's qcc for the target and run it there; the
 * layout test compares its output with the values the Rust side states. */
#include <stddef.h>
#include <stdio.h>
#include <sys/iofunc.h>
#include <sys/dispatch.h>
#include <sys/resmgr.h>
#include <sys/iomsg.h>
#include <sys/stat.h>
#include <errno.h>
#include <devctl.h>
#include <hw/i2c.h>
#include <hw/io-spi.h>
#include <time.h>
#include <poll.h>
#include <signal.h>
#include "sensor_devctl.h"

#define SIZE(t)       printf("size %s %zu\n", #t, sizeof(t))
#define ALIGN(t)      printf("align %s %zu\n", #t, _Alignof(t))
#define OFF(t, f)     printf("offset %s.%s %zu\n", #t, #f, offsetof(t, f))
#define CONST(c)      printf("const %s %lld\n", #c, (long long)(c))

int main(void) {
    SIZE(resmgr_attr_t);          ALIGN(resmgr_attr_t);
    OFF(resmgr_attr_t, nparts_max);
    OFF(resmgr_attr_t, msg_max_size);

    SIZE(resmgr_connect_funcs_t); ALIGN(resmgr_connect_funcs_t);
    SIZE(resmgr_io_funcs_t);      ALIGN(resmgr_io_funcs_t);
    OFF(resmgr_io_funcs_t, read);
    OFF(resmgr_io_funcs_t, write);
    OFF(resmgr_io_funcs_t, close_ocb);
    OFF(resmgr_io_funcs_t, notify);
    OFF(resmgr_io_funcs_t, devctl);

    SIZE(iofunc_attr_t);          ALIGN(iofunc_attr_t);
    OFF(iofunc_attr_t, nbytes);
    OFF(iofunc_attr_t, uid);
    OFF(iofunc_attr_t, gid);
    SIZE(iofunc_ocb_t);           ALIGN(iofunc_ocb_t);
    OFF(iofunc_ocb_t, attr);
    OFF(iofunc_ocb_t, offset);

    SIZE(resmgr_context_t);       ALIGN(resmgr_context_t);
    OFF(resmgr_context_t, rcvid);
    OFF(resmgr_context_t, status);
    OFF(resmgr_context_t, iov);

    SIZE(iov_t);
    OFF(iov_t, iov_base);
    OFF(iov_t, iov_len);

    SIZE(io_read_t);
    OFF(struct _io_read, type);
    OFF(struct _io_read, nbytes);
    OFF(struct _io_read, xtype);
    SIZE(io_write_t);
    OFF(struct _io_write, nbytes);
    OFF(struct _io_write, xtype);

    CONST(_FTYPE_ANY);
    CONST(S_IFNAM);
    CONST(_IO_XTYPE_MASK);
    CONST(_IO_XTYPE_NONE);
    CONST(_RESMGR_CONNECT_NFUNCS);
    CONST(_RESMGR_IO_NFUNCS);
    CONST(_RESMGR_DEFAULT);
    CONST(EOK);
    CONST(EIO);
    CONST(EINVAL);
    CONST(ENOSYS);
    CONST(EFBIG);
    CONST(EAGAIN);

    SIZE(iofunc_notify_t);
    CONST(IOFUNC_NOTIFY_INPUT);
    CONST(_NOTIFY_COND_INPUT);
    SIZE(struct sigevent);
    OFF(struct sigevent, __sigev_un1);
    OFF(struct sigevent, sigev_value);
    OFF(struct sigevent, __sigev_un2);
    CONST(SIGEV_PULSE);
    CONST(SIGEV_PULSE_PRIO_INHERIT);
    CONST(MSG_FLAG_ALLOC_PULSE);
    CONST(MSG_FLAG_SIDE_CHANNEL);
    CONST(CLOCK_MONOTONIC);
    SIZE(timer_t);
    SIZE(struct timespec);
    SIZE(struct itimerspec);
    OFF(struct itimerspec, it_interval);
    SIZE(struct pollfd);
    CONST(POLLIN);

    SIZE(io_devctl_t);
    OFF(struct _io_devctl, dcmd);
    OFF(struct _io_devctl, nbytes);
    SIZE(struct _io_devctl_reply);
    OFF(struct _io_devctl_reply, nbytes);
    CONST(_RESMGR_DEFAULT);
    CONST(ENOTTY);
    CONST(EOVERFLOW);

    SIZE(sensor_reading_t);
    OFF(sensor_reading_t, offset_mc);
    OFF(sensor_reading_t, sequence);
    SIZE(sensor_stats_t);
    OFF(sensor_stats_t, missed);
    OFF(sensor_stats_t, ticks);
    OFF(sensor_stats_t, late_min_us);
    OFF(sensor_stats_t, late_max_us);
    OFF(sensor_stats_t, late_mean_us);
    CONST(DCMD_SENSOR_READING);
    CONST(DCMD_SENSOR_SET_OFFSET);
    CONST(DCMD_SENSOR_STATS);
    SIZE(imu_sample_t);
    OFF(imu_sample_t, accel_ug);
    OFF(imu_sample_t, gyro_mdps);
    OFF(imu_sample_t, sequence);
    CONST(DCMD_IMU_SAMPLE);

    SIZE(i2c_addr_t);
    SIZE(i2c_send_t);
    OFF(i2c_send_t, len);
    OFF(i2c_send_t, stop);
    SIZE(i2c_sendrecv_t);
    OFF(i2c_sendrecv_t, send_len);
    OFF(i2c_sendrecv_t, recv_len);
    OFF(i2c_sendrecv_t, stop);
    CONST(I2C_ADDRFMT_7BIT);
    CONST(DCMD_I2C_SEND);
    CONST(DCMD_I2C_SENDRECV);

    SIZE(spi_cfg_t);
    OFF(spi_cfg_t, clock_rate);
    SIZE(spi_xchng_t);
    OFF(spi_xchng_t, data);
    CONST(SPI_MODE_WORD_WIDTH_8);
    CONST(SPI_MODE_CPHA_1);
    CONST(SPI_MODE_CPOL_1);
    CONST(SPI_MODE_BODER_MSB);
    CONST(DCMD_SPI_SET_CONFIG);
    CONST(DCMD_SPI_DATA_XCHNG);
    return 0;
}
