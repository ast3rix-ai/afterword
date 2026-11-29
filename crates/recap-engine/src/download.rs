//! Verified downloads (size + SHA-256) with progress, and archive unpacking with the system tar.
//! Adapted from Cutword's models.rs / gpu.rs download loops.

use crate::sha256::Sha256;
use anyhow::{anyhow, bail, Context, Result};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// A pinned remote file.
#[derive(Clone, Copy, Debug)]
pub struct Asset {
    pub url: &'static str,
    pub size: u64,
    /// lowercase hex; empty = not pinned (size check only)
    pub sha256: &'static str,
}

fn open(url: &str) -> Result<(Box<dyn Read>, Option<u64>)> {
    if let Some(p) = url.strip_prefix("file://") {
        let f = std::fs::File::open(p).with_context(|| format!("open {p}"))?;
        let len = f.metadata().ok().map(|m| m.len());
        return Ok((Box::new(f), len));
    }
    let client = reqwest::blocking::Client::builder()
        .user_agent("recap-engine")
        .timeout(None)
        .build()?;
    let resp = client.get(url).send().with_context(|| format!("download {url}"))?;
    if !resp.status().is_success() {
        bail!("download {url}: HTTP {}", resp.status());
    }
    let len = resp.content_length();
    Ok((Box::new(resp), len))
}

/// True when `dest` exists with the pinned size (hash is checked at download time only: re-hashing
/// a 1.6 GB model on every run would cost seconds).
pub fn present(dest: &Path, asset: &Asset) -> bool {
    dest.metadata().map(|m| m.is_file() && m.len() == asset.size).unwrap_or(false)
}

/// Download `asset` to `dest` (via `dest.part`), verifying size and SHA-256. `on(done, total)` in bytes.
pub fn fetch(asset: &Asset, dest: &Path, on: &dyn Fn(u64, u64), cancel: Option<&AtomicBool>) -> Result<()> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let r = (|| -> Result<()> {
        let (mut body, len) = open(asset.url)?;
        if let Some(l) = len {
            if l != asset.size {
                bail!("{} has an unexpected size ({l} bytes, expected {})", asset.url, asset.size);
            }
        }
        let mut file = std::fs::File::create(&part)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 17];
        let mut done = 0u64;
        let mut last = 0u64;
        loop {
            if cancel.map(|c| c.load(Ordering::SeqCst)).unwrap_or(false) {
                bail!(crate::CANCELLED);
            }
            let n = body.read(&mut buf).context("download interrupted")?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            h.update(&buf[..n]);
            done += n as u64;
            if done > asset.size {
                bail!("{} is larger than expected", asset.url);
            }
            if done - last >= asset.size / 200 + 1 {
                last = done;
                on(done, asset.size);
            }
        }
        file.flush()?;
        drop(file);
        if done != asset.size {
            bail!("download incomplete ({done} of {} bytes)", asset.size);
        }
        let got = h.hex();
        if !asset.sha256.is_empty() && !got.eq_ignore_ascii_case(asset.sha256) {
            bail!("checksum mismatch for {} (got {got})", asset.url);
        }
        on(done, asset.size);
        Ok(())
    })();
    match r {
        Ok(()) => {
            std::fs::rename(&part, dest)?;
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Windows' own bsdtar reads zip and tar.bz2; a GNU tar earlier on PATH (Git Bash) cannot read zip.
pub fn system_tar() -> PathBuf {
    if cfg!(windows) {
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let t = Path::new(&sys).join("System32").join("tar.exe");
        if t.is_file() {
            return t;
        }
    }
    PathBuf::from("tar")
}

pub fn unpack(archive: &Path, into: &Path) -> Result<()> {
    let _ = std::fs::remove_dir_all(into);
    std::fs::create_dir_all(into)?;
    let out = crate::bins::command(&system_tar()).arg("-xf").arg(archive).arg("-C").arg(into).output()
        .context("could not run tar")?;
    if !out.status.success() {
        return Err(anyhow!("unpacking {} failed: {}", archive.display(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

pub fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().map(|n| n.eq_ignore_ascii_case(name)).unwrap_or(false) {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_hash_and_size() {
        let d = std::env::temp_dir().join(format!("recap-dl-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("src.bin");
        std::fs::write(&src, b"hello").unwrap();
        let url: &'static str = Box::leak(format!("file://{}", src.display()).into_boxed_str());
        let good = Asset { url, size: 5, sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" };
        let dest = d.join("out.bin");
        fetch(&good, &dest, &|_, _| {}, None).unwrap();
        assert!(present(&dest, &good));
        let bad = Asset { sha256: "00", ..good };
        let dest2 = d.join("out2.bin");
        assert!(fetch(&bad, &dest2, &|_, _| {}, None).unwrap_err().to_string().contains("checksum"));
        assert!(!dest2.exists() && !d.join("out2.bin.part").exists());
        let short = Asset { size: 6, ..good };
        assert!(fetch(&short, &dest2, &|_, _| {}, None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
