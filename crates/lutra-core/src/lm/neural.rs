//! Pure-Rust lightweight character-level GRU neural language model.
//!
//! Architecture:
//!   char -> Vocab ID -> Embedding(V, E) -> GRU(E, H) -> Linear(H, V) -> log_softmax
//!
//! Designed specifically for CPU-only office laptops:
//! - Zero C++ / GPU dependencies, 100% auditable Rust.
//! - Shares the encoded context hidden state across all Top-K candidates in a batch.
//! - Supports loading trained weights from a compact binary format (`LTRM` magic),
//!   and ships with a deterministic lightweight built-in model so M1 runs out of the box.

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use thiserror::Error;

use super::Reranker;

const MAGIC: &[u8; 4] = b"LTRM";

#[derive(Debug, Error)]
pub enum NeuralModelError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid model format: {0}")]
    InvalidFormat(&'static str),
}

/// Compact row-major weights for a 1-layer character GRU language model.
#[derive(Debug, Clone)]
pub struct CharRnnWeights {
    pub vocab_size: usize,
    pub embed_dim: usize,
    pub hidden_dim: usize,

    /// [vocab_size, embed_dim]
    pub embedding: Vec<f32>,

    // Update gate z_t = sigmoid(W_z x_t + U_z h_{t-1} + b_z)
    pub w_z: Vec<f32>, // [hidden_dim, embed_dim]
    pub u_z: Vec<f32>, // [hidden_dim, hidden_dim]
    pub b_z: Vec<f32>, // [hidden_dim]

    // Reset gate r_t = sigmoid(W_r x_t + U_r h_{t-1} + b_r)
    pub w_r: Vec<f32>, // [hidden_dim, embed_dim]
    pub u_r: Vec<f32>, // [hidden_dim, hidden_dim]
    pub b_r: Vec<f32>, // [hidden_dim]

    // Candidate activation h~_t = tanh(W_h x_t + U_h (r_t * h_{t-1}) + b_h)
    pub w_h: Vec<f32>, // [hidden_dim, embed_dim]
    pub u_h: Vec<f32>, // [hidden_dim, hidden_dim]
    pub b_h: Vec<f32>, // [hidden_dim]

    // Output projection logits = W_out h_t + b_out
    pub w_out: Vec<f32>, // [vocab_size, hidden_dim]
    pub b_out: Vec<f32>, // [vocab_size]
}

impl CharRnnWeights {
    /// Deterministic lightweight built-in weights (V=256, E=24, H=32, ~25K params, ~100 KB).
    ///
    /// Runs genuine GRU forward passes in sub-millisecond time on CPU and can be
    /// swapped with externally trained weights via [`Self::load_from_file`].
    pub fn builtin_lightweight() -> Self {
        let vocab_size = 256;
        let embed_dim = 24;
        let hidden_dim = 32;

        let mut seed = 0x517C_C1B7_2722_0A95u64;
        let mut next_w = |scale: f32| -> f32 {
            // xorshift64*
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            let v = seed.wrapping_mul(0x2545_F491_4F6C_DD1D);
            let unit = ((v >> 40) as f32) / ((1u32 << 24) as f32) * 2.0 - 1.0;
            unit * scale
        };

        let mut gen_vec = |len: usize, scale: f32| -> Vec<f32> {
            (0..len).map(|_| next_w(scale)).collect()
        };

        let e_scale = (1.0 / embed_dim as f32).sqrt() * 0.5;
        let h_scale = (1.0 / hidden_dim as f32).sqrt() * 0.5;

        Self {
            vocab_size,
            embed_dim,
            hidden_dim,
            embedding: gen_vec(vocab_size * embed_dim, 0.25),
            w_z: gen_vec(hidden_dim * embed_dim, e_scale),
            u_z: gen_vec(hidden_dim * hidden_dim, h_scale),
            b_z: vec![0.0; hidden_dim],
            w_r: gen_vec(hidden_dim * embed_dim, e_scale),
            u_r: gen_vec(hidden_dim * hidden_dim, h_scale),
            b_r: vec![0.0; hidden_dim],
            w_h: gen_vec(hidden_dim * embed_dim, e_scale),
            u_h: gen_vec(hidden_dim * hidden_dim, h_scale),
            b_h: vec![0.0; hidden_dim],
            w_out: gen_vec(vocab_size * hidden_dim, h_scale),
            b_out: vec![0.0; vocab_size],
        }
    }

