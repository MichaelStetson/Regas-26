//! The Model Context Protocol: an agent's program (its client) starts
//! `bananav mcp` and they talk JSON-RPC 2.0 over its standard input and
//! output, a message a line. BananaV answers the handshake, lists its
//! tools and runs them on a [`Backend`]: a BananaV of its own without a
//! window, or the open window's (`--live`). What it writes goes nowhere
//! else: the program's other output is kept off the line
//! (`bv_platform::protocol_output`).

use std::io::{BufRead, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::{Backend, Outcome};

/// The protocol's revisions BananaV speaks, the newest first: a client's
/// own when it is one of them, else the newest.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// JSON-RPC's codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// The full AI editing guide embedded into the binary and served via MCP
/// (`resources/read` -> `regas://guide/ai-editing` and `prompts/get` -> `editing-guide`).
pub(crate) const AI_EDITING_GUIDE: &str = include_str!("../../../../AI_EDITING.md");

const GUIDE_URI: &str = "regas://guide/ai-editing";
const QUICKSTART_URI: &str = "regas://guide/quickstart";
const PROJECT_SUMMARY_URI: &str = "regas://project/summary";
const EFFECTS_CATALOG_URI: &str = "regas://effects/catalog";

const QUICKSTART_GUIDE: &str = "\
# Regas MCP Quickstart\n\
1. Read `regas://guide/ai-editing` before complex edits, and `regas://project/summary` or `regas://effects/catalog` for live state.\n\
2. Headless: call `new_project` (or `open_project`) first, `save_project` at the end.\n\
3. Use `set_project_settings` with `resample: \"frame_blend\"` for smooth high-fps -> 60fps export.\n\
4. Inspect raw files with `probe_media`, `preview_media_frame`, `preview_strip`, `detect_silence`, `detect_scenes`, and `analyze_audio_peaks`.\n\
5. Group multi-step edits in `batch` so they execute in ONE atomic undo step (with automatic rollback on error).\n\
6. Use `insert_transition_between` for clean overlapping transitions, `set_pan_crop`/`set_track_motion` for 2D/3D framing, and `set_effect` batch `keyframes` with Bézier curves.\n\
7. Use 1-call creator tools: `remove_silence`, `apply_voice_polish`, `configure_ducking`, `normalize_loudness`, `import_subtitles`, `youtube_chapters`, `beat_sync_clips`, `detect_beats`, `add_lyric_sequence`, `add_pip_chorus_drop`, `add_beat_impact`, and `apply_montage_look`.\n\
8. Always inspect parameter names with `get_effect` (or `list_effect_presets`) and check installed fonts with `list_fonts`.\n\
9. Visually QA your timeline with `preview_strip` / `preview_frame` and run `diagnose_project` before export.\n\
10. Call `list_render_templates` -> pick a `ready: true` NVENC/hardware template -> `render_wait` (or `render` + `render_status`).\n";

/// What an agent is told at the handshake: how Regas's tools work.
const INSTRUCTIONS: &str = "Regas is a native Rust video editor. Read the MCP resource \
`regas://guide/ai-editing` (or prompt `editing-guide`) for complete editing workflows, best \
built-in FX/transition IDs, frame blending, audio mixing, and NVENC render tips. Its tools \
edit one project: the open window's (--live) or one of this server's own (headless: call \
open_project or new_project first, save_project at the end). Times are seconds from 0.0; \
tracks are 0-indexed from top; events, media and markers use ids returned by list tools. \
Overlap adjacent clips by 0.25-0.30s before calling set_transition. Set `resample: \"frame_blend\"` \
in new_project or set_project_settings for smooth multi-frame blending on high-fps footage. \
Always check effect params with get_effect and visually verify results with preview_frame. \
In --live mode, saving, rendering and opening wait for the user's confirmation.";

/// A server's state between messages.
#[derive(Debug, Default)]
struct Session {
    /// The revision agreed at the handshake.
    version: Option<&'static str>,
}

/// Serves the protocol on `input` and `out` until the client closes its
/// end. Between messages, while the backend has work going on (a render),
/// it is given time every tenth of a second.
pub(crate) fn serve(
    backend: &mut dyn Backend,
    input: Box<dyn BufRead + Send>,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("mcp-input".into())
        .spawn(move || {
            for line in input.lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        })?;
    let mut session = Session::default();
    loop {
        let line = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => {
                backend.idle();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if let Some(reply) = answer(backend, &mut session, line.trim()) {
            out.write_all(reply.as_bytes())?;
            out.write_all(b"\n")?;
            out.flush()?;
        }
    }
    Ok(())
}

/// The answer to a line: a message or a batch of them (`None` for
/// notifications only).
fn answer(backend: &mut dyn Backend, session: &mut Session, line: &str) -> Option<String> {
    if line.is_empty() {
        return None;
    }
    let message: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, PARSE_ERROR, &e.to_string()).to_string()),
    };
    match message {
        Value::Array(batch) => {
            if batch.is_empty() {
                return Some(error(Value::Null, INVALID_REQUEST, "empty batch").to_string());
            }
            let replies: Vec<Value> = batch
                .into_iter()
                .filter_map(|m| one(backend, session, m))
                .collect();
            (!replies.is_empty()).then(|| Value::Array(replies).to_string())
        }
        m => one(backend, session, m).map(|r| r.to_string()),
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// One message's answer: none for a notification or a response.
fn one(backend: &mut dyn Backend, session: &mut Session, message: Value) -> Option<Value> {
    let Value::Object(m) = message else {
        return Some(error(Value::Null, INVALID_REQUEST, "not an object"));
    };
    let id = m.get("id").cloned();
    let Some(method) = m.get("method").and_then(Value::as_str) else {
        // A response to something BananaV never asks: nothing to do.
        return match id {
            Some(_) if m.contains_key("result") || m.contains_key("error") => None,
            id => Some(error(
                id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "no method",
            )),
        };
    };
    let params = m.get("params").cloned().unwrap_or(Value::Null);
    // Notifications (initialized, cancelled…): BananaV needs none.
    let id = id?;
    Some(match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let version = VERSIONS
                .iter()
                .copied()
                .find(|v| *v == asked)
                .unwrap_or(VERSIONS[0]);
            session.version = Some(version);
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": {"listChanged": false},
                        "resources": {"subscribe": false, "listChanged": false},
                        "prompts": {"listChanged": false},
                    },
                    "serverInfo": {
                        "name": "regas",
                        "title": "Regas",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools": super::tools::list(backend.live())})),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, INVALID_PARAMS, "no tool name"));
            };
            if !super::tools::exists(name, backend.live()) {
                return Some(error(id, INVALID_PARAMS, &format!("unknown tool: {name}")));
            }
            let args = match params.get("arguments") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(a)) => a.clone(),
                Some(_) => return Some(error(id, INVALID_PARAMS, "arguments must be an object")),
            };
            result(id, call_result(backend.call(name, &args)))
        }
        "resources/list" => result(id, json!({"resources": resources_list()})),
        "resources/templates/list" => result(id, json!({"resourceTemplates": []})),
        "resources/read" => match read_resource(backend, &params) {
            Ok(v) => result(id, v),
            Err(msg) => error(id, INVALID_PARAMS, &msg),
        },
        "prompts/list" => result(id, json!({"prompts": prompts_list()})),
        "prompts/get" => match get_prompt(&params) {
            Ok(v) => result(id, v),
            Err(msg) => error(id, INVALID_PARAMS, &msg),
        },
        other => error(id, METHOD_NOT_FOUND, &format!("unknown method: {other}")),
    })
}

