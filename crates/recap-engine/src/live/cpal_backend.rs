//! cpal capture: microphone on every OS, and system audio on Windows via WASAPI loopback (cpal opens
//! an *output* device as an input stream with AUDCLNT_STREAMFLAGS_LOOPBACK).

use super::{Opened, Sink};
use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

struct StreamGuard(#[allow(dead_code)] cpal::Stream);
// cpal 0.18 asserts Stream: Send + Sync on every backend.

fn name_of(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| d.to_string())
}

pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices().map(|it| it.map(|d| name_of(&d)).collect()).unwrap_or_default()
}

fn build<T>(device: &cpal::Device, config: &StreamConfig, sink: Sink) -> Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let err_sink = sink.clone();
    let mut buf: Vec<f32> = Vec::new();
    let stream = device.build_input_stream::<T, _, _>(
        *config,
        move |data: &[T], _info| {
            buf.clear();
            buf.extend(data.iter().map(|s| s.to_sample::<f32>()));
            sink.push(&buf);
        },
        move |e| err_sink.error(format!("audio stream error: {e}")),
        None,
    )?;
    Ok(stream)
}

fn open(device: cpal::Device, supported: cpal::SupportedStreamConfig, sink: Sink) -> Result<Opened> {
    let config: StreamConfig = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, sink)?,
        SampleFormat::I16 => build::<i16>(&device, &config, sink)?,
        SampleFormat::I32 => build::<i32>(&device, &config, sink)?,
        SampleFormat::U16 => build::<u16>(&device, &config, sink)?,
        SampleFormat::U8 => build::<u8>(&device, &config, sink)?,
        SampleFormat::F64 => build::<f64>(&device, &config, sink)?,
        f => return Err(anyhow!("unsupported sample format {f:?}")),
    };
    stream.play().context("start audio stream")?;
    Ok(Opened { guard: Box::new(StreamGuard(stream)), rate: config.sample_rate, channels: config.channels })
}

pub fn open_mic(name: Option<&str>, sink: Sink) -> Result<Opened> {
    let host = cpal::default_host();
    let device = match name {
        Some(n) => host
            .input_devices()?
            .find(|d| name_of(d) == n)
            .ok_or_else(|| anyhow!("microphone '{n}' not found"))?,
        None => host.default_input_device().ok_or_else(|| anyhow!("no microphone found"))?,
    };
    let cfg = device.default_input_config().context("microphone config")?;
    open(device, cfg, sink)
}

/// Windows: loopback of the default render device. Delivers no packets while nothing plays;
/// the writer pads those gaps with silence.
#[cfg(windows)]
pub fn open_loopback(sink: Sink) -> Result<Opened> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or_else(|| anyhow!("no audio output device"))?;
    let cfg = device.default_output_config().context("output device config")?;
    open(device, cfg, sink)
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn open_loopback(_sink: Sink) -> Result<Opened> {
    Err(anyhow!("system audio capture is not supported on this OS yet"))
}

/// Name of the device system audio is captured from (Windows), for UI and smoke tests.
pub fn default_output_name() -> Option<String> {
    cpal::default_host().default_output_device().map(|d| name_of(&d))
}
