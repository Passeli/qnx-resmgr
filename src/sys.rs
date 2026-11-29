//! The parts of the QNX 8.0 C API this crate calls, declared by hand: the
//! resource-manager library and the I2C master's devctl commands. Structures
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
pub const IOFUNC_ATTR_NBYTES: usize = 56; // off_t
pub const IOFUNC_OCB_ATTR: usize = 0; // iofunc_attr_t *
pub const IOFUNC_OCB_OFFSET: usize = 16; // off_t
pub const RESMGR_CONTEXT_STATUS: usize = 112; // long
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
pub const EFBIG: c_int = 27;
pub const ENOSYS: c_int = 89;

/// `resmgr_context_t`, `dispatch_t` and the message unions stay behind raw
/// pointers: Rust never owns or sizes them.
pub type Ctp = *mut c_void;
pub type Dispatch = *mut c_void;

/// The shape of the I/O handlers this crate installs: read, write and close_ocb
/// all take the context, one pointer and the open control block.
pub type IoHandler = unsafe extern "C" fn(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int;

/// `i2c_addr_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct I2cAddr {
    pub addr: u32,
    pub fmt: u32,
}

/// `i2c_send_t`: the header of DCMD_I2C_SEND; the bytes to send follow it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct I2cSend {
    pub slave: I2cAddr,
    pub len: u32,
    pub stop: u32,
}

/// `i2c_sendrecv_t`: the header of DCMD_I2C_SENDRECV. The bytes to send follow
/// it, and the driver writes the bytes received over them.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct I2cSendRecv {
    pub slave: I2cAddr,
    pub send_len: u32,
    pub recv_len: u32,
    pub stop: u32,
}

pub const I2C_ADDRFMT_7BIT: u32 = 0x0002;

const DCMD_MISC: u32 = 0x05;
const DEVDIR_TO: u32 = 0x8000_0000;
const DEVDIR_TOFROM: u32 = 0xC000_0000;

/// `__DIOT` and `__DIOTF`: the data size, class and command packed with the
/// direction bits.
const fn dcmd(dir: u32, cmd: u32, size: usize) -> c_int {
    (((size as u32) << 16) + (DCMD_MISC << 8) + cmd + dir).cast_signed()
}

pub const DCMD_I2C_SEND: c_int = dcmd(DEVDIR_TO, 5, size_of::<I2cSend>());
pub const DCMD_I2C_SENDRECV: c_int = dcmd(DEVDIR_TOFROM, 7, size_of::<I2cSendRecv>());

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