/// MCP resources exposing Regas's embedded guides and live project/catalog views.
fn resources_list() -> Value {
    json!([
        {
            "uri": GUIDE_URI,
            "name": "ai-editing-guide",
            "title": "Regas AI Editing Guide",
            "description": "Complete guide teaching AI agents how to edit montages, cut boring parts, sync beats, apply FX/transitions, enable frame blending, mix audio, and render in Regas.",
            "mimeType": "text/markdown",
        },
        {
            "uri": QUICKSTART_URI,
            "name": "quickstart",
            "title": "Regas MCP Quickstart",
            "description": "Short 10-point checklist for editing videos cleanly in Regas via MCP.",
            "mimeType": "text/markdown",
        },
        {
            "uri": PROJECT_SUMMARY_URI,
            "name": "project-summary",
            "title": "Live Project Summary",
            "description": "Live JSON snapshot of the open project's settings, tracks, events, media, markers, and regions.",
            "mimeType": "application/json",
        },
        {
            "uri": EFFECTS_CATALOG_URI,
            "name": "effects-catalog",
            "title": "Grouped Effects Catalog",
            "description": "Live JSON catalog of every available video FX, audio FX, transition, and generator grouped by kind.",
            "mimeType": "application/json",
        },
    ])
}

fn read_resource(backend: &mut dyn Backend, params: &Value) -> Result<Value, String> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing resource uri".to_string())?;
    let (mime, text) = match uri {
        GUIDE_URI => ("text/markdown", AI_EDITING_GUIDE.to_string()),
        QUICKSTART_URI => ("text/markdown", QUICKSTART_GUIDE.to_string()),
        PROJECT_SUMMARY_URI => {
            let mut a = Map::new();
            a.insert("detail".into(), Value::Bool(true));
            let out = backend.call("project_info", &a)?;
            let body = serde_json::to_string_pretty(&out.value).unwrap_or_default();
            ("application/json", body)
        }
        EFFECTS_CATALOG_URI => {
            let out = backend.call("list_available_effects", &Map::new())?;
            let mut video = Vec::new();
            let mut audio = Vec::new();
            let mut transition = Vec::new();
            let mut generator = Vec::new();
            if let Some(arr) = out.value.get("effects").and_then(Value::as_array) {
                for item in arr {
                    match item.get("kind").and_then(Value::as_str) {
                        Some("video") => video.push(item.clone()),
                        Some("audio") => audio.push(item.clone()),
                        Some("transition") => transition.push(item.clone()),
                        Some("generator") => generator.push(item.clone()),
                        _ => {}
                    }
                }
            }
            let grouped = json!({
                "counts": {
                    "video": video.len(),
                    "audio": audio.len(),
                    "transition": transition.len(),
                    "generator": generator.len(),
                },
                "video": video,
                "audio": audio,
                "transition": transition,
                "generator": generator,
            });
            (
                "application/json",
                serde_json::to_string_pretty(&grouped).unwrap_or_default(),
            )
        }
        other => return Err(format!("unknown resource uri: {other}")),
    };
    Ok(json!({
        "contents": [{
            "uri": uri,
            "mimeType": mime,
            "text": text,
        }]
    }))
}

