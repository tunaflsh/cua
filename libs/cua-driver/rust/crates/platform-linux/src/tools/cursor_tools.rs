// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.

use async_trait::async_trait;
use cua_driver_core::{
    protocol::ToolResult,
    tool::{Tool, ToolDef},
};
use serde_json::{json, Value};
use std::sync::Arc;

use super::impl_::{resolve_cursor_key, ToolState};

// ── set_agent_cursor_enabled ──────────────────────────────────────────────────

pub struct SetAgentCursorEnabledV2Tool {
    pub(crate) state: Arc<ToolState>,
}

static CURSOR_ENABLED_V2_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

#[async_trait]
impl Tool for SetAgentCursorEnabledV2Tool {
    fn def(&self) -> &ToolDef {
        CURSOR_ENABLED_V2_DEF.get_or_init(|| canonical_cursor_def("set_agent_cursor_enabled"))
    }

    async fn invoke(&self, args: Value) -> ToolResult {
        let enabled = match args.get("enabled").and_then(Value::as_bool) {
            Some(value) => value,
            None => return ToolResult::error("Missing required boolean field `enabled`."),
        };
        let session = resolve_cursor_key(&args);
        self.state.cursor_registry.set_enabled(&session, enabled);
        crate::overlay::send_command_for(
            session.clone(),
            cursor_overlay::OverlayCommand::SetEnabled(enabled),
        );
        ToolResult::text(format!(
            "Agent cursor for session '{session}' {}.",
            if enabled { "enabled" } else { "disabled" }
        ))
        .with_structured(json!({"session":session,"enabled":enabled}))
    }
}

pub struct SetAgentCursorMotionV2Tool;

static CURSOR_MOTION_V2_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

fn cursor_number(value: Option<&Value>) -> Option<f64> {
    value.and_then(|value| {
        value
            .as_f64()
            .or_else(|| value.as_i64().map(|integer| integer as f64))
    })
}

#[async_trait]
impl Tool for SetAgentCursorMotionV2Tool {
    fn def(&self) -> &ToolDef {
        CURSOR_MOTION_V2_DEF.get_or_init(|| canonical_cursor_def("set_agent_cursor_motion"))
    }

    async fn invoke(&self, args: Value) -> ToolResult {
        let session = resolve_cursor_key(&args);
        let current = crate::overlay::current_motion_for(&session);
        let motion = current.with_overrides(
            cursor_number(args.get("start_handle")),
            cursor_number(args.get("end_handle")),
            cursor_number(args.get("arc_size")),
            cursor_number(args.get("arc_flow")),
            cursor_number(args.get("spring")),
            cursor_number(args.get("glide_duration_ms")),
            cursor_number(args.get("dwell_after_click_ms")),
            cursor_number(args.get("idle_hide_ms")),
            None,
            cursor_number(args.get("turn_radius")),
        );
        let motion = match motion.with_style_args(&args) {
            Ok(motion) => motion,
            Err(message) => return ToolResult::error(message),
        };
        crate::overlay::send_command_for(
            session.clone(),
            cursor_overlay::OverlayCommand::SetMotion(motion.clone()),
        );
        ToolResult::text(format!(
            "Agent cursor motion updated for session '{session}'."
        ))
        .with_structured(json!({"session":session,"motion":motion.output_json()}))
    }
}

pub struct SetAgentCursorThemeTool {
    pub(crate) state: Arc<ToolState>,
}

static CURSOR_THEME_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

fn cursor_reduced_motion(value: Option<&str>) -> cursor_overlay::ReducedMotion {
    match value {
        Some("on") => cursor_overlay::ReducedMotion::On,
        Some("off") => cursor_overlay::ReducedMotion::Off,
        _ => cursor_overlay::ReducedMotion::Auto,
    }
}

#[async_trait]
impl Tool for SetAgentCursorThemeTool {
    fn def(&self) -> &ToolDef {
        CURSOR_THEME_DEF.get_or_init(|| canonical_cursor_def("set_agent_cursor_theme"))
    }

