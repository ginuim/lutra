//! Persistent user configuration, dictionary pack manifest, and pure-Rust SHA-256.
//!
//! Designed to stay 100% offline with zero extra crate dependencies while storing
//! standard UTF-8 JSON (`config.json`) compatible with future enterprise dictionary
//! sync agents (`lutra-sync`) and cross-platform UIs (Windows & macOS).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use thiserror::Error;

use crate::dict::{DictError, Dictionary};

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// Built-in dictionary templates embedded directly into binaries so users can
/// export and follow them offline without hunting for repository files.
pub const DICT_TEMPLATE_FILES: &[(&str, &str)] = &[
    (
        "lutra_dict_template.tsv",
        include_str!("../../../examples/dict/lutra_dict_template.tsv"),
    ),
    (
        "lutra_dict_template.txt",
        include_str!("../../../examples/dict/lutra_dict_template.txt"),
    ),
    (
        "lutra_dict_template.dict.yaml",
        include_str!("../../../examples/dict/lutra_dict_template.dict.yaml"),
    ),
    (
        "README.md",
        include_str!("../../../examples/dict/README.md"),
    ),
];

/// Write all embedded dictionary template files into `target_dir` and return the created directory.
pub fn export_dict_templates(target_dir: &Path) -> Result<PathBuf, std::io::Error> {
    fs::create_dir_all(target_dir)?;
    for (name, content) in DICT_TEMPLATE_FILES {
        fs::write(target_dir.join(name), content.as_bytes())?;
    }
    Ok(target_dir.to_path_buf())
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("dictionary error: {0}")]
    Dict(#[from] DictError),
    #[error("invalid config JSON: {0}")]
    Parse(String),
    #[error("import failed: {0}")]
    Import(String),
}

/// Configurable global hotkey for toggling Chinese / English input mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToggleHotkey {
    /// Tap either Left or Right Shift alone.
    #[default]
    Shift,
    /// Tap Left Shift alone.
    LeftShift,
    /// Tap Right Shift alone.
    RightShift,
    /// Tap either Left or Right Ctrl alone.
    Ctrl,
    /// Tap Left Ctrl alone.
    LeftCtrl,
    /// Tap Right Ctrl alone.
    RightCtrl,
    /// Press Ctrl + Space chord (swallowed on keydown).
    CtrlSpace,
    /// Disable keyboard toggle (use tray / status bar only).
    Disabled,
}

impl ToggleHotkey {
    pub const ALL: &'static [ToggleHotkey] = &[
        ToggleHotkey::Shift,
        ToggleHotkey::LeftShift,
        ToggleHotkey::RightShift,
        ToggleHotkey::Ctrl,
        ToggleHotkey::LeftCtrl,
        ToggleHotkey::RightCtrl,
        ToggleHotkey::CtrlSpace,
        ToggleHotkey::Disabled,
    ];

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Shift => "shift",
            Self::LeftShift => "lshift",
            Self::RightShift => "rshift",
            Self::Ctrl => "ctrl",
            Self::LeftCtrl => "lctrl",
            Self::RightCtrl => "rctrl",
            Self::CtrlSpace => "ctrl_space",
            Self::Disabled => "disabled",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "shift" => Some(Self::Shift),
            "lshift" | "left_shift" => Some(Self::LeftShift),
            "rshift" | "right_shift" => Some(Self::RightShift),
            "ctrl" => Some(Self::Ctrl),
            "lctrl" | "left_ctrl" => Some(Self::LeftCtrl),
            "rctrl" | "right_ctrl" => Some(Self::RightCtrl),
            "ctrl_space" | "ctrl+space" => Some(Self::CtrlSpace),
            "disabled" | "none" => Some(Self::Disabled),
            _ => None,
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Shift => "轻按 Shift（左/右均可）",
            Self::LeftShift => "仅轻按左 Shift",
            Self::RightShift => "仅轻按右 Shift",
            Self::Ctrl => "轻按 Ctrl（左/右均可）",
            Self::LeftCtrl => "仅轻按左 Ctrl",
            Self::RightCtrl => "仅轻按右 Ctrl",
            Self::CtrlSpace => "Ctrl + Space（组合键）",
            Self::Disabled => "禁用快捷键切换",
        }
    }
}

/// Active input scheme (Phase 1 uses full Pinyin; Shuangpin & Wubi reserved in schema).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputScheme {
    #[default]
    Pinyin,
    ShuangpinXiaohe,
    ShuangpinMicrosoft,
    ShuangpinZiranma,
    Wubi86,
    Wubi98,
}

