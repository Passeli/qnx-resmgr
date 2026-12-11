//! The parts of the QNX 8.0 C API this crate calls, declared by hand: the
//! resource-manager library and io-spi's devctl commands. Structures
//! the C library fills in are opaque byte blocks of the C size and alignment;
//! the fields Rust touches are read and written at their C offsets. Every
//! size, offset and constant here is printed by the `layout` binary and
//! compared on the target with what `tests/layout/probe.c` reads from the C
//! headers (`tests/pi/layout-check.sh`).

use std::ffi::{c_char, c_int, c_long, c_uint, c_void};

macro_rules! opaque {
    ($name:ident, $size:expr) => {
        #[repr(C, align(8))]
        pub struct $name(pub [u8; $size]);
        impl $name {
            pub const fn zeroed() -> Self {
                Self([0; $size])
            }
        }
    };
}

opaque!(ResmgrAttr, 40);
opaque!(ConnectFuncs, 80);
opaque!(IoFuncs, 272);
opaque!(IofuncAttr, 128);

pub const RESMGR_ATTR_NPARTS_MAX: usize = 4; // unsigned
pub const RESMGR_ATTR_MSG_MAX_SIZE: usize = 8; // size_t
pub const IO_FUNCS_READ: usize = 8; // function pointer
pub const IO_FUNCS_WRITE: usize = 16; // function pointer
pub const IO_FUNCS_CLOSE_OCB: usize = 24; // function pointer
pub const IO_FUNCS_NOTIFY: usize = 40; // function pointer
pub const IO_FUNCS_DEVCTL: usize = 48; // function pointer
pub const IO_FUNCS_MMAP: usize = 144; // function pointer
pub const IO_DEVCTL_DCMD: usize = 4; // int32
pub const IO_DEVCTL_NBYTES: usize = 8; // uint32
pub const IO_DEVCTL_HEADER: usize = 16; // sizeof(io_devctl_t): the data follows it
/// `struct _io_devctl_reply`: zero, ret_val, nbytes, zero2; the data follows it.
pub const IO_DEVCTL_REPLY_HEADER: usize = 16;
pub const IO_DEVCTL_REPLY_NBYTES: usize = 8; // uint32
pub const IOFUNC_ATTR_NBYTES: usize = 56; // off_t
pub const IOFUNC_ATTR_UID: usize = 72; // uid_t
pub const IOFUNC_ATTR_GID: usize = 76; // gid_t
pub const IOFUNC_OCB_ATTR: usize = 0; // iofunc_attr_t *
pub const IOFUNC_OCB_OFFSET: usize = 16; // off_t
pub const RESMGR_CONTEXT_STATUS: usize = 112; // long
/// `ctp->info.dstmsglen`: the room the sender left for the reply.
pub const RESMGR_CONTEXT_INFO_DSTMSGLEN: usize = 56; // ssize64
/// `struct _io_mmap`, the message the memory manager sends for a client's
/// `mmap`, and `struct _io_mmap_reply_ext`, its reply in the same buffer.
pub const IO_MMAP_PROT: usize = 4; // uint32
pub const IO_MMAP_OFFSET: usize = 8; // uint64
pub const IO_MMAP_REQUIRED_PROT: usize = 64; // uint32
pub const IO_MMAP_REQUESTED_LEN: usize = 80; // uint64
pub const IO_MMAP_REPLY_ALLOWED_PROT: usize = 4; // uint32
pub const IO_MMAP_REPLY_OFFSET: usize = 8; // uint64
pub const IO_MMAP_REPLY_FD: usize = 20; // int32
pub const IO_MMAP_REPLY_EXT_FLAGS: usize = 24; // uint32
pub const IO_MMAP_REPLY_EXT_SIZE: usize = 184;
pub const IO_READ_NBYTES: usize = 4; // uint32
pub const IO_READ_XTYPE: usize = 8; // uint32
pub const IO_WRITE_NBYTES: usize = 4; // uint32
pub const IO_WRITE_XTYPE: usize = 8; // uint32
pub const IO_WRITE_HEADER: usize = 16; // sizeof(io_write_t): the data follows it

