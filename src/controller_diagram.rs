//! Controller tab: commands grouped into sections per button or stick,
//! listed with keycap chips like the keyboard page.

use std::fs;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Frame, Label, Orientation, Separator};

use crate::keymap::{combo_keys, keycap_row, placeholder_card, section_head};

const MAPPING_FILE: &str = "/var/lib/cynager/pickleinp_keymapping.json";

// ───────────────────────────── file parsing ─────────────────────────────

/// Read a JSON string starting at the opening quote at `i`.
/// Returns the value and the index after the closing quote.
fn json_string(s: &str, i: usize) -> Option<(String, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut j = i + 1;
    while j < bytes.len() {
        match bytes[j] {
            b'"' => return Some((out, j + 1)),
            b'\\' => {
                j += 1;
                match bytes.get(j) {
                    Some(b'n') => out.push('\n'),
                    Some(b't') => out.push('\t'),
                    Some(c) => out.push(*c as char),
                    None => return None,
                }
            }
            c => out.push(c as char),
        }
        j += 1;
    }
    None
}

/// Read the `"commands"` object from the pickleinp mapping file.
fn read_controller_commands() -> Result<Vec<(String, String)>, String> {
    let text =
        fs::read_to_string(MAPPING_FILE).map_err(|_| format!("Could not read {MAPPING_FILE}"))?;

    let key_pos = text
        .find("\"commands\"")
        .ok_or_else(|| "No commands section in the mapping file.".to_string())?;
    let open = text[key_pos..]
        .find('{')
        .map(|i| key_pos + i)
        .ok_or_else(|| "Commands section is not an object.".to_string())?;

    let bytes = text.as_bytes();
    let mut i = open + 1;
    let mut out = Vec::new();
    loop {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'}' {
            break;
        }
        let Some((key, next)) = json_string(&text, i) else {
            break;
        };
        i = next;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b':') {
            break;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some((val, next)) = json_string(&text, i) else {
            break;
        };
        i = next;
        out.push((key, val));
    }
    Ok(out)
}

/// Make a controller command easy to read.
fn describe_command(cmd: &str) -> String {
    let c = cmd.trim();
    if let Some(m) = c.strip_prefix("mouse:") {
        return match m {
            "left" => "Left click".to_string(),
            "right" => "Right click".to_string(),
            "middle" => "Middle click".to_string(),
            other => format!("Mouse {other}"),
        };
    }
    if let Some(k) = c.strip_prefix("key:") {
        return combo_keys(k).join(" + ");
    }
    if let Some(a) = c.strip_prefix("cyri msg action ") {
        let words = a.replace('-', " ");
        let mut chars = words.chars();
        return match chars.next() {
            Some(ch) => ch.to_uppercase().collect::<String>() + chars.as_str(),
            None => words,
        };
    }
    match c {
        "pkill -USR1 capsule" => "Show Desktop".to_string(),
        "pkill -USR2 altdock" => "Focus recent app".to_string(),
        "pkill -WINCH altdock" => "Cycle between open apps".to_string(),
        _ => c.to_string(),
    }
}

// ───────────────────────────── sections ─────────────────────────────

/// One controller section: a title and the mapping keys inside it.
struct ControllerSection {
    title: &'static str,
    keys: &'static [&'static str],
}

const SECTIONS: &[ControllerSection] = &[
    ControllerSection {
        title: "Guide",
        keys: &["guide"],
    },
    ControllerSection {
        title: "Face Button",
        keys: &["b"],
    },
    ControllerSection {
        title: "Left Trigger",
        keys: &["lefttrigger"],
    },
    ControllerSection {
        title: "Right Trigger",
        keys: &["righttrigger"],
    },
    ControllerSection {
        title: "D-Pad",
        keys: &["dpleft", "dpright", "dpup", "dpdown"],
    },
    ControllerSection {
        title: "Left Stick",
        keys: &[
            "leftstick",
            "leftstick_up",
            "leftstick_down",
            "leftstick_left",
            "leftstick_right",
        ],
    },
    ControllerSection {
        title: "Right Stick",
        keys: &["rightstick"],
    },
];

