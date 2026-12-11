//! A record shared through memory: one writer stores it, any number of
//! readers copy it, and a reader never gets half of one store and half of
//! another. A served path's page ([`crate::server::Server::attach_mapped`])
//! is one; this module is only the page's format and holds no QNX calls.
//!
//! The page is a 16-byte header, then the record:
//!
//! | offset | field | |
//! |---|---|---|
//! | 0 | `magic: u32` | [`Record::MAGIC`], naming the record |
//! | 4 | `size: u32` | the record's size in bytes |
//! | 8 | `seq: u64` | twice the stores so far; odd while one is in progress |
//! | 16 | the record | |
//!
//! The writer makes `seq` odd, writes the record, then makes it even. A
//! reader copies the record between two reads of `seq` and keeps the copy
//! only if both read the same even value. Every access is atomic, so a reader
//! racing the writer is not undefined behaviour, and the fences are those of
//! Boehm's "Can seqlocks get along with programming language memory models?"
//! (2012). `include/sensor_devctl.h` declares the same page for C, with a
//! reader that does the same.

// Off QNX only the tests set up a page: the server and client do on QNX.
#![cfg_attr(not(target_os = "qnx"), allow(dead_code))]

use crate::proto::ImuSample;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicU32, AtomicU64, fence};

/// The bytes a page takes; its record starts at [`HEADER`].
pub const PAGE: usize = 4096;
/// The header's size: the record's offset in the page.
pub const HEADER: usize = 16;
/// The byte offset of the header's `seq`.
pub const SEQ: usize = 8;
/// How many times a read tries before it gives up, when every try met a store
/// in progress. A store takes well under a microsecond, so only a writer that
/// was stopped mid-store, or ended there, makes a read give up.
pub const READ_TRIES: u32 = 100;

mod private {
    pub trait Sealed {}
}

/// A record that can be shared: plain data, whole 32-bit words with no
/// padding, valid for every bit pattern. Only this crate implements it.
pub trait Record: Copy + private::Sealed {
    /// The page's first word, naming the record; a reader refuses a page with
    /// another.
    const MAGIC: u32;
}

impl private::Sealed for ImuSample {}
impl Record for ImuSample {
    /// `IMU_SHARED_MAGIC` in C: "IMU1" read as a big-endian number.
    const MAGIC: u32 = 0x494d_5531;
}

/// The words of a record.
const fn words<T: Record>() -> usize {
    const {
        assert!(size_of::<T>().is_multiple_of(4) && size_of::<T>() <= PAGE - HEADER && align_of::<T>() <= 8);
    }
    size_of::<T>() / 4
}

/// A page of memory, mapped or not, seen as a header and words.
struct Page(NonNull<u8>);

impl Page {
    fn magic(&self) -> &AtomicU32 {
        unsafe { &*self.0.as_ptr().cast::<AtomicU32>() }
    }
    fn size(&self) -> &AtomicU32 {
        unsafe { &*self.0.as_ptr().add(4).cast::<AtomicU32>() }
    }
    fn seq(&self) -> &AtomicU64 {
        unsafe { &*self.0.as_ptr().add(SEQ).cast::<AtomicU64>() }
    }
    fn word(&self, i: usize) -> &AtomicU32 {
        debug_assert!(HEADER + 4 * i < PAGE);
        unsafe { &*self.0.as_ptr().add(HEADER + 4 * i).cast::<AtomicU32>() }
    }
}

/// Stores records in a page. There is one per page: `store` takes `&mut`.
pub struct Writer<T: Record> {
    page: Page,
    _record: PhantomData<T>,
}

// SAFETY: the writer only touches the page through atomics, and the page
// outlives it (`Writer::new`'s contract).
unsafe impl<T: Record> Send for Writer<T> {}

impl<T: Record> Writer<T> {
    /// Sets up the page's header, with no record stored yet.
    ///
    /// # Safety
    /// `base` must point to [`PAGE`] writable bytes, 8-byte aligned, that stay
    /// valid as long as the writer, and no other writer may use them.
    pub(crate) unsafe fn new(base: NonNull<u8>) -> Self {
        let page = Page(base);
        page.seq().store(0, Relaxed);
        page.size().store(size_of::<T>() as u32, Relaxed);
        // the magic last, so a reader that sees it sees the rest
        page.magic().store(T::MAGIC, Release);
        Writer { page, _record: PhantomData }
    }

    /// Stores `record`; readers get it from now on.
    pub fn store(&mut self, record: &T) {
        let seq = self.page.seq().load(Relaxed);
        self.page.seq().store(seq + 1, Relaxed);
        fence(Release);
        let src = (record as *const T).cast::<u32>();
        for i in 0..words::<T>() {
            // SAFETY: T is whole words (Record), so word i is in bounds
            let w = unsafe { src.add(i).read_unaligned() };
            self.page.word(i).store(w, Relaxed);
        }
        self.page.seq().store(seq + 2, Release);
    }
}

/// Copies records out of a page.
pub struct Reader<T: Record> {
    page: Page,
    _record: PhantomData<T>,
}

