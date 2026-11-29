//! A resource manager whose files are [`Resource`]s: no unsafe code is needed
//! to serve one. A path is read-only unless its resource is writable; then
//! each client write reaches [`Resource::write`] whole, up to [`WRITE_MAX`]
//! bytes. A panic in a resource ends that one request with EIO, and the
//! server goes on.

use crate::content::{Resource, Snapshots};
use crate::sys;
use std::convert::Infallible;
use std::ffi::{CString, c_int, c_long, c_void};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::null_mut;

/// One attached path. `attr` comes first so that the C library's pointer to
/// the attribute block (`ocb->attr`) is also a pointer to the node.
#[repr(C)]
struct Node<R> {
    attr: sys::IofuncAttr,
    snapshots: Snapshots,
    resource: R,
}

/// The largest write a resource is given; a larger one is refused with EFBIG.
pub const WRITE_MAX: usize = 4096;

pub struct Server {
    dpp: sys::Dispatch,
}

impl Server {
    pub fn new() -> io::Result<Server> {
        let dpp = unsafe { sys::dispatch_create() };
        if dpp.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Server { dpp })
    }

    /// Serves `resource` at `path` (registering a path needs the path-space
    /// ability, so this runs as root). The path stays until the process ends.
    pub fn attach<R: Resource + 'static>(&mut self, path: &str, resource: R) -> io::Result<()> {
        let cpath = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mode = if resource.writable() { 0o644 } else { 0o444 };
        // The C library keeps pointers to these for as long as the path is attached.
        let rattr = Box::into_raw(Box::new(sys::ResmgrAttr::zeroed()));
        let connect = Box::into_raw(Box::new(sys::ConnectFuncs::zeroed()));
        let io = Box::into_raw(Box::new(sys::IoFuncs::zeroed()));
        let node = Box::into_raw(Box::new(Node { attr: sys::IofuncAttr::zeroed(), snapshots: Snapshots::default(), resource }));
        unsafe {
            sys::put::<u32>(rattr.cast(), sys::RESMGR_ATTR_NPARTS_MAX, 1);
            sys::put::<usize>(rattr.cast(), sys::RESMGR_ATTR_MSG_MAX_SIZE, 2048);
            sys::iofunc_func_init(sys::RESMGR_CONNECT_NFUNCS, connect, sys::RESMGR_IO_NFUNCS, io);
            let read: sys::IoHandler = io_read::<R>;
            let write: sys::IoHandler = io_write::<R>;
            let close: sys::IoHandler = io_close_ocb::<R>;
            sys::put(io.cast(), sys::IO_FUNCS_READ, read);
            sys::put(io.cast(), sys::IO_FUNCS_WRITE, write);
            sys::put(io.cast(), sys::IO_FUNCS_CLOSE_OCB, close);
            let attr = &raw mut (*node).attr;
            sys::iofunc_attr_init_sized(attr, sys::S_IFNAM | mode, null_mut(), null_mut(), size_of::<sys::IofuncAttr>());
            if sys::resmgr_attach(self.dpp, rattr, cpath.as_ptr(), sys::FTYPE_ANY, 0, connect, io, attr.cast()) == -1 {
                let err = io::Error::last_os_error();
                drop(Box::from_raw(node));
                drop(Box::from_raw(io));
                drop(Box::from_raw(connect));
                drop(Box::from_raw(rattr));
                return Err(err);
            }
        }
        Ok(())
    }

    /// Answers requests on every attached path, one at a time, until a
    /// dispatch call fails.
    pub fn run(self) -> io::Result<Infallible> {
        unsafe {
            let mut ctp = sys::dispatch_context_alloc(self.dpp);
            if ctp.is_null() {
                return Err(io::Error::last_os_error());
            }
            loop {
                ctp = sys::dispatch_block(ctp);
                if ctp.is_null() {
                    return Err(io::Error::last_os_error());
                }
                sys::dispatch_handler(ctp);
            }
        }
    }
}

/// The errno a client sees for `e`: its own code if it carries one (a QNX
/// call's), else one for its kind.
fn errno(e: &io::Error) -> c_int {
    e.raw_os_error().unwrap_or(match e.kind() {
        io::ErrorKind::Unsupported => sys::ENOSYS,
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => sys::EINVAL,
        _ => sys::EIO,
    })
}

