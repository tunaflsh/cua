// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.

//! Public runtime facade for capture publication and capture-bound actions.

pub use crate::capture_registry::{
    admission_error_code, CaptureActionAdmission, CaptureActionError, CaptureActionRequest,
    CaptureBinding, CaptureId, CaptureIdParseError, CaptureLookupError, CapturePublication,
    CaptureService, CaptureStoreError, CaptureTarget, EncodedScreenshotDimensions,
    NativeActionDimensions, PruneOutcome, ScreenshotToActionTransform, CAPTURE_ACTION_REFUSED_CODE,
    CAPTURE_ID_INVALID_CODE,
};

/// Append `capture_id=<id>` to a `get_desktop_state` text summary when a
/// capture id was minted, keeping the structured `capture_id` visible to
/// text-only MCP/CLI consumers.
pub fn append_capture_id_summary(summary: &mut String, capture_id: Option<&str>) {
    if let Some(capture_id) = capture_id.filter(|id| !id.is_empty()) {
        summary.push_str(&format!(" capture_id={capture_id}"));
    }
}

#[cfg(test)]
mod tests {
    use super::append_capture_id_summary;

    #[test]
    fn append_capture_id_summary_skips_none_or_empty_and_appends_present() {
        let mut s = String::from("desktop screenshot 100x50 px");
        append_capture_id_summary(&mut s, None);
        append_capture_id_summary(&mut s, Some(""));
        assert_eq!(s, "desktop screenshot 100x50 px");

        append_capture_id_summary(&mut s, Some("cap_abc123"));
        assert_eq!(s, "desktop screenshot 100x50 px capture_id=cap_abc123");
    }
}
