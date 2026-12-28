//! Stable COM CLSID and TSF Language Profile GUIDs for Lutra IME (小水獭).

#[cfg(windows)]
use windows::core::GUID;

/// CLSID for `LutraTextService`: `{8C4E9A12-3B7F-4D51-9E2A-61B8C4F0A701}`
#[cfg(windows)]
pub const CLSID_LUTRA_TEXT_SERVICE: GUID = GUID::from_u128(0x8c4e9a12_3b7f_4d51_9e2a_61b8c4f0a701);

/// TSF Profile GUID for Simplified Chinese (zh-CN, LANGID 0x0804):
/// `{8C4E9A12-3B7F-4D51-9E2A-61B8C4F0A702}`
#[cfg(windows)]
pub const GUID_LUTRA_PROFILE: GUID = GUID::from_u128(0x8c4e9a12_3b7f_4d51_9e2a_61b8c4f0a702);

/// Simplified Chinese (PRC) LANGID.
pub const LANGID_ZH_CN: u16 = 0x0804;

/// String form of `CLSID_LUTRA_TEXT_SERVICE` for Registry registration.
pub const CLSID_STR: &str = "{8C4E9A12-3B7F-4D51-9E2A-61B8C4F0A701}";
