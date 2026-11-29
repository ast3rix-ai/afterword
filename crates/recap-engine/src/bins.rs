//! Locates the sidecar binaries (ffmpeg, ffprobe, whisper-cli, sherpa-onnx diarization CLI).
//! Adapted from Cutword's bins.rs.
//!
//! Tool folders (`whisper/`, `whisper-cpu/`, `sherpa-onnx/`) are searched in: `EngineConfig::bin_dir`,
//! `RECAP_BIN_DIR`, next to the running exe (and its `binaries/`, `resources/binaries/`), then the dev
//! tree `crates/recap-engine/binaries` (only when the exe runs from this source tree).
//! whisper-cli candidates, in preference order: `RECAP_WHISPER` override, the downloaded GPU pack
//! (`<data_dir>/gpu/whisper`), a `whisper/` CUDA build, then the `whisper-cpu/` build.
//! ffmpeg/ffprobe: `RECAP_FFMPEG`/`RECAP_FFPROBE`, the roots above (`ffmpeg.exe` or
//! `ffmpeg-<triple>.exe`, Tauri's externalBin naming), then PATH.

use crate::EngineConfig;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug)]
pub struct Bins {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    /// Candidates in preference order (GPU build first, CPU fallback after).
    pub whisper: Vec<PathBuf>,
    /// sherpa-onnx-offline-speaker-diarization, if found in a bundled folder.
    pub diarizer: Option<PathBuf>,
}

pub fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// The compile-time `binaries/` only counts when this exe runs from the source tree
/// (`cargo test`, `cargo run`). An installed copy must never pick up a developer's folders.
fn dev_binaries() -> Option<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = manifest.parent().and_then(Path::parent).unwrap_or(manifest);
    let exe = std::env::current_exe().ok()?;
    let inside = exe.starts_with(repo)
        || std::env::var_os("CARGO_TARGET_DIR").map(|t| exe.starts_with(PathBuf::from(t))).unwrap_or(false);
    inside.then(|| manifest.join("binaries"))
}

pub fn roots(cfg: &EngineConfig) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(b) = &cfg.bin_dir {
        roots.push(b.clone());
    }
    if let Some(b) = std::env::var_os("RECAP_BIN_DIR") {
        roots.push(PathBuf::from(b));
    }
    if let Some(d) = exe_dir() {
        roots.push(d.join("binaries"));
        roots.push(d.join("resources").join("binaries"));
        roots.push(d.clone());
        // macOS bundle: Contents/MacOS/<exe> -> Contents/Resources
        roots.push(d.join("..").join("Resources").join("binaries"));
    }
    roots.extend(dev_binaries());
    roots
}

fn find_tool(roots: &[PathBuf], name: &str, env_key: &str) -> PathBuf {
    if let Ok(p) = std::env::var(env_key) {
        if Path::new(&p).is_file() {
            return PathBuf::from(p);
        }
    }
    let triple = target_triple();
    for r in roots {
        for c in [r.join(exe(name)), r.join(exe(&format!("{name}-{triple}")))] {
            if c.is_file() {
                return c;
            }
        }
    }
    PathBuf::from(exe(name)) // PATH
}

fn target_triple() -> &'static str {
    if cfg!(all(windows, target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(target_os = "macos") {
        "x86_64-apple-darwin"
    } else {
        "x86_64-unknown-linux-gnu"
    }
}

pub fn resolve(cfg: &EngineConfig) -> Bins {
    let roots = roots(cfg);
    let mut whisper = Vec::new();
    if let Ok(p) = std::env::var("RECAP_WHISPER") {
        if Path::new(&p).is_file() {
            whisper.push(PathBuf::from(p));
        }
    }
    let pack = crate::gpu::pack_dir(&cfg.data_dir);
    if crate::gpu::installed(&cfg.data_dir) {
        whisper.push(pack.join(exe("whisper-cli")));
    }
    for sub in ["whisper", "whisper-cpu"] {
        for root in &roots {
            let c = root.join(sub).join(exe("whisper-cli"));
            if c.is_file() && !whisper.contains(&c) {
                whisper.push(c);
                break;
            }
        }
    }
    if whisper.is_empty() {
        whisper.push(PathBuf::from(exe("whisper-cli")));
    }
    let diar_name = exe("sherpa-onnx-offline-speaker-diarization");
    let diarizer = std::env::var("RECAP_DIARIZER").ok().map(PathBuf::from).filter(|p| p.is_file()).or_else(|| {
        roots
            .iter()
            .map(|r| r.join("sherpa-onnx").join(&diar_name))
            .chain([
                crate::diarize::runtime_dir(&cfg.data_dir).join(&diar_name),
                crate::diarize::runtime_dir(&cfg.data_dir).join("bin").join(&diar_name),
            ])
            .find(|p| p.is_file())
    });
    Bins {
        ffmpeg: find_tool(&roots, "ffmpeg", "RECAP_FFMPEG"),
        ffprobe: find_tool(&roots, "ffprobe", "RECAP_FFPROBE"),
        whisper,
        diarizer,
    }
}

/// A `Command` that never flashes a console window on Windows.
pub fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}
