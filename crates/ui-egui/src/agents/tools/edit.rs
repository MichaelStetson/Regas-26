//! Undo and redo, the whole model as JSON (read and patched), and the
//! keyboard map's commands.

use bv_timeline::Project;
use serde_json::{Map, Value, json};

use super::{Args, Kind, Tool, arg};
use crate::agents::{Outcome, Output, patch};
use crate::app::BananaApp;
use crate::i18n::tr;

fn done(v: Value) -> Outcome {
    Ok(Output::value(v))
}

fn undo(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let count = a.opt_u64("count")?.unwrap_or(1);
    if !(1..=50).contains(&count) {
        return Err(tr("count must be between 1 and 50.").into());
    }
    if !app.history.can_undo() {
        return Err(tr("There is nothing to undo.").into());
    }
    let mut labels = Vec::new();
    for _ in 0..count {
        if !app.history.can_undo() {
            break;
        }
        let what = app.undo_label().map(|l| tr(l).to_string());
        app.undo();
        labels.push(what);
    }
    let last = labels.last().cloned().flatten();
    done(json!({
        "count": labels.len(),
        "undone": last,
        "labels": labels,
        "can_undo": app.history.can_undo(),
        "can_redo": app.history.can_redo(),
        "undo_depth": app.history.undo_len(),
    }))
}

fn redo(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let count = a.opt_u64("count")?.unwrap_or(1);
    if !(1..=50).contains(&count) {
        return Err(tr("count must be between 1 and 50.").into());
    }
    if !app.history.can_redo() {
        return Err(tr("There is nothing to redo.").into());
    }
    let mut labels = Vec::new();
    for _ in 0..count {
        if !app.history.can_redo() {
            break;
        }
        let what = app.redo_label().map(|l| tr(l).to_string());
        app.redo();
        labels.push(what);
    }
    let last = labels.last().cloned().flatten();
    done(json!({
        "count": labels.len(),
        "redone": last,
        "labels": labels,
        "can_undo": app.history.can_undo(),
        "can_redo": app.history.can_redo(),
        "undo_depth": app.history.undo_len(),
    }))
}

fn history_info(app: &mut BananaApp, _: &Args<'_>) -> Outcome {
    done(json!({
        "can_undo": app.history.can_undo(),
        "can_redo": app.history.can_redo(),
        "undo_depth": app.history.undo_len(),
        "undo_label": app.undo_label().map(|l| tr(l).to_string()),
        "redo_label": app.redo_label().map(|l| tr(l).to_string()),
        "revision": app.history.revision(),
        "edits": app.history.edits(),
        "dirty": app.is_dirty(),
    }))
}

fn batch(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let Some(ops) = a.get("operations").and_then(Value::as_array) else {
        return Err(tr("\"operations\" must be an array of {tool, arguments}.").into());
    };
    let stop_on_error = a.bool_or("stop_on_error", true)?;
    let live = !app.agents.headless;
    // Validate structure and disallowed tools up front before mutating anything.
    let mut parsed: Vec<(String, Map<String, Value>)> = Vec::with_capacity(ops.len());
    for (i, item) in ops.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(format!("Batch operation #{i} must be an object with \"tool\"."));
        };
        let Some(tool_name) = obj.get("tool").and_then(Value::as_str) else {
            return Err(format!("Batch operation #{i} is missing string \"tool\"."));
        };
        if tool_name == "batch" {
            return Err(format!("Batch operation #{i}: nested \"batch\" calls are not allowed."));
        }
        let Some(tool) = super::find(tool_name, live) else {
            return Err(format!("Batch operation #{i}: unknown tool \"{tool_name}\"."));
        };
        if matches!(tool.kind, Kind::Replace) {
            return Err(format!(
                "Batch operation #{i} ({tool_name}): project-replacing tools cannot run inside batch."
            ));
        }
        if live && matches!(tool.kind, Kind::Write) {
            return Err(format!(
                "Batch operation #{i} ({tool_name}): file-writing tools require confirmation in --live mode and cannot run inside batch."
            ));
        }
        let tool_args = match obj.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => {
                return Err(format!(
                    "Batch operation #{i} ({tool_name}): \"arguments\" must be an object."
                ));
            }
        };
        parsed.push((tool_name.to_string(), tool_args));
    }

    let prev_selection = app.selection.clone();
    let prev_cursor = app.cursor;
    let mark = app.history.undo_mark();
    let mut results = Vec::with_capacity(parsed.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;

    let mut aborted: Option<(usize, String, String)> = None;
    for (i, (tool_name, tool_args)) in parsed.iter().enumerate() {
        match super::call(app, tool_name, tool_args, live) {
            Ok(out) => {
                succeeded += 1;
                results.push(json!({
                    "index": i,
                    "tool": tool_name,
                    "ok": true,
                    "value": out.value,
                }));
            }
            Err(err) => {
                failed += 1;
                if stop_on_error {
                    aborted = Some((i, tool_name.clone(), err));
                    break;
                }
                results.push(json!({
                    "index": i,
                    "tool": tool_name,
                    "ok": false,
                    "error": err,
                }));
            }
        }
    }

    // Collapse all edits from this batch into at most a single undo step.
    app.history.join_since(mark);
    if let Some((step, tool_name, err)) = aborted {
        if app.history.undo_mark() > mark {
            app.undo();
        }
        app.selection = prev_selection;
        app.cursor = prev_cursor;
        return Err(format!(
            "Batch failed at step {step} ({tool_name}): {err} (rolled back)"
        ));
    }

    done(json!({
        "count": parsed.len(),
        "succeeded": succeeded,
        "failed": failed,
        "undo_depth": app.history.undo_len(),
        "results": results,
    }))
}

