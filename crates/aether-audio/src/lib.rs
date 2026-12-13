//! Audio output, the audio master clock and producer-side DSP.

pub mod dsp;
pub mod output;
pub mod ring;

pub use dsp::Dsp;
pub use output::{AudioError, AudioOutput, OutputFormat, TARGET_BUFFER, list_devices};
