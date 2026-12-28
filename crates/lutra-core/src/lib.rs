//! `lutra-core`: 100% offline Chinese pinyin engine with pure-Rust neural reranking.

pub mod config;
pub mod dict;
pub mod engine;
pub mod lm;
pub mod pinyin;
pub mod user_dict;

pub use config::{
    sha256_hex, ConfigError, DictPackMeta, DictPackSource, InputScheme, LutraConfig, ToggleHotkey,
};
pub use dict::Dictionary;
pub use engine::{KeyOutcome, LoadedOverlay, LutraEngine};
pub use lm::{CompositeReranker, Reranker};