    pub fn param_count(&self) -> usize {
        self.embedding.len()
            + self.w_z.len()
            + self.u_z.len()
            + self.b_z.len()
            + self.w_r.len()
            + self.u_r.len()
            + self.b_r.len()
            + self.w_h.len()
            + self.u_h.len()
            + self.b_h.len()
            + self.w_out.len()
            + self.b_out.len()
    }

    /// Serialize weights to a compact little-endian binary blob.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.param_count() * 4);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.vocab_size as u32).to_le_bytes());
        out.extend_from_slice(&(self.embed_dim as u32).to_le_bytes());
        out.extend_from_slice(&(self.hidden_dim as u32).to_le_bytes());

        let slices: &[&[f32]] = &[
            &self.embedding,
            &self.w_z,
            &self.u_z,
            &self.b_z,
            &self.w_r,
            &self.u_r,
            &self.b_r,
            &self.w_h,
            &self.u_h,
            &self.b_h,
            &self.w_out,
            &self.b_out,
        ];
        for s in slices {
            for &v in *s {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    /// Load weights from a binary file previously written by [`Self::to_bytes`].
    pub fn load_from_file(path: &Path) -> Result<Self, NeuralModelError> {
        let bytes = fs::read(path)?;
        Self::from_bytes(&bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, NeuralModelError> {
        if bytes.len() < 16 || &bytes[0..4] != MAGIC {
            return Err(NeuralModelError::InvalidFormat("missing LTRM header"));
        }
        let vocab_size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let embed_dim = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let hidden_dim = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;

        let mut cursor = 16usize;
        let mut take_f32s = |count: usize| -> Result<Vec<f32>, NeuralModelError> {
            let need = count
                .checked_mul(4)
                .ok_or(NeuralModelError::InvalidFormat("dimension overflow"))?;
            if cursor + need > bytes.len() {
                return Err(NeuralModelError::InvalidFormat("truncated weight payload"));
            }
            let mut v = Vec::with_capacity(count);
            for chunk in bytes[cursor..cursor + need].chunks_exact(4) {
                v.push(f32::from_le_bytes(chunk.try_into().unwrap()));
            }
            cursor += need;
            Ok(v)
        };

        Ok(Self {
            vocab_size,
            embed_dim,
            hidden_dim,
            embedding: take_f32s(vocab_size * embed_dim)?,
            w_z: take_f32s(hidden_dim * embed_dim)?,
            u_z: take_f32s(hidden_dim * hidden_dim)?,
            b_z: take_f32s(hidden_dim)?,
            w_r: take_f32s(hidden_dim * embed_dim)?,
            u_r: take_f32s(hidden_dim * hidden_dim)?,
            b_r: take_f32s(hidden_dim)?,
            w_h: take_f32s(hidden_dim * embed_dim)?,
            u_h: take_f32s(hidden_dim * hidden_dim)?,
            b_h: take_f32s(hidden_dim)?,
            w_out: take_f32s(vocab_size * hidden_dim)?,
            b_out: take_f32s(vocab_size)?,
        })
    }
}

/// Pure-Rust character-level GRU neural reranker.
pub struct CharRnnReranker {
    weights: CharRnnWeights,
    char_to_id: HashMap<char, usize>,
}

impl CharRnnReranker {
    pub fn builtin_lightweight() -> Self {
        Self::new(CharRnnWeights::builtin_lightweight(), HashMap::new())
    }

    pub fn new(weights: CharRnnWeights, char_to_id: HashMap<char, usize>) -> Self {
        Self {
            weights,
            char_to_id,
        }
    }

    pub fn weights(&self) -> &CharRnnWeights {
        &self.weights
    }

    #[inline]
    fn token_id(&self, ch: char) -> usize {
        if let Some(&id) = self.char_to_id.get(&ch) {
            if id < self.weights.vocab_size {
                return id;
            }
        }
        // Deterministic FNV-1a hash fallback into [1, vocab_size - 1] (0 reserved for BOS).
        let mut h = 2166136261u32;
        for b in (ch as u32).to_le_bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(16777619);
        }
        1 + (h as usize % (self.weights.vocab_size - 1).max(1))
    }

    /// Run a single GRU step: `h_next = gru_step(token_id, h_prev)`.
    fn gru_step(&self, token_id: usize, h_prev: &[f32], h_out: &mut [f32]) {
        let w = &self.weights;
        let e = w.embed_dim;
        let h = w.hidden_dim;
        let x = &w.embedding[token_id * e..(token_id + 1) * e];

        let mut z = vec![0.0f32; h];
        let mut r = vec![0.0f32; h];

        for i in 0..h {
            let row_e = i * e;
            let row_h = i * h;
            let mut sum_z = w.b_z[i];
            let mut sum_r = w.b_r[i];
            for j in 0..e {
                let xj = x[j];
                sum_z += w.w_z[row_e + j] * xj;
                sum_r += w.w_r[row_e + j] * xj;
            }
            for j in 0..h {
                let hj = h_prev[j];
                sum_z += w.u_z[row_h + j] * hj;
                sum_r += w.u_r[row_h + j] * hj;
            }
            z[i] = sigmoid(sum_z);
            r[i] = sigmoid(sum_r);
        }

        for i in 0..h {
            let row_e = i * e;
            let row_h = i * h;
            let mut sum_h = w.b_h[i];
            for j in 0..e {
                sum_h += w.w_h[row_e + j] * x[j];
            }
            for j in 0..h {
                sum_h += w.u_h[row_h + j] * (r[j] * h_prev[j]);
            }
            let h_tilde = sum_h.tanh();
            h_out[i] = (1.0 - z[i]) * h_prev[i] + z[i] * h_tilde;
        }
    }

    /// Compute `log_softmax(W_out * h + b_out)[target_id]`.
    fn log_prob_of(&self, h_state: &[f32], target_id: usize) -> f32 {
        let w = &self.weights;
        let v = w.vocab_size;
        let h = w.hidden_dim;

        let mut max_logit = f32::NEG_INFINITY;
        let mut target_logit = 0.0f32;
        let mut logits = Vec::with_capacity(v);

        for row in 0..v {
            let base = row * h;
            let mut acc = w.b_out[row];
            for j in 0..h {
                acc += w.w_out[base + j] * h_state[j];
            }
            if acc > max_logit {
                max_logit = acc;
            }
            if row == target_id {
                target_logit = acc;
            }
            logits.push(acc);
        }

        let sum_exp: f32 = logits.iter().map(|&l| (l - max_logit).exp()).sum();
        target_logit - (max_logit + sum_exp.ln())
    }

    /// Encode preceding context once so every candidate in the batch shares it.
    fn encode_context(&self, context: &str) -> Vec<f32> {
        let h = self.weights.hidden_dim;
        let mut state = vec![0.0f32; h];
        let mut next_state = vec![0.0f32; h];

        // Start from BOS token (0).
        self.gru_step(0, &state, &mut next_state);
        std::mem::swap(&mut state, &mut next_state);

        // Keep at most last 16 context characters for tight latency budget.
        let tail: Vec<char> = context.chars().rev().take(16).collect();
        for ch in tail.into_iter().rev() {
            let tid = self.token_id(ch);
            self.gru_step(tid, &state, &mut next_state);
            std::mem::swap(&mut state, &mut next_state);
        }
        state
    }

    fn score_from_state(&self, initial_state: &[f32], candidate: &str) -> f32 {
        if candidate.is_empty() {
            return 0.0;
        }
        let mut state = initial_state.to_vec();
        let mut next_state = vec![0.0f32; self.weights.hidden_dim];
        let mut total_log_prob = 0.0f32;
        let mut count = 0usize;

        for ch in candidate.chars() {
            let tid = self.token_id(ch);
            total_log_prob += self.log_prob_of(&state, tid);
            self.gru_step(tid, &state, &mut next_state);
            std::mem::swap(&mut state, &mut next_state);
            count += 1;
        }

        total_log_prob / (count as f32)
    }
}

impl Reranker for CharRnnReranker {
    fn name(&self) -> &'static str {
        "pure-rust-char-gru"
    }

    fn score(&self, context: &str, candidate: &str) -> f32 {
        let ctx_state = self.encode_context(context);
        self.score_from_state(&ctx_state, candidate)
    }

    fn score_batch(&self, context: &str, candidates: &[&str]) -> Vec<f32> {
        let ctx_state = self.encode_context(context);
        candidates
            .iter()
            .map(|c| self.score_from_state(&ctx_state, c))
            .collect()
    }
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_roundtrip_and_batch_matches_single() {
        let weights = CharRnnWeights::builtin_lightweight();
        let blob = weights.to_bytes();
        let loaded = CharRnnWeights::from_bytes(&blob).unwrap();
        assert_eq!(weights.param_count(), loaded.param_count());

        let reranker = CharRnnReranker::new(loaded, HashMap::new());
        let batch = reranker.score_batch("今天", &["你好", "输入法", "小水獭"]);
        assert_eq!(batch.len(), 3);
        for (score, cand) in batch.iter().zip(["你好", "输入法", "小水獭"]) {
            assert!(score.is_finite());
            assert!(*score <= 0.0);
            let single = reranker.score("今天", cand);
            assert!((score - single).abs() < 1e-5);
        }
    }
}
