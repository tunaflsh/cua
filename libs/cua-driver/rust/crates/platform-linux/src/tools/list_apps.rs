// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.

use async_trait::async_trait;
use cua_driver_core::{
    protocol::ToolResult,
    tool::{Tool, ToolDef},
};
use serde_json::{json, Value};

use super::impl_::{exec_basename, window_record_json};

// ── list_apps ────────────────────────────────────────────────────────────────

pub struct ListAppsTool;
static LIST_APPS_DEF: std::sync::OnceLock<ToolDef> = std::sync::OnceLock::new();

#[async_trait]
impl Tool for ListAppsTool {
    fn def(&self) -> &ToolDef {
        LIST_APPS_DEF.get_or_init(|| ToolDef {
            name: "list_apps".into(),
            description:
                "List Linux apps — both currently running and installed-but-not-running — \
                with per-app state flags:\n\n\
                - running: is a process for this app live? (pid is 0 when false)\n\
                - active: reserved (Linux X11/Wayland focus model differs from frontmost-app); \
                always false.\n\
                - kind: `\"desktop\"` for XDG `.desktop` launcher entries.\n\
                - launch_path: the launcher command from `Exec=` (field codes stripped). \
                Pass to `launch_app(launch_path=...)`.\n\
                - bundle_id: the XDG \"desktop file id\" — the `.desktop` file's path \
                relative to its XDG `applications/` root with the `.desktop` suffix \
                stripped and path separators replaced with `-` \
                (e.g. `kde4/konqbrowser.desktop` → `kde4-konqbrowser`).\n\
                - last_used: RFC3339 mtime of the `.desktop` file, when readable.\n\
                - windows: the app's current top-level windows (same records as list_windows); \
                empty for a process without one.\n\n\
                Running apps come from `/proc`. Installed apps come from XDG Desktop Entry \
                files in $XDG_DATA_HOME/applications and each $XDG_DATA_DIRS entry's \
                applications/ subdir. Entries with `NoDisplay=true` or `Hidden=true` are \
                filtered. A `.desktop` file whose launcher matches a running process \
                (by basename), or whose WM_CLASS a top-level window carries, is merged \
                into a single entry with `running: true`.\n\n\
                Use this for \"is X installed?\" as well as \"is X running?\". For per-window \
                state — visibility, geometry, titles — call list_windows instead."
                    .into(),
            input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
            read_only: true,
            destructive: false,
            idempotent: true,
            open_world: false,
        })
    }

    async fn invoke(&self, _args: Value) -> ToolResult {
        let apps = tokio::task::spawn_blocking(|| -> Vec<serde_json::Value> {
            let procs = crate::proc_fs::list_processes();
            let installed = crate::installed_apps::list_installed_apps();
            let mut windows = crate::wayland::list_windows_dispatch(None);
            if crate::wayland::is_wayland() {
                let _ = crate::wayland::rebase_windows_to_desktop_frame(&mut windows);
            }
            build_app_entries(&procs, &installed, &windows)
        })
        .await
        .unwrap_or_default();

        let running_count = apps
            .iter()
            .filter(|a| a["running"].as_bool().unwrap_or(false))
            .count();
        let total = apps.len();
        let installed_only = total - running_count;
        let mut lines = vec![format!(
            "✅ Found {total} app(s): {running_count} running, {installed_only} installed-not-running."
        )];
        for app in apps
            .iter()
            .filter(|a| a["running"].as_bool().unwrap_or(false))
        {
            let name = app["name"].as_str().unwrap_or("?");
            let pid = app["pid"].as_u64().unwrap_or(0);
            lines.push(format!("- {name} (pid {pid})"));
        }
        // Unified `apps` array + legacy `processes` alias for older callers.
        let structured = json!({
            "apps": apps,
            "processes": apps.iter().filter(|a| a["running"].as_bool().unwrap_or(false))
                .map(|a| json!({
                    "pid":  a["pid"], "name": a["name"]
                })).collect::<Vec<_>>(),
        });
        ToolResult::text(lines.join("\n")).with_structured(structured)
    }
}

fn app_window_records(
    windows: &[crate::x11::WindowInfo],
    pid: Option<u32>,
    app: Option<&crate::installed_apps::InstalledApp>,
) -> Vec<Value> {
    let Some(pid) = pid else {
        return Vec::new();
    };
    windows
        .iter()
        .filter(|w| w.pid == Some(pid))
        .filter(|w| app.is_none_or(|installed| installed.owns_window_class(&w.app_name)))
        .map(window_record_json)
        .collect()
}

