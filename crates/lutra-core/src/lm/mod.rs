//! Language modeling & neural reranking abstractions.

pub mod neural;
pub mod ngram;
pub mod onnx;

/// Pluggable candidate reranker interface.
///
/// Implementations score candidate Chinese strings given optional preceding
/// context (volatile RAM only, cleared on focus loss or sensitive mode).
pub trait Reranker: Send + Sync {
    /// Name of this reranker for diagnostics and telemetry.
    fn name(&self) -> &'static str;

    /// Score a single candidate given preceding context. Higher is better (typically log-prob).
    fn score(&self, context: &str, candidate: &str) -> f32;

    /// Score a batch of candidates sharing the same context.
    /// Neural implementations override this to compute context state only once.
    fn score_batch(&self, context: &str, candidates: &[&str]) -> Vec<f32> {
        candidates
            .iter()
            .map(|c| self.score(context, c))
            .collect()
    }
}

/// Weighted linear combination of multiple rerankers (e.g., N-gram + Neural LM).
pub struct CompositeReranker {
    components: Vec<(f32, Box<dyn Reranker>)>,
}

impl CompositeReranker {
    pub fn new() -> Self {
        Self {
            components: Vec::new(),
        }
    }

    pub fn with_component(mut self, weight: f32, reranker: Box<dyn Reranker>) -> Self {
        self.components.push((weight, reranker));
        self
    }

    /// Default offline pipeline: smoothed Bigram LM + optional trained neural LM.
    ///
    /// Note: The built-in lightweight GRU ships with placeholder weights for zero-dependency
    /// smoke testing and benchmarking. It is weighted at `0.0` by default so untrained
    /// weights do not inject noise into candidate rankings. Load trained `LTRM` weights
    /// (or `--features onnx`) to enable active neural reranking.
    pub fn default_offline() -> Self {
        Self::new()
            .with_component(1.0, Box::new(ngram::NgramReranker::with_builtin()))
            .with_component(0.0, Box::new(neural::CharRnnReranker::builtin_lightweight()))
    }
}

impl Default for CompositeReranker {
    fn default() -> Self {
        Self::default_offline()
    }
}

impl Reranker for CompositeReranker {
    fn name(&self) -> &'static str {
        "composite(ngram+neural)"
    }

    fn score(&self, context: &str, candidate: &str) -> f32 {
        self.components
            .iter()
            .map(|(w, r)| w * r.score(context, candidate))
            .sum()
    }

    fn score_batch(&self, context: &str, candidates: &[&str]) -> Vec<f32> {
        let mut total = vec![0.0f32; candidates.len()];
        for (weight, reranker) in &self.components {
            let scores = reranker.score_batch(context, candidates);
            for (acc, s) in total.iter_mut().zip(scores) {
                *acc += weight * s;
            }
        }
        total
    }
}