/// Built-in MCP prompts for common AI video editing workflows.
fn prompts_list() -> Value {
    json!([
        {
            "name": "editing-guide",
            "title": "Regas AI Editing Guide",
            "description": "Load the full Regas AI video editing handbook (workflows, FX IDs, transitions, frame blending, audio levels, and NVENC rendering).",
            "arguments": [],
        },
        {
            "name": "edit-montage",
            "title": "Edit a Beat-Synced Montage",
            "description": "Cut boring parts from gameplay/video clips, sync highlights to a song, add smooth transitions & frame blending, and render.",
            "arguments": [
                {"name": "clips", "description": "Full path(s) to source video clips.", "required": true},
                {"name": "song", "description": "Full path to the music track.", "required": false},
                {"name": "style", "description": "Desired vibe (e.g. clean, hype, no shakes, no vignette).", "required": false},
            ],
        },
        {
            "name": "cut-boring-parts",
            "title": "Cut Boring Parts & Dead Air",
            "description": "Inspect a recording, split and ripple-delete boring or idle sections, and keep only the engaging moments.",
            "arguments": [
                {"name": "video", "description": "Full path to the video file to trim.", "required": true},
                {"name": "goal", "description": "What parts to keep vs cut out.", "required": false},
            ],
        },
        {
            "name": "lyric-montage",
            "title": "Edit a Lyric-Synced Neon Gaming Montage",
            "description": "Detect exact song beats, sync highlight clips with zoom/kaleidoscope beat hits, build framed PiP chorus drops over cosmic particle backdrops, add glowing karaoke/chorus-pop lyrics, and render with Frame Blend + NVENC.",
            "arguments": [
                {"name": "clips", "description": "Full path(s) to gameplay clips.", "required": true},
                {"name": "song", "description": "Full path to the song.", "required": true},
                {"name": "lyrics", "description": "Optional LRC-timestamped lyrics or chorus lines.", "required": false},
                {"name": "theme", "description": "Color palette: neon_magenta, cyber_cyan, ultraviolet, or gold_ember.", "required": false},
            ],
        },
        {
            "name": "story-documentary",
            "title": "Edit a Story / Documentary Video",
            "description": "Create a crisp storytelling & motion-graphics YouTube video with white-studio/dark-void emphasis title cards, 3D Polaroid showcases, punch-in zooms, silence removal, voice polish, auto-ducking, subtitles, and YouTube chapters.",
            "arguments": [
                {"name": "topic", "description": "Video topic or headline.", "required": true},
                {"name": "clips", "description": "Full path(s) to narration, gameplay, or B-roll files.", "required": true},
                {"name": "script", "description": "Optional narration script or key beat notes.", "required": false},
            ],
        },
        {
            "name": "ae-hyper-montage",
            "title": "Edit an AE-Style Hyper Beat-Synced Montage",
            "description": "Build a hyper-edited beat-synced lyric montage with Frame Blend, 600% velocity ramps, glowing WaveBounce/ArcScatter/WideGhost lyrics, AcidBokeh/WarpStreaks tilted PiP drops, TileWhip/ZoomPunch transitions, and color looks.",
            "arguments": [
                {"name": "clips", "description": "Full path(s) to high-FPS gameplay/action clips.", "required": true},
                {"name": "song", "description": "Full path to the music track.", "required": true},
                {"name": "lyrics", "description": "Optional LRC timestamps or lyric lines.", "required": false},
                {"name": "theme", "description": "Palette: neon_magenta, cyber_cyan, ultraviolet, or gold_ember.", "required": false},
            ],
        },
        {
            "name": "polish-and-export",
            "title": "Polish & Hardware-Render Project",
            "description": "Review the current timeline, enable smooth frame blending, balance audio fades/levels, verify frames, and export with NVENC/hardware encoding.",
            "arguments": [
                {"name": "resolution", "description": "Target resolution (e.g. 1080p or 4K).", "required": false},
                {"name": "fps", "description": "Target frame rate (default 60).", "required": false},
            ],
        },
    ])
}