impl InputScheme {
    pub fn as_id(self) -> &'static str {
        match self {
            Self::Pinyin => "pinyin",
            Self::ShuangpinXiaohe => "shuangpin_xiaohe",
            Self::ShuangpinMicrosoft => "shuangpin_ms",
            Self::ShuangpinZiranma => "shuangpin_ziranma",
            Self::Wubi86 => "wubi86",
            Self::Wubi98 => "wubi98",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pinyin" => Some(Self::Pinyin),
            "shuangpin_xiaohe" => Some(Self::ShuangpinXiaohe),
            "shuangpin_ms" | "shuangpin_microsoft" => Some(Self::ShuangpinMicrosoft),
            "shuangpin_ziranma" => Some(Self::ShuangpinZiranma),
            "wubi86" => Some(Self::Wubi86),
            "wubi98" => Some(Self::Wubi98),
            _ => None,
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Pinyin => "全拼",
            Self::ShuangpinXiaohe => "小鹤双拼（即将上线）",
            Self::ShuangpinMicrosoft => "微软双拼（即将上线）",
            Self::ShuangpinZiranma => "自然码双拼（即将上线）",
            Self::Wubi86 => "五笔 86（即将上线）",
            Self::Wubi98 => "五笔 98（即将上线）",
        }
    }
}

/// Origin of a dictionary pack (distinguishes manual imports from future DB-synced packs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DictPackSource {
    #[default]
    LocalImport,
    ManagedSync,
}

impl DictPackSource {
    pub fn as_id(self) -> &'static str {
        match self {
            Self::LocalImport => "local_import",
            Self::ManagedSync => "managed_sync",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "managed_sync" | "remote" | "sync" => Self::ManagedSync,
            _ => Self::LocalImport,
        }
    }
}

/// Metadata for an installed overlay dictionary pack (e.g. 泰康词库, 部门词库).
#[derive(Debug, Clone, PartialEq)]
pub struct DictPackMeta {
    pub id: String,
    pub name: String,
    pub category: String,
    pub enabled: bool,
    pub weight: f32,
    /// Relative filename inside `dicts/` (e.g. `taikang_1735456.ltrd`) or absolute path.
    pub file: String,
    pub entry_count: usize,
    pub version: String,
    pub sha256: String,
    pub source: DictPackSource,
    pub updated_at: u64,
}

impl DictPackMeta {
    /// Resolve the on-disk `.ltrd` path relative to `dicts_dir`.
    pub fn resolve_path(&self, dicts_dir: &Path) -> PathBuf {
        let p = PathBuf::from(&self.file);
        if p.is_absolute() {
            p
        } else {
            dicts_dir.join(p)
        }
    }
}

/// Top-level persistent configuration for Lutra IME.
#[derive(Debug, Clone, PartialEq)]
pub struct LutraConfig {
    pub schema_version: u32,
    pub toggle_hotkey: ToggleHotkey,
    pub input_scheme: InputScheme,
    pub dictionaries: Vec<DictPackMeta>,
}

impl Default for LutraConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            toggle_hotkey: ToggleHotkey::Shift,
            input_scheme: InputScheme::Pinyin,
            dictionaries: Vec::new(),
        }
    }
}

