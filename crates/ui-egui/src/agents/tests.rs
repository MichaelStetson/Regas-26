//! The tools on a BananaV without a window, the MCP server on them, and
//! the open window's line: its calls run between frames, what writes
//! waits for the user's yes.

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::{Backend, Headless, Outcome};

fn args(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn call(h: &mut Headless, tool: &str, a: Value) -> Outcome {
    h.call(tool, &args(a))
}

fn ok(h: &mut Headless, tool: &str, a: Value) -> Value {
    match call(h, tool, a) {
        Ok(o) => o.value,
        Err(e) => panic!("{tool}: {e}"),
    }
}

fn demo() -> Headless {
    crate::i18n::set_language(crate::i18n::Language::English);
    let mut h = Headless::new();
    h.app.load_demo();
    h.pump();
    h
}

/// Tracks, events, markers, envelopes, undo and redo, and the model as
/// JSON, read and patched.
#[test]
fn the_tools_edit_a_project() {
    let mut h = demo();
    let info = ok(&mut h, "project_info", json!({"detail": true}));
    let tracks = info["tracks"].as_u64().expect("tracks");
    assert!(tracks >= 2, "{info}");
    assert_eq!(
        info["track_list"].as_array().map(Vec::len),
        Some(tracks as usize)
    );
    // A track at the top, named.
    let t = ok(
        &mut h,
        "add_track",
        json!({"kind": "video", "index": 0, "name": "Titles"}),
    );
    assert_eq!(t["index"], 0);
    assert_eq!(t["name"], "Titles");
    assert_eq!(
        ok(&mut h, "list_tracks", json!({}))["tracks"]
            .as_array()
            .map(Vec::len),
        Some(tracks as usize + 1)
    );
    let t = ok(
        &mut h,
        "set_track",
        json!({"track": 0, "muted": true, "level": 0.5}),
    );
    assert_eq!(t["muted"], true);
    assert_eq!(t["level"], 0.5);
    // The demo's first event: moved, trimmed, split, the piece deleted.
    let events = ok(&mut h, "list_events", json!({}))["events"].clone();
    let first = events[0].clone();
    let id = first["id"].as_u64().expect("an id");
    let start = first["start"].as_f64().expect("a start");
    let moved = ok(
        &mut h,
        "move_event",
        json!({"event": id, "start": start + 1.0}),
    );
    assert!(
        (moved["start"].as_f64().unwrap() - (start + 1.0)).abs() < 0.05,
        "{moved}"
    );
    let end = moved["end"].as_f64().unwrap();
    let trimmed = ok(&mut h, "trim_event", json!({"event": id, "end": end - 0.5}));
    assert!(
        (trimmed["end"].as_f64().unwrap() - (end - 0.5)).abs() < 0.05,
        "{trimmed}"
    );
    let middle = (trimmed["start"].as_f64().unwrap() + trimmed["end"].as_f64().unwrap()) / 2.0;
    let split = ok(&mut h, "split_event", json!({"event": id, "at": middle}));
    let piece = split["new_events"][0]["id"].as_u64().expect("the piece");
    let changed = ok(
        &mut h,
        "set_event",
        json!({"event": id, "fade_in": 0.25, "fade_in_curve": "linear"}),
    );
    assert!(
        (changed["fade_in"].as_f64().unwrap() - 0.25).abs() < 0.05,
        "{changed}"
    );
    ok(&mut h, "delete_events", json!({"events": [piece]}));
    assert!(call(&mut h, "set_event", json!({"event": piece, "muted": true})).is_err());
    // Undone and redone.
    let undone = ok(&mut h, "undo", json!({}));
    assert!(undone["undone"].is_string(), "{undone}");
    assert!(call(&mut h, "set_event", json!({"event": piece, "muted": true})).is_ok());
    ok(&mut h, "undo", json!({}));
    ok(&mut h, "redo", json!({}));
    // Markers and regions.
    let m = ok(&mut h, "add_marker", json!({"at": 1.0, "name": "Here"}));
    ok(
        &mut h,
        "add_region",
        json!({"start": 2.0, "end": 3.0, "name": "Part"}),
    );
    let marks = ok(&mut h, "list_markers", json!({}));
    assert!(
        marks["markers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "Here")
    );
    assert!(
        marks["regions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["name"] == "Part")
    );
    ok(&mut h, "delete_marker", json!({"marker": m["id"]}));
    // An envelope on the video track of the event.
    let track = first["track"].as_u64().unwrap() + 1;
    let kind = ok(&mut h, "list_tracks", json!({}))["tracks"][track as usize]["kind"].clone();
    let env = if kind == "video" {
        "composite_level"
    } else {
        "volume"
    };
    let e = ok(
        &mut h,
        "set_envelope",
        json!({"track": track, "kind": env, "points": [{"at": 0.0, "value": 1.0}, {"at": 2.0, "value": 0.5, "curve": "linear"}]}),
    );
    let points = e["envelopes"][0]["points"]
        .as_array()
        .expect("points")
        .len();
    assert!(points >= 2, "{e}");
    // The model as JSON: read, patched, and a patch that breaks it refused.
    let width = ok(
        &mut h,
        "project_json",
        json!({"pointer": "/settings/width"}),
    )["value"]
        .clone();
    assert_eq!(width, info["settings"]["width"]);
    ok(
        &mut h,
        "patch_project",
        json!({"patch": [{"op": "replace", "path": "/tracks/0/name", "value": "Patched"}]}),
    );
    assert_eq!(
        ok(&mut h, "list_tracks", json!({}))["tracks"][0]["name"],
        "Patched"
    );
    let before = h.app.history.revision();
    assert!(
        call(
            &mut h,
            "patch_project",
            json!({"patch": [{"op": "replace", "path": "/next_id", "value": 0}]})
        )
        .is_err()
    );
    assert_eq!(h.app.history.revision(), before, "nothing changed");
    // Checked arguments.
    let e = call(&mut h, "add_marker", json!({"time": 1.0})).unwrap_err();
    assert!(e.contains("time"), "{e}");
    assert!(call(&mut h, "play", json!({})).is_err(), "the window's own");
    // A new project.
    let p = ok(
        &mut h,
        "new_project",
        json!({"width": 1280, "height": 720, "frame_rate": 29.97}),
    );
    assert_eq!(p["settings"]["width"], 1280);
    // NTSC's exact rate, 30000/1001.
    assert!((p["settings"]["frame_rate"].as_f64().unwrap() - 29.97).abs() < 0.001);
    assert_eq!(p["dirty"], false);
}

/// An effect added to an event, its parameters read, set and keyframed; a
/// generated title placed and its text changed; a frame seen.
#[test]
fn the_tools_set_effects_and_see_frames() {
    let mut h = demo();
    let video = ok(
        &mut h,
        "list_available_effects",
        json!({"kind": "video", "search": "blur"}),
    );
    let id = video["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|e| {
            e["id"]
                .as_str()
                .filter(|i| i.starts_with("org.regas."))
                .map(str::to_string)
        })
        .expect("one of Regas's blurs");
    let events = ok(&mut h, "list_events", json!({}))["events"].clone();
    let event = events
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let t = e["track"].as_u64().unwrap() as usize;
            h.app.project().tracks[t].kind == bv_timeline::TrackKind::Video
        })
        .expect("a video event")
        .clone();
    let ev = event["id"].as_u64().unwrap();
    let added = ok(&mut h, "add_effect", json!({"event": ev, "effect": id}));
    let index = added["index"].as_u64().unwrap();
    let param = added["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["type"] == "number" && p["min"].is_number() && p["max"].is_number())
        .expect("a number to set")
        .clone();
    let name = param["name"].as_str().unwrap();
    let (lo, hi) = (
        param["min"].as_f64().unwrap(),
        param["max"].as_f64().unwrap(),
    );
    let mid = (lo + hi) / 2.0;
    let set = ok(
        &mut h,
        "set_effect",
        json!({"event": ev, "index": index, "values": {name: mid}}),
    );
    let got = set["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap()["value"]
        .as_f64()
        .unwrap();
    assert!((got - mid).abs() < 1e-6, "{got} {mid}");
    // Keyframed at the event's middle: two keyframes, from its start.
    let at = (event["start"].as_f64().unwrap() + event["end"].as_f64().unwrap()) / 2.0;
    let keyed = ok(
        &mut h,
        "set_effect",
        json!({"event": ev, "index": index, "values": {name: hi}, "at": at}),
    );
    let p = keyed["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap()
        .clone();
    assert_eq!(p["keyframes"].as_array().map(Vec::len), Some(2), "{p}");
    // Animated: a value without `at` is refused until its keyframes go.
    assert!(
        call(
            &mut h,
            "set_effect",
            json!({"event": ev, "index": index, "values": {name: lo}})
        )
        .is_err()
    );
    ok(
        &mut h,
        "set_effect",
        json!({"event": ev, "index": index, "values": {name: lo}, "clear_keyframes": true}),
    );
    let chain = ok(&mut h, "list_effects", json!({"event": ev}));
    assert_eq!(
        chain["effects"].as_array().map(Vec::len),
        Some(index as usize + 1)
    );
    ok(
        &mut h,
        "remove_effect",
        json!({"event": ev, "index": index}),
    );
    // Titles & Text on a track of its own.
    ok(&mut h, "add_track", json!({"kind": "video", "index": 0}));
    let title = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "org.regas.TitlesText", "track": 0, "at": 0.0, "length": 3.0, "values": {"text": "Hello"}}),
    );
    let t = title["events"][0]["id"]
        .as_u64()
        .expect("the title's event");
    let g = ok(&mut h, "get_generated_media", json!({"event": t}));
    let text = g["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "text")
        .unwrap()["value"]
        .clone();
    assert_eq!(text, "Hello");
    let g = ok(
        &mut h,
        "set_generated_media",
        json!({"event": t, "values": {"text": "Bye"}}),
    );
    let text = g["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "text")
        .unwrap()["value"]
        .clone();
    assert_eq!(text, "Bye");
    // A frame, as a picture.
    let out = call(&mut h, "preview_frame", json!({"at": 1.0, "width": 320})).expect("a frame");
    let png = out.image.expect("a picture");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(out.value["width"], 320);
    let templates = ok(&mut h, "list_render_templates", json!({"search": "wav"}));
    assert!(!templates["templates"].as_array().unwrap().is_empty());
}

/// A render started, followed until done: its file there.
#[test]
fn a_render_goes_to_its_file() {
    let mut h = demo();
    let dir = std::env::temp_dir().join(format!("bv-agents-render-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("sound.wav");
    let _ = std::fs::remove_file(&file);
    let started = ok(
        &mut h,
        "render",
        json!({"path": file.to_string_lossy(), "from": 0.0, "to": 1.0}),
    );
    assert!(
        started["template"].as_str().unwrap().starts_with("wav"),
        "{started}"
    );
    let t0 = Instant::now();
    let status = loop {
        h.idle();
        let s = ok(&mut h, "render_status", json!({}));
        if !matches!(s["state"].as_str(), Some("starting" | "running")) {
            break s;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "the render ends");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(status["state"], "done", "{status}");
    assert!(file.exists());
    assert!(
        call(&mut h, "render", json!({"path": file.to_string_lossy()})).is_err(),
        "not over it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The MCP server: the handshake, the tools listed, a call that edits.
#[test]
fn an_mcp_client_edits_a_project() {
    let mut h = demo();
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"add_marker","arguments":{"at":2.5,"name":"From MCP"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"preview_frame","arguments":{"width":64}}}"#,
    ];
    let input = Box::new(std::io::Cursor::new(lines.join("\n").into_bytes()));
    let mut out = Vec::new();
    super::mcp::serve(&mut h, input, &mut out).expect("served");
    let replies: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    let tools = replies[1]["result"]["tools"].as_array().unwrap();
    assert!(tools.len() > 40, "{}", tools.len());
    assert!(
        !tools.iter().any(|t| t["name"] == "play"),
        "headless: no playback"
    );
    assert_eq!(replies[2]["result"]["isError"], false);
    assert!(h.app.project().markers.iter().any(|m| m.name == "From MCP"));
    let content = replies[3]["result"]["content"].as_array().unwrap();
    assert!(
        content
            .iter()
            .any(|c| c["type"] == "image" && c["mimeType"] == "image/png")
    );
}

/// The open window with agents allowed: a client's call runs between its
/// frames; one that writes waits for the user's yes, and a no is the
/// agent's answer.
#[test]
fn the_window_runs_agents_calls_and_asks_first() {
    use crate::app::BananaApp;
    crate::i18n::set_language(crate::i18n::Language::English);
    let dir = std::env::temp_dir().join(format!("bv-agents-window-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let address = dir.join("agents.json");
    let ctx = crate::egui::Context::default();
    let mut app = BananaApp::new(ctx.clone());
    app.welcome_for_review("closed");
    app.settings = app.settings.unsaved();
    app.load_demo();
    app.agents.address = Some(address.clone());
    app.settings.mods.agents = true;
    let frame = |app: &mut BananaApp| {
        let raw = crate::egui::RawInput {
            screen_rect: Some(crate::egui::Rect::from_min_size(
                crate::egui::Pos2::ZERO,
                crate::egui::vec2(1600.0, 960.0),
            )),
            focused: false,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    frame(&mut app);
    assert!(app.agents_listening().0, "listening");
    // A call that edits: done in a frame.
    let file = address.clone();
    let client = std::thread::spawn(move || {
        let mut live = super::link::Live::at(file);
        let marker = live.call("add_marker", &args(json!({"at": 1.0, "name": "Live"})));
        let save = live.call(
            "save_project",
            &args(json!({"path": "C:/nowhere/x.regas"})),
        );
        (marker, save)
    });
    let t0 = Instant::now();
    while app.agent_asks() == 0 {
        frame(&mut app);
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "the client's calls came"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.project().markers.iter().any(|m| m.name == "Live"));
    // Saving waits for the user: a no.
    app.agent_answer(false);
    let (marker, save) = client.join().expect("the client");
    assert!(marker.is_ok());
    assert_eq!(save.unwrap_err(), "The user said no.");
    // Agents off: the window stops listening.
    app.settings.mods.agents = false;
    frame(&mut app);
    assert!(!app.agents_listening().0);
    assert!(!address.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Atomic batch transactions: single undo step on commit, full rollback on error,
/// rejection of nested batch / project-replacing tools, plus multi-step undo/redo & history_info.
#[test]
fn batch_commits_atomically_and_rolls_back_on_error() {
    let mut h = demo();
    let tracks_before = ok(&mut h, "list_tracks", json!({}))["tracks"]
        .as_array()
        .unwrap()
        .len();
    let depth_before = ok(&mut h, "history_info", json!({}))["undo_depth"]
        .as_u64()
        .unwrap();

    // Multi-op batch must consume exactly 1 undo step.
    let res = ok(
        &mut h,
        "batch",
        json!({
            "operations": [
                {"tool": "add_track", "arguments": {"kind": "video", "index": 0, "name": "BatchTrack", "composite_mode": "add"}},
                {"tool": "add_marker", "arguments": {"at": 1.5, "name": "BatchMark"}},
                {"tool": "set_track", "arguments": {"track": 0, "level": 0.75, "bypass_motion_blur": true}},
            ]
        }),
    );
    assert_eq!(res["count"], 3);
    assert_eq!(res["succeeded"], 3);
    assert_eq!(res["failed"], 0);
    assert_eq!(
        ok(&mut h, "history_info", json!({}))["undo_depth"]
            .as_u64()
            .unwrap(),
        depth_before + 1,
        "batch must collapse into 1 undo step"
    );
    assert_eq!(
        ok(&mut h, "list_tracks", json!({}))["tracks"][0]["name"],
        "BatchTrack"
    );
    assert_eq!(
        ok(&mut h, "list_tracks", json!({}))["tracks"][0]["bypass_motion_blur"],
        true
    );

    // One undo reverts all 3 edits.
    ok(&mut h, "undo", json!({}));
    assert_eq!(
        ok(&mut h, "list_tracks", json!({}))["tracks"]
            .as_array()
            .unwrap()
            .len(),
        tracks_before
    );
    assert!(
        !h.app
            .project()
            .markers
            .iter()
            .any(|m| m.name == "BatchMark")
    );

    // Failing step with stop_on_error: true rolls back earlier steps cleanly.
    let depth_pre_fail = ok(&mut h, "history_info", json!({}))["undo_depth"]
        .as_u64()
        .unwrap();
    let err = call(
        &mut h,
        "batch",
        json!({
            "operations": [
                {"tool": "add_marker", "arguments": {"at": 2.0, "name": "ShouldRollback"}},
                {"tool": "set_event", "arguments": {"event": 999_999, "muted": true}},
            ]
        }),
    )
    .unwrap_err();
    assert!(err.contains("step 1") && err.contains("set_event"), "{err}");
    assert!(
        !h.app
            .project()
            .markers
            .iter()
            .any(|m| m.name == "ShouldRollback"),
        "earlier step must be rolled back"
    );
    assert_eq!(
        ok(&mut h, "history_info", json!({}))["undo_depth"]
            .as_u64()
            .unwrap(),
        depth_pre_fail
    );

    // Nested batch and project-replacing tools inside batch are rejected.
    assert!(
        call(
            &mut h,
            "batch",
            json!({"operations": [{"tool": "batch", "arguments": {"operations": []}}]})
        )
        .is_err()
    );
    assert!(
        call(
            &mut h,
            "batch",
            json!({"operations": [{"tool": "new_project", "arguments": {}}]})
        )
        .is_err()
    );

    // Multi-step undo & redo with `count`.
    ok(&mut h, "add_marker", json!({"at": 1.0, "name": "M1"}));
    ok(&mut h, "add_marker", json!({"at": 2.0, "name": "M2"}));
    let u = ok(&mut h, "undo", json!({"count": 2}));
    assert_eq!(u["count"], 2);
    assert!(!h.app.project().markers.iter().any(|m| m.name == "M1"));
    let r = ok(&mut h, "redo", json!({"count": 2}));
    assert_eq!(r["count"], 2);
    assert!(h.app.project().markers.iter().any(|m| m.name == "M2"));
}

/// Pan/Crop normalized round-trip + batch keyframes, and 2D/3D Track Motion.
#[test]
fn pan_crop_and_track_motion_round_trip() {
    let mut h = demo();
    let events = ok(&mut h, "list_events", json!({}))["events"].clone();
    let video_ev = events
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let t = e["track"].as_u64().unwrap() as usize;
            h.app.project().tracks[t].kind == bv_timeline::TrackKind::Video
        })
        .expect("video event")
        .clone();
    let ev_id = video_ev["id"].as_u64().unwrap();
    let ev_start = video_ev["start"].as_f64().unwrap();
    let ev_track = video_ev["track"].as_u64().unwrap();

    // Single normalized Pan/Crop set -> read back accurately.
    let pc = ok(
        &mut h,
        "set_pan_crop",
        json!({
            "event": ev_id,
            "zoom": 1.5,
            "x": 0.2,
            "y": -0.1,
            "rotation_deg": 15.0,
            "flip_h": true,
            "curve": "smooth",
            "smoothness": 0.5,
        }),
    );
    let cur = &pc["current"];
    assert!((cur["zoom"].as_f64().unwrap() - 1.5).abs() < 1e-3, "{cur}");
    assert!((cur["x"].as_f64().unwrap() - 0.2).abs() < 1e-3, "{cur}");
    assert!((cur["y"].as_f64().unwrap() - (-0.1)).abs() < 1e-3, "{cur}");
    assert!((cur["rotation_deg"].as_f64().unwrap() - 15.0).abs() < 1e-2, "{cur}");
    assert_eq!(cur["flip_h"], true);

    // Batch Pan/Crop keyframes in 1 call.
    let pc2 = ok(
        &mut h,
        "set_pan_crop",
        json!({
            "event": ev_id,
            "clear_keyframes": true,
            "keyframes": [
                {"at": ev_start, "zoom": 1.0, "x": 0.0, "y": 0.0, "curve": "smooth"},
                {"at": ev_start + 1.0, "zoom": 2.0, "x": 0.25, "y": -0.15, "curve": "smooth"},
            ]
        }),
    );
    assert_eq!(pc2["keyframes"].as_array().map(Vec::len), Some(2), "{pc2}");
    let mid = ok(&mut h, "get_pan_crop", json!({"event": ev_id, "at": ev_start + 0.5}));
    let mid_zoom = mid["current"]["zoom"].as_f64().unwrap();
    assert!(mid_zoom > 1.1 && mid_zoom < 1.9, "interpolated zoom: {mid_zoom}");

    // 2D Track Motion with drop shadow + 3D Track Motion auto-upgrade.
    let tm2 = ok(
        &mut h,
        "set_track_motion",
        json!({
            "track": ev_track,
            "x": 0.1,
            "y": -0.05,
            "scale_x": 0.75,
            "scale_y": 0.75,
            "rot_z": -5.0,
            "shadow": {"enabled": true, "blur": 0.35, "intensity": 0.8},
        }),
    );
    assert!((tm2["current_2d"]["scale_x"].as_f64().unwrap() - 0.75).abs() < 1e-3);
    assert_eq!(tm2["shadow"]["enabled"], true);

    let tm3 = ok(
        &mut h,
        "set_track_motion",
        json!({
            "track": ev_track,
            "keyframes": [
                {"at": 0.0, "z": 0.2, "rot_y": -12.0, "scale_x": 0.8, "scale_y": 0.8},
                {"at": 1.0, "z": 0.0, "rot_y": 0.0, "scale_x": 1.0, "scale_y": 1.0},
            ]
        }),
    );
    assert_eq!(tm3["is_3d"], true);
    assert_eq!(tm3["keyframes_3d"].as_array().map(Vec::len), Some(2));
}

/// Preview strip contact sheet & raw media frame preview.
#[test]
fn preview_strip_and_media_frame_produce_valid_pngs() {
    let mut h = demo();
    let strip = call(
        &mut h,
        "preview_strip",
        json!({"from": 0.0, "to": 2.0, "count": 4, "cols": 2, "thumb_width": 160}),
    )
    .expect("preview_strip");
    let png = strip.image.expect("strip PNG");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(strip.value["count"], 4);
    assert_eq!(strip.value["cols"], 2);
    assert_eq!(strip.value["rows"], 2);
    assert_eq!(strip.value["timestamps"].as_array().map(Vec::len), Some(4));
    let decoded = bv_png::decode(&png).expect("valid PNG");
    assert_eq!(decoded.width, strip.value["width"].as_u64().unwrap() as u32);
    assert_eq!(decoded.height, strip.value["height"].as_u64().unwrap() as u32);

    // Inspect a video media item directly without placing it.
    let media_list = ok(&mut h, "list_media", json!({}))["media"].clone();
    if let Some(vid) = media_list
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["video"].is_object())
    {
        let mid = vid["id"].as_u64().unwrap();
        let mf = call(
            &mut h,
            "preview_media_frame",
            json!({"media": mid, "at": 0.0, "width": 160}),
        )
        .expect("preview_media_frame");
        let mpng = mf.image.expect("media PNG");
        assert_eq!(&mpng[..8], b"\x89PNG\r\n\x1a\n");
    }
}

/// Subtitle import (SRT + CSV) and SRT export round-trip.
#[test]
fn subtitles_import_and_export_round_trip() {
    let mut h = demo();
    let srt = "1\n00:00:00,500 --> 00:00:02,000\nHello World\n\n2\n00:00:02,500 --> 00:00:04,000\nSecond Line\n";
    let imp = ok(
        &mut h,
        "import_subtitles",
        json!({"text": srt, "animation": "pop", "font": "Segoe UI", "size": 30}),
    );
    assert_eq!(imp["count"], 2);
    assert_eq!(imp["track_name"], "Subtitles");

    let exp = ok(&mut h, "export_subtitles", json!({}));
    assert_eq!(exp["count"], 2);
    let out_srt = exp["srt"].as_str().unwrap();
    assert!(out_srt.contains("Hello World"), "{out_srt}");
    assert!(out_srt.contains("Second Line"), "{out_srt}");
    assert!(out_srt.contains("00:00:00,500 --> 00:00:02,000"), "{out_srt}");

    // CSV import too.
    let csv = "start,end,text\n0.0,1.0,First CSV\n1.5,2.5,Second CSV\n";
    let imp_csv = ok(
        &mut h,
        "import_subtitles",
        json!({"text": csv, "format": "csv", "track_name": "CSV Subs"}),
    );
    assert_eq!(imp_csv["count"], 2);
}

/// Batch keyframes, Bézier handles, remove_at, clone_unique, adjustment/test_tone generators,
/// and single-undo-step set_transition.
#[test]
fn effects_bezier_batch_keyframes_clone_unique_and_single_undo_transition() {
    let mut h = demo();
    let events = ok(&mut h, "list_events", json!({}))["events"].clone();
    let video_ev = events
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let t = e["track"].as_u64().unwrap() as usize;
            h.app.project().tracks[t].kind == bv_timeline::TrackKind::Video
        })
        .expect("video event")
        .clone();
    let ev = video_ev["id"].as_u64().unwrap();
    let ev_start = video_ev["start"].as_f64().unwrap();

    // Add blur effect and author batch Bézier keyframes with handles.
    let blurs = ok(
        &mut h,
        "list_available_effects",
        json!({"kind": "video", "search": "blur"}),
    );
    let blur_id = blurs["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|e| {
            e["id"]
                .as_str()
                .filter(|i| i.starts_with("org.regas."))
                .map(str::to_string)
        })
        .expect("blur");
    let added = ok(&mut h, "add_effect", json!({"event": ev, "effect": blur_id}));
    let idx = added["index"].as_u64().unwrap();
    let param = added["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["type"] == "number" && p["min"].is_number() && p["max"].is_number())
        .expect("numeric param")
        .clone();
    let pname = param["name"].as_str().unwrap();
    let lo = param["min"].as_f64().unwrap();
    let hi = param["max"].as_f64().unwrap();

    let set = ok(
        &mut h,
        "set_effect",
        json!({
            "event": ev,
            "index": idx,
            "keyframes": [
                {
                    "at": ev_start,
                    "values": {pname: lo},
                    "curve": "bezier",
                    "handles": {"in_x": -0.1, "in_y": 0.0, "out_x": 0.25, "out_y": 0.1},
                },
                {
                    "at": ev_start + 1.0,
                    "values": {pname: hi},
                    "curve": "bezier_split",
                },
            ]
        }),
    );
    let p_json = set["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == pname)
        .unwrap();
    let kfs = p_json["keyframes"].as_array().expect("keyframes");
    assert_eq!(kfs.len(), 2, "{p_json}");
    assert_eq!(kfs[0]["curve"], "bezier");
    assert!(kfs[0]["handles"].is_array(), "{p_json}");
    assert_eq!(kfs[1]["curve"], "bezier_split");

    // remove_at deletes the keyframe at ev_start + 1.0.
    let removed = ok(
        &mut h,
        "set_effect",
        json!({"event": ev, "index": idx, "remove_at": ev_start + 1.0}),
    );
    let p_after = removed["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == pname)
        .unwrap();
    assert!(p_after.get("keyframes").is_none(), "single remaining keyframe collapses: {p_after}");

    // set_transition (side: "in") with effect + length is ONE undo step.
    let trans = ok(&mut h, "list_available_effects", json!({"kind": "transition"}));
    let trans_id = trans["effects"][0]["id"].as_str().unwrap().to_string();
    let depth_before = ok(&mut h, "history_info", json!({}))["undo_depth"]
        .as_u64()
        .unwrap();
    let tr_res = ok(
        &mut h,
        "set_transition",
        json!({"event": ev, "side": "in", "effect": trans_id, "length": 0.5}),
    );
    assert_eq!(tr_res["transition_in"], trans_id);
    assert_eq!(
        ok(&mut h, "history_info", json!({}))["undo_depth"]
            .as_u64()
            .unwrap(),
        depth_before + 1,
        "set_transition must be 1 atomic undo step"
    );

    // Adjustment & test_tone generated media + clone_unique.
    let adj = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "adjustment", "at": 0.0, "length": 2.0}),
    );
    assert_eq!(adj["events"].as_array().map(Vec::len), Some(1));
    let tone = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "test_tone", "at": 0.0, "length": 1.0, "values": {"frequency_hz": 440.0, "level_db": -12.0}}),
    );
    assert_eq!(tone["events"].as_array().map(Vec::len), Some(1));

    // Duplicate a title and mutate with clone_unique: true -> original stays unchanged.
    ok(&mut h, "add_track", json!({"kind": "video", "index": 0}));
    let title = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "org.regas.TitlesText", "track": 0, "at": 0.0, "length": 2.0, "values": {"text": "Original"}}),
    );
    assert!(title["parameters"].is_array(), "add_generated_media returns params");
    let t1 = title["events"][0]["id"].as_u64().unwrap();
    let t2 = ok(&mut h, "duplicate_event", json!({"event": t1, "at": 3.0}))["id"]
        .as_u64()
        .unwrap();
    ok(
        &mut h,
        "set_generated_media",
        json!({"event": t2, "values": {"text": "Cloned"}, "clone_unique": true}),
    );
    let g1 = ok(&mut h, "get_generated_media", json!({"event": t1}));
    let g2 = ok(&mut h, "get_generated_media", json!({"event": t2}));
    let txt_of = |g: &Value| {
        g["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "text")
            .unwrap()["value"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(txt_of(&g1), "Original");
    assert_eq!(txt_of(&g2), "Cloned");
}

/// Project diagnostics, pro creator tools, presets, fonts, ducking, video bus, and render_wait.
#[test]
fn diagnose_and_pro_creator_tools_work_end_to_end() {
    let mut h = demo();
    // Create a clean project to test diagnose_project deterministically.
    ok(
        &mut h,
        "new_project",
        json!({"width": 1920, "height": 1080, "frame_rate": 60, "resample": "disable", "motion_blur": "pyramid", "render_quality": "best"}),
    );
    // Validate new_project rejects out-of-range sample_rate.
    assert!(call(&mut h, "new_project", json!({"sample_rate": 100})).is_err());

    let t0 = ok(&mut h, "add_track", json!({"kind": "video", "name": "V1"}));
    assert_eq!(t0["index"], 0);
    ok(&mut h, "add_track", json!({"kind": "audio", "name": "Voice"}));
    ok(&mut h, "add_track", json!({"kind": "audio", "name": "Music"}));

    // Place two solid color clips with a black gap + a micro-sliver.
    let c1 = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "solid_color", "track": 0, "at": 0.0, "length": 1.0}),
    )["events"][0]["id"]
        .as_u64()
        .unwrap();
    let c2 = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "solid_color", "track": 0, "at": 2.0, "length": 1.0}),
    )["events"][0]["id"]
        .as_u64()
        .unwrap();
    let sliver = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "solid_color", "track": 0, "at": 3.0, "length": 0.05}),
    )["events"][0]["id"]
        .as_u64()
        .unwrap();

    // Add 1 marker (triggers YouTube chapter warning < 3 chapters).
    ok(&mut h, "add_marker", json!({"at": 1.0, "name": "Only One"}));

    let diag = ok(&mut h, "diagnose_project", json!({}));
    assert_eq!(diag["healthy"], false);
    let cats: Vec<&str> = diag["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["category"].as_str())
        .collect();
    assert!(cats.contains(&"black_gap"), "{cats:?}");
    assert!(cats.contains(&"micro_sliver"), "{cats:?}");
    assert!(cats.contains(&"youtube_chapters"), "{cats:?}");

    // Close gaps (c2 closes 1.0..2.0, then sliver closes 2.0..3.0 -> 2 gaps closed) & insert transition between c1 and c2.
    let closed = ok(&mut h, "close_gaps", json!({"track": 0}));
    assert_eq!(closed["gaps_closed"], 2);
    let trans_id = ok(&mut h, "list_available_effects", json!({"kind": "transition"}))["effects"][0]
        ["id"]
        .as_str()
        .unwrap()
        .to_string();
    let itb = ok(
        &mut h,
        "insert_transition_between",
        json!({"event_a": c1, "event_b": c2, "effect": trans_id, "length": 0.25}),
    );
    assert_eq!(itb["effect"], trans_id);

    // Copy effects from c1 to c2.
    let fx_id = ok(&mut h, "list_available_effects", json!({"kind": "video", "search": "color"}))
        ["effects"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    ok(&mut h, "add_effect", json!({"event": c1, "effect": fx_id}));
    let copied = ok(
        &mut h,
        "copy_effects",
        json!({"from_event": c1, "to_events": [c2], "include_pan_crop": true}),
    );
    assert_eq!(copied["effects_copied"], 1);
    assert_eq!(copied["pan_crop_copied"], true);

    // Delete sliver (deterministic grouped: false default).
    ok(&mut h, "delete_events", json!({"events": [sliver]}));

    // Presets, fonts, voice polish, aspect preset, ducking, video bus, chapters, beat_sync_clips.
    let presets = ok(
        &mut h,
        "list_effect_presets",
        json!({"effect": "org.regas.ColorCorrector"}),
    );
    assert!(presets["presets"].is_array());
    if let Some(first_preset) = presets["presets"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|p| p["name"].as_str())
    {
        let cc = ok(
            &mut h,
            "add_effect",
            json!({"event": c1, "effect": "org.regas.ColorCorrector"}),
        );
        let applied = ok(
            &mut h,
            "apply_effect_preset",
            json!({"event": c1, "index": cc["index"], "preset": first_preset}),
        );
        assert_eq!(applied["id"], "org.regas.ColorCorrector");
    }
    ok(&mut h, "add_marker", json!({"at": 2.0, "name": "Beat 2"}));
    ok(&mut h, "add_marker", json!({"at": 3.0, "name": "Beat 3"}));
    let bs = ok(
        &mut h,
        "beat_sync_clips",
        json!({"track": 0, "beats_per_cut": 1, "crossfade": 0.1}),
    );
    assert_eq!(bs["synced"], 2);
    let fonts = ok(&mut h, "list_fonts", json!({}));
    assert!(fonts["fonts"].is_array());
    let vp = ok(&mut h, "apply_voice_polish", json!({"track": 1}));
    assert_eq!(vp["effects_added"].as_array().map(Vec::len), Some(4));
    let asp = ok(&mut h, "switch_aspect_preset", json!({"preset": "shorts_9_16"}));
    assert_eq!(asp["width"], 1080);
    assert_eq!(asp["height"], 1920);
    let duck = ok(
        &mut h,
        "configure_ducking",
        json!({"controller_track": 1, "listener_tracks": [2], "floor_db": -14.0}),
    );
    assert_eq!(duck["floor_db"], -14.0);
    let vb = ok(
        &mut h,
        "set_video_bus",
        json!({"motion_blur": 0.08, "supersampling": 2.0, "mute": false}),
    );
    assert!((vb["motion_blur"].as_f64().unwrap() - 0.08).abs() < 1e-4);
    let ch = ok(&mut h, "youtube_chapters", json!({}));
    assert!(ch["text"].is_string());

    // Add a test tone on audio track so loudness + audio peaks + render_wait work cleanly.
    let tone = ok(
        &mut h,
        "add_generated_media",
        json!({"generator": "test_tone", "track": 1, "at": 0.0, "length": 1.0, "values": {"frequency_hz": 440.0, "level_db": -12.0}}),
    );
    let tone_media = tone["events"][0]["media"].as_u64().unwrap();
    let tone_ev = tone["events"][0]["id"].as_u64().unwrap();
    let sil = ok(
        &mut h,
        "detect_silence",
        json!({"event": tone_ev, "threshold_db": -34.0}),
    );
    assert_eq!(sil["silence_count"], 0);
    let peaks = ok(
        &mut h,
        "analyze_audio_peaks",
        json!({"media": tone_media, "from": 0.0, "to": 1.0, "buckets": 20}),
    );
    assert_eq!(peaks["bucket_count"], 20);
    assert!(peaks["max_peak_db"].as_f64().unwrap() > -20.0);

    let loud = ok(&mut h, "measure_loudness", json!({"from": 0.0, "to": 1.0}));
    assert_eq!(loud["silent"], false);
    let norm = ok(
        &mut h,
        "normalize_loudness",
        json!({"target_lufs": -14.0, "add_limiter": true, "from": 0.0, "to": 1.0}),
    );
    assert_eq!(norm["limiter_added"], true);

    // render_wait synchronously finishes WAV render in headless mode.
    let dir = std::env::temp_dir().join(format!("bv-agents-rwait-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let wav = dir.join("wait.wav");
    let _ = std::fs::remove_file(&wav);
    let rw = ok(
        &mut h,
        "render_wait",
        json!({"path": wav.to_string_lossy(), "from": 0.0, "to": 0.5, "timeout_sec": 60}),
    );
    assert_eq!(rw["state"], "done", "{rw}");
    assert!(rw["file_size_bytes"].as_u64().unwrap_or(0) > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Dynamic MCP resources (`project/summary`, `effects/catalog`) and new pro prompts.
#[test]
fn mcp_dynamic_resources_and_pro_prompts_work() {
    let mut h = demo();
    let lines = [
        r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"regas://project/summary"}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"regas://effects/catalog"}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"prompts/list"}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"prompts/get","params":{"name":"story-documentary","arguments":{"topic":"How It Happened","clips":"narration.mp4"}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"prompts/get","params":{"name":"ae-hyper-montage","arguments":{"clips":"frag.mp4","song":"beat.mp3","theme":"cyber_cyan"}}}"#,
    ];
    let input = Box::new(std::io::Cursor::new(lines.join("\n").into_bytes()));
    let mut out = Vec::new();
    super::mcp::serve(&mut h, input, &mut out).expect("served");
    let replies: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 6);

    let uris: Vec<&str> = replies[0]["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["uri"].as_str())
        .collect();
    assert!(uris.contains(&"regas://project/summary"), "{uris:?}");
    assert!(uris.contains(&"regas://effects/catalog"), "{uris:?}");

    let summary_text = replies[1]["result"]["contents"][0]["text"].as_str().unwrap();
    let summary: Value = serde_json::from_str(summary_text).expect("valid JSON");
    assert!(summary["track_list"].is_array());

    let catalog_text = replies[2]["result"]["contents"][0]["text"].as_str().unwrap();
    let catalog: Value = serde_json::from_str(catalog_text).expect("valid JSON");
    assert!(catalog["counts"]["video"].as_u64().unwrap() > 0);
    assert!(catalog["counts"]["audio"].as_u64().unwrap() > 0);

    let prompt_names: Vec<&str> = replies[3]["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(prompt_names.contains(&"story-documentary"));
    assert!(prompt_names.contains(&"ae-hyper-montage"));

    let story_text = replies[4]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(story_text.contains("How It Happened") && story_text.contains("narration.mp4"));

    let ae_text = replies[5]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(ae_text.contains("frag.mp4") && ae_text.contains("cyber_cyan"));
}
