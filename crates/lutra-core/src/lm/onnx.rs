//! Optional ONNX Runtime (`ort`) plugin interface for external quantized neural LMs.
//!
//! Compile `lutra-core` with `--features onnx` to enable loading external `.onnx`
//! models (e.g., an INT8-quantized 15M Chinese GPT-2 / RWKV / TinyLM).
//! By default, `lutra-core` has zero C++ dependencies and uses `CharRnnReranker`.

use std::path::PathBuf;
use thiserror::Error;

use super::Reranker;

#[derive(Debug, Clone)]
pub struct OnnxRerankerConfig {
    pub model_path: PathBuf,
    pub intra_threads: usize,
    pub max_context_chars: usize,
}

#[derive(Debug, Error)]
pub enum OnnxRerankerError {
    #[error("ONNX support is disabled at compile time; rebuild lutra-core with `--features onnx`")]
    FeatureDisabled,
    #[error("failed to load ONNX model: {0}")]
    LoadFailed(String),
}

#[cfg(feature = "onnx")]
pub struct OnnxReranker {
    session: std::sync::Mutex<ort::session::Session>,
    max_context_chars: usize,
}

#[cfg(feature = "onnx")]
impl OnnxReranker {
    pub fn load(config: OnnxRerankerConfig) -> Result<Self, OnnxRerankerError> {
        let session = ort::session::Session::builder()
            .map_err(|e| OnnxRerankerError::LoadFailed(e.to_string()))?
            .with_intra_threads(config.intra_threads.max(1))
            .map_err(|e| OnnxRerankerError::LoadFailed(e.to_string()))?
            .commit_from_file(&config.model_path)
            .map_err(|e| OnnxRerankerError::LoadFailed(e.to_string()))?;

        Ok(Self {
            session: std::sync::Mutex::new(session),
            max_context_chars: config.max_context_chars,
        })
    }
}

#[cfg(feature = "onnx")]
impl Reranker for OnnxReranker {
    fn name(&self) -> &'static str {
        "onnx-runtime-lm"
    }

    fn score(&self, context: &str, candidate: &str) -> f32 {
        // Placeholder tensor hook: map (context + candidate) into input_ids: [1, seq_len]
        // and evaluate average log-probability from output logits [1, seq_len, vocab].
        let _ = (&self.session, self.max_context_chars, context, candidate);
        0.0
    }
}

#[cfg(not(feature = "onnx"))]
pub struct OnnxReranker;

#[cfg(not(feature = "onnx"))]
impl OnnxReranker {
    pub fn load(_config: OnnxRerankerConfig) -> Result<Self, OnnxRerankerError> {
        Err(OnnxRerankerError::FeatureDisabled)
    }
}

#[cfg(not(feature = "onnx"))]
impl Reranker for OnnxReranker {
    fn name(&self) -> &'static str {
        "onnx-disabled"
    }

    fn score(&self, _context: &str, _candidate: &str) -> f32 {
        0.0
    }
}
