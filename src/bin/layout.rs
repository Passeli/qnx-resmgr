//! Prints every size, offset and constant `src/sys.rs` states, one
//! "kind name value" line each, in the format `tests/layout/probe.c` prints
//! from the C headers. `tests/pi/layout-check.sh` requires every line here to
//! appear in the probe's output.

#[cfg(target_os = "qnx")]
fn main() {
    use qnx_resmgr::proto::{DCMD_SENSOR_READING, DCMD_SENSOR_SET_OFFSET, DCMD_SENSOR_STATS, Reading, Stats};
    use qnx_resmgr::sys::*;
    use std::mem::offset_of;

    let lines: &[(&str, &str, i64)] = &[
        ("size", "resmgr_attr_t", size_of::<ResmgrAttr>() as i64),
        ("align", "resmgr_attr_t", align_of::<ResmgrAttr>() as i64),
        ("offset", "resmgr_attr_t.nparts_max", RESMGR_ATTR_NPARTS_MAX as i64),
        ("offset", "resmgr_attr_t.msg_max_size", RESMGR_ATTR_MSG_MAX_SIZE as i64),
        ("size", "resmgr_connect_funcs_t", size_of::<ConnectFuncs>() as i64),
        ("size", "resmgr_io_funcs_t", size_of::<IoFuncs>() as i64),
        ("offset", "resmgr_io_funcs_t.read", IO_FUNCS_READ as i64),
        ("offset", "resmgr_io_funcs_t.write", IO_FUNCS_WRITE as i64),
        ("offset", "resmgr_io_funcs_t.close_ocb", IO_FUNCS_CLOSE_OCB as i64),
        ("offset", "resmgr_io_funcs_t.notify", IO_FUNCS_NOTIFY as i64),
        ("offset", "resmgr_io_funcs_t.devctl", IO_FUNCS_DEVCTL as i64),
        ("size", "iofunc_attr_t", size_of::<IofuncAttr>() as i64),
        ("align", "iofunc_attr_t", align_of::<IofuncAttr>() as i64),
        ("offset", "iofunc_attr_t.nbytes", IOFUNC_ATTR_NBYTES as i64),
        ("offset", "iofunc_attr_t.uid", IOFUNC_ATTR_UID as i64),
        ("offset", "iofunc_attr_t.gid", IOFUNC_ATTR_GID as i64),
        ("offset", "iofunc_ocb_t.attr", IOFUNC_OCB_ATTR as i64),
        ("offset", "iofunc_ocb_t.offset", IOFUNC_OCB_OFFSET as i64),
        ("offset", "resmgr_context_t.status", RESMGR_CONTEXT_STATUS as i64),
        ("offset", "struct _io_read.nbytes", IO_READ_NBYTES as i64),
        ("offset", "struct _io_read.xtype", IO_READ_XTYPE as i64),
        ("size", "io_write_t", IO_WRITE_HEADER as i64),
        ("offset", "struct _io_write.nbytes", IO_WRITE_NBYTES as i64),
        ("offset", "struct _io_write.xtype", IO_WRITE_XTYPE as i64),
        ("size", "i2c_addr_t", size_of::<I2cAddr>() as i64),
        ("size", "i2c_send_t", size_of::<I2cSend>() as i64),
        ("offset", "i2c_send_t.len", offset_of!(I2cSend, len) as i64),
        ("offset", "i2c_send_t.stop", offset_of!(I2cSend, stop) as i64),
        ("size", "i2c_sendrecv_t", size_of::<I2cSendRecv>() as i64),
        ("offset", "i2c_sendrecv_t.send_len", offset_of!(I2cSendRecv, send_len) as i64),
        ("offset", "i2c_sendrecv_t.recv_len", offset_of!(I2cSendRecv, recv_len) as i64),
        ("offset", "i2c_sendrecv_t.stop", offset_of!(I2cSendRecv, stop) as i64),
        ("const", "_FTYPE_ANY", i64::from(FTYPE_ANY)),
        ("const", "S_IFNAM", i64::from(S_IFNAM)),
        ("const", "_IO_XTYPE_MASK", i64::from(IO_XTYPE_MASK)),
        ("const", "_IO_XTYPE_NONE", i64::from(IO_XTYPE_NONE)),
        ("const", "_RESMGR_CONNECT_NFUNCS", i64::from(RESMGR_CONNECT_NFUNCS)),
        ("const", "_RESMGR_IO_NFUNCS", i64::from(RESMGR_IO_NFUNCS)),
        ("const", "EOK", i64::from(EOK)),
        ("const", "EIO", i64::from(EIO)),
        ("const", "EINVAL", i64::from(EINVAL)),
        ("const", "ENOSYS", i64::from(ENOSYS)),
        ("const", "EFBIG", i64::from(EFBIG)),
        ("const", "EAGAIN", i64::from(EAGAIN)),
        ("size", "iofunc_notify_t", size_of::<IofuncNotify>() as i64),
        ("const", "IOFUNC_NOTIFY_INPUT", i64::from(IOFUNC_NOTIFY_INPUT)),
        ("const", "_NOTIFY_COND_INPUT", i64::from(NOTIFY_COND_INPUT)),
        ("size", "struct sigevent", size_of::<SigEvent>() as i64),
        ("offset", "struct sigevent.__sigev_un1", offset_of!(SigEvent, un1) as i64),
        ("offset", "struct sigevent.sigev_value", offset_of!(SigEvent, value) as i64),
        ("offset", "struct sigevent.__sigev_un2", offset_of!(SigEvent, un2) as i64),
        ("const", "SIGEV_PULSE", i64::from(SIGEV_PULSE)),
        ("const", "SIGEV_PULSE_PRIO_INHERIT", i64::from(SIGEV_PULSE_PRIO_INHERIT)),
        ("const", "MSG_FLAG_ALLOC_PULSE", i64::from(MSG_FLAG_ALLOC_PULSE)),
        ("const", "MSG_FLAG_SIDE_CHANNEL", i64::from(MSG_FLAG_SIDE_CHANNEL)),
        ("const", "CLOCK_MONOTONIC", i64::from(CLOCK_MONOTONIC)),
        ("size", "timer_t", size_of::<std::ffi::c_int>() as i64),
        ("size", "struct timespec", size_of::<Timespec>() as i64),
        ("size", "struct itimerspec", size_of::<Itimerspec>() as i64),
        ("offset", "struct itimerspec.it_interval", offset_of!(Itimerspec, interval) as i64),
        ("size", "struct pollfd", size_of::<PollFd>() as i64),
        ("const", "POLLIN", i64::from(POLLIN)),
        ("size", "io_devctl_t", IO_DEVCTL_HEADER as i64),
        ("offset", "struct _io_devctl.dcmd", IO_DEVCTL_DCMD as i64),
        ("offset", "struct _io_devctl.nbytes", IO_DEVCTL_NBYTES as i64),
        ("size", "struct _io_devctl_reply", IO_DEVCTL_REPLY_HEADER as i64),
        ("offset", "struct _io_devctl_reply.nbytes", IO_DEVCTL_REPLY_NBYTES as i64),
        ("const", "_RESMGR_DEFAULT", i64::from(RESMGR_DEFAULT)),
        ("const", "ENOTTY", i64::from(ENOTTY)),
        ("const", "EOVERFLOW", i64::from(EOVERFLOW)),
        ("size", "sensor_reading_t", size_of::<Reading>() as i64),
        ("offset", "sensor_reading_t.offset_mc", offset_of!(Reading, offset_mc) as i64),
        ("offset", "sensor_reading_t.sequence", offset_of!(Reading, sequence) as i64),
        ("size", "sensor_stats_t", size_of::<Stats>() as i64),
        ("offset", "sensor_stats_t.missed", offset_of!(Stats, missed) as i64),
        ("offset", "sensor_stats_t.ticks", offset_of!(Stats, ticks) as i64),
        ("offset", "sensor_stats_t.late_min_us", offset_of!(Stats, late_min_us) as i64),
        ("offset", "sensor_stats_t.late_max_us", offset_of!(Stats, late_max_us) as i64),
        ("offset", "sensor_stats_t.late_mean_us", offset_of!(Stats, late_mean_us) as i64),
        ("const", "DCMD_SENSOR_READING", i64::from(DCMD_SENSOR_READING)),
        ("const", "DCMD_SENSOR_SET_OFFSET", i64::from(DCMD_SENSOR_SET_OFFSET)),
        ("const", "DCMD_SENSOR_STATS", i64::from(DCMD_SENSOR_STATS)),
        ("const", "I2C_ADDRFMT_7BIT", i64::from(I2C_ADDRFMT_7BIT)),
        ("const", "DCMD_I2C_SEND", i64::from(DCMD_I2C_SEND)),
        ("const", "DCMD_I2C_SENDRECV", i64::from(DCMD_I2C_SENDRECV)),
        ("size", "spi_cfg_t", size_of::<SpiCfg>() as i64),
        ("offset", "spi_cfg_t.clock_rate", offset_of!(SpiCfg, clock_rate) as i64),
        ("size", "spi_xchng_t", size_of::<SpiXchng>() as i64),
        ("offset", "spi_xchng_t.data", size_of::<SpiXchng>() as i64),
        ("const", "SPI_MODE_WORD_WIDTH_8", i64::from(SPI_MODE_WORD_WIDTH_8)),
        ("const", "SPI_MODE_CPHA_1", i64::from(SPI_MODE_CPHA_1)),
        ("const", "SPI_MODE_CPOL_1", i64::from(SPI_MODE_CPOL_1)),
        ("const", "SPI_MODE_BODER_MSB", i64::from(SPI_MODE_BODER_MSB)),
        ("const", "DCMD_SPI_SET_CONFIG", i64::from(DCMD_SPI_SET_CONFIG)),
        ("const", "DCMD_SPI_DATA_XCHNG", i64::from(DCMD_SPI_DATA_XCHNG)),
    ];
    for (kind, name, value) in lines {
        println!("{kind} {name} {value}");
    }
}

#[cfg(not(target_os = "qnx"))]
fn main() {
    eprintln!("layout: the declarations it prints are QNX's");
    std::process::exit(2);
}
