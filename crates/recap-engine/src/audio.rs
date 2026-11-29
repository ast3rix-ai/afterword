//! 16-bit PCM wav reading (streamed, so hour-long files never sit in memory as f32), 10 ms energy
//! frames, and a streaming wav writer. Energy analysis adapted from Cutword's audio.rs.

use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const HOP: f64 = 0.01; // 10 ms frames

#[derive(Clone, Copy, Debug)]
pub struct WavInfo {
    pub rate: u32,
    pub channels: u16,
    pub data_offset: u64,
    pub data_len: u64,
}

impl WavInfo {
    pub fn frames(&self) -> u64 {
        self.data_len / (2 * self.channels.max(1) as u64)
    }
    pub fn duration(&self) -> f64 {
        self.frames() as f64 / self.rate.max(1) as f64
    }
}

/// Parse a RIFF/WAVE header (16-bit PCM only).
pub fn wav_info(path: &Path) -> Result<WavInfo> {
    let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let file_len = f.metadata()?.len();
    let mut head = [0u8; 12];
    f.read_exact(&mut head)?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        bail!("{} is not a RIFF/WAVE file", path.display());
    }
    let (mut rate, mut channels, mut bits) = (16000u32, 1u16, 16u16);
    let mut pos = 12u64;
    loop {
        let mut ch = [0u8; 8];
        if f.read_exact(&mut ch).is_err() {
            bail!("wav has no data chunk");
        }
        let size = u32::from_le_bytes(ch[4..8].try_into().unwrap()) as u64;
        let body = pos + 8;
        if &ch[0..4] == b"fmt " {
            let mut fmt = vec![0u8; size.min(64) as usize];
            f.read_exact(&mut fmt)?;
            channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
            bits = u16::from_le_bytes([fmt[14], fmt[15]]);
        } else if &ch[0..4] == b"data" {
            if bits != 16 {
                bail!("expected 16-bit PCM, got {bits}-bit");
            }
            // ffmpeg writes 0xFFFFFFFF / 0 sizes when it cannot seek; trust the file length then.
            let len = if size == 0 || size == 0xFFFF_FFFF || body + size > file_len { file_len - body } else { size };
            return Ok(WavInfo { rate, channels, data_offset: body, data_len: len });
        }
        pos = body + size + (size & 1);
        f.seek(SeekFrom::Start(pos))?;
    }
}

/// Mono samples (channel 0) for frames `[from, from+count)`, as f32 in -1..1.
pub fn read_range(path: &Path, info: &WavInfo, from: u64, count: u64) -> Result<Vec<f32>> {
    let ch = info.channels.max(1) as u64;
    let from = from.min(info.frames());
    let count = count.min(info.frames() - from);
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(info.data_offset + from * 2 * ch))?;
    let mut bytes = vec![0u8; (count * 2 * ch) as usize];
    f.read_exact(&mut bytes)?;
    Ok(bytes.chunks_exact(2 * ch as usize).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect())
}

/// RMS level per 10 ms frame in dBFS, streamed from the file.
pub fn frame_db_file(path: &Path) -> Result<Vec<f32>> {
    let info = wav_info(path)?;
    let ch = info.channels.max(1) as usize;
    let hop = ((info.rate as f64) * HOP) as usize;
    let mut r = BufReader::with_capacity(1 << 16, File::open(path)?);
    r.seek(SeekFrom::Start(info.data_offset))?;
    let mut r = r.take(info.data_len);
    let mut out = Vec::with_capacity((info.frames() as usize) / hop.max(1) + 1);
    let mut buf = vec![0u8; hop.max(1) * 2 * ch];
    loop {
        let mut filled = 0;
        while filled < buf.len() {
            let n = r.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        let frames = filled / (2 * ch);
        if frames == 0 {
            break;
        }
        let e: f32 = buf[..frames * 2 * ch]
            .chunks_exact(2 * ch)
            .map(|b| {
                let s = i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0;
                s * s
            })
            .sum::<f32>()
            / frames as f32;
        out.push(10.0 * e.max(1e-10).log10());
        if filled < buf.len() {
            break;
        }
    }
    Ok(out)
}

/// Adaptive speech threshold: between the noise floor (10th pct) and speech level (90th pct).
pub fn speech_threshold(db: &[f32]) -> f32 {
    if db.is_empty() {
        return -50.0;
    }
    let mut s = db.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let floor = s[s.len() / 10];
    let speech = s[(s.len() * 9) / 10];
    (floor + 0.18 * (speech - floor)).max(floor + 6.0).min(speech - 3.0).max(-60.0)
}

/// Streaming 16-bit PCM wav writer; the header sizes are patched on `finish` (and on drop).
pub struct WavWriter {
    w: Option<BufWriter<File>>,
    data_bytes: u64,
    pub rate: u32,
    pub channels: u16,
}

impl WavWriter {
    pub fn create(path: &Path, rate: u32, channels: u16) -> Result<Self> {
        let mut w = BufWriter::with_capacity(1 << 16, File::create(path).with_context(|| format!("create {}", path.display()))?);
        let block = channels * 2;
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&channels.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * block as u32).to_le_bytes());
        h.extend_from_slice(&block.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&0u32.to_le_bytes());
        w.write_all(&h)?;
        Ok(Self { w: Some(w), data_bytes: 0, rate, channels })
    }

    /// Interleaved f32 samples, clamped to -1..1.
    pub fn write_f32(&mut self, samples: &[f32]) -> Result<()> {
        let w = self.w.as_mut().expect("writer finished");
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        w.write_all(&bytes)?;
        self.data_bytes += bytes.len() as u64;
        Ok(())
    }

    pub fn write_silence(&mut self, frames: u64) -> Result<()> {
        let w = self.w.as_mut().expect("writer finished");
        let zeros = vec![0u8; 1 << 14];
        let mut left = frames * 2 * self.channels as u64;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            w.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        self.data_bytes += frames * 2 * self.channels as u64;
        Ok(())
    }

    pub fn frames(&self) -> u64 {
        self.data_bytes / (2 * self.channels as u64)
    }

    pub fn finish(&mut self) -> Result<()> {
        if let Some(mut w) = self.w.take() {
            w.flush()?;
            let mut f = w.into_inner().map_err(|e| e.into_error())?;
            let data = self.data_bytes.min(u32::MAX as u64 - 36) as u32;
            f.seek(SeekFrom::Start(4))?;
            f.write_all(&(36 + data).to_le_bytes())?;
            f.seek(SeekFrom::Start(40))?;
            f.write_all(&data.to_le_bytes())?;
            f.flush()?;
        }
        Ok(())
    }
}

impl Drop for WavWriter {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_roundtrip_and_frames() {
        let p = std::env::temp_dir().join(format!("recap-wav-{}.wav", std::process::id()));
        let mut w = WavWriter::create(&p, 16000, 1).unwrap();
        w.write_f32(&vec![0.5; 1600]).unwrap();
        w.write_silence(1600).unwrap();
        w.finish().unwrap();
        let info = wav_info(&p).unwrap();
        assert_eq!((info.rate, info.channels, info.frames()), (16000, 1, 3200));
        let s = read_range(&p, &info, 1590, 20).unwrap();
        assert!((s[0] - 0.5).abs() < 1e-3 && s[19] == 0.0);
        let db = frame_db_file(&p).unwrap();
        assert_eq!(db.len(), 20);
        assert!(db[0] > -7.0 && db[19] < -90.0);
        let _ = std::fs::remove_file(&p);
    }
}
