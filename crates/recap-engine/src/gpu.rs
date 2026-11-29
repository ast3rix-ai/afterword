//! Optional NVIDIA GPU pack: the official whisper.cpp CUDA 12.4 build (pinned b5907, ~735 MB),
//! downloaded on request, checked against the GitHub-listed size and SHA-256, and unpacked into
//! `<data_dir>/gpu/whisper/`. `bins::resolve` prefers it over bundled builds. Adapted from Cutword's
//! gpu.rs. The zip carries cudart/cublas; only nvcuda.dll comes from the NVIDIA driver.

use crate::download::{self, Asset};
use crate::{EngineConfig, Progress, Stage};
use anyhow::{anyhow, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub const RELEASE: &str = "b5907";
pub const ASSET: Asset = Asset {
    url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip",
    size: 735_571_214,
    sha256: "34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039",
};
const MARKER: &str = "b5907/whisper-bin-win-cuda-12.4.0-x64.zip";

pub fn pack_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("gpu").join("whisper")
}

pub fn installed(data_dir: &Path) -> bool {
    let d = pack_dir(data_dir);
    d.join(crate::bins::exe("whisper-cli")).is_file()
        && std::fs::read_to_string(d.join(".release")).map(|s| s.trim() == MARKER).unwrap_or(false)
}

/// Whether an NVIDIA driver is present (Windows x64 only; the pack exists only there).
pub fn nvidia_present() -> bool {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return false;
    }
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    Path::new(&sys).join("System32").join("nvcuda.dll").is_file()
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GpuStatus {
    pub supported: bool,
    pub nvidia: bool,
    pub installed: bool,
    /// a bundled `whisper/` CUDA build was found (dev tree or installer), so no download is needed
    pub bundled: bool,
    pub download_mb: u32,
}

pub fn status(cfg: &EngineConfig) -> GpuStatus {
    let bundled = crate::bins::roots(cfg).iter().any(|r| r.join("whisper").join(crate::bins::exe("whisper-cli")).is_file());
    GpuStatus {
        supported: cfg!(all(windows, target_arch = "x86_64")),
        nvidia: nvidia_present(),
        installed: installed(&cfg.data_dir),
        bundled,
        download_mb: (ASSET.size / 1_000_000) as u32,
    }
}

/// Download, verify and unpack the GPU pack; failure or cancel leaves no partial pack.
pub fn install(cfg: &EngineConfig, on: &dyn Fn(Progress), cancel: &AtomicBool) -> Result<PathBuf> {
    if installed(&cfg.data_dir) {
        return Ok(pack_dir(&cfg.data_dir));
    }
    let root = cfg.data_dir.join("gpu");
    let zip = root.join("download.zip");
    let staging = root.join("unpack.tmp");
    let dest = pack_dir(&cfg.data_dir);
    let r = (|| -> Result<()> {
        download::fetch(&ASSET, &zip, &|d, t| on(Progress {
            stage: Stage::DownloadingModel,
            fraction: d as f32 / t.max(1) as f32,
            eta_sec: None,
            message: format!("Downloading GPU acceleration - {} / {} MB", d / 1_000_000, t / 1_000_000),
        }), Some(cancel))?;
        download::unpack(&zip, &staging)?;
        let cli = download::find_file(&staging, &crate::bins::exe("whisper-cli")).ok_or_else(|| anyhow!("whisper-cli missing in GPU pack"))?;
        let src = cli.parent().unwrap().to_path_buf();
        let new = dest.with_extension("new");
        let _ = std::fs::remove_dir_all(&new);
        std::fs::create_dir_all(&new)?;
        std::fs::rename(&cli, new.join(cli.file_name().unwrap()))?;
        for e in std::fs::read_dir(&src)?.flatten() {
            let p = e.path();
            if p.extension().map(|x| x.eq_ignore_ascii_case("dll")).unwrap_or(false) {
                std::fs::rename(&p, new.join(p.file_name().unwrap()))?;
            }
        }
        std::fs::write(new.join(".release"), MARKER)?;
        let _ = std::fs::remove_dir_all(&dest);
        std::fs::rename(&new, &dest)?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&zip);
    let _ = std::fs::remove_dir_all(&staging);
    r.map(|_| dest.clone()).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&dest);
    })
}

pub fn remove(cfg: &EngineConfig) -> Result<()> {
    let r = cfg.data_dir.join("gpu");
    if r.exists() {
        std::fs::remove_dir_all(r)?;
    }
    Ok(())
}