impl LutraConfig {
    /// Default data directory for Lutra user state (`config.json`, `dicts/`, `user_dict.ltru`).
    pub fn default_data_dir() -> PathBuf {
        #[cfg(windows)]
        {
            if let Ok(appdata) = std::env::var("APPDATA") {
                if !appdata.trim().is_empty() {
                    return PathBuf::from(appdata).join("Lutra");
                }
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    return dir.to_path_buf();
                }
            }
            PathBuf::from("Lutra")
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(home) = std::env::var("HOME") {
                if !home.trim().is_empty() {
                    return PathBuf::from(home)
                        .join("Library")
                        .join("Application Support")
                        .join("Lutra");
                }
            }
            PathBuf::from("Lutra")
        }
        #[cfg(all(not(windows), not(target_os = "macos")))]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
                if !xdg.trim().is_empty() {
                    return PathBuf::from(xdg).join("lutra");
                }
            }
            if let Ok(home) = std::env::var("HOME") {
                if !home.trim().is_empty() {
                    return PathBuf::from(home).join(".config").join("lutra");
                }
            }
            PathBuf::from("lutra")
        }
    }

    pub fn default_config_path() -> PathBuf {
        Self::default_data_dir().join("config.json")
    }

    pub fn default_dicts_dir() -> PathBuf {
        Self::default_data_dir().join("dicts")
    }

    pub fn load_or_default(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }
        Self::load_from_file(path).unwrap_or_default()
    }

    pub fn load_from_file(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path)?;
        Self::from_json_str(&raw)
    }

    /// Atomically persist `config.json` via temporary file + rename.
    pub fn save_to_file(&self, path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let json = self.to_json_pretty();
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes())?;
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Import an external dictionary file (`.tsv`, `.txt`, `.dict.yaml`, or `.ltrd`),
    /// compile it to a standalone `.ltrd` pack under `dicts_dir`, compute SHA-256,
    /// register it in `self.dictionaries`, and return the new metadata.
    pub fn import_dict_pack(
        &mut self,
        source_path: &Path,
        dicts_dir: &Path,
        base_dict: &Dictionary,
        name: Option<&str>,
        category: Option<&str>,
        weight: f32,
    ) -> Result<DictPackMeta, ConfigError> {
        let char_map = base_dict.char_to_primary_pinyin();
        self.import_dict_pack_with_char_map(
            source_path,
            dicts_dir,
            &char_map,
            name,
            category,
            weight,
        )
    }

    pub fn import_dict_pack_with_char_map(
        &mut self,
        source_path: &Path,
        dicts_dir: &Path,
        char_map: &HashMap<char, String>,
        name: Option<&str>,
        category: Option<&str>,
        weight: f32,
    ) -> Result<DictPackMeta, ConfigError> {
        if !source_path.exists() {
            return Err(ConfigError::Import(format!(
                "文件不存在: {}",
                source_path.display()
            )));
        }

        let dict = Dictionary::import_from_file_with_char_map(source_path, char_map, 5000.0)?;
        let entry_count = dict.entry_count();
        if entry_count == 0 {
            return Err(ConfigError::Import(
                "未解析到有效词条（支持 TSV、纯文本词表、Rime .dict.yaml 或 .ltrd）".to_string(),
            ));
        }

        let derived_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                let stem = source_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("自定义词库");
                stem.strip_suffix(".dict").unwrap_or(stem).to_string()
            });

        let cat = category
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("自定义词库")
            .to_string();

        let now = unix_now();
        let slug = sanitize_id(&derived_name);
        let id = make_unique_id(&self.dictionaries, &slug, now);
        let file_name = format!("{id}.ltrd");

        fs::create_dir_all(dicts_dir)?;
        let target_path = dicts_dir.join(&file_name);
        let bytes = dict.to_binary_bytes()?;
        let sha256 = sha256_hex(&bytes);
        fs::write(&target_path, &bytes)?;

        let meta = DictPackMeta {
            id,
            name: derived_name,
            category: cat,
            enabled: true,
            weight: weight.clamp(0.2, 20.0),
            file: file_name,
            entry_count,
            version: "1.0.0".to_string(),
            sha256,
            source: DictPackSource::LocalImport,
            updated_at: now,
        };
        self.dictionaries.push(meta.clone());
        Ok(meta)
    }

    pub fn set_dict_enabled(&mut self, id: &str, enabled: bool) -> bool {
        if let Some(pack) = self.dictionaries.iter_mut().find(|d| d.id == id) {
            pack.enabled = enabled;
            true
        } else {
            false
        }
    }

    pub fn remove_dict_pack(&mut self, id: &str, dicts_dir: &Path) -> bool {
        let Some(pos) = self.dictionaries.iter().position(|d| d.id == id) else {
            return false;
        };
        let removed = self.dictionaries.remove(pos);
        // Only remove compiled `.ltrd` files stored inside our managed `dicts_dir`.
        let resolved = removed.resolve_path(dicts_dir);
        if resolved.starts_with(dicts_dir) && resolved.exists() {
            let _ = fs::remove_file(resolved);
        }
        true
    }

    pub fn to_json_pretty(&self) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("{\n");
        out.push_str(&format!("  \"schema_version\": {},\n", self.schema_version));
        out.push_str(&format!(
            "  \"toggle_hotkey\": {},\n",
            json_quote(self.toggle_hotkey.as_id())
        ));
        out.push_str(&format!(
            "  \"input_scheme\": {},\n",
            json_quote(self.input_scheme.as_id())
        ));
        out.push_str("  \"dictionaries\": [");
        if !self.dictionaries.is_empty() {
            out.push('\n');
            for (idx, d) in self.dictionaries.iter().enumerate() {
                out.push_str("    {\n");
                out.push_str(&format!("      \"id\": {},\n", json_quote(&d.id)));
                out.push_str(&format!("      \"name\": {},\n", json_quote(&d.name)));
                out.push_str(&format!(
                    "      \"category\": {},\n",
                    json_quote(&d.category)
                ));
                out.push_str(&format!("      \"enabled\": {},\n", d.enabled));
                out.push_str(&format!("      \"weight\": {:.2},\n", d.weight));
                out.push_str(&format!("      \"file\": {},\n", json_quote(&d.file)));
                out.push_str(&format!("      \"entry_count\": {},\n", d.entry_count));
                out.push_str(&format!("      \"version\": {},\n", json_quote(&d.version)));
                out.push_str(&format!("      \"sha256\": {},\n", json_quote(&d.sha256)));
                out.push_str(&format!(
                    "      \"source\": {},\n",
                    json_quote(d.source.as_id())
                ));
                out.push_str(&format!("      \"updated_at\": {}\n", d.updated_at));
                out.push_str("    }");
                if idx + 1 < self.dictionaries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("  ");
        }
        out.push_str("]\n}\n");
        out
    }

    pub fn to_json_compact(&self) -> String {
        let mut out = String::with_capacity(384);
        out.push('{');
        out.push_str(&format!("\"schema_version\":{},", self.schema_version));
        out.push_str(&format!(
            "\"toggle_hotkey\":{},",
            json_quote(self.toggle_hotkey.as_id())
        ));
        out.push_str(&format!(
            "\"input_scheme\":{},",
            json_quote(self.input_scheme.as_id())
        ));
        out.push_str("\"dictionaries\":[");
        for (idx, d) in self.dictionaries.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push('{');
            out.push_str(&format!("\"id\":{},", json_quote(&d.id)));
            out.push_str(&format!("\"name\":{},", json_quote(&d.name)));
            out.push_str(&format!("\"category\":{},", json_quote(&d.category)));
            out.push_str(&format!("\"enabled\":{},", d.enabled));
            out.push_str(&format!("\"weight\":{:.2},", d.weight));
            out.push_str(&format!("\"file\":{},", json_quote(&d.file)));
            out.push_str(&format!("\"entry_count\":{},", d.entry_count));
            out.push_str(&format!("\"version\":{},", json_quote(&d.version)));
            out.push_str(&format!("\"sha256\":{},", json_quote(&d.sha256)));
            out.push_str(&format!("\"source\":{},", json_quote(d.source.as_id())));
            out.push_str(&format!("\"updated_at\":{}", d.updated_at));
            out.push('}');
        }
        out.push_str("]}");
        out
    }

    pub fn from_json_str(input: &str) -> Result<Self, ConfigError> {
        let val = JsonParser::new(input)
            .parse_root()
            .map_err(ConfigError::Parse)?;
        let JsonValue::Object(map) = val else {
            return Err(ConfigError::Parse("expected top-level JSON object".into()));
        };

        let mut cfg = Self::default();
        if let Some(v) = map.get("schema_version").and_then(JsonValue::as_u64) {
            cfg.schema_version = v as u32;
        }
        if let Some(s) = map.get("toggle_hotkey").and_then(JsonValue::as_str) {
            if let Some(hk) = ToggleHotkey::from_id(s) {
                cfg.toggle_hotkey = hk;
            }
        }
        if let Some(s) = map.get("input_scheme").and_then(JsonValue::as_str) {
            if let Some(scheme) = InputScheme::from_id(s) {
                cfg.input_scheme = scheme;
            }
        }
        if let Some(JsonValue::Array(items)) = map.get("dictionaries") {
            for item in items {
                let JsonValue::Object(obj) = item else {
                    continue;
                };
                let Some(id) = obj.get("id").and_then(JsonValue::as_str) else {
                    continue;
                };
                let Some(file) = obj.get("file").and_then(JsonValue::as_str) else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(JsonValue::as_str)
                    .unwrap_or(id)
                    .to_string();
                let category = obj
                    .get("category")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("自定义词库")
                    .to_string();
                let enabled = obj
                    .get("enabled")
                    .and_then(JsonValue::as_bool)
                    .unwrap_or(true);
                let weight = obj
                    .get("weight")
                    .and_then(JsonValue::as_f64)
                    .map(|v| (v as f32).clamp(0.2, 20.0))
                    .unwrap_or(2.5);
                let entry_count = obj
                    .get("entry_count")
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0) as usize;
                let version = obj
                    .get("version")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("1.0.0")
                    .to_string();
                let sha256 = obj
                    .get("sha256")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_string();
                let source = obj
                    .get("source")
                    .and_then(JsonValue::as_str)
                    .map(DictPackSource::from_id)
                    .unwrap_or(DictPackSource::LocalImport);
                let updated_at = obj
                    .get("updated_at")
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0);

                cfg.dictionaries.push(DictPackMeta {
                    id: id.to_string(),
                    name,
                    category,
                    enabled,
                    weight,
                    file: file.to_string(),
                    entry_count,
                    version,
                    sha256,
                    source,
                    updated_at,
                });
            }
        }
        Ok(cfg)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn sanitize_id(name: &str) -> String {
    let mut s: String = name
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() {
                Some(c.to_ascii_lowercase())
            } else if c == '-' || c == '_' || c == ' ' {
                Some('_')
            } else {
                None
            }
        })
        .collect();
    s = s.trim_matches('_').to_string();
    if s.is_empty() {
        "pack".to_string()
    } else {
        s.chars().take(24).collect()
    }
}

