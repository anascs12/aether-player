//! A bounded single-producer/single-consumer ring of interleaved `f32`
//! samples built only from atomics (no `unsafe`).
//!
//! Positions are monotonically increasing *frame* counters (one frame = one
//! sample per channel); storage indexes are taken modulo the capacity. The
//! producer owns `write`, the consumer owns `read`; `flush_to` lets the
//! producer discard everything written so far without touching `read`.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[derive(Debug)]
pub struct SampleRing {
    data: Box<[AtomicU32]>,
    channels: usize,
    capacity_frames: u64,
    write: AtomicU64,
    read: AtomicU64,
    flush_to: AtomicU64,
}

impl SampleRing {
    pub fn new(capacity_frames: usize, channels: usize) -> Self {
        let channels = channels.max(1);
        let capacity_frames = capacity_frames.max(1);
        let data = (0..capacity_frames * channels)
            .map(|_| AtomicU32::new(0))
            .collect();
        Self {
            data,
            channels,
            capacity_frames: capacity_frames as u64,
            write: AtomicU64::new(0),
            read: AtomicU64::new(0),
            flush_to: AtomicU64::new(0),
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn capacity_frames(&self) -> usize {
        self.capacity_frames as usize
    }

    /// Total frames ever written.
    pub fn written(&self) -> u64 {
        self.write.load(Ordering::Acquire)
    }
    /// Total frames consumed (played or flushed).
    pub fn consumed(&self) -> u64 {
        self.read
            .load(Ordering::Acquire)
            .max(self.flush_to.load(Ordering::Acquire))
    }
    pub fn buffered_frames(&self) -> usize {
        self.written().saturating_sub(self.consumed()) as usize
    }
    pub fn free_frames(&self) -> usize {
        self.capacity_frames as usize - self.buffered_frames().min(self.capacity_frames as usize)
    }

    /// Producer: appends as many whole frames of `samples` as fit; returns frames written.
    pub fn push(&self, samples: &[f32]) -> usize {
        let frames = (samples.len() / self.channels).min(self.free_frames());
        let w = self.write.load(Ordering::Relaxed);
        let ch = self.channels as u64;
        for f in 0..frames as u64 {
            let base = (((w + f) % self.capacity_frames) * ch) as usize;
            for c in 0..self.channels {
                self.data[base + c].store(
                    samples[f as usize * self.channels + c].to_bits(),
                    Ordering::Relaxed,
                );
            }
        }
        self.write.store(w + frames as u64, Ordering::Release);
        frames
    }

    /// Producer: discards all buffered audio.
    pub fn flush(&self) {
        let w = self.write.load(Ordering::Relaxed);
        self.flush_to.store(w, Ordering::Release);
    }

    /// Frame counter of the last flush: frames before it belong to discarded
    /// audio.
    pub fn flushed_at(&self) -> u64 {
        self.flush_to.load(Ordering::Acquire)
    }

    /// Consumer: pops up to `out.len() / channels` frames; returns frames read.
    /// `start` receives the frame counter of the first popped frame.
    pub fn pop(&self, out: &mut [f32], start: &mut u64) -> usize {
        let mut r = self.read.load(Ordering::Relaxed);
        let ft = self.flush_to.load(Ordering::Acquire);
        if ft > r {
            r = ft;
        }
        let w = self.write.load(Ordering::Acquire);
        let frames = ((w - r) as usize).min(out.len() / self.channels);
        let ch = self.channels as u64;
        for f in 0..frames as u64 {
            let base = (((r + f) % self.capacity_frames) * ch) as usize;
            for c in 0..self.channels {
                out[f as usize * self.channels + c] =
                    f32::from_bits(self.data[base + c].load(Ordering::Relaxed));
            }
        }
        *start = r;
        self.read.store(r + frames as u64, Ordering::Release);
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn push_pop_wraps_and_bounds() {
        let r = SampleRing::new(4, 2);
        assert_eq!(r.push(&[1.0, 1.5, 2.0, 2.5, 3.0, 3.5]), 3);
        assert_eq!(r.free_frames(), 1);
        assert_eq!(r.push(&[4.0, 4.5, 5.0, 5.5]), 1, "only one frame fits");
        let mut out = [0.0; 4];
        let mut start = 0;
        assert_eq!(r.pop(&mut out, &mut start), 2);
        assert_eq!(out, [1.0, 1.5, 2.0, 2.5]);
        assert_eq!(start, 0);
        assert_eq!(r.push(&[6.0, 6.5, 7.0, 7.5]), 2);
        let mut out = [0.0; 8];
        assert_eq!(r.pop(&mut out, &mut start), 4);
        assert_eq!(start, 2);
        assert_eq!(&out[..8], &[3.0, 3.5, 4.0, 4.5, 6.0, 6.5, 7.0, 7.5]);
    }

    #[test]
    fn flush_discards_only_old_data() {
        let r = SampleRing::new(8, 1);
        r.push(&[1.0, 2.0, 3.0]);
        r.flush();
        r.push(&[9.0]);
        let mut out = [0.0; 8];
        let mut start = 0;
        assert_eq!(r.pop(&mut out, &mut start), 1);
        assert_eq!(out[0], 9.0);
        assert_eq!(start, 3);
        assert_eq!(r.buffered_frames(), 0);
    }

    #[test]
    fn concurrent_producer_consumer_preserve_order() {
        let r = Arc::new(SampleRing::new(64, 1));
        let p = Arc::clone(&r);
        let t = std::thread::spawn(move || {
            let mut next = 0u32;
            while next < 100_000 {
                let chunk: Vec<f32> = (next..(next + 17).min(100_000)).map(|v| v as f32).collect();
                let n = p.push(&chunk);
                next += n as u32;
                if n == 0 {
                    std::thread::yield_now();
                }
            }
        });
        let mut expect = 0u32;
        let mut buf = [0.0f32; 23];
        let mut start = 0;
        while expect < 100_000 {
            let n = r.pop(&mut buf, &mut start);
            for v in &buf[..n] {
                assert_eq!(*v, expect as f32);
                expect += 1;
            }
            if n == 0 {
                std::thread::yield_now();
            }
        }
        t.join().unwrap();
    }
}