    async fn invoke(&self, args: Value) -> ToolResult {
        let Some(theme_id) = args.get("theme_id").and_then(Value::as_str) else {
            return ToolResult::error("Missing required string field `theme_id`.");
        };
        let session = resolve_cursor_key(&args);
        let resolved_theme = match cursor_overlay::resolve_theme_selection(theme_id) {
            Ok(theme) => theme,
            Err(error) => {
                return ToolResult::error(format!(
                    "Cursor theme '{theme_id}' cannot be selected: {error}"
                ));
            }
        };
        let (version, profile) = resolved_theme
            .as_deref()
            .map(|theme| (theme.version.as_str(), theme.profile.as_str()))
            .unwrap_or((
                cursor_overlay::DEFAULT_THEME_VERSION,
                cursor_overlay::THEME_PROFILE,
            ));
        let reduced_motion =
            cursor_reduced_motion(args.get("reduced_motion").and_then(Value::as_str));
        self.state
            .cursor_registry
            .update_config(&session, |config| {
                config.theme_id = theme_id.to_owned();
                config.reduced_motion = reduced_motion;
            });
        crate::overlay::send_command_for(
            session.clone(),
            cursor_overlay::OverlayCommand::SetTheme {
                theme_id: theme_id.to_owned(),
                reduced_motion,
            },
        );
        ToolResult::text(format!(
            "Agent cursor theme for session '{session}' set to '{theme_id}'."
        ))
        .with_structured(json!({"session":session,"theme":{
            "id":theme_id,
            "version":version,
            "profile":profile,
            "reduced_motion":reduced_motion,
            "fallback":null
        }}))
    }
}

pub struct SetAgentCursorBadgeTool;

static CURSOR_BADGE_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

#[async_trait]
impl Tool for SetAgentCursorBadgeTool {
    fn def(&self) -> &ToolDef {
        CURSOR_BADGE_DEF.get_or_init(|| canonical_cursor_def("set_agent_cursor_badge"))
    }

    async fn invoke(&self, args: Value) -> ToolResult {
        let Some(show_session_label) = args.get("show_session_label").and_then(Value::as_bool)
        else {
            return ToolResult::error("Missing required boolean field `show_session_label`.");
        };
        let session = resolve_cursor_key(&args);
        crate::overlay::send_command_for(
            session.clone(),
            cursor_overlay::OverlayCommand::SetSessionLabelVisible(show_session_label),
        );
        ToolResult::text(format!(
            "Agent cursor session label for session '{session}' {}.",
            if show_session_label {
                "shown"
            } else {
                "hidden"
            }
        ))
        .with_structured(json!({
            "session":session,
            "badge":{"show_session_label":show_session_label}
        }))
    }
}

pub struct GetAgentCursorStateV2Tool {
    pub(crate) state: Arc<ToolState>,
}

static CURSOR_STATE_V2_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

#[async_trait]
impl Tool for GetAgentCursorStateV2Tool {
    fn def(&self) -> &ToolDef {
        CURSOR_STATE_V2_DEF.get_or_init(|| canonical_cursor_def("get_agent_cursor_state"))
    }

    async fn invoke(&self, args: Value) -> ToolResult {
        let session = resolve_cursor_key(&args);
        let enabled = crate::overlay::is_enabled_for(&session);
        let motion = crate::overlay::current_motion_for(&session);
        let show_session_label = crate::overlay::current_show_session_label_for(&session);
        let (theme_id, version, profile, fallback, visual) =
            crate::overlay::current_theme_state_for(&session).unwrap_or_else(|| {
                (
                    cursor_overlay::DEFAULT_THEME_ID.into(),
                    cursor_overlay::DEFAULT_THEME_VERSION.into(),
                    cursor_overlay::THEME_PROFILE.into(),
                    None,
                    cursor_overlay::CursorVisualState::default(),
                )
            });
        let modifiers: Vec<&str> = [
            visual.delivery.map(|value| value.as_str()),
            visual.target.map(|value| value.as_str()),
        ]
        .into_iter()
        .flatten()
        .collect();
        // The last point this session's cursor was placed at, `null` until
        // it first moves (same registry source as macOS).
        let position = self
            .state
            .cursor_registry
            .get(&session)
            .and_then(|cursor| cursor.x.zip(cursor.y))
            .map(|(x, y)| json!({"x": x, "y": y}));
        let structured = json!({
            "session":session,
            "enabled":enabled,
            "position":position,
            "theme":{
                "id":theme_id,
                "version":version,
                "profile":profile,
                "reduced_motion":visual.reduced_motion,
                "fallback":fallback
            },
            "visual_state":{
                "requested_action":visual.requested_action,
                "resolved_action":visual.resolved_action,
                "modifiers":modifiers,
                "phase":visual.phase(),
                "frame":visual.frame(),
                "preempted_count":visual.preempted_count
            },
            "motion":motion.output_json(),
            "badge":{"show_session_label":show_session_label}
        });
        ToolResult::text(cua_driver_core::agent_cursor::format_state_summary(
            &structured,
        ))
        .with_structured(structured)
    }
}