/// The project's model as JSON.
fn model(app: &BananaApp) -> Result<Value, String> {
    serde_json::from_str(&app.project().to_json()).map_err(|e| e.to_string())
}

fn project_json(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let doc = model(app)?;
    let pointer = a.opt_str("pointer")?.unwrap_or("");
    let part = patch::get(&doc, pointer).map_err(|e| trf!("The pointer finds nothing: {}", e))?;
    done(json!({"pointer": pointer, "value": part}))
}

fn patch_project(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let Some(ops) = a.get("patch") else {
        return Err(trf!("The argument \"{}\" is missing.", "patch"));
    };
    let mut doc = model(app)?;
    patch::apply(&mut doc, ops).map_err(|e| trf!("The patch did not apply: {}", e))?;
    let new = Project::from_json(&doc.to_string())
        .map_err(|e| trf!("The patched project is not one: {}", e))?;
    new.check_invariants()
        .map_err(|e| trf!("The patched project does not hold together: {}", e))?;
    let count = ops.as_array().map_or(0, Vec::len);
    app.agent_modify(|p| *p = new);
    app.prune_selection();
    done(json!({"applied": count, "undo": app.undo_label().map(|l| tr(l).to_string())}))
}

/// The keyboard map's commands an agent can run (none still to come), each
/// once.
fn commands() -> Vec<&'static crate::keymap::KeyCommand> {
    let mut seen = std::collections::BTreeSet::new();
    let reg = crate::keymap::registry();
    // The window's own first, as a key press in it finds them.
    reg.iter()
        .filter(|c| c.context == crate::keymap::Context::Global)
        .chain(reg.iter())
        .filter(|c| !matches!(c.action, crate::keymap::Action::Soon))
        .filter(|c| seen.insert(c.id.as_str()))
        .collect()
}

fn list_commands(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let search = a.opt_str("search")?.map(str::to_lowercase);
    let list: Vec<Value> = commands()
        .into_iter()
        .filter_map(|c| {
            let name = match c.action {
                crate::keymap::Action::Cmd(cmd) => cmd.label(app),
                _ => String::new(),
            };
            let keep = search
                .as_ref()
                .is_none_or(|q| c.id.to_lowercase().contains(q) || name.to_lowercase().contains(q));
            keep.then(|| {
                json!({
                    "id": c.id,
                    "name": name,
                    "keys": c.defaults.iter().map(|b| b.label()).collect::<Vec<_>>(),
                })
            })
        })
        .collect();
    done(json!({"commands": list}))
}

