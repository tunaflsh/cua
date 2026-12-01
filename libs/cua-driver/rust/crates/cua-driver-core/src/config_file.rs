// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.

//! Helpers for the persisted `~/.cua-driver/config.json` file that the
//! per-platform `set_config` / `get_config` tools read and write.

/// Canonical `~/.cua-driver/config.json` path matching what the per-platform
/// `set_config` tools write to. Returns `None` when neither `HOME` nor
/// `USERPROFILE` is set (sandboxed CI).
pub fn default_config_path() -> Option<std::path::PathBuf> {
    crate::paths::AppPaths::for_namespace(crate::paths::RELEASE_NAMESPACE).config_file
}

/// Read a single key from `~/.cua-driver/config.json` as a raw JSON value,
/// returning `None` when the file is missing/malformed or the key is absent.
/// Used by the per-platform `load_driver_config` helpers to rehydrate the
/// in-memory `DriverConfig` at process startup so `set_config` writes survive
/// across stateless `cua-driver call` invocations.
pub fn read_config_value(key: &str) -> Option<serde_json::Value> {
    let path = default_config_path()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get(key).cloned()
}

/// Merge a single `key`/`value` into `~/.cua-driver/config.json`,
/// preserving any other keys that are already there. Used by the
/// per-platform `set_config` tools to persist settings so the next daemon
/// restart picks them up.
pub fn write_config_key(key: &str, value: serde_json::Value) -> Result<(), String> {
    let path = default_config_path().ok_or_else(|| "$HOME is not set".to_string())?;
    let mut json: serde_json::Value = path
        .exists()
        .then(|| std::fs::read_to_string(&path).ok())
        .flatten()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    json[key] = value;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    Ok(())
}

/// Format a concise text summary for `get_config` from its canonical structured
/// payload so text-only MCP/CLI callers observe the active configuration
/// without losing `structuredContent`.
pub fn format_config_summary(config: &serde_json::Value) -> String {
    let version = config["version"].as_str().unwrap_or("unknown");
    let platform = config["platform"].as_str().unwrap_or("unknown");
    let max_image_dimension = config["max_image_dimension"]
        .as_u64()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into());
    let max_elements = config["get_window_state"]["max_elements"]
        .as_u64()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into());
    let max_depth = config["get_window_state"]["max_depth"]
        .as_u64()
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into());
    let fast_path = config["fast_path"].as_str().unwrap_or("unknown");
    let cursor_style = config["cursor"]["motion"]["style"]
        .as_str()
        .unwrap_or("unknown");
    let cursor_timing = config["cursor"]["motion"]["timing"]
        .as_str()
        .unwrap_or("unknown");
    let cursor_badges = config["cursor"]["badges"].as_str().unwrap_or("unknown");
    let mut summary = format!(
        "cua-driver-rs configuration ({platform} v{version}): max_image_dimension={max_image_dimension} get_window_state=({max_elements} elements, depth {max_depth}) fast_path={fast_path} cursor=(style={cursor_style}, timing={cursor_timing}, badges={cursor_badges})"
    );
    if let Some(enabled) = config["agent_cursor"]["enabled"].as_bool() {
        summary.push_str(&format!(" agent_cursor_enabled={enabled}"));
    }
    summary.push('.');
    summary
}

#[cfg(test)]
mod tests {
    use super::format_config_summary;
    use serde_json::json;

    #[test]
    fn config_summary_surfaces_key_fields_with_and_without_agent_cursor() {
        let linux = json!({
            "version": "0.70.5",
            "platform": "linux",
            "max_image_dimension": 1920,
            "get_window_state": { "max_elements": 500, "max_depth": 12 },
            "fast_path": "guard",
            "cursor": {
                "motion": { "style": "signature_arc", "timing": "steady" },
                "badges": "minimal"
            }
        });
        assert_eq!(
            format_config_summary(&linux),
            "cua-driver-rs configuration (linux v0.70.5): max_image_dimension=1920 get_window_state=(500 elements, depth 12) fast_path=guard cursor=(style=signature_arc, timing=steady, badges=minimal)."
        );

        let macos = json!({
            "version": "0.70.5",
            "platform": "macos",
            "max_image_dimension": 0,
            "agent_cursor": { "enabled": false },
            "get_window_state": { "max_elements": 250, "max_depth": 25 },
            "fast_path": "off",
            "cursor": {
                "motion": { "style": "direct", "timing": "fitts" },
                "badges": "verbose"
            }
        });
        assert_eq!(
            format_config_summary(&macos),
            "cua-driver-rs configuration (macos v0.70.5): max_image_dimension=0 get_window_state=(250 elements, depth 25) fast_path=off cursor=(style=direct, timing=fitts, badges=verbose) agent_cursor_enabled=false."
        );
    }
}