pub const FTYPE_ANY: c_int = 0;
pub const S_IFNAM: u32 = 0o050000;
pub const IO_XTYPE_MASK: u32 = 0xff;
pub const IO_XTYPE_NONE: u32 = 0;
pub const RESMGR_CONNECT_NFUNCS: c_uint = 9;
pub const RESMGR_IO_NFUNCS: c_uint = 33;
pub const EOK: c_int = 0;
pub const EIO: c_int = 5;
pub const EINVAL: c_int = 22;
pub const EAGAIN: c_int = 11;
pub const ENOTTY: c_int = 25;
pub const EOVERFLOW: c_int = 79;
/// What `iofunc_devctl_default` returns for a command it does not know.
pub const RESMGR_DEFAULT: c_int = c_int::MIN + 1;
pub const EFBIG: c_int = 27;
pub const IOFUNC_NOTIFY_INPUT: c_int = 0;
pub const NOTIFY_COND_INPUT: c_int = 0x1000_0000;
pub const SIGEV_PULSE: c_int = 4;
pub const SIGEV_PULSE_PRIO_INHERIT: i16 = -1;
pub const MSG_FLAG_ALLOC_PULSE: c_int = 0x0000_0002;
pub const MSG_FLAG_SIDE_CHANNEL: c_int = 0x0000_0200;
pub const CLOCK_MONOTONIC: c_int = 2;
pub const POLLIN: i16 = 0x0005;
pub const ENOSYS: c_int = 89;
pub const EACCES: c_int = 13;
pub const ENXIO: c_int = 6;
pub const PROT_READ: c_int = 0x100;
pub const PROT_WRITE: c_int = 0x200;
pub const PROT_EXEC: c_int = 0x400;
pub const PROT_MASK: c_int = 0xf00;
pub const MAP_SHARED: c_int = 1;
pub const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;
pub const O_RDWR: c_int = 2;
pub const O_CREAT: c_int = 0o400;
/// `shm_open`'s name for an object with no name.
pub const SHM_ANON: *const c_char = usize::MAX as *const c_char;
pub const IO_MMAP_REPLY_FLAGS_USE_EXTENDED: u32 = 1 << 0;
/// The reply names one of the server's shared-memory objects (in its `fd`)
/// for the client to map.
pub const IO_MMAP_REPLY_FLAGS_SERVER_SHMEM_OBJECT: u32 = 1 << 7;

/// `resmgr_context_t`, `dispatch_t` and the message unions stay behind raw
/// pointers: Rust never owns or sizes them.
pub type Ctp = *mut c_void;
pub type Dispatch = *mut c_void;
pub type PthreadT = c_int;

/// The shape of the I/O handlers this crate installs: read, write and close_ocb
/// all take the context, one pointer and the open control block.
pub type IoHandler = unsafe extern "C" fn(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int;

/// `spi_cfg_t`: a device's SPI mode bits and bus speed.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpiCfg {
    pub mode: u32,
    pub clock_rate: u32,
}

/// `spi_xchng_t`: the header of DCMD_SPI_DATA_XCHNG. The bytes to send follow
/// it, and the driver writes the bytes received over them.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpiXchng {
    pub nbytes: u32,
}

pub const SPI_MODE_WORD_WIDTH_8: u32 = 8;
pub const SPI_MODE_CPHA_1: u32 = 1 << 8;
pub const SPI_MODE_CPOL_1: u32 = 1 << 9;
pub const SPI_MODE_BODER_MSB: u32 = 1 << 10;

/// `iofunc_notify_t`: the clients armed for one condition. The C library
/// keeps the list; Rust only starts it empty and passes it back.
#[repr(C)]
pub struct IofuncNotify {
    pub cnt: c_int,
    pub list: *mut c_void,
}

impl IofuncNotify {
    pub const fn empty() -> Self {
        IofuncNotify { cnt: 0, list: std::ptr::null_mut() }
    }
}

