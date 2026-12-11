//! A resource manager whose files are [`Resource`]s: no unsafe code is needed
//! to serve one.
//!
//! - A path is read-only unless its resource is writable; then each client
//!   write reaches [`Resource::write`] whole, up to [`WRITE_MAX`] bytes.
//! - [`Server::attach`] serves a plain file: `poll` and `select` always find
//!   it readable. [`Server::attach_live`] serves one whose content changes:
//!   it returns a [`Path`], and a client waiting in `poll` or `select` wakes
//!   when [`Path::changed`] is called and it has not read since. Any thread
//!   may hold the `Path`.
//! - [`Server::attach_mapped`] serves a live path that clients may also map,
//!   read-only, to copy a record from memory with no message: the returned
//!   [`Writer`] stores it, and a reader never gets half of one store.
//! - [`Server::every`] runs a closure at a fixed rate from a QNX timer, on the
//!   server's one thread, with each tick's lateness against the schedule.
//! - [`Server::on_wake`] runs a closure on the server's thread whenever
//!   another thread calls [`Waker::wake`]: a thread that does slow work, such
//!   as reading a sensor, wakes clients through it without holding up any
//!   request. [`set_thread_priority`] lets such a thread run above the
//!   clients.
//! - A panic in a resource or a tick ends that one request or tick, and the
//!   server goes on.

use crate::access::Access;
use crate::content::{Resource, Snapshots};
use crate::mapped::{self, Record, Writer};
use crate::pace::{Pace, Tick};
use crate::sys;
use std::collections::HashMap;
use std::convert::Infallible;
use std::ffi::{CString, c_int, c_long, c_uint, c_void};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{NonNull, null, null_mut};
use std::time::{Duration, Instant};

/// The part of a path that is the same for every resource type. `attr` comes
/// first so that the C library's pointer to the attribute block (`ocb->attr`)
/// is also a pointer to the core, and to the node it begins.
#[repr(C)]
struct NodeCore {
    attr: sys::IofuncAttr,
    /// The clients armed by `poll` or `select`, per condition (input, output,
    /// out-of-band).
    notify: [sys::IofuncNotify; 3],
    live: bool,
    /// How many times the content has changed.
    generation: u64,
    /// The generation each open last read.
    seen: HashMap<usize, u64>,
    snapshots: Snapshots,
    /// The shared-memory object a client's `mmap` maps, for a path from
    /// [`Server::attach_mapped`]; -1 for any other.
    page_fd: c_int,
}

#[repr(C)]
struct Node<R> {
    core: NodeCore,
    resource: R,
}

/// The largest write a resource is given; a larger one is refused with EFBIG.
pub const WRITE_MAX: usize = 4096;

/// A path served by [`Server::attach_live`]. Any thread may hold one and say
/// the content changed.
pub struct Path {
    core: *mut NodeCore,
}

// SAFETY: the node a Path points to is never freed once attached, and
// `changed` touches it only under the path's attribute lock, which the C
// library holds around every request to the path and `io_close_ocb` takes.
unsafe impl Send for Path {}
unsafe impl Sync for Path {}

impl Path {
    /// The content has changed: clients waiting in `poll` or `select` wake,
    /// and each open reads as unread until it reads again.
    ///
    /// This takes the path's lock, so from a thread other than the server's
    /// it may wait for the request in progress on this path to finish. Never
    /// call it holding a lock that this path's resource takes in a request:
    /// the two would wait for each other.
    pub fn changed(&self) {
        let _lock = AttrLock::new(self.core);
        unsafe {
            (*self.core).generation += 1;
            sys::iofunc_notify_trigger((&raw mut (*self.core).notify).cast(), 1, sys::IOFUNC_NOTIFY_INPUT);
        }
    }
}

/// Holds a path's attribute lock until dropped.
struct AttrLock(*mut sys::IofuncAttr);

impl AttrLock {
    fn new(core: *mut NodeCore) -> AttrLock {
        // `attr` is the core's first field
        let attr = core.cast::<sys::IofuncAttr>();
        // fails only on a lock that is not initialized, and every path's is
        let rc = unsafe { sys::iofunc_attr_lock(attr) };
        debug_assert_eq!(rc, sys::EOK);
        AttrLock(attr)
    }
}