/// Pick which of several `.desktop`-derived installed apps best matches a
/// running process whose basename collided. Precedence:
///   1. exact full-launch-path equality with the process's cmdline token
///      (so `/usr/bin/firefox` beats `/snap/firefox/current/firefox`)
///   2. most recently modified launcher (`last_used` desc, RFC3339 string
///      ordering is lexicographic-safe for our format)
///   3. first candidate (deterministic by source order)
fn disambiguate_installed_match(
    candidates: &[usize],
    installed: &[crate::installed_apps::InstalledApp],
    proc_key_source: &str,
) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return Some(candidates[0]);
    }

    // Look for an exact path match against the cmdline's first token.
    let proc_path = proc_key_source.split_whitespace().next().unwrap_or("");
    if !proc_path.is_empty() {
        if let Some(&idx) = candidates
            .iter()
            .find(|&&i| installed[i].launch_path == proc_path)
        {
            return Some(idx);
        }
    }

    // Fall back to the candidate with the most recent `last_used`.
    candidates
        .iter()
        .copied()
        .max_by(|&a, &b| {
            installed[a]
                .last_used
                .as_deref()
                .unwrap_or("")
                .cmp(installed[b].last_used.as_deref().unwrap_or(""))
        })
        .or_else(|| candidates.first().copied())
}

