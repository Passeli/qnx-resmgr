//! The feasibility check: a resource manager written in Rust that serves one
//! read-only file, `/dev/hello` by default, on QNX 8.0. `cat` on it prints
//! the message. Registering a path needs the path-space ability, so it runs
//! as root.

mod sys;

use std::ffi::{CString, c_int, c_long, c_void};
use std::ptr::null_mut;

const MESSAGE: &[u8] = b"Hello from a QNX resource manager written in Rust\n";

/// The read handler: copies the part of `MESSAGE` from the open file's
/// offset, as much as the client asked for, and moves the offset on.
unsafe extern "C" fn io_read(ctp: sys::Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int {
    unsafe {
        let status = sys::iofunc_read_verify(ctp, msg, ocb, null_mut());
        if status != sys::EOK {
            return status;
        }
        let xtype: u32 = sys::get(msg, sys::IO_READ_XTYPE);
        if xtype & sys::IO_XTYPE_MASK != sys::IO_XTYPE_NONE {
            return sys::ENOSYS;
        }
        let offset: i64 = sys::get(ocb, sys::IOFUNC_OCB_OFFSET);
        let asked: u32 = sys::get(msg, sys::IO_READ_NBYTES);
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(MESSAGE.len());
        let n = (MESSAGE.len() - start).min(asked as usize);
        if n > 0 {
            sys::resmgr_msgwrite(ctp, MESSAGE[start..].as_ptr().cast(), n, 0);
            sys::put(ocb, sys::IOFUNC_OCB_OFFSET, offset + n as i64);
        }
        sys::set_status(ctp, n as c_long);
        // _RESMGR_NPARTS(0): the data went with resmgr_msgwrite; reply with the status only
        0
    }
}

/// Refuses writes. Left to the C library's defaults, a write is accepted and
/// its data dropped, and root is not stopped by the file's read-only mode.
unsafe extern "C" fn io_write(_ctp: sys::Ctp, _msg: *mut c_void, _ocb: *mut c_void) -> c_int {
    sys::ENOSYS
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/dev/hello".to_owned());
    let cpath = CString::new(path.clone()).expect("the path has no NUL byte");

    // The C library keeps pointers to these for as long as the path is attached.
    let rattr = Box::leak(Box::new(sys::ResmgrAttr::zeroed()));
    let connect = Box::leak(Box::new(sys::ConnectFuncs::zeroed()));
    let io = Box::leak(Box::new(sys::IoFuncs::zeroed()));
    let attr = Box::leak(Box::new(sys::IofuncAttr::zeroed()));

    unsafe {
        let dpp = sys::dispatch_create();
        if dpp.is_null() {
            eprintln!("hello: dispatch_create failed: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
        let rattr_p: *mut c_void = (rattr as *mut sys::ResmgrAttr).cast();
        sys::put::<u32>(rattr_p, sys::RESMGR_ATTR_NPARTS_MAX, 1);
        sys::put::<usize>(rattr_p, sys::RESMGR_ATTR_MSG_MAX_SIZE, 2048);

        sys::iofunc_func_init(sys::RESMGR_CONNECT_NFUNCS, connect, sys::RESMGR_IO_NFUNCS, io);
        let handler: sys::IoHandler = io_read;
        sys::put((io as *mut sys::IoFuncs).cast(), sys::IO_FUNCS_READ, handler);
        let refuse: sys::IoHandler = io_write;
        sys::put((io as *mut sys::IoFuncs).cast(), sys::IO_FUNCS_WRITE, refuse);

        sys::iofunc_attr_init_sized(attr, sys::S_IFNAM | 0o444, null_mut(), null_mut(), size_of::<sys::IofuncAttr>());
        sys::put::<i64>((attr as *mut sys::IofuncAttr).cast(), sys::IOFUNC_ATTR_NBYTES, MESSAGE.len() as i64);

        let id = sys::resmgr_attach(dpp, rattr, cpath.as_ptr(), sys::FTYPE_ANY, 0, connect, io, (attr as *mut sys::IofuncAttr).cast());
        if id == -1 {
            eprintln!("hello: resmgr_attach {path} failed: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
        eprintln!("hello: serving {path}");

        let mut ctp = sys::dispatch_context_alloc(dpp);
        if ctp.is_null() {
            eprintln!("hello: dispatch_context_alloc failed: {}", std::io::Error::last_os_error());
            std::process::exit(1);
        }
        loop {
            ctp = sys::dispatch_block(ctp);
            if ctp.is_null() {
                eprintln!("hello: dispatch_block failed: {}", std::io::Error::last_os_error());
                std::process::exit(1);
            }
            sys::dispatch_handler(ctp);
        }
    }
}