fn get_prompt(params: &Value) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing prompt name".to_string())?;
    let arg = |k: &str| {
        params
            .get("arguments")
            .and_then(|a| a.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
    };
    let (desc, text) = match name {
        "editing-guide" => (
            "Full Regas AI editing guide",
            AI_EDITING_GUIDE.to_string(),
        ),
        "edit-montage" => {
            let clips = arg("clips");
            let song = arg("song");
            let style = arg("style");
            (
                "Beat-synced montage editing workflow",
                format!(
                    "Edit a clean, beat-synced montage in Regas.\n\
                     - Source clips: {clips}\n\
                     - Song: {}\n\
                     - Style notes: {}\n\n\
                     Follow these rules:\n\
                     1. Read `regas://guide/ai-editing` if you need effect/transition IDs.\n\
                     2. Set project to 1920x1080 @ 60fps with `resample: \"frame_blend\"`.\n\
                     3. Inspect clips with `preview_frame` first and cut out all boring/idle parts.\n\
                     4. Place music on Track 2, subtle clip SFX on Track 1 (level ~0.18), and trimmed highlights on Track 0 with 0.26s overlaps + smooth transitions (e.g. BlurDissolve, AberrationDissolve, ElasticWhip) and beat markers.\n\
                     5. Do NOT add unrequested vignettes, heavy sharpen, or shakes.\n\
                     6. Visually verify key frames with `preview_frame`, then render with a ready NVENC/hardware template.",
                    if song.is_empty() { "(ask user or pick from project)" } else { song },
                    if style.is_empty() { "clean, smooth, no shakes or heavy vignette" } else { style },
                ),
            )
        }
        "cut-boring-parts" => {
            let video = arg("video");
            let goal = arg("goal");
            (
                "Trim boring sections and dead air",
                format!(
                    "Trim the boring sections out of `{video}` in Regas.\n\
                     Goal: {}\n\n\
                     1. Import and place the video on Track 0 (video) and Track 1 (audio).\n\
                     2. Sample frames across the timeline using `preview_frame` to identify boring/idle segments.\n\
                     3. Cut from latest timestamp to earliest (or re-list events after each edit) using `split_event` + `delete_events` with `ripple: true`.\n\
                     4. Add 0.04s audio fade-in/fade-out on cut boundaries to prevent clicks, verify with `preview_frame`, and save.",
                    if goal.is_empty() { "keep only active, interesting moments" } else { goal },
                ),
            )
        }
        "lyric-montage" => {
            let clips = arg("clips");
            let song = arg("song");
            let lyrics = arg("lyrics");
            let theme = if arg("theme").is_empty() {
                "neon_magenta"
            } else {
                arg("theme")
            };
            (
                "Lyric-synced neon montage workflow",
                format!(
                    "Create a fast-paced lyric-synced neon gaming montage in Regas.\n\
                     - Source clips: {clips}\n\
                     - Song: {song}\n\
                     - Theme palette: {theme}\n\
                     - Lyrics: {}\n\n\
                     Use Regas's high-level montage tools:\n\
                     1. `new_project` at 1920x1080 @ 60fps with `resample: \"frame_blend\"`.\n\
                     2. `import_media` for clips and song, then run `detect_beats(media: <song>, add_markers: true)` to get exact BPM and beat timestamps.\n\
                     3. Place trimmed action highlights aligned to beat markers with 0.25s overlaps and smooth transitions (`org.regas.fx.ZoomPunch`, `org.regas.fx.KaleidoscopeDissolve`, `org.regas.fx.SlidePush`, `org.regas.fx.BlurDissolve`).\n\
                     4. Call `add_beat_impact` on major beat drops (`zoom_blur`, `kaleidoscope`, `neon_flash`, or `velocity_ramp`).\n\
                     5. On chorus sections, call `add_pip_chorus_drop(start, end, theme: \"{theme}\")` to shrink gameplay into a framed PiP box over an animated cosmic starry/bokeh backdrop.\n\
                     6. Call `add_lyric_sequence` (`karaoke` for chorus lines, `chorus_pop` or `stretched_glow` for big vocal hits, with pixel/bold font and matching `{theme}` glow).\n\
                     7. Call `apply_montage_look(look: \"{theme}\")` on the gameplay track, verify key moments with `preview_frame`, and export via a `ready: true` NVENC template.",
                    if lyrics.is_empty() {
                        "(ask user or omit lyrics)"
                    } else {
                        lyrics
                    },
                ),
            )
        }
        "story-documentary" => {
            let topic = arg("topic");
            let clips = arg("clips");
            let script = arg("script");
            (
                "Storytelling & motion-graphics documentary workflow",
                format!(
                    "Edit a crisp YouTube storytelling / documentary video in Regas.\n\
                     - Topic: {topic}\n\
                     - Clips / voiceover: {clips}\n\
                     - Script / notes: {}\n\n\
                     Follow this pro storytelling pipeline:\n\
                     1. Configure 1920x1080 @ 60fps (`new_project` or `switch_aspect_preset(preset: \"1080p60\")`) with `resample: \"frame_blend\"`.\n\
                     2. Inspect raw files with `probe_media` and `preview_strip(media: ...)` before placing.\n\
                     3. Tighten narration with `detect_silence` -> `remove_silence(ripple: true, grouped: true)`, then polish voice with `apply_voice_polish` and duck background music via `configure_ducking(floor_db: -14)`.\n\
                     4. Build clean white-studio and dark-void chapter title cards using `org.regas.SolidColor` + `org.regas.TitlesText` (use inline emphasis color markup like `{{red:key word}}` and pick an installed font from `list_fonts`).\n\
                     5. Create 3D Polaroid / tilted screenshot showcases using a video track with `composite_mode: \"3d_source_alpha\"` and `set_track_motion` (3D tilt + 2D drop shadow).\n\
                     6. Add smooth punch-in zooms and camera pans on key beats using `set_pan_crop` batch `keyframes` with `curve: \"smooth\"`.\n\
                     7. Add chapter markers (`add_marker`), generate `youtube_chapters`, optionally burn captions via `import_subtitles`, and level audio via `normalize_loudness(target_lufs: -14.0, add_limiter: true)`.\n\
                     8. Run `diagnose_project` + `preview_strip` to verify zero gaps or issues, then export with `render_wait`.",
                    if script.is_empty() { "(derive structure from clips)" } else { script },
                ),
            )
        }
        "ae-hyper-montage" => {
            let clips = arg("clips");
            let song = arg("song");
            let lyrics = arg("lyrics");
            let theme = if arg("theme").is_empty() {
                "neon_magenta"
            } else {
                arg("theme")
            };
            (
                "After Effects-style hyper beat-synced montage workflow",
                format!(
                    "Create an After Effects-style hyper-edited beat-synced montage in Regas.\n\
                     - High-FPS clips: {clips}\n\
                     - Song: {song}\n\
                     - Theme: {theme}\n\
                     - Lyrics: {}\n\n\
                     Execute this high-impact pipeline:\n\
                     1. Create 1920x1080 @ 60fps project with `resample: \"frame_blend\"` (linear-light sub-frame motion blur on 120/240/360fps footage).\n\
                     2. Import clips & song; run `detect_beats(media: <song>, add_markers: true)` AND `analyze_audio_peaks(media: <song>)` to locate exact drops and loud hits.\n\
                     3. Scan raw clips with `preview_strip(media: ...)` to pick peak-action slices, align cuts via `beat_sync_clips`, and author 600% speed-up -> slow-mo velocity ramps with `set_envelope(event: ..., kind: \"velocity\")`.\n\
                     4. Connect major cuts using `insert_transition_between` with `org.regas.fx.TileWhip`, `org.regas.fx.ZoomPunch`, or `org.regas.fx.WhipPan` (0.25-0.30s overlaps).\n\
                     5. On chorus drops, call `add_pip_chorus_drop(start, end, theme: \"{theme}\")` (paired with AcidBokeh / WarpStreaks backdrops and tilted 3D Track Motion framing).\n\
                     6. Author glowing WaveBounce / ArcScatter / WideGhost kinetic lyrics with `add_lyric_sequence` (check `list_fonts` for bold/display fonts) and hit drops with `add_beat_impact`.\n\
                     7. Apply cohesive color grade via `apply_montage_look(look: \"{theme}\")`, bundle repetitive edits inside `batch`, verify with `preview_strip` + `diagnose_project`, normalize with `normalize_loudness`, and export via `render_wait` with a ready NVENC template.",
                    if lyrics.is_empty() { "(ask user or instrumental hits)" } else { lyrics },
                ),
            )
        }
        "polish-and-export" => {
            let res = arg("resolution");
            let fps = arg("fps");
            (
                "Polish timeline and hardware-render",
                format!(
                    "Polish and export the current Regas project ({}, {} fps).\n\
                     1. Inspect the timeline with `project_info(detail: true)`.\n\
                     2. Enable smooth frame blending via `set_project_settings(resample: \"frame_blend\")` if any clip has higher fps than the project.\n\
                     3. Ensure clean intro/outro fades on video and audio, and verify key frames with `preview_frame`.\n\
                     4. Call `list_render_templates`, pick the best `ready: true` hardware template, render, and wait for `render_status` == done.",
                    if res.is_empty() { "1080p" } else { res },
                    if fps.is_empty() { "60" } else { fps },
                ),
            )
        }
        other => return Err(format!("unknown prompt: {other}")),
    };
    Ok(json!({
        "description": desc,
        "messages": [{
            "role": "user",
            "content": {"type": "text", "text": text},
        }]
    }))
}

