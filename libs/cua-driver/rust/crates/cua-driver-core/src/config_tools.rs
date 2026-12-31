// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.

//! Shared runtime settings. The overlay supplies its own saved preferences
//! so the driver core has no dependency on the renderer.

use crate::{
    config_file, image_defaults,
    protocol::ToolResult,
    tool_args::ArgsExt,
    walk_defaults::{self, WalkLimits},
    wire::{ToolDef, Wire},
};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

#[derive(Clone)]
pub struct DriverConfig {
    /// Long edge cap in pixels. Zero leaves the image at native size.
    pub max_image_dimension: u32,
}

impl DriverConfig {
    pub fn load(limits: WalkLimits, default_dimension: u32) -> Self {
        walk_defaults::load_active(limits);
        let max_image_dimension = config_file::read_config_value("max_image_dimension")
            .and_then(|v| v.as_u64())
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(default_dimension);
        Self {
            max_image_dimension,
        }
    }
}

/// Session-scoped screenshot overrides on hosts that support them. The public
/// label can be reused, so key overrides by the driver's lifecycle id.
#[derive(Default)]
pub struct SessionConfigRegistry {
    dimensions: std::sync::Mutex<HashMap<String, u32>>,
}

impl SessionConfigRegistry {
    fn set(&self, session: &str, dimension: u32) {
        let mut dimensions = self.dimensions.lock().unwrap();
        // End marks the session before clearing its override. Check under
        // this lock so a late write cannot undo the cleanup.
        if !crate::session::is_session_ended(session) {
            dimensions.insert(session.to_owned(), dimension);
        }
    }

    pub fn effective_max_image_dimension(
        &self,
        session: Option<&str>,
        global: &DriverConfig,
    ) -> u32 {
        session
            .and_then(|id| self.dimensions.lock().unwrap().get(id).copied())
            .unwrap_or(global.max_image_dimension)
    }

    pub fn clear(&self, session: &str) {
        self.dimensions.lock().unwrap().remove(session);
    }
}

pub trait CursorDefaults: Send + Sync {
    fn properties(&self) -> Map<String, Value>;
    fn saved(&self) -> Value;
    fn apply(
        &self,
        args: &Value,
        saved: &mut Vec<String>,
        immediate: &mut Vec<String>,
    ) -> Result<(), String>;
}

pub(crate) struct Settings {
    config: Arc<RwLock<DriverConfig>>,
    sessions: Option<Arc<SessionConfigRegistry>>,
    limits: WalkLimits,
    cursor: Box<dyn CursorDefaults>,
    enabled: Box<dyn Fn(&Value) -> bool + Send + Sync>,
}

pub fn register(
    registry: &mut Wire,
    config: Arc<RwLock<DriverConfig>>,
    sessions: Option<Arc<SessionConfigRegistry>>,
    limits: WalkLimits,
    cursor: impl CursorDefaults + 'static,
    enabled: impl Fn(&Value) -> bool + Send + Sync + 'static,
) {
    let mut properties = cursor.properties();
    properties.extend(image_defaults::config_schema_properties());
    properties.extend(walk_defaults::config_schema_properties(limits));
    properties.insert(
        "max_image_dimension".into(),
        json!({
            "type":"integer", "minimum":0, "maximum":u32::MAX,
            "description":"Max dimension for screenshot resizing (0 = no limit)."
        }),
    );
    let settings = Arc::new(Settings {
        config,
        sessions,
        limits,
        cursor: Box::new(cursor),
        enabled: Box::new(enabled),
    });
    for def in [
        ToolDef {
            name: "get_config".into(),
            description: "Return the current driver configuration.".into(),
            input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            read_only: true, destructive: false, idempotent: true, open_world: false,
        },
        ToolDef {
            name: "set_config".into(),
            description: "Update driver configuration. Changes to max_image_dimension take effect immediately.\n\n\
                Pass each setting as its own field, e.g. `{\"max_image_dimension\": 0}`.\n\n\
                `cursor.badges` (`minimal` default, `verbose`, or `off`) sets when agent \
                cursors show their session name, for every cursor at once.\n\n\
                `get_window_state.max_elements` (1 to 5000) and `get_window_state.max_depth` \
                (1 or more), or `0` to clear, are saved defaults for `get_window_state` \
                reads that omit the argument and pass no `query` or `full_output`. A per-call \
                argument always wins. They apply to every session at once.".into(),
            input_schema: json!({"type":"object","properties":properties,"additionalProperties":false}),
            read_only: false, destructive: false, idempotent: true, open_world: false,
        },
    ] {
        registry.describe(def);
    }
    registry.settings = Some(settings);
}
fn fmt_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "null".to_owned(),
    }
}