/// `struct sigevent`'s first union: a pulse names its connection here.
#[repr(C)]
#[derive(Clone, Copy)]
pub union SigevUn1 {
    pub coid: c_int,
    pub ptr: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SigevCodePriority {
    pub code: i16,
    pub priority: i16,
}

/// `struct sigevent`'s second union: a pulse's code and priority.
#[repr(C)]
#[derive(Clone, Copy)]
pub union SigevUn2 {
    pub st: SigevCodePriority,
    pub ptr: *mut c_void,
}

/// `struct sigevent`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SigEvent {
    pub notify: c_int,
    pub un1: SigevUn1,
    pub value: *mut c_void,
    pub un2: SigevUn2,
}

impl SigEvent {
    /// `SIGEV_PULSE_INIT(ev, coid, priority, code, value)`.
    pub fn pulse(coid: c_int, priority: i16, code: i16, value: *mut c_void) -> Self {
        let mut un1 = SigevUn1 { ptr: std::ptr::null_mut() };
        un1.coid = coid;
        let mut un2 = SigevUn2 { ptr: std::ptr::null_mut() };
        un2.st = SigevCodePriority { code, priority };
        SigEvent { notify: SIGEV_PULSE, un1, value, un2 }
    }
}

/// `struct timespec`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Timespec {
    pub sec: i64,
    pub nsec: c_long,
}

impl Timespec {
    pub fn of(d: std::time::Duration) -> Self {
        Timespec { sec: i64::try_from(d.as_secs()).unwrap_or(i64::MAX), nsec: c_long::from(d.subsec_nanos()) }
    }
}

/// `struct itimerspec`: on QNX the first expiry comes before the interval.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Itimerspec {
    pub value: Timespec,
    pub interval: Timespec,
}

/// `struct pollfd`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PollFd {
    pub fd: c_int,
    pub events: i16,
    pub revents: i16,
}

/// `message_context_t` stays behind a raw pointer, as the resource context does.
pub type PulseHandler = unsafe extern "C" fn(ctp: *mut c_void, code: c_int, flags: c_uint, handle: *mut c_void) -> c_int;

const DCMD_MISC: u32 = 0x05;
const DEVDIR_TO: u32 = 0x8000_0000;
const DEVDIR_TOFROM: u32 = 0xC000_0000;

/// `__DIOT` and `__DIOTF`: the data size, class and command packed with the
/// direction bits.
const fn dcmd(dir: u32, cmd: u32, size: usize) -> c_int {
    (((size as u32) << 16) + (DCMD_MISC << 8) + cmd + dir).cast_signed()
}

pub const DCMD_SPI_SET_CONFIG: c_int = dcmd(DEVDIR_TO, 0x11, size_of::<SpiCfg>());
pub const DCMD_SPI_DATA_XCHNG: c_int = dcmd(DEVDIR_TOFROM, 0x14, size_of::<SpiXchng>());