fn make_unique_id(existing: &[DictPackMeta], slug: &str, now: u64) -> String {
    let mut candidate = format!("{slug}_{now}");
    let mut seq = 1u32;
    while existing.iter().any(|d| d.id == candidate) {
        candidate = format!("{slug}_{now}_{seq}");
        seq += 1;
    }
    candidate
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency JSON serializer/parser
// ---------------------------------------------------------------------------

pub fn json_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Debug)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

impl JsonValue {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }
    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(n) if *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn parse_root(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        let val = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("unexpected trailing bytes at {}", self.pos));
        }
        Ok(val)
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => self.expect_literal(b"true", JsonValue::Bool(true)),
            Some(b'f') => self.expect_literal(b"false", JsonValue::Bool(false)),
            Some(b'n') => self.expect_literal(b"null", JsonValue::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            other => Err(format!("unexpected token {:?} at {}", other, self.pos)),
        }
    }

    fn expect_literal(&mut self, lit: &[u8], val: JsonValue) -> Result<JsonValue, String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("invalid literal at {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '{'
        let mut map = HashMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
        Ok(JsonValue::Object(map))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.pos += 1; // '['
        let mut arr = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(arr));
        }
        loop {
            let val = self.parse_value()?;
            arr.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
        Ok(JsonValue::Array(arr))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    return Err("unterminated escape".into());
                }
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.bytes[self.pos..].starts_with(b"\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            let combined =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            if let Some(c) = char::from_u32(combined) {
                                out.push(c);
                            }
                        } else if let Some(c) = char::from_u32(code as u32) {
                            out.push(c);
                        }
                    }
                    _ => return Err(format!("invalid escape \\{}", esc as char)),
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                let ch = rest.chars().next().unwrap();
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err("unterminated string".into())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("truncated \\u escape".into());
        }
        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|_| "invalid \\u hex".to_string())?;
        let v = u16::from_str_radix(hex, 16).map_err(|_| "invalid \\u hex".to_string())?;
        self.pos += 4;
        Ok(v)
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(
            self.peek(),
            Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
        ) {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid number".to_string())?;
        let n = s
            .parse::<f64>()
            .map_err(|_| format!("invalid number '{s}'"))?;
        Ok(JsonValue::Number(n))
    }
}

// ---------------------------------------------------------------------------
// Pure-Rust FIPS 180-4 SHA-256 (zero external dependencies)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Compute lowercase hex SHA-256 digest of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn config_json_roundtrip_utf8() {
        let mut cfg = LutraConfig::default();
        cfg.toggle_hotkey = ToggleHotkey::CtrlSpace;
        cfg.input_scheme = InputScheme::Pinyin;
        cfg.dictionaries.push(DictPackMeta {
            id: "taikang_1".into(),
            name: "泰康集团词库 \"2026\"".into(),
            category: "企业词库".into(),
            enabled: true,
            weight: 3.0,
            file: "taikang_1.ltrd".into(),
            entry_count: 1280,
            version: "2.1.0".into(),
            sha256: "deadbeef".into(),
            source: DictPackSource::ManagedSync,
            updated_at: 1735456789,
        });

        let json = cfg.to_json_pretty();
        let parsed = LutraConfig::from_json_str(&json).unwrap();
        assert_eq!(parsed, cfg);

        let compact = cfg.to_json_compact();
        let parsed2 = LutraConfig::from_json_str(&compact).unwrap();
        assert_eq!(parsed2, cfg);
    }
}