impl Drop for AttrLock {
    fn drop(&mut self) {
        unsafe { sys::iofunc_attr_unlock(self.0) };
    }
}

struct Timer {
    pace: Pace,
    tick: Box<dyn FnMut(&Tick)>,
}

/// Runs a closure on the server's thread, from any thread: see
/// [`Server::on_wake`].
#[derive(Clone, Copy, Debug)]
pub struct Waker {
    coid: c_int,
    code: c_int,
}

impl Waker {
    /// Queues a call of the closure on the server's thread, after the request
    /// it is answering, and returns at once. The call runs at this thread's
    /// priority.
    pub fn wake(&self) -> io::Result<()> {
        if unsafe { sys::MsgSendPulse(self.coid, -1, self.code, 0) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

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

    /// Serves `resource` at `path` as a plain file (registering a path needs
    /// the path-space ability, so this runs as root). The path stays until the
    /// process ends.
    /// The path is owned by root, readable by everyone, and writable by root
    /// alone if the resource takes writes; [`Server::attach_with`] sets that.
    pub fn attach<R: Resource + 'static>(&mut self, path: &str, resource: R) -> io::Result<()> {
        let access = Access::default_for(resource.writable());
        self.attach_node(path, resource, false, access, -1).map(drop)
    }

    /// As [`Server::attach`], with the mode, owner and group given. Every open
    /// is checked against them, as a file's would be. A mode that grants
    /// writing to a resource that takes no writes is refused.
    pub fn attach_with<R: Resource + 'static>(&mut self, path: &str, resource: R, access: Access) -> io::Result<()> {
        self.attach_node(path, resource, false, access, -1).map(drop)
    }

