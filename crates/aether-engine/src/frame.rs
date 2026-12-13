//! Decoded pictures as handed to the renderer.

use aether_core::time::MediaTime;
use aether_ffmpeg::{ColorInfo, Frame, PixelLayout, Plane, Rational};

/// Colour matrix of YUV content (subset of FFmpeg's `AVColorSpace`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// Transfer characteristic relevant for display (FFmpeg `AVColorTransferCharacteristic`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// BT.709 / sRGB-like SDR gamma.
    Sdr,
    /// SMPTE ST 2084 (HDR10).
    Pq,
    /// ARIB STD-B67 (HLG).
    Hlg,
}

/// A decoded picture ready for presentation. Planes stay in their native
/// layout; the renderer converts YUV→RGB on the GPU.
#[derive(Debug)]
pub struct VideoFrame {
    pub frame: Frame,
    pub layout: PixelLayout,
    pub width: u32,
    pub height: u32,
    pub color: ColorInfo,
    pub sample_aspect_ratio: Option<Rational>,
    /// Presentation time relative to the start of the media.
    pub pts: MediaTime,
    pub duration: MediaTime,
    /// Clockwise display rotation from the container (0/90/180/270).
    pub rotation: u32,
    /// Monotonic id; changes whenever a different picture is shown.
    pub id: u64,
    pub(crate) serial: u64,
}

impl VideoFrame {
    /// Wraps a decoded frame outside of playback (stills, tests). The frame
    /// must already be in a renderer layout (not [`PixelLayout::Other`]).
    pub fn from_frame(frame: Frame, id: u64) -> Self {
        let i = frame.video_info();
        Self {
            layout: i.layout,
            width: i.width,
            height: i.height,
            color: i.color,
            sample_aspect_ratio: i.sample_aspect_ratio,
            pts: MediaTime::ZERO,
            duration: MediaTime::ZERO,
            rotation: 0,
            id,
            serial: 0,
            frame,
        }
    }

    pub fn planes(&self) -> Vec<Plane<'_>> {
        self.frame.planes()
    }

    /// Full (PC/JPEG) range rather than limited (TV) range.
    pub fn full_range(&self) -> bool {
        // AVCOL_RANGE_JPEG = 2; RGB is always full range.
        self.color.range == 2 || matches!(self.layout, PixelLayout::Yuvj420p | PixelLayout::Rgba)
    }

    /// Colour matrix, guessing from the size when the stream does not say
    /// (the same rule FFmpeg and most players use: SD → BT.601, HD → BT.709).
    pub fn matrix(&self) -> Matrix {
        match self.color.space {
            1 => Matrix::Bt709,
            5..=7 => Matrix::Bt601,
            9 | 10 => Matrix::Bt2020,
            _ if self.width >= 1280 || self.height > 576 => Matrix::Bt709,
            _ => Matrix::Bt601,
        }
    }

    pub fn transfer(&self) -> Transfer {
        match self.color.transfer {
            16 => Transfer::Pq,
            18 => Transfer::Hlg,
            _ => Transfer::Sdr,
        }
    }

    /// Wide-gamut BT.2020 primaries.
    pub fn bt2020_primaries(&self) -> bool {
        self.color.primaries == 9
    }

    /// Display aspect ratio (width / height) including the pixel aspect ratio,
    /// before rotation.
    pub fn display_aspect(&self) -> f64 {
        let sar = self
            .sample_aspect_ratio
            .filter(|r| r.num > 0 && r.den > 0)
            .map_or(1.0, |r| r.as_f64());
        if self.height == 0 {
            1.0
        } else {
            self.width as f64 * sar / self.height as f64
        }
    }

    /// Display size in square pixels after rotation.
    pub fn display_size(&self) -> (u32, u32) {
        let w = (self.height as f64 * self.display_aspect())
            .round()
            .max(1.0) as u32;
        if self.rotation % 180 == 90 {
            (self.height, w)
        } else {
            (w, self.height)
        }
    }
}