/// Runs a handler body, turning a panic into EIO for this request.
fn guard(body: impl FnOnce() -> c_int) -> c_int {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(sys::EIO)
}

/// Copies the part of the open's snapshot from its offset, as much as the
/// client asked for, and moves the offset on.
unsafe extern "C" fn io_read<R: Resource>(ctp: sys::Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int {
    guard(|| unsafe {
        let status = sys::iofunc_read_verify(ctp, msg, ocb, null_mut());
        if status != sys::EOK {
            return status;
        }
        let xtype: u32 = sys::get(msg, sys::IO_READ_XTYPE);
        if xtype & sys::IO_XTYPE_MASK != sys::IO_XTYPE_NONE {
            return sys::ENOSYS;
        }
        let node = &mut *sys::get::<*mut Node<R>>(ocb, sys::IOFUNC_OCB_ATTR);
        let Ok(offset) = u64::try_from(sys::get::<i64>(ocb, sys::IOFUNC_OCB_OFFSET)) else {
            return sys::EINVAL;
        };
        let asked: u32 = sys::get(msg, sys::IO_READ_NBYTES);
        let Node { attr, snapshots, resource } = node;
        let (chunk, total) = match snapshots.read(ocb.addr(), offset, asked as usize, || resource.content()) {
            Ok(r) => r,
            Err(e) => return errno(&e),
        };
        // the size `ls -l` and stat show is the snapshot read last
        sys::put::<i64>((attr as *mut sys::IofuncAttr).cast(), sys::IOFUNC_ATTR_NBYTES, total as i64);
        let n = chunk.len();
        if n > 0 && sys::resmgr_msgwrite(ctp, chunk.as_ptr().cast(), n, 0) == -1 {
            return errno(&io::Error::last_os_error());
        }
        sys::put(ocb, sys::IOFUNC_OCB_OFFSET, (offset + n as u64) as i64);
        sys::set_status(ctp, n as c_long);
        // _RESMGR_NPARTS(0): the data went with resmgr_msgwrite; reply with the status only
        0
    })
}

/// Hands a client's write to the resource whole, or refuses it. A resource
/// that is not writable refuses every write: left to the C library's
/// defaults, a write is accepted and its data dropped, and root is not stopped
/// by the file's read-only mode.
unsafe extern "C" fn io_write<R: Resource>(ctp: sys::Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int {
    guard(|| unsafe {
        let node = &mut *sys::get::<*mut Node<R>>(ocb, sys::IOFUNC_OCB_ATTR);
        if !node.resource.writable() {
            return sys::ENOSYS;
        }
        let status = sys::iofunc_write_verify(ctp, msg, ocb, null_mut());
        if status != sys::EOK {
            return status;
        }
        let xtype: u32 = sys::get(msg, sys::IO_WRITE_XTYPE);
        if xtype & sys::IO_XTYPE_MASK != sys::IO_XTYPE_NONE {
            return sys::ENOSYS;
        }
        let nbytes = sys::get::<u32>(msg, sys::IO_WRITE_NBYTES) as usize;
        if nbytes > WRITE_MAX {
            return sys::EFBIG;
        }
        let mut data = vec![0u8; nbytes];
        let got = sys::resmgr_msgget(ctp, data.as_mut_ptr().cast(), nbytes, sys::IO_WRITE_HEADER);
        if got == -1 {
            return errno(&io::Error::last_os_error());
        }
        if usize::try_from(got) != Ok(nbytes) {
            return sys::EIO;
        }
        if let Err(e) = node.resource.write(&data) {
            return errno(&e);
        }
        sys::set_status(ctp, nbytes as c_long);
        0
    })
}

/// Drops the open's snapshot, then lets the C library close it.
unsafe extern "C" fn io_close_ocb<R: Resource>(ctp: sys::Ctp, reserved: *mut c_void, ocb: *mut c_void) -> c_int {
    unsafe {
        let node = sys::get::<*mut Node<R>>(ocb, sys::IOFUNC_OCB_ATTR);
        let _ = catch_unwind(AssertUnwindSafe(|| (*node).snapshots.close(ocb.addr())));
        sys::iofunc_close_ocb_default(ctp, reserved, ocb)
    }
}