    /// Serves `resource` at `path` as a file whose content changes; the
    /// returned [`Path`] says when it has.
    pub fn attach_live<R: Resource + 'static>(&mut self, path: &str, resource: R) -> io::Result<Path> {
        let access = Access::default_for(resource.writable());
        self.attach_node(path, resource, true, access, -1)
    }

    /// As [`Server::attach_live`], with the mode, owner and group given.
    pub fn attach_live_with<R: Resource + 'static>(&mut self, path: &str, resource: R, access: Access) -> io::Result<Path> {
        self.attach_node(path, resource, true, access, -1)
    }

    /// As [`Server::attach_live`], and a client may also map the path to read
    /// a `T` from memory, with no message: `mmap` with `PROT_READ`,
    /// `MAP_SHARED`, offset 0 and at most [`mapped::PAGE`] bytes gives the
    /// path's page, whose format [`crate::mapped`] describes. The returned
    /// [`Writer`] stores a `T` there, from any thread; readers see it at once.
    /// A mapping to write or execute is refused with EACCES, and one past the
    /// page with ENXIO; a private mapping is the client's own copy.
    ///
    /// Opening the path is checked as for any other, but a mapping, once
    /// made, stays: it outlives the client's open and the server.
    pub fn attach_mapped<R: Resource + 'static, T: Record>(&mut self, path: &str, resource: R) -> io::Result<(Path, Writer<T>)> {
        let access = Access::default_for(resource.writable());
        self.attach_mapped_with(path, resource, access)
    }

    /// As [`Server::attach_mapped`], with the mode, owner and group given.
    pub fn attach_mapped_with<R: Resource + 'static, T: Record>(&mut self, path: &str, resource: R, access: Access) -> io::Result<(Path, Writer<T>)> {
        let (fd, base) = shared_page()?;
        match self.attach_node(path, resource, true, access, fd) {
            // SAFETY: the page is PAGE writable bytes, page-aligned, never
            // unmapped, and this is its one writer
            Ok(live) => Ok((live, unsafe { Writer::new(base) })),
            Err(e) => {
                unsafe {
                    sys::munmap(base.as_ptr().cast(), mapped::PAGE);
                    sys::close(fd);
                }
                Err(e)
            }
        }
    }

    /// Attaches the path; `page_fd`, if not -1, is the object its `mmap` maps.
    fn attach_node<R: Resource + 'static>(&mut self, path: &str, resource: R, live: bool, access: Access, page_fd: c_int) -> io::Result<Path> {
        let cpath = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        access.check_for(resource.writable())?;
        let mode = access.permissions();
        // The C library keeps pointers to these for as long as the path is attached.
        let rattr = Box::into_raw(Box::new(sys::ResmgrAttr::zeroed()));
        let connect = Box::into_raw(Box::new(sys::ConnectFuncs::zeroed()));
        let io = Box::into_raw(Box::new(sys::IoFuncs::zeroed()));
        let core = NodeCore {
            attr: sys::IofuncAttr::zeroed(),
            notify: [sys::IofuncNotify::empty(), sys::IofuncNotify::empty(), sys::IofuncNotify::empty()],
            live,
            generation: 0,
            seen: HashMap::new(),
            snapshots: Snapshots::default(),
            page_fd,
        };
        let node = Box::into_raw(Box::new(Node { core, resource }));
        unsafe {
            sys::put::<u32>(rattr.cast(), sys::RESMGR_ATTR_NPARTS_MAX, 1);
            sys::put::<usize>(rattr.cast(), sys::RESMGR_ATTR_MSG_MAX_SIZE, 2048);
            // keeps the library's lock_ocb and unlock_ocb, which lock the path
            // around each request: Path is Sync because of them, so they must
            // stay even though one thread answers every request
            sys::iofunc_func_init(sys::RESMGR_CONNECT_NFUNCS, connect, sys::RESMGR_IO_NFUNCS, io);
            let read: sys::IoHandler = io_read::<R>;
            let write: sys::IoHandler = io_write::<R>;
            let close: sys::IoHandler = io_close_ocb;
            let notify: sys::IoHandler = io_notify;
            let devctl: sys::IoHandler = io_devctl::<R>;
            sys::put(io.cast(), sys::IO_FUNCS_DEVCTL, devctl);
            sys::put(io.cast(), sys::IO_FUNCS_READ, read);
            sys::put(io.cast(), sys::IO_FUNCS_WRITE, write);
            sys::put(io.cast(), sys::IO_FUNCS_CLOSE_OCB, close);
            sys::put(io.cast(), sys::IO_FUNCS_NOTIFY, notify);
            if page_fd != -1 {
                let mmap: sys::IoHandler = io_mmap;
                sys::put(io.cast(), sys::IO_FUNCS_MMAP, mmap);
            }
            let attr = &raw mut (*node).core.attr;
            sys::iofunc_attr_init_sized(attr, sys::S_IFNAM | mode, null_mut(), null_mut(), size_of::<sys::IofuncAttr>());
            sys::put::<u32>(attr.cast(), sys::IOFUNC_ATTR_UID, access.uid());
            sys::put::<u32>(attr.cast(), sys::IOFUNC_ATTR_GID, access.gid());
            if sys::resmgr_attach(self.dpp, rattr, cpath.as_ptr(), sys::FTYPE_ANY, 0, connect, io, attr.cast()) == -1 {
                let err = io::Error::last_os_error();
                drop(Box::from_raw(node));
                drop(Box::from_raw(io));
                drop(Box::from_raw(connect));
                drop(Box::from_raw(rattr));
                return Err(err);
            }
            Ok(Path { core: &raw mut (*node).core })
        }
    }

    /// Calls `tick` every `period`, from a monotonic-clock timer whose pulses
    /// arrive on the server's own channel, so a tick never runs while a
    /// request is being answered. The first tick comes one period from now.
    pub fn every(&mut self, period: Duration, tick: impl FnMut(&Tick) + 'static) -> io::Result<()> {
        if period.is_zero() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "a zero period"));
        }
        let timer = Box::into_raw(Box::new(Timer { pace: Pace::new(period, Instant::now()), tick: Box::new(tick) }));
        unsafe {
            let code = sys::pulse_attach(self.dpp, sys::MSG_FLAG_ALLOC_PULSE, 0, on_pulse, timer.cast());
            if code == -1 {
                return Err(io::Error::last_os_error());
            }
            let coid = sys::message_connect(self.dpp, sys::MSG_FLAG_SIDE_CHANNEL);
            if coid == -1 {
                return Err(io::Error::last_os_error());
            }
            let code = i16::try_from(code).map_err(|_| io::Error::other("pulse code out of range"))?;
            let mut event = sys::SigEvent::pulse(coid, sys::SIGEV_PULSE_PRIO_INHERIT, code, null_mut());
            let mut id: c_int = 0;
            if sys::timer_create(sys::CLOCK_MONOTONIC, &mut event, &mut id) == -1 {
                return Err(io::Error::last_os_error());
            }
            let every = sys::Timespec::of(period);
            (*timer).pace = Pace::new(period, Instant::now());
            if sys::timer_settime(id, 0, &sys::Itimerspec { value: every, interval: every }, null_mut()) == -1 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// Returns a [`Waker`], which any thread may use to have `f` run on the
    /// server's thread, between requests. `f` may touch what the requests
    /// touch, such as a [`Path`], with no lock.
    pub fn on_wake(&mut self, f: impl FnMut() + 'static) -> io::Result<Waker> {
        let handle: Box<Box<dyn FnMut()>> = Box::new(Box::new(f));
        let handle = Box::into_raw(handle);
        unsafe {
            let code = sys::pulse_attach(self.dpp, sys::MSG_FLAG_ALLOC_PULSE, 0, on_wake_pulse, handle.cast());
            if code == -1 {
                drop(Box::from_raw(handle));
                return Err(io::Error::last_os_error());
            }
            let coid = sys::message_connect(self.dpp, sys::MSG_FLAG_SIDE_CHANNEL);
            if coid == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(Waker { coid, code })
        }
    }

    /// Answers requests and ticks, one at a time, until a dispatch call fails.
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

/// A page of a new shared-memory object with no name, mapped to write, and
/// the object's descriptor.
fn shared_page() -> io::Result<(c_int, NonNull<u8>)> {
    unsafe {
        let fd = sys::shm_open(sys::SHM_ANON, sys::O_RDWR | sys::O_CREAT, 0o600);
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        let base = if sys::ftruncate(fd, mapped::PAGE as i64) == -1 {
            sys::MAP_FAILED
        } else {
            sys::mmap(null_mut(), mapped::PAGE, sys::PROT_READ | sys::PROT_WRITE, sys::MAP_SHARED, fd, 0)
        };
        match NonNull::new(base.cast::<u8>()) {
            Some(base) if base.as_ptr() != sys::MAP_FAILED.cast() => Ok((fd, base)),
            _ => {
                let err = io::Error::last_os_error();
                sys::close(fd);
                Err(err)
            }
        }
    }
}

/// Sets the calling thread's priority, keeping its scheduling policy. A
/// thread doing a driver's fixed-rate work can run above its clients, so
/// busy clients do not delay it. Priorities above 63 need root.
pub fn set_thread_priority(priority: u8) -> io::Result<()> {
    let rc = unsafe { sys::pthread_setschedprio(sys::pthread_self(), c_int::from(priority)) };
    if rc != sys::EOK {
        return Err(io::Error::from_raw_os_error(rc));
    }
    Ok(())
}

/// The errno a client sees for `e`: its own code if it carries one (a QNX
/// call's), else one for its kind.
fn errno(e: &io::Error) -> c_int {
    e.raw_os_error().unwrap_or(match e.kind() {
        io::ErrorKind::Unsupported => sys::ENOSYS,
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData => sys::EINVAL,
        io::ErrorKind::WouldBlock => sys::EAGAIN,
        _ => sys::EIO,
    })
}

/// Runs a handler body, turning a panic into EIO for this request.
fn guard(body: impl FnOnce() -> c_int) -> c_int {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(sys::EIO)
}

/// The core of the path `ocb` was opened on.
///
/// # Safety
/// `ocb` must be an open control block of a path this server attached.
unsafe fn core_of(ocb: *mut c_void) -> *mut NodeCore {
    unsafe { sys::get::<*mut NodeCore>(ocb, sys::IOFUNC_OCB_ATTR) }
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
        let node = &mut *core_of(ocb).cast::<Node<R>>();
        let Ok(offset) = u64::try_from(sys::get::<i64>(ocb, sys::IOFUNC_OCB_OFFSET)) else {
            return sys::EINVAL;
        };
        let asked: u32 = sys::get(msg, sys::IO_READ_NBYTES);
        let Node { core, resource } = node;
        let (chunk, total) = match core.snapshots.read(ocb.addr(), offset, asked as usize, || resource.content()) {
            Ok(r) => r,
            Err(e) => return errno(&e),
        };
        core.seen.insert(ocb.addr(), core.generation);
        // the size `ls -l` and stat show is the snapshot read last
        sys::put::<i64>((&raw mut core.attr).cast(), sys::IOFUNC_ATTR_NBYTES, total as i64);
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
        let node = &mut *core_of(ocb).cast::<Node<R>>();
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

/// A devctl command: the C library's generic commands first, then the
/// resource's. The reply's header and data are written to the client
/// together; data longer than the client's buffer is refused with EOVERFLOW.
unsafe extern "C" fn io_devctl<R: Resource>(ctp: sys::Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int {
    guard(|| unsafe {
        let status = sys::iofunc_devctl_default(ctp, msg, ocb);
        if status != sys::RESMGR_DEFAULT {
            return status;
        }
        let dcmd: i32 = sys::get(msg, sys::IO_DEVCTL_DCMD);
        let nbytes = sys::get::<u32>(msg, sys::IO_DEVCTL_NBYTES) as usize;
        if nbytes > WRITE_MAX {
            return sys::EFBIG;
        }
        let mut input = Vec::new();
        if crate::proto::sends_data(dcmd) && nbytes > 0 {
            input.resize(nbytes, 0);
            let got = sys::resmgr_msgget(ctp, input.as_mut_ptr().cast(), nbytes, sys::IO_DEVCTL_HEADER);
            if got == -1 {
                return errno(&io::Error::last_os_error());
            }
            if usize::try_from(got) != Ok(nbytes) {
                return sys::EIO;
            }
        }
        let node = &mut *core_of(ocb).cast::<Node<R>>();
        let out = match node.resource.devctl(dcmd, &input) {
            Ok(out) => out,
            Err(e) if e.kind() == io::ErrorKind::Unsupported => return sys::ENOTTY,
            Err(e) => return errno(&e),
        };
        if out.len() > nbytes {
            return sys::EOVERFLOW;
        }
        let mut reply = vec![0u8; sys::IO_DEVCTL_REPLY_HEADER];
        sys::put::<u32>(reply.as_mut_ptr().cast(), sys::IO_DEVCTL_REPLY_NBYTES, out.len() as u32);
        reply.extend_from_slice(&out);
        if sys::resmgr_msgwrite(ctp, reply.as_ptr().cast(), reply.len(), 0) == -1 {
            return errno(&io::Error::last_os_error());
        }
        sys::set_status(ctp, 0);
        0
    })
}

/// `poll` and `select`: input is ready on a plain file always, and on a live
/// one when its content changed after this open last read it. A client that
/// finds nothing ready is armed, and [`Path::changed`] wakes it.
unsafe extern "C" fn io_notify(ctp: sys::Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int {
    guard(|| unsafe {
        let core = &mut *core_of(ocb);
        let ready = !core.live || core.generation > core.seen.get(&ocb.addr()).copied().unwrap_or(0);
        let trig = if ready { sys::NOTIFY_COND_INPUT } else { 0 };
        sys::iofunc_notify(ctp, msg, (&raw mut core.notify).cast(), trig, std::ptr::null(), null_mut())
    })
}

/// `mmap` of a path from [`Server::attach_mapped`]: the memory manager maps
/// the path's own page for the client, read-only. A mapping to write or
/// execute is refused (EACCES), as is one past the page (ENXIO) or from a
/// memory manager that cannot take a server's object (ENOSYS).
unsafe extern "C" fn io_mmap(ctp: sys::Ctp, msg: *mut c_void, ocb: *mut c_void) -> c_int {
    unsafe {
        let core = core_of(ocb);
        let page_fd = (*core).page_fd;
        if page_fd == -1 {
            return sys::ENXIO;
        }
        // the extended reply has room only when the memory manager knows it
        if sys::get::<i64>(ctp, sys::RESMGR_CONTEXT_INFO_DSTMSGLEN) < sys::IO_MMAP_REPLY_EXT_SIZE as i64 {
            return sys::ENOSYS;
        }
        // the reply overwrites the message, so read it all first
        let prot = sys::get::<u32>(msg, sys::IO_MMAP_PROT);
        let required = sys::get::<u32>(msg, sys::IO_MMAP_REQUIRED_PROT);
        let offset = sys::get::<u64>(msg, sys::IO_MMAP_OFFSET);
        let len = sys::get::<u64>(msg, sys::IO_MMAP_REQUESTED_LEN);
        // a memory manager that sets bits outside PROT_MASK says in
        // required_prot what it must have; prot may ask for more
        let needs = if prot & !(sys::PROT_MASK as u32) != 0 { required } else { prot };
        if needs & (sys::PROT_WRITE | sys::PROT_EXEC) as u32 != 0 {
            return sys::EACCES;
        }
        if offset != 0 || len > mapped::PAGE as u64 {
            return sys::ENXIO;
        }
        let flags = sys::IO_MMAP_REPLY_FLAGS_USE_EXTENDED | sys::IO_MMAP_REPLY_FLAGS_SERVER_SHMEM_OBJECT;
        // the library checks the open against the mapping and sets up the
        // reply; then it names the page, to be read only
        let rc = sys::iofunc_mmap_ext(ctp, msg, ocb, core.cast(), flags, null());
        if rc > 0 {
            return rc;
        }
        sys::put::<u32>(msg, sys::IO_MMAP_REPLY_ALLOWED_PROT, sys::PROT_READ as u32);
        sys::put::<u64>(msg, sys::IO_MMAP_REPLY_OFFSET, 0);
        sys::put::<i32>(msg, sys::IO_MMAP_REPLY_FD, page_fd);
        sys::put::<u32>(msg, sys::IO_MMAP_REPLY_EXT_FLAGS, flags);
        rc
    }
}

/// Forgets the open's snapshot and what it read, drops any arming it left,
/// then lets the C library close it.
unsafe extern "C" fn io_close_ocb(ctp: sys::Ctp, reserved: *mut c_void, ocb: *mut c_void) -> c_int {
    unsafe {
        let core = core_of(ocb);
        {
            // the docs do not say whether the library holds the lock here; it
            // counts, so taking it again is safe either way
            let _lock = AttrLock::new(core);
            let _ = catch_unwind(AssertUnwindSafe(|| {
                (*core).seen.remove(&ocb.addr());
                (*core).snapshots.close(ocb.addr());
            }));
            sys::iofunc_notify_remove(ctp, (&raw mut (*core).notify).cast());
        }
        sys::iofunc_close_ocb_default(ctp, reserved, ocb)
    }
}

/// A [`Waker`]'s pulse: runs its closure.
unsafe extern "C" fn on_wake_pulse(_ctp: *mut c_void, _code: c_int, _flags: c_uint, handle: *mut c_void) -> c_int {
    unsafe {
        let f = &mut *handle.cast::<Box<dyn FnMut()>>();
        let _ = catch_unwind(AssertUnwindSafe(f));
    }
    0
}

/// A timer pulse: records the tick against the schedule and runs its closure.
unsafe extern "C" fn on_pulse(_ctp: *mut c_void, _code: c_int, _flags: c_uint, handle: *mut c_void) -> c_int {
    unsafe {
        let timer = &mut *handle.cast::<Timer>();
        let tick = timer.pace.tick(Instant::now());
        let _ = catch_unwind(AssertUnwindSafe(|| (timer.tick)(&tick)));
    }
    0
}
