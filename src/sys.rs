//! The parts of the QNX 8.0 resource-manager C API this crate calls, declared
//! by hand. Structures the C library fills in are opaque byte blocks of the
//! C size and alignment; the fields Rust touches are read and written at their
//! C offsets. Every size, offset and constant here is checked against the C
//! headers by `tests/layout/probe.c`, run on the target.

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
pub const IOFUNC_ATTR_NBYTES: usize = 56; // off_t
pub const IOFUNC_OCB_OFFSET: usize = 16; // off_t
pub const RESMGR_CONTEXT_STATUS: usize = 112; // long
pub const IO_READ_NBYTES: usize = 4; // uint32
pub const IO_READ_XTYPE: usize = 8; // uint32

pub const FTYPE_ANY: c_int = 0;
pub const S_IFNAM: u32 = 0o050000;
pub const IO_XTYPE_MASK: u32 = 0xff;
pub const IO_XTYPE_NONE: u32 = 0;
pub const RESMGR_CONNECT_NFUNCS: c_uint = 9;
pub const RESMGR_IO_NFUNCS: c_uint = 33;
pub const EOK: c_int = 0;
pub const ENOSYS: c_int = 89;

/// `resmgr_context_t`, `dispatch_t` and the message unions stay behind raw
/// pointers: Rust never owns or sizes them.
pub type Ctp = *mut c_void;
pub type Dispatch = *mut c_void;

pub type IoHandler = unsafe extern "C" fn(ctp: Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int;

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
    pub fn resmgr_msgwrite(ctp: Ctp, msg: *const c_void, size: usize, offset: usize) -> isize;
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