/// A tool's outcome as the protocol's call result: its value as text (and
/// as structured content when it is an object), its picture, or its error.
pub(crate) fn call_result(outcome: Outcome) -> Value {
    match outcome {
        Ok(out) => {
            let text = serde_json::to_string_pretty(&out.value).unwrap_or_default();
            let mut content = vec![json!({"type": "text", "text": text})];
            if let Some(png) = &out.image {
                content.push(json!({
                    "type": "image",
                    "data": super::base64(png),
                    "mimeType": "image/png",
                }));
            }
            let mut r = json!({"content": content, "isError": false});
            if out.value.is_object() {
                r["structuredContent"] = out.value;
            }
            r
        }
        Err(message) => json!({
            "content": [{"type": "text", "text": message}],
            "isError": true,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::Output;

    /// A backend answering every tool with its name and arguments.
    #[derive(Debug, Default)]
    struct Echo {
        calls: usize,
    }

    impl Backend for Echo {
        fn call(&mut self, name: &str, args: &Map<String, Value>) -> Outcome {
            self.calls += 1;
            if name == "undo" {
                return Err("nothing to undo".into());
            }
            Ok(Output::value(json!({"tool": name, "args": args})))
        }

        fn live(&self) -> bool {
            false
        }
    }

    fn talk(lines: &[&str]) -> (Vec<Value>, Echo) {
        let mut echo = Echo::default();
        let input = Box::new(std::io::Cursor::new(lines.join("\n").into_bytes()));
        let mut out = Vec::new();
        serve(&mut echo, input, &mut out).expect("served");
        let replies = String::from_utf8(out)
            .expect("text")
            .lines()
            .map(|l| serde_json::from_str(l).expect("a JSON line"))
            .collect();
        (replies, echo)
    }

    /// The handshake agrees on the client's revision (else the newest),
    /// notifications get no answer, the tools are listed and run, and a
    /// tool's failure is a result marked as an error, not a protocol one.
    #[test]
    fn a_client_talks_to_bananav() {
        let (replies, echo) = talk(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"project_info","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"undo"}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"no_such_tool"}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"bogus"}"#,
            r#"not json"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        ]);
        assert_eq!(replies.len(), 8, "{replies:?}");
        assert_eq!(replies[0]["id"], 1);
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(replies[0]["result"]["serverInfo"]["name"], "regas");
        assert!(replies[0]["result"]["capabilities"]["tools"].is_object());
        assert!(replies[0]["result"]["capabilities"]["resources"].is_object());
        assert!(replies[0]["result"]["capabilities"]["prompts"].is_object());
        let tools = replies[1]["result"]["tools"].as_array().expect("tools");
        assert!(tools.iter().any(|t| t["name"] == "project_info"));
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
        assert_eq!(replies[2]["result"]["isError"], false);
        assert_eq!(
            replies[2]["result"]["structuredContent"]["tool"],
            "project_info"
        );
        assert_eq!(replies[3]["result"]["isError"], true);
        assert_eq!(
            replies[3]["result"]["content"][0]["text"],
            "nothing to undo"
        );
        assert_eq!(replies[4]["error"]["code"], INVALID_PARAMS);
        assert_eq!(replies[5]["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(replies[6]["error"]["code"], PARSE_ERROR);
        assert_eq!(replies[6]["id"], Value::Null);
        assert_eq!(replies[7]["result"]["protocolVersion"], VERSIONS[0]);
        assert_eq!(echo.calls, 2);
    }

    /// A batch gets a batch back, without the notifications' answers.
    #[test]
    fn a_batch_is_answered_as_one() {
        let (replies, _) = talk(&[
            r#"[{"jsonrpc":"2.0","id":"a","method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":"b","method":"ping"}]"#,
        ]);
        let batch = replies[0].as_array().expect("a batch");
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0]["id"], "a");
        assert_eq!(batch[1]["id"], "b");
    }

    #[test]
    fn resources_and_prompts_serve_the_ai_editing_guide() {
        let (replies, _) = talk(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"regas://guide/ai-editing"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"prompts/list"}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"prompts/get","params":{"name":"edit-montage","arguments":{"clips":"clip.mp4","song":"song.m4a"}}}"#,
        ]);
        assert_eq!(replies.len(), 4);
        assert!(
            replies[0]["result"]["resources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["uri"] == GUIDE_URI)
        );
        let md = replies[1]["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(md.contains("Regas AI Editing Guide"));
        assert!(
            replies[2]["result"]["prompts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "edit-montage")
        );
        let msg = replies[3]["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap();
        assert!(msg.contains("clip.mp4") && msg.contains("song.m4a"));
    }
}