fn build_app_entries(
    procs: &[crate::proc_fs::ProcessInfo],
    installed: &[crate::installed_apps::InstalledApp],
    windows: &[crate::x11::WindowInfo],
) -> Vec<Value> {
    // An app whose launcher is not its process (`libreoffice --calc`
    // runs `soffice.bin`, `google-chrome` runs `chrome`, `gnome-terminal`
    // hands off to `gnome-terminal-server`) never matches by
    // basename. Its top-level windows still carry its WM_CLASS, so
    // owning one is what makes it running.
    let by_window: std::collections::HashMap<usize, u32> = installed
        .iter()
        .enumerate()
        .filter_map(|(i, app)| {
            windows
                .iter()
                .find(|w| w.pid.is_some() && app.owns_window_class(&w.app_name))
                .and_then(|w| w.pid)
                .map(|pid| (i, pid))
        })
        .collect();

    // Match running processes to installed apps by executable
    // basename (Exec=firefox %u → "firefox"; cmdline /usr/bin/firefox
    // → "firefox"). Many distros register multiple .desktop entries
    // sharing the same basename (e.g. several `firefox` profiles, a
    // `code` and a `code-insiders` both shelling `code`), so the
    // bucket is `Vec<usize>` — we pick a winner per running process
    // via `disambiguate_installed_match` instead of overwriting.
    let mut by_exe: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();
    for (i, app) in installed.iter().enumerate() {
        let basename = exec_basename(&app.launch_path);
        if !basename.is_empty() {
            by_exe.entry(basename).or_default().push(i);
        }
    }

    let mut consumed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in procs {
        let key_source = if !p.cmdline.is_empty() {
            &p.cmdline
        } else {
            &p.name
        };
        let basename = exec_basename(key_source);
        if basename.is_empty() {
            continue;
        }
        let candidates = by_exe.get(&basename).map(|v| v.as_slice()).unwrap_or(&[]);
        let merged =
            disambiguate_installed_match(candidates, installed, key_source).or_else(|| {
                by_window
                    .iter()
                    .filter(|(_, pid)| **pid == p.pid)
                    .map(|(idx, _)| *idx)
                    .min()
            });
        if let Some(idx) = merged {
            consumed.insert(idx);
        }
        let (name, bundle_id, launch_path, kind, last_used) = match merged {
            Some(idx) => {
                let a = &installed[idx];
                (
                    a.name.clone(),
                    Some(a.bundle_id.clone()),
                    Some(a.launch_path.clone()),
                    Some("desktop".to_owned()),
                    a.last_used.clone(),
                )
            }
            None => (
                if !p.name.is_empty() {
                    p.name.clone()
                } else {
                    basename.clone()
                },
                None,
                None,
                None,
                None,
            ),
        };
        let owned = app_window_records(windows, Some(p.pid), merged.map(|idx| &installed[idx]));
        out.push(json!({
            "pid":         p.pid,
            "bundle_id":   bundle_id,
            "name":        name,
            "running":     true,
            "active":      false,
            "kind":        kind,
            "launch_path": launch_path,
            "last_used":   last_used,
            "windows":     owned,
        }));
    }
    for (i, app) in installed.iter().enumerate() {
        if consumed.contains(&i) {
            continue;
        }
        // One process can own windows of several entries (a single
        // `soffice.bin` showing Calc and Writer): each entry with a
        // window is running under its own id.
        let window_pid = by_window.get(&i).copied();
        let owned = app_window_records(windows, window_pid, Some(app));
        out.push(json!({
            "pid":         window_pid.unwrap_or(0),
            "bundle_id":   app.bundle_id.clone(),
            "name":        app.name.clone(),
            "running":     window_pid.is_some(),
            "active":      false,
            "kind":        "desktop",
            "launch_path": app.launch_path.clone(),
            "last_used":   app.last_used.clone(),
            "windows":     owned,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{app_window_records, build_app_entries};
    use crate::installed_apps::InstalledApp;
    use crate::wayland::hyprland::{DesktopFrame, FrameOutput};
    use crate::x11::WindowInfo;
    use serde_json::json;

    #[test]
    fn app_windows_rebase_into_desktop_frame_and_keep_zero_size_untouched() {
        let frame = DesktopFrame {
            x: 0,
            y: -520,
            width: 1920,
            height: 1600,
            scale: 1.0,
            outputs: vec![
                FrameOutput {
                    name: "DP-1".into(),
                    x: 0,
                    y: -520,
                    width: 1920,
                    height: 520,
                },
                FrameOutput {
                    name: "DP-2".into(),
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
            ],
        };
        let app = InstalledApp {
            name: "Example".into(),
            bundle_id: "org.example.App".into(),
            launch_path: "/usr/bin/example".into(),
            last_used: None,
            startup_wm_class: Some("example".into()),
        };
        let mut windows = vec![
            WindowInfo {
                xid: 1,
                pid: Some(77),
                app_name: "example".into(),
                title: "Placed".into(),
                is_on_screen: true,
                z_index: None,
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            WindowInfo {
                xid: 2,
                pid: Some(77),
                app_name: "example".into(),
                title: "Hidden".into(),
                is_on_screen: false,
                z_index: None,
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
        ];

        frame.rebase_windows(&mut windows);
        let records = app_window_records(&windows, Some(77), Some(&app));

        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0]["bounds"],
            json!({ "x": 0, "y": 520, "width": 800, "height": 600 })
        );
        assert_eq!(
            (&records[0]["x"], &records[0]["y"]),
            (&json!(0), &json!(520))
        );
        assert_eq!(
            records[1]["bounds"],
            json!({ "x": 0, "y": 0, "width": 0, "height": 0 })
        );
        assert_eq!((&records[1]["x"], &records[1]["y"]), (&json!(0), &json!(0)));
    }

    #[test]
    fn list_apps_excludes_kernel_threads_and_keeps_empty_cmdline_userspace_apps() {
        let dir = tempfile::tempdir().expect("temp proc");
        let write_proc = |pid: u32, status: &str, stat: Option<&str>, cmdline: &[u8]| {
            let pdir = dir.path().join(pid.to_string());
            std::fs::create_dir_all(&pdir).expect("mkdir pid");
            std::fs::write(pdir.join("status"), status).expect("write status");
            if let Some(stat) = stat {
                std::fs::write(pdir.join("stat"), stat).expect("write stat");
            }
            std::fs::write(pdir.join("cmdline"), cmdline).expect("write cmdline");
        };

        write_proc(
            2,
            "Name:\tkthreadd\nState:\tS (sleeping)\nPid:\t2\nPPid:\t0\nKthread:\t1\n",
            None,
            b"",
        );
        write_proc(
            15,
            "Name:\tkworker/0:1\nState:\tI (idle)\nPid:\t15\nPPid:\t2\n",
            Some("15 (kworker/0:1) I 2 0 0 0 -1 2129984 0"),
            b"",
        );
        write_proc(
            101,
            "Name:\tfirefox\nState:\tS (sleeping)\nPid:\t101\nPPid:\t1\nKthread:\t0\n",
            None,
            b"/usr/bin/firefox\0",
        );
        write_proc(
            102,
            "Name:\tuser-daemon\nState:\tS (sleeping)\nPid:\t102\nPPid:\t1\nKthread:\t0\n",
            None,
            b"",
        );

        let procs = crate::proc_fs::list_processes_in(dir.path());
        let installed = vec![InstalledApp {
            name: "Firefox".into(),
            bundle_id: "firefox".into(),
            launch_path: "/usr/bin/firefox".into(),
            last_used: None,
            startup_wm_class: None,
        }];
        let apps = build_app_entries(&procs, &installed, &[]);

        let names: Vec<&str> = apps.iter().filter_map(|a| a["name"].as_str()).collect();
        assert_eq!(names, vec!["Firefox", "user-daemon"]);
        assert!(apps.iter().all(|a| a["running"] == true));
    }
}