unsafe extern "C" {
    pub fn dispatch_create() -> Dispatch;
    pub fn dispatch_context_alloc(dpp: Dispatch) -> Ctp;
    pub fn dispatch_block(ctp: Ctp) -> Ctp;
    pub fn dispatch_handler(ctp: Ctp) -> c_int;
    pub fn resmgr_attach(
        dpp: Dispatch,
        attr: *mut ResmgrAttr,
        path: *const c_char,
        file_type: c_int,
        flags: c_uint,
        connect_funcs: *const ConnectFuncs,
        io_funcs: *const IoFuncs,
        handle: *mut c_void,
    ) -> c_int;
    pub fn iofunc_func_init(nconnect: c_uint, connect: *mut ConnectFuncs, nio: c_uint, io: *mut IoFuncs);
    /// `iofunc_attr_init` in C is a macro over this, passing the structure's size.
    pub fn iofunc_attr_init_sized(attr: *mut IofuncAttr, mode: u32, dattr: *mut IofuncAttr, info: *mut c_void, size: usize);
    pub fn iofunc_read_verify(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void, nonblock: *mut c_int) -> c_int;
    pub fn iofunc_write_verify(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void, nonblock: *mut c_int) -> c_int;
    /// Copies `size` bytes of the client's message from `offset`, from the
    /// receive buffer or, past its end, from the client.
    pub fn resmgr_msgget(ctp: Ctp, msg: *mut c_void, size: usize, offset: usize) -> isize;
    pub fn iofunc_close_ocb_default(ctp: Ctp, reserved: *mut c_void, ocb: *mut c_void) -> c_int;
    pub fn resmgr_msgwrite(ctp: Ctp, msg: *const c_void, size: usize, offset: usize) -> isize;
    pub fn iofunc_devctl_default(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int;
    pub fn iofunc_notify(ctp: Ctp, msg: *mut c_void, nop: *mut IofuncNotify, trig: c_int, notifycnts: *const c_int, armed: *mut c_int) -> c_int;
    pub fn iofunc_notify_trigger(nop: *mut IofuncNotify, cnt: c_int, index: c_int);
    pub fn iofunc_notify_remove(ctp: Ctp, nop: *mut IofuncNotify);
    /// Locks a path's attribute block, the lock the library holds around each
    /// I/O request to the path. It counts: a thread holding it may take it
    /// again, and must release it as many times. Returns EOK or an errno value.
    pub fn iofunc_mmap_ext(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void, attr: *mut IofuncAttr, flags: u32, stat: *const c_void) -> c_int;
    pub fn shm_open(name: *const c_char, oflag: c_int, mode: u32) -> c_int;
    pub fn ftruncate(fd: c_int, len: i64) -> c_int;
    pub fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
    pub fn munmap(addr: *mut c_void, len: usize) -> c_int;
    pub fn close(fd: c_int) -> c_int;
    pub fn iofunc_attr_lock(attr: *mut IofuncAttr) -> c_int;
    pub fn iofunc_attr_unlock(attr: *mut IofuncAttr) -> c_int;
    pub fn pulse_attach(dpp: Dispatch, flags: c_int, code: c_int, func: PulseHandler, handle: *mut c_void) -> c_int;
    pub fn message_connect(dpp: Dispatch, flags: c_int) -> c_int;
    pub fn timer_create(clock: c_int, evp: *mut SigEvent, timerid: *mut c_int) -> c_int;
    pub fn pthread_self() -> PthreadT;
    /// Returns EOK or an errno value; it does not set `errno`.
    pub fn pthread_setschedprio(thread: PthreadT, prio: c_int) -> c_int;
    /// Sends a pulse on a connection; a priority of -1 is the caller's.
    pub fn MsgSendPulse(coid: c_int, priority: c_int, code: c_int, value: c_int) -> c_int;
    pub fn timer_settime(timerid: c_int, flags: c_int, value: *const Itimerspec, ovalue: *mut Itimerspec) -> c_int;
    pub fn poll(fds: *mut PollFd, nfds: c_uint, timeout_ms: c_int) -> c_int;
    /// Returns EOK or an errno value; it does not set `errno`.
    pub fn devctl(fd: c_int, dcmd: c_int, data: *mut c_void, nbytes: usize, info: *mut c_int) -> c_int;
}

/// Writes `value` at `offset` bytes into the block `base` points to.
///
/// # Safety
/// `base + offset` must be inside the block and hold a `T` at that C offset.
pub unsafe fn put<T>(base: *mut c_void, offset: usize, value: T) {
    unsafe { base.cast::<u8>().add(offset).cast::<T>().write_unaligned(value) }
}

/// Reads the `T` at `offset` bytes into the block `base` points to.
///
/// # Safety
/// As for [`put`].
pub unsafe fn get<T: Copy>(base: *const c_void, offset: usize) -> T {
    unsafe { base.cast::<u8>().add(offset).cast::<T>().read_unaligned() }
}

/// `_IO_SET_READ_NBYTES(ctp, n)`: the status the reply carries.
///
/// # Safety
/// `ctp` must be the context the handler was called with.
pub unsafe fn set_status(ctp: Ctp, n: c_long) {
    unsafe { put(ctp, RESMGR_CONTEXT_STATUS, n) }
}
