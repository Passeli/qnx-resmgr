//! What a served file holds, and how reads walk through it. This part has no
//! QNX calls, so it is tested on any host.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io;

/// A file's content source. `content` is asked when a client reads an open
/// file from offset 0 (or reads it for the first time at any offset); later
/// reads of the same open continue through that snapshot, so a value that
/// changes between reads never tears across two of them.
pub trait Resource {
    fn content(&mut self) -> io::Result<Vec<u8>>;

    /// Whether clients may write the file. A resource that takes writes says
    /// so here and implements [`Resource::write`].
    fn writable(&self) -> bool {
        false
    }

    /// One client write, whole: each write call a client makes arrives as one
    /// `data`, the way a setting file takes one value at a time. The offset is
    /// not used. An error refuses the write and the client sees it.
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        let _ = data;
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    /// A devctl command a client sent: `input` is the data it carried to the
    /// driver (empty for a command that only fetches), and the returned bytes
    /// go back as the command's data. The C library's generic commands are
    /// answered before this is asked. The default knows no command: an
    /// `Unsupported` error reaches the client as ENOTTY.
    fn devctl(&mut self, dcmd: i32, input: &[u8]) -> io::Result<Vec<u8>> {
        let _ = (dcmd, input);
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// The snapshot of each open file, keyed by its open control block.
#[derive(Default)]
pub struct Snapshots {
    open: HashMap<usize, Vec<u8>>,
}

impl Snapshots {
    /// The bytes of `key`'s snapshot from `offset`, at most `asked` of them, and
    /// the snapshot's whole length. A read at offset 0, or the first read of an
    /// open, takes a new snapshot with `take`; if `take` fails nothing is kept.
    pub fn read(
        &mut self,
        key: usize,
        offset: u64,
        asked: usize,
        take: impl FnOnce() -> io::Result<Vec<u8>>,
    ) -> io::Result<(&[u8], usize)> {
        let content = match self.open.entry(key) {
            Entry::Occupied(mut e) => {
                if offset == 0 {
                    e.insert(take()?);
                }
                e.into_mut()
            }
            Entry::Vacant(e) => e.insert(take()?),
        };
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(content.len());
        let n = (content.len() - start).min(asked);
        Ok((&content[start..start + n], content.len()))
    }

    /// Forgets `key`'s snapshot; the open it belonged to is closed.
    pub fn close(&mut self, key: usize) {
        self.open.remove(&key);
    }

    /// How many opens hold a snapshot.
    pub fn len(&self) -> usize {
        self.open.len()
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter() -> impl FnMut() -> io::Result<Vec<u8>> {
        let mut n = 0;
        move || {
            n += 1;
            Ok(format!("sample {n}\n").into_bytes())
        }
    }

    /// Reads `key` to its end in pieces of `size`, as a client's loop does.
    fn read_all(s: &mut Snapshots, key: usize, size: usize, take: &mut impl FnMut() -> io::Result<Vec<u8>>) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let (chunk, _) = s.read(key, out.len() as u64, size, &mut *take).unwrap();
            if chunk.is_empty() {
                return out;
            }
            out.extend_from_slice(chunk);
        }
    }

    #[test]
    fn small_reads_reassemble_one_snapshot() {
        let mut s = Snapshots::default();
        let mut take = counter();
        assert_eq!(read_all(&mut s, 1, 3, &mut take), b"sample 1\n");
        // the pieces after the first did not take new snapshots
        assert_eq!(take().unwrap(), b"sample 2\n");
    }

    #[test]
    fn reading_from_zero_again_takes_a_new_snapshot() {
        let mut s = Snapshots::default();
        let mut take = counter();
        assert_eq!(read_all(&mut s, 1, 64, &mut take), b"sample 1\n");
        assert_eq!(read_all(&mut s, 1, 64, &mut take), b"sample 2\n");
    }

    #[test]
    fn opens_keep_their_own_snapshots() {
        let mut s = Snapshots::default();
        let mut take = counter();
        let (a, _) = s.read(1, 0, 4, &mut take).unwrap();
        assert_eq!(a, b"samp");
        // another open starts meanwhile and gets the next sample
        assert_eq!(read_all(&mut s, 2, 64, &mut take), b"sample 2\n");
        // the first open goes on through its own
        let (rest, len) = s.read(1, 4, 64, &mut take).unwrap();
        assert_eq!(rest, b"le 1\n");
        assert_eq!(len, 9);
    }

    #[test]
    fn past_the_end_is_empty() {
        let mut s = Snapshots::default();
        let mut take = counter();
        s.read(1, 0, 1, &mut take).unwrap();
        let (chunk, len) = s.read(1, 1000, 64, &mut take).unwrap();
        assert!(chunk.is_empty());
        assert_eq!(len, 9);
    }

    #[test]
    fn close_forgets_the_snapshot() {
        let mut s = Snapshots::default();
        let mut take = counter();
        s.read(1, 0, 1, &mut take).unwrap();
        s.read(2, 0, 1, &mut take).unwrap();
        assert_eq!(s.len(), 2);
        s.close(1);
        assert_eq!(s.len(), 1);
        s.close(2);
        assert!(s.is_empty());
    }

    #[test]
    fn a_failed_sample_keeps_nothing() {
        let mut s = Snapshots::default();
        let err = s.read(1, 0, 64, || Err(io::Error::other("sensor gone"))).unwrap_err();
        assert_eq!(err.to_string(), "sensor gone");
        assert!(s.is_empty());
    }
}
