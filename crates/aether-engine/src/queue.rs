//! Bounded queues between the demuxer, the decoders and the presenter.
//!
//! Every item carries the *serial* of the seek generation it belongs to
//! (the technique ffplay and VLC's `es_out` use for flushing): a seek bumps
//! the session serial, clears the queues, and consumers discard any stale
//! item that slipped in concurrently. Packet queues are bounded by the
//! demuxer's backpressure check (bytes and buffered duration); the frame
//! queue has a fixed capacity and rejects frames from an old serial under
//! its own lock, so a flush can never be undone by a racing producer.

use crate::frame::VideoFrame;
use aether_core::player::TrackId;
use aether_ffmpeg::Packet;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Locks a mutex, recovering the data if another thread panicked while
/// holding it (all state guarded here stays consistent between statements).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
pub(crate) enum QItem {
    Packet {
        pkt: Packet,
        serial: u64,
        /// Which track the packet belongs to (external audio files have
        /// their own demuxer, so the stream index alone is ambiguous).
        source: TrackId,
    },
    /// The demuxer reached the end of input for this serial.
    Eof { serial: u64 },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct QueueLevel {
    pub packets: usize,
    pub bytes: usize,
    pub duration_us: i64,
    pub has_eof: bool,
}

#[derive(Debug, Default)]
struct PacketInner {
    items: VecDeque<(QItem, usize, i64)>,
    level: QueueLevel,
}

/// A packet FIFO for one decoder.
#[derive(Debug, Default)]
pub(crate) struct PacketQueue {
    inner: Mutex<PacketInner>,
    cv: Condvar,
}

impl PacketQueue {
    pub(crate) fn push(&self, item: QItem, duration_us: i64) {
        let mut g = lock(&self.inner);
        let bytes = match &item {
            QItem::Packet { pkt, .. } => pkt.size(),
            QItem::Eof { .. } => {
                g.level.has_eof = true;
                0
            }
        };
        let d = duration_us.max(0);
        g.level.packets += 1;
        g.level.bytes += bytes;
        g.level.duration_us += d;
        g.items.push_back((item, bytes, d));
        drop(g);
        self.cv.notify_one();
    }

    /// Waits up to `timeout` for an item.
    pub(crate) fn pop(&self, timeout: Duration) -> Option<QItem> {
        let mut g = lock(&self.inner);
        if g.items.is_empty() && !timeout.is_zero() {
            g = self
                .cv
                .wait_timeout(g, timeout)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let (item, bytes, d) = g.items.pop_front()?;
        g.level.packets -= 1;
        g.level.bytes -= bytes;
        g.level.duration_us -= d;
        if matches!(item, QItem::Eof { .. }) {
            g.level.has_eof = g
                .items
                .iter()
                .any(|(i, _, _)| matches!(i, QItem::Eof { .. }));
        }
        Some(item)
    }

    pub(crate) fn clear(&self) {
        let mut g = lock(&self.inner);
        g.items.clear();
        g.level = QueueLevel::default();
    }

    /// Wakes a consumer blocked in [`pop`](Self::pop) (used on shutdown).
    pub(crate) fn wake(&self) {
        self.cv.notify_all();
    }

    pub(crate) fn level(&self) -> QueueLevel {
        lock(&self.inner).level
    }
}

/// Decoded pictures waiting for presentation.
#[derive(Debug)]
pub(crate) struct FrameQueue {
    inner: Mutex<VecDeque<Arc<VideoFrame>>>,
    cv: Condvar,
    capacity: usize,
}

impl FrameQueue {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            inner: Mutex::new(VecDeque::with_capacity(capacity)),
            cv: Condvar::new(),
            capacity: capacity.max(1),
        }
    }

    /// Pushes `frame`, waiting while the queue is full. Gives up (returning
    /// `false`) when the frame's serial is no longer current or `cancel`
    /// says so; the serial is re-checked under the lock so a concurrent
    /// [`flush`](Self::flush) always wins.
    pub(crate) fn push(
        &self,
        frame: Arc<VideoFrame>,
        serial: &AtomicU64,
        cancel: impl Fn() -> bool,
    ) -> bool {
        let mut g = lock(&self.inner);
        loop {
            if frame.serial != serial.load(Ordering::Acquire) || cancel() {
                return false;
            }
            if g.len() < self.capacity {
                g.push_back(frame);
                return true;
            }
            g = self
                .cv
                .wait_timeout(g, Duration::from_millis(10))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Clones of the first two frames (current candidate and its successor).
    pub(crate) fn peek2(&self) -> (Option<Arc<VideoFrame>>, Option<Arc<VideoFrame>>) {
        let g = lock(&self.inner);
        (g.front().cloned(), g.get(1).cloned())
    }

    pub(crate) fn pop(&self) -> Option<Arc<VideoFrame>> {
        let f = lock(&self.inner).pop_front();
        self.cv.notify_all();
        f
    }

    pub(crate) fn len(&self) -> usize {
        lock(&self.inner).len()
    }

    pub(crate) fn flush(&self) {
        lock(&self.inner).clear();
        self.cv.notify_all();
    }

    pub(crate) fn wake(&self) {
        self.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_queue_accounts_levels() {
        let q = PacketQueue::default();
        let pkt = Packet::new().unwrap();
        q.push(
            QItem::Packet {
                pkt,
                serial: 1,
                source: TrackId::Embedded(0),
            },
            40_000,
        );
        q.push(QItem::Eof { serial: 1 }, 0);
        let l = q.level();
        assert_eq!((l.packets, l.duration_us, l.has_eof), (2, 40_000, true));
        assert!(matches!(
            q.pop(Duration::ZERO),
            Some(QItem::Packet { serial: 1, .. })
        ));
        assert_eq!(q.level().duration_us, 0);
        assert!(matches!(
            q.pop(Duration::ZERO),
            Some(QItem::Eof { serial: 1 })
        ));
        assert!(!q.level().has_eof);
        assert!(q.pop(Duration::from_millis(1)).is_none());
        q.push(QItem::Eof { serial: 2 }, 0);
        q.clear();
        assert_eq!(q.level(), QueueLevel::default());
    }
}
