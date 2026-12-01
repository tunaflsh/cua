// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.

use async_trait::async_trait;
use cua_driver_core::{
    protocol::ToolResult,
    tool::{Tool, ToolDef},
};
use serde_json::{json, Value};
use std::sync::Arc;

use super::impl_::ToolState;

// ── get_config ────────────────────────────────────────────────────────────────

pub struct GetConfigTool {
    pub(crate) state: Arc<ToolState>,
}
static GCFG_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

#[async_trait]
impl Tool for GetConfigTool {
    fn def(&self) -> &ToolDef {
        GCFG_DEF.get_or_init(|| ToolDef {
            name: "get_config".into(),
            description: "Return current cua-driver-rs configuration.".into(),
            input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            read_only: true,
            destructive: false,
            idempotent: true,
            open_world: false,
        })
    }
    async fn invoke(&self, _args: Value) -> ToolResult {
        let cfg = self.state.config.read().unwrap();
        let structured = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "source_sha": option_env!("CUA_DRIVER_SOURCE_SHA"),
            "platform": "linux",
            "capture_mode": cfg.capture_mode,
            "max_image_dimension": cfg.max_image_dimension,
            "cursor": cursor_overlay::cursor_options::saved_config_json(),
            "get_window_state": cua_driver_core::walk_defaults::config_json(
                super::get_window_state::WALK_LIMITS,
            ),
            "fast_path": cua_driver_core::fast_path::wire::config_value()
        });
        ToolResult::text(cua_driver_core::config_file::format_config_summary(
            &structured,
        ))
        .with_structured(structured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cua_driver_core::protocol::Content;

    #[tokio::test]
    async fn get_config_text_surfaces_structured_fields() {
        let state = ToolState::new();
        let tool = GetConfigTool { state };
        let result = tool.invoke(json!({})).await;
        assert_ne!(result.is_error, Some(true));
        let Content::Text { text, .. } = &result.content[0] else {
            panic!("expected text content");
        };
        let structured = result
            .structured_content
            .as_ref()
            .expect("structured config payload");
        let version = structured["version"].as_str().expect("version string");
        let max_dim = structured["max_image_dimension"]
            .as_u64()
            .expect("max_image_dimension");
        assert!(
            text.starts_with(&format!("cua-driver-rs configuration (linux v{version}): ")),
            "{text}"
        );
        assert!(
            text.contains(&format!("max_image_dimension={max_dim}")),
            "{text}"
        );
        assert!(text.contains("get_window_state=("), "{text}");
        assert!(text.contains("fast_path="), "{text}");
        assert!(text.contains("cursor=("), "{text}");
    }
}
