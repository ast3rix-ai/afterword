//! macOS system audio via ScreenCaptureKit (macOS 13+), using the `screencapturekit` crate.
//!
//! UNVERIFIED: written against screencapturekit 12.0.0 / apple-cf 0.12.0 sources on Windows; it has
//! never been compiled or run. Needs the Screen Recording permission (the OS prompts on first use;
//! the app's Info.plist should carry NSScreenCaptureUsageDescription / NSMicrophoneUsageDescription).
//! A 2x2 video stream is configured because SCStream always captures a display; frames are ignored.

use super::{Opened, Sink};
use anyhow::{anyhow, Result};
use screencapturekit::prelude::*;

const RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

struct Capture(SCStream);

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.0.stop_capture();
    }
}

pub fn open_system_audio(sink: Sink) -> Result<Opened> {
    let content = SCShareableContent::get().map_err(|e| anyhow!("screen recording permission or content unavailable: {e:?}"))?;
    let display = content.displays().into_iter().next().ok_or_else(|| anyhow!("no display found"))?;
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&[])
        .build()
        .map_err(|e| anyhow!("content filter: {e:?}"))?;
    let config = SCStreamConfiguration::new()
        .with_width(2)
        .with_height(2)
        .with_captures_audio(true)
        .with_excludes_current_process_audio(true)
        .with_sample_rate(RATE as i32)
        .with_channel_count(CHANNELS as i32);
    let mut stream = SCStream::new(&filter, &config).map_err(|e| anyhow!("SCStream: {e:?}"))?;
    stream
        .add_output_handler(
            move |buf: CMSampleBuffer, _t: SCStreamOutputType| {
                let Ok(list) = buf.audio_buffer_list() else { return };
                // ScreenCaptureKit delivers Float32 PCM, normally non-interleaved (one buffer per
                // channel); handle the interleaved single-buffer case too.
                let planes: Vec<Vec<f32>> = list
                    .iter()
                    .map(|b| b.data().chunks_exact(4).map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect())
                    .collect();
                if planes.is_empty() {
                    return;
                }
                let out: Vec<f32> = if planes.len() == 1 {
                    if list.iter().next().map(|b| b.number_channels).unwrap_or(1) as u16 == CHANNELS {
                        planes[0].clone()
                    } else {
                        planes[0].iter().flat_map(|s| [*s, *s]).collect()
                    }
                } else {
                    let n = planes.iter().map(Vec::len).min().unwrap_or(0);
                    (0..n).flat_map(|i| [planes[0][i], planes[1][i]]).collect()
                };
                sink.push(&out);
            },
            SCStreamOutputType::Audio,
        )
        .map_err(|e| anyhow!("audio handler: {e:?}"))?;
    stream.start_capture().map_err(|e| anyhow!("start system audio capture: {e:?}"))?;
    Ok(Opened { guard: Box::new(Capture(stream)), rate: RATE, channels: CHANNELS })
}