// SAFETY: as for Writer; reading through atomics is safe from any thread.
unsafe impl<T: Record> Send for Reader<T> {}
unsafe impl<T: Record> Sync for Reader<T> {}

impl<T: Record> Reader<T> {
    /// A reader of the page at `base`, or None if the page's header names
    /// another record.
    ///
    /// # Safety
    /// `base` must point to [`PAGE`] readable bytes, 8-byte aligned, that stay
    /// valid as long as the reader.
    pub(crate) unsafe fn new(base: NonNull<u8>) -> Option<Self> {
        let page = Page(base);
        let ok = page.magic().load(Acquire) == T::MAGIC && page.size().load(Relaxed) == size_of::<T>() as u32;
        ok.then_some(Reader { page, _record: PhantomData })
    }

    /// The latest record, or None if none has been stored yet, or every one
    /// of [`READ_TRIES`] tries met a store in progress.
    pub fn read(&self) -> Option<T> {
        for _ in 0..READ_TRIES {
            let before = self.page.seq().load(Acquire);
            if before == 0 {
                return None;
            }
            if before % 2 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let mut out = MaybeUninit::<T>::uninit();
            let dst = out.as_mut_ptr().cast::<u32>();
            for i in 0..words::<T>() {
                // SAFETY: T is whole words, so word i is in bounds
                unsafe { dst.add(i).write_unaligned(self.page.word(i).load(Relaxed)) };
            }
            fence(Acquire);
            if self.page.seq().load(Relaxed) == before {
                // SAFETY: every word was written, and every bit pattern is a T (Record)
                return Some(unsafe { out.assume_init() });
            }
        }
        None
    }

    /// How many records have been stored. A writer that stopped storing, or
    /// whose process ended, leaves it still.
    pub fn stores(&self) -> u64 {
        self.page.seq().load(Acquire) / 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    /// A page-sized, 8-aligned block standing in for a mapping.
    struct Block(Box<[AtomicU64]>);

    impl Block {
        fn new() -> Self {
            Block((0..PAGE / 8).map(|_| AtomicU64::new(0)).collect())
        }
        fn base(&self) -> NonNull<u8> {
            NonNull::from(&self.0[0]).cast()
        }
    }

    /// A sample whose every word is `k`.
    fn every_word(k: u32) -> ImuSample {
        let i = k as i32;
        ImuSample {
            temp_mc: i,
            accel_ug: [i; 3],
            gyro_mdps: [i; 3],
            reserved: k,
            sequence: (u64::from(k) << 32) | u64::from(k),
        }
    }

    #[test]
    fn reads_nothing_until_a_store_then_the_latest() {
        let block = Block::new();
        let mut w = unsafe { Writer::<ImuSample>::new(block.base()) };
        let r = unsafe { Reader::<ImuSample>::new(block.base()) }.unwrap();
        assert_eq!(r.read(), None);
        assert_eq!(r.stores(), 0);
        w.store(&every_word(1));
        w.store(&every_word(2));
        assert_eq!(r.read(), Some(every_word(2)));
        assert_eq!(r.stores(), 2);
    }

    #[test]
    fn refuses_a_page_of_another_record() {
        let block = Block::new();
        assert!(unsafe { Reader::<ImuSample>::new(block.base()) }.is_none());
        let _w = unsafe { Writer::<ImuSample>::new(block.base()) };
        block.0[0].fetch_xor(1, Relaxed);
        assert!(unsafe { Reader::<ImuSample>::new(block.base()) }.is_none());
    }

    #[test]
    fn gives_up_on_a_store_left_in_progress() {
        let block = Block::new();
        let mut w = unsafe { Writer::<ImuSample>::new(block.base()) };
        let r = unsafe { Reader::<ImuSample>::new(block.base()) }.unwrap();
        w.store(&every_word(1));
        block.0[SEQ / 8].fetch_add(1, Relaxed);
        assert_eq!(r.read(), None);
    }

    /// One writer storing as fast as it can, three readers checking each copy
    /// is one store's: every word the same.
    #[test]
    fn never_reads_half_a_store() {
        let block = Arc::new(Block::new());
        let mut w = unsafe { Writer::<ImuSample>::new(block.base()) };
        let stop = Arc::new(AtomicBool::new(false));
        let readers: Vec<_> = (0..3)
            .map(|_| {
                let (block, stop) = (Arc::clone(&block), Arc::clone(&stop));
                std::thread::spawn(move || {
                    let r = unsafe { Reader::<ImuSample>::new(block.base()) }.unwrap();
                    let (mut reads, mut last) = (0u64, 0u32);
                    while !stop.load(Relaxed) {
                        if let Some(s) = r.read() {
                            let k = s.reserved;
                            assert_eq!(s, every_word(k), "a torn read");
                            assert!(k >= last, "went back from {last} to {k}");
                            (reads, last) = (reads + 1, k);
                        }
                    }
                    reads
                })
            })
            .collect();
        let end = Instant::now() + Duration::from_millis(300);
        let mut k = 0u32;
        while Instant::now() < end {
            k += 1;
            w.store(&every_word(k));
        }
        stop.store(true, Relaxed);
        for r in readers {
            assert!(r.join().unwrap() > 0);
        }
        assert!(k > 1000);
    }
}