fn canonical_cursor_def(name: &str) -> ToolDef {
    let contract = cua_driver_contract::tool_contract(name)
        .unwrap_or_else(|| panic!("missing canonical cursor contract for {name}"));
    ToolDef::from_contract(&contract)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cua_driver_core::protocol::Content;

    #[tokio::test]
    async fn get_agent_cursor_state_text_surfaces_structured_fields() {
        let state = ToolState::new();
        state
            .cursor_registry
            .update_position("linux-cursor-summary", 42.0, 84.0);
        let tool = GetAgentCursorStateV2Tool { state };
        let result = tool
            .invoke(json!({ "session": "linux-cursor-summary" }))
            .await;
        assert_ne!(result.is_error, Some(true));
        let Content::Text { text, .. } = &result.content[0] else {
            panic!("expected text content");
        };
        let enabled = result
            .structured_content
            .as_ref()
            .and_then(|s| s["enabled"].as_bool())
            .expect("structured enabled bool");
        assert!(
            text.starts_with("Agent cursor state for session 'linux-cursor-summary': "),
            "{text}"
        );
        assert!(text.contains(&format!("enabled={enabled}")), "{text}");
        assert!(text.contains("position=(42, 84)"), "{text}");
        assert!(text.contains("theme="), "{text}");
        assert!(text.contains("phase="), "{text}");
        assert!(text.contains("style="), "{text}");
        assert!(text.contains("timing="), "{text}");
        assert!(text.contains("badge="), "{text}");
    }

    #[tokio::test]
    async fn set_agent_cursor_controls_update_get_agent_cursor_state() {
        crate::overlay::init(cursor_overlay::CursorConfig::default());
        let state = ToolState::new();
        let session = "cursor-tools-state-sync";
        state.cursor_registry.update_position(session, 2424.0, 63.0);

        let set_enabled = SetAgentCursorEnabledV2Tool {
            state: state.clone(),
        };
        let res = set_enabled
            .invoke(json!({ "session": session, "enabled": false }))
            .await;
        assert_ne!(res.is_error, Some(true));

        let set_motion = SetAgentCursorMotionV2Tool;
        let res = set_motion
            .invoke(json!({
                "session": session,
                "style": "spring_settle",
                "timing": "relaxed"
            }))
            .await;
        assert_ne!(res.is_error, Some(true));

        // Partial motion update must preserve previously set style and timing.
        let res = set_motion
            .invoke(json!({
                "session": session,
                "arc_size": 0.75
            }))
            .await;
        assert_ne!(res.is_error, Some(true));

        let set_badge = SetAgentCursorBadgeTool;
        let res = set_badge
            .invoke(json!({ "session": session, "show_session_label": false }))
            .await;
        assert_ne!(res.is_error, Some(true));

        let get_state = GetAgentCursorStateV2Tool {
            state: state.clone(),
        };
        let state_res = get_state.invoke(json!({ "session": session })).await;
        assert_ne!(state_res.is_error, Some(true));
        let structured = state_res
            .structured_content
            .as_ref()
            .expect("structured state");
        assert_eq!(structured["enabled"], false);
        assert_eq!(structured["position"]["x"], 2424.0);
        assert_eq!(structured["position"]["y"], 63.0);
        assert_eq!(structured["motion"]["style"], "spring_settle");
        assert_eq!(structured["motion"]["timing"], "relaxed");
        assert_eq!(structured["motion"]["arc_size"], 0.75);
        assert_eq!(structured["badge"]["show_session_label"], false);

        // An untouched session keeps its defaults.
        let other_res = get_state
            .invoke(json!({ "session": "cursor-tools-state-other" }))
            .await;
        let other = other_res
            .structured_content
            .as_ref()
            .expect("other structured state");
        assert_eq!(other["enabled"], true);
        assert_eq!(other["motion"]["style"], "signature_arc");
        assert_eq!(other["motion"]["timing"], "steady");
        assert_eq!(other["badge"]["show_session_label"], true);
    }
}