fn format_config_summary(payload: &Value) -> String {
    let gws = &payload["get_window_state"];
    [
        "Driver configuration".to_owned(),
        format!("- version: {}", fmt_value(payload.get("version"))),
        format!("- platform: {}", fmt_value(payload.get("platform"))),
        format!(
            "- max_image_dimension: {}",
            fmt_value(payload.get("max_image_dimension"))
        ),
        format!(
            "- get_window_state: max_elements={}, max_depth={}",
            fmt_value(gws.get("max_elements")),
            fmt_value(gws.get("max_depth"))
        ),
        format!(
            "- cursor.badges: {}",
            fmt_value(payload.get("cursor").and_then(|c| c.get("badges")))
        ),
        format!(
            "- agent_cursor.enabled: {}",
            fmt_value(payload.get("agent_cursor").and_then(|c| c.get("enabled")))
        ),
    ]
    .join("\n")
}

impl Settings {
    pub(crate) fn invoke(&self, args: &Value, read_only: bool, id: Option<&str>) -> ToolResult {
        let session = self.sessions.as_deref().zip(id);
        let update_message = if read_only {
            None
        } else {
            match self.update(args, session) {
                Ok(message) => Some(message),
                Err(error) => return ToolResult::error(error),
            }
        };
        let dimension = {
            let cfg = self.config.read().unwrap();
            session.map_or(cfg.max_image_dimension, |(sessions, id)| {
                sessions.effective_max_image_dimension(Some(id), &cfg)
            })
        };
        let mut payload = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "platform": std::env::consts::OS,
            "max_image_dimension": dimension,
            "image": image_defaults::config_json(),
            "get_window_state": walk_defaults::config_json(self.limits),
        });
        let message = if read_only {
            payload["schema_version"] = json!(1);
            payload["source_sha"] = json!(option_env!("CUA_DRIVER_SOURCE_SHA"));
            payload["agent_cursor"] = json!({"enabled": (self.enabled)(args)});
            payload["cursor"] = self.cursor.saved();
            format_config_summary(&payload)
        } else {
            update_message.expect("update_message set for write path")
        };
        ToolResult::text(message).with_structured(payload)
    }

    fn update(
        &self,
        args: &Value,
        session: Option<(&SessionConfigRegistry, &str)>,
    ) -> Result<String, String> {
        let dimension = args
            .opt_u64("max_image_dimension")
            .map(|dim| {
                u32::try_from(dim)
                    .map_err(|_| format!("max_image_dimension {dim} exceeds u32::MAX"))
            })
            .transpose()?;
        walk_defaults::check_config_args(args, self.limits)?;
        image_defaults::check_config_args(args)?;
        let mut saved = Vec::new();
        let mut immediate = Vec::new();
        self.cursor.apply(args, &mut saved, &mut immediate)?;
        saved.extend(image_defaults::apply_config_args(args)?);
        immediate.extend(walk_defaults::apply_config_args(args, self.limits)?);
        let mut parts = Vec::new();
        if !saved.is_empty() {
            parts.push(format!("{} (applies to new sessions)", saved.join(", ")));
        }
        if !immediate.is_empty() {
            parts.push(format!("{} (applies now)", immediate.join(", ")));
        }
        if let Some(dim) = dimension {
            if let Some((sessions, id)) = session {
                sessions.set(id, dim);
                parts.push(format!(
                    "max_image_dimension={dim} (session-scoped; persisted default unchanged)"
                ));
            } else {
                self.config.write().unwrap().max_image_dimension = dim;
                let saved = config_file::update(|config| {
                    config.insert("max_image_dimension".into(), dim.into());
                });
                parts.push(match saved {
                    Ok(()) => format!("max_image_dimension={dim}"),
                    Err(error) => {
                        tracing::warn!(
                            "set_config: failed to persist max_image_dimension: {error}"
                        );
                        format!("max_image_dimension={dim} (applies until restart; {error})")
                    }
                });
            }
        }
        Ok(if parts.is_empty() {
            "Config unchanged (no known parameters).".to_owned()
        } else {
            format!("Config updated: {}", parts.join(", "))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_overrides_are_isolated_and_cannot_outlive_the_session() {
        let registry = SessionConfigRegistry::default();
        let global = DriverConfig {
            max_image_dimension: 1366,
        };
        let dimension = |id| registry.effective_max_image_dimension(id, &global);
        let id = "config-override-test";
        registry.set(id, 0);
        assert_eq!(dimension(Some(id)), 0);
        assert_eq!(dimension(None), 1366);
        assert_eq!(dimension(Some("another-session")), 1366);
        crate::session::fire_session_end(id);
        registry.clear(id);
        registry.set(id, 800);
        assert_eq!(dimension(Some(id)), 1366);
    }

    #[test]
    fn config_summary_formats_header_and_compact_bullets() {
        let payload = json!({
            "version": "0.91.0",
            "platform": "linux",
            "max_image_dimension": 1568,
            "get_window_state": {"max_elements": 250, "max_depth": 12},
            "cursor": {"badges": "minimal"},
            "agent_cursor": {"enabled": true},
        });
        let text = format_config_summary(&payload);
        assert_eq!(
            text,
            "Driver configuration\n\
             - version: 0.91.0\n\
             - platform: linux\n\
             - max_image_dimension: 1568\n\
             - get_window_state: max_elements=250, max_depth=12\n\
             - cursor.badges: minimal\n\
             - agent_cursor.enabled: true"
        );
    }
}
