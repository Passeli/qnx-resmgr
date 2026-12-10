//! The recent samples of a sampled driver, for clients that want every one:
//! each kept with its number, the oldest dropped first. A client asks for the
//! samples after the last number it has, so the driver keeps no state per
//! client. This part has no QNX calls, so it is tested on any host.

use std::collections::VecDeque;

pub struct History<T> {
    items: VecDeque<(u64, T)>,
    cap: usize,
}

impl<T: Clone> History<T> {
    /// A history of the last `cap` samples (at least 1).
    pub fn new(cap: usize) -> Self {
        History { items: VecDeque::with_capacity(cap.max(1)), cap: cap.max(1) }
    }

    /// Adds a sample. Numbers rise; they may skip, for samples never received.
    pub fn push(&mut self, number: u64, item: T) {
        if self.items.len() == self.cap {
            self.items.pop_front();
        }
        self.items.push_back((number, item));
    }

    /// Up to `max` samples numbered after `after`, oldest first, and how many
    /// numbers between `after` and the last of them have no sample: dropped
    /// from the history before the client asked, or never received.
    pub fn after(&self, after: u64, max: usize) -> (Vec<(u64, T)>, u64) {
        let start = self.items.partition_point(|(n, _)| *n <= after);
        let out: Vec<(u64, T)> = self.items.range(start..).take(max).cloned().collect();
        let lost = out.last().map_or(0, |(last, _)| last - after - out.len() as u64);
        (out, lost)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(v: &[(u64, char)]) -> Vec<u64> {
        v.iter().map(|(n, _)| *n).collect()
    }

    #[test]
    fn a_client_gets_what_came_after_its_last() {
        let mut h = History::new(8);
        for (n, c) in [(1, 'a'), (2, 'b'), (3, 'c')] {
            h.push(n, c);
        }
        let (got, lost) = h.after(1, 10);
        assert_eq!((numbers(&got), lost), (vec![2, 3], 0));
        assert_eq!(h.after(3, 10), (vec![], 0));
    }

    #[test]
    fn at_most_max_and_the_rest_next_time() {
        let mut h = History::new(8);
        for n in 1..=5 {
            h.push(n, 'x');
        }
        let (got, lost) = h.after(0, 2);
        assert_eq!((numbers(&got), lost), (vec![1, 2], 0));
        assert_eq!(numbers(&h.after(2, 2).0), vec![3, 4]);
    }

    #[test]
    fn a_slow_client_is_told_what_it_missed() {
        let mut h = History::new(3);
        for n in 1..=6 {
            h.push(n, 'x');
        }
        // 2 and 3 fell out of the history
        let (got, lost) = h.after(1, 10);
        assert_eq!((numbers(&got), lost), (vec![4, 5, 6], 2));
        assert_eq!(h.len(), 3);
    }

    #[test]
    fn numbers_never_received_count_as_lost() {
        let mut h = History::new(8);
        for n in [1, 2, 5, 6] {
            h.push(n, 'x');
        }
        let (got, lost) = h.after(2, 10);
        assert_eq!((numbers(&got), lost), (vec![5, 6], 2));
    }
}
