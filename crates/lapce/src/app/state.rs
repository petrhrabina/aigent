//! What the journal of errors tells of a window tab.

use floem::reactive::{SignalGet, SignalWith};
use serde_json::{Value, json};
use workbench::window_tab::WindowTabData;

/// A window tab: the layout, the open files, the focus and what is shown over them. Call it where
/// nothing is tracked.
pub(crate) fn of_tab(tab: &WindowTabData) -> Value {
    let editor = tab.main_split.active_editor.get().map(|editor| {
        let doc = editor.doc();
        json!({
            "file": doc.content.get().path(),
            "offset": editor.cursor().with(|cursor| cursor.offset()),
            "is_saved": doc.is_pristine(),
        })
    });
    let thread = tab.agent.panel.active.get();
    let messages = tab.messages.with(|messages| {
        let titles = messages.iter().map(|message| message.title.clone());
        titles.collect::<Vec<_>>()
    });
    // As it is stored between sessions.
    let mut layout = serde_json::to_value(tab.workspace_info())
        .unwrap_or_else(|err| json!(format!("not told: {err}")));
    leave_out_texts(&mut layout);
    json!({
        "folder": tab.workspace.path,
        "focus": format!("{:?}", tab.common.focus.get()),
        "is_in_front": tab.in_front.get(),
        "active_editor": editor,
        "layout": layout,
        "agent": {
            "thread": thread.id.get().map(|id| id.to_string()),
            "phase": format!("{:?}", thread.phase.get()),
            "turn": format!("{:?}", thread.turn.get()),
        },
        "terminals": tab.terminal.tab_info.with(|info| info.tabs.len()),
        "asks": tab.alert_data.active.get().then(|| tab.alert_data.title.get()),
        "messages": messages,
    })
}

/// The text of a file that is not saved can be long and private: its length is enough.
fn leave_out_texts(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                match value {
                    Value::String(text) if name == "unsaved" => {
                        *value = json!({ "bytes": text.len() });
                    }
                    _ => leave_out_texts(value),
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(leave_out_texts),
        _ => {}
    }
}