fn run_command(app: &mut BananaApp, a: &Args<'_>) -> Outcome {
    let id = a.str("id")?;
    let c = commands()
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| trf!("There is no command {} (list_commands gives them).", id))?;
    match c.action {
        crate::keymap::Action::Cmd(cmd) => {
            if !cmd.enabled(app) {
                return Err(trf!("The command {} cannot run now.", id));
            }
            cmd.run(app);
        }
        crate::keymap::Action::Extra(e) => app.run_extra(e),
        crate::keymap::Action::Soon => {}
    }
    done(json!({"ran": id}))
}

pub(super) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "batch",
            title: "Atomic batch transaction",
            description: "Runs a sequence of non-batch, non-confirming tools inside a SINGLE undo step. If `stop_on_error` is true (default) and any step fails, all changes made by earlier steps are rolled back cleanly and the failing step index + error are returned.",
            properties: || {
                json!({
                    "operations": {
                        "type": "array",
                        "description": "Ordered list of tool calls: [{\"tool\": \"add_track\", \"arguments\": {...}}, ...].",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tool": {"type": "string"},
                                "arguments": {"type": "object"}
                            },
                            "required": ["tool"]
                        }
                    },
                    "stop_on_error": arg("boolean", "Stop and roll back on the first failing operation (default true)."),
                })
            },
            required: &["operations"],
            kind: Kind::Edit,
            run: batch,
        },
        Tool {
            name: "undo",
            title: "Undo",
            description: "Undoes the last edit (or up to `count` edits, 1-50).",
            properties: || json!({"count": arg("integer", "How many undo steps to revert (1-50, default 1).")}),
            required: &[],
            kind: Kind::Edit,
            run: undo,
        },
        Tool {
            name: "redo",
            title: "Redo",
            description: "Redoes the last edit undone (or up to `count` edits, 1-50).",
            properties: || json!({"count": arg("integer", "How many redo steps to reapply (1-50, default 1).")}),
            required: &[],
            kind: Kind::Edit,
            run: redo,
        },
        Tool {
            name: "history_info",
            title: "Undo/redo history info",
            description: "Inspects the undo/redo stack state: can_undo, can_redo, undo_depth, next undo/redo labels, revision, edit count, and dirty flag.",
            properties: || json!({}),
            required: &[],
            kind: Kind::Read,
            run: history_info,
        },
        Tool {
            name: "project_json",
            title: "Read the project's model",
            description: "The project's whole model as JSON, or the part a JSON Pointer (RFC 6901) names: \"/settings\", \"/tracks/0\", \"/tracks/0/clips/2/pan_crop\", \"/media/1\"… Times in it are ticks: 254016000000 a second.",
            properties: || json!({"pointer": arg("string", "A JSON Pointer (\"\" or nothing: all of it).")}),
            required: &[],
            kind: Kind::Read,
            run: project_json,
        },
        Tool {
            name: "patch_project",
            title: "Patch the project's model",
            description: "Changes the project's model with a JSON Patch (RFC 6902: add, remove, replace, move, copy, test), for what no other tool does: every setting of tracks, events, Pan/Crop, Track Motion, masks, busses… All of it applies as one undo step, or none of it when the project it makes does not hold together (ids unique and below next_id, events in order and inside their media…). Times are ticks: 254016000000 a second.",
            properties: || json!({"patch": {"type": "array", "items": {"type": "object"}, "description": "The operations, in order."}}),
            required: &["patch"],
            kind: Kind::Edit,
            run: patch_project,
        },
        Tool {
            name: "list_commands",
            title: "List the window's commands",
            description: "The commands of the window's menus and keyboard map (as Options › Customize Keyboard lists them): id, name, default keys. run_command runs them in the open window.",
            properties: || json!({"search": arg("string", "Only those whose id or name has this text.")}),
            required: &[],
            kind: Kind::Read,
            run: list_commands,
        },
        Tool {
            name: "run_command",
            title: "Run a window's command",
            description: "Runs a command of the open window's menus (an id from list_commands, e.g. \"Edit.Undo\", \"View.Window.Mixer\"), as its menu item or key does: on the selection and the cursor. Commands that ask for a file open the window's dialog for the user.",
            properties: || json!({"id": arg("string", "The command's id.")}),
            required: &["id"],
            kind: Kind::Window,
            run: run_command,
        },
    ]
}
