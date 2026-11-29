//! Model catalogue (whisper ggml + diarization ONNX), pinned by size and SHA-256, downloaded on
//! first use into `<data_dir>/models`. Adapted from Cutword's models.rs.

use crate::download::{self, Asset};
use crate::{EngineConfig, Progress, Stage};
use anyhow::{anyhow, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub struct WhisperModel {
    pub id: &'static str,
    pub label: &'static str,
    /// whisper.cpp `--dtw` alignment-head preset
    pub dtw: &'static str,
    pub asset: Asset,
}

pub const WHISPER_MODELS: &[WhisperModel] = &[
    WhisperModel {
        id: "large-v3-turbo",
        label: "Large v3 Turbo (best, GPU recommended)",
        dtw: "large.v3.turbo",
        asset: Asset {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
            size: 1_624_555_275,
            sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        },
    },
    WhisperModel {
        id: "small",
        label: "Small (faster)",
        dtw: "small",
        asset: Asset {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
            size: 487_601_967,
            sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        },
    },
    WhisperModel {
        id: "base",
        label: "Base (fastest)",
        dtw: "base",
        asset: Asset {
            url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
            size: 147_951_465,
            sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        },
    },
];

/// pyannote/segmentation-3.0 exported to ONNX by sherpa-onnx (archive; `model.onnx` is extracted).
pub const SEGMENTATION: Asset = Asset {
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2",
    size: 6_958_444,
    sha256: "24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488",
};
pub const SEGMENTATION_FILE: &str = "pyannote-segmentation-3.0.onnx";

/// NVIDIA NeMo TitaNet-small speaker embeddings (ONNX export by sherpa-onnx). Chosen over WeSpeaker
/// ResNet34-LM, 3D-Speaker ERes2Net and CAM++ on the 3-speaker fixture: it separated the two
/// similar male voices best at the default threshold. GitHub lists no digest for this asset; the
/// SHA-256 below was computed from two independent downloads (29 Nov 2026).
pub const EMBEDDING: Asset = Asset {
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_small.onnx",
    size: 40_257_283,
    sha256: "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
};
pub const EMBEDDING_FILE: &str = "nemo_en_titanet_small.onnx";

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

pub fn whisper_model(id: &str) -> Result<&'static WhisperModel> {
    WHISPER_MODELS.iter().find(|m| m.id == id).ok_or_else(|| anyhow!("unknown model '{id}' (use large-v3-turbo, small or base)"))
}

pub fn whisper_path(data_dir: &Path, id: &str) -> PathBuf {
    models_dir(data_dir).join(format!("ggml-{id}.bin"))
}

pub fn segmentation_path(data_dir: &Path) -> PathBuf {
    models_dir(data_dir).join("diarization").join(SEGMENTATION_FILE)
}

pub fn embedding_path(data_dir: &Path) -> PathBuf {
    models_dir(data_dir).join("diarization").join(EMBEDDING_FILE)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    pub id: String,
    pub label: String,
    pub size_mb: u32,
    pub installed: bool,
}

/// Whisper models with install state (for a model picker).
pub fn list(cfg: &EngineConfig) -> Vec<ModelStatus> {
    WHISPER_MODELS
        .iter()
        .map(|m| ModelStatus {
            id: m.id.into(),
            label: m.label.into(),
            size_mb: (m.asset.size / 1_000_000) as u32,
            installed: download::present(&whisper_path(&cfg.data_dir, m.id), &m.asset),
        })
        .collect()
}

fn dl_progress<'a>(on: &'a dyn Fn(Progress), what: &'a str) -> impl Fn(u64, u64) + 'a {
    move |done, total| {
        on(Progress {
            stage: Stage::DownloadingModel,
            fraction: (done as f64 / total.max(1) as f64) as f32,
            eta_sec: None,
            message: format!("Downloading {what} - {} / {} MB", done / 1_000_000, total / 1_000_000),
        })
    }
}

pub fn ensure_whisper(cfg: &EngineConfig, id: &str, on: &dyn Fn(Progress), cancel: Option<&AtomicBool>) -> Result<PathBuf> {
    let m = whisper_model(id)?;
    let dest = whisper_path(&cfg.data_dir, id);
    if !download::present(&dest, &m.asset) {
        download::fetch(&m.asset, &dest, &dl_progress(on, &format!("speech model {id}")), cancel)?;
    }
    Ok(dest)
}

/// Segmentation + embedding models, downloaded when missing.
pub fn ensure_diarization(cfg: &EngineConfig, on: &dyn Fn(Progress), cancel: Option<&AtomicBool>) -> Result<(PathBuf, PathBuf)> {
    let seg = segmentation_path(&cfg.data_dir);
    let emb = embedding_path(&cfg.data_dir);
    if !seg.is_file() {
        let dir = seg.parent().unwrap().to_path_buf();
        let archive = dir.join("segmentation.tar.bz2");
        download::fetch(&SEGMENTATION, &archive, &dl_progress(on, "speaker segmentation model"), cancel)?;
        let staging = dir.join("segmentation.tmp");
        download::unpack(&archive, &staging)?;
        let model = download::find_file(&staging, "model.onnx").ok_or_else(|| anyhow!("model.onnx missing in segmentation archive"))?;
        std::fs::rename(model, &seg)?;
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_file(&archive);
    }
    if !download::present(&emb, &EMBEDDING) {
        download::fetch(&EMBEDDING, &emb, &dl_progress(on, "speaker embedding model"), cancel)?;
    }
    Ok((seg, emb))
}