/// Keycap chips for one mapping key, e.g. `leftstick_up` -> `["Left Stick", "Up"]`.
fn key_chips(key: &str) -> Vec<String> {
    match key {
        "guide" => vec!["Guide".to_string()],
        "b" => vec!["B".to_string()],
        "lefttrigger" => vec!["Left Trigger".to_string()],
        "righttrigger" => vec!["Right Trigger".to_string()],
        "leftstick" => vec!["Left Stick".to_string(), "Click".to_string()],
        "rightstick" => vec!["Right Stick".to_string(), "Click".to_string()],
        "leftstick_up" => vec!["Left Stick".to_string(), "Up".to_string()],
        "leftstick_down" => vec!["Left Stick".to_string(), "Down".to_string()],
        "leftstick_left" => vec!["Left Stick".to_string(), "Left".to_string()],
        "leftstick_right" => vec!["Left Stick".to_string(), "Right".to_string()],
        "dpleft" => vec!["D-Pad".to_string(), "Left".to_string()],
        "dpright" => vec!["D-Pad".to_string(), "Right".to_string()],
        "dpup" => vec!["D-Pad".to_string(), "Up".to_string()],
        "dpdown" => vec!["D-Pad".to_string(), "Down".to_string()],
        other => vec![other.to_string()],
    }
}

fn caption(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("row-label");
    l.set_halign(Align::Start);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

/// A named group of binding rows: chips and the action text.
struct BindingRow {
    chips: Vec<String>,
    action: String,
}

fn build_section_frame(rows: Vec<BindingRow>) -> Frame {
    let frame = Frame::new(None);
    let list = GtkBox::new(Orientation::Vertical, 0);

    let total = rows.len();
    for (i, row_data) in rows.into_iter().enumerate() {
        let row = GtkBox::new(Orientation::Horizontal, 16);
        row.set_margin_top(10);
        row.set_margin_bottom(10);
        row.set_margin_start(14);
        row.set_margin_end(14);

        let keys = keycap_row(&row_data.chips);

        let desc_lbl = caption(&row_data.action);
        desc_lbl.set_hexpand(true);
        desc_lbl.set_valign(Align::Center);

        row.append(&keys);
        row.append(&desc_lbl);
        list.append(&row);

        if i != total - 1 {
            list.append(&Separator::new(Orientation::Horizontal));
        }
    }

    frame.set_child(Some(&list));
    frame
}

pub fn build_controller_page() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 16);

    match read_controller_commands() {
        Ok(commands) if !commands.is_empty() => {
            page.append(&section_head(
                "Controller",
                "Controller button commands from your pickleinp mapping.",
            ));

            let mut used: Vec<String> = Vec::new();

            for section in SECTIONS {
                let rows: Vec<BindingRow> = section
                    .keys
                    .iter()
                    .filter_map(|key| {
                        commands
                            .iter()
                            .find(|(name, _)| name == *key)
                            .map(|(_, value)| BindingRow {
                                chips: key_chips(key),
                                action: describe_command(value),
                            })
                    })
                    .collect();
                if rows.is_empty() {
                    continue;
                }
                for key in section.keys {
                    if commands.iter().any(|(name, _)| name == *key) {
                        used.push((*key).to_string());
                    }
                }

                let head = Label::new(Some(section.title));
                head.add_css_class("frame-title");
                head.set_halign(Align::Start);
                head.set_xalign(0.0);
                head.set_margin_top(10);
                head.set_margin_start(20);
                page.append(&head);
                page.append(&build_section_frame(rows));
            }

            // Commands that are not in any known section.
            let other_rows: Vec<BindingRow> = commands
                .iter()
                .filter(|(key, _)| !used.contains(key))
                .map(|(key, value)| BindingRow {
                    chips: key_chips(key),
                    action: describe_command(value),
                })
                .collect();
            if !other_rows.is_empty() {
                let head = Label::new(Some("Other"));
                head.add_css_class("frame-title");
                head.set_halign(Align::Start);
                head.set_xalign(0.0);
                head.set_margin_top(10);
                head.set_margin_start(20);
                page.append(&head);
                page.append(&build_section_frame(other_rows));
            }
        }
        Ok(_) => {
            page.append(&section_head("Controller", ""));
            page.append(&placeholder_card(
                "Controller",
                "No controller commands found.",
            ));
        }
        Err(msg) => {
            page.append(&section_head("Controller", ""));
            page.append(&placeholder_card("Controller", &msg));
        }
    }

    page
}
