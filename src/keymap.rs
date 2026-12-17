use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, DrawingArea, Frame, Image, Label, Orientation, ScrolledWindow, Separator,
    Stack, StackSwitcher, StackTransitionType,
};

use crate::controller_diagram::build_controller_page;
use std::fs;

use crate::home::{page_scroller, rounded_rect};

const KEYS_FILE: &str = "/var/lib/cynager/niri/keys.kdl";

pub(crate) fn section_head(title: &str, subtitle: &str) -> GtkBox {
    let head = GtkBox::new(Orientation::Vertical, 2);
    head.set_hexpand(true);
    head.set_margin_top(20);
    head.set_margin_start(20);

    let t = Label::new(Some(title));
    t.add_css_class("frame-title");
    t.set_halign(Align::Start);

    let s = Label::new(Some(subtitle));
    s.add_css_class("frame-subtitle");
    s.set_halign(Align::Start);

    head.append(&t);
    head.append(&s);
    head
}

fn caption(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("row-label");
    l.set_halign(Align::Start);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

/// A card with a title and a short message.
pub(crate) fn placeholder_card(title: &str, message: &str) -> Frame {
    let frame = Frame::new(None);
    let inner = GtkBox::new(Orientation::Vertical, 6);
    inner.set_margin_top(20);
    inner.set_margin_bottom(20);
    inner.set_margin_start(20);
    inner.set_margin_end(20);

    let t = Label::new(Some(title));
    t.add_css_class("frame-title");
    t.set_halign(Align::Start);
    t.set_xalign(0.0);

    let m = Label::new(Some(message));
    m.add_css_class("frame-subtitle");
    m.set_halign(Align::Start);
    m.set_xalign(0.0);
    m.set_wrap(true);

    inner.append(&t);
    inner.append(&m);
    frame.set_child(Some(&inner));
    frame
}

// ───────────────────────────── keyboard ─────────────────────────────

/// Extract the value of `key="value"` from a bind line.
fn prop_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let start = line.find(&format!("{key}=\""))? + key.len() + 2;
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Make each part of a key combo readable: `Mod+Ctrl+T` -> `["Super", "Ctrl", "T"]`.
pub(crate) fn combo_keys(combo: &str) -> Vec<String> {
    combo
        .split('+')
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "mod" => "Super".to_string(),
            "ctrl" => "Ctrl".to_string(),
            "shift" => "Shift".to_string(),
            "alt" => "Alt".to_string(),
            "page_down" => "Page Down".to_string(),
            "page_up" => "Page Up".to_string(),
            "bracketleft" => "[".to_string(),
            "bracketright" => "]".to_string(),
            "comma" => ",".to_string(),
            "period" => ".".to_string(),
            "minus" => "-".to_string(),
            "equal" => "=".to_string(),
            "return" => "Enter".to_string(),
            "backspace" => "Backspace".to_string(),
            "wheelscrolldown" => "Scroll Down".to_string(),
            "wheelscrollup" => "Scroll Up".to_string(),
            "wheelscrollleft" => "Scroll Left".to_string(),
            "wheelscrollright" => "Scroll Right".to_string(),
            "xf86audioraisevolume" => "Volume Up".to_string(),
            "xf86audiolowervolume" => "Volume Down".to_string(),
            "xf86audiomute" => "Mute".to_string(),
            "xf86audiomicmute" => "Mic Mute".to_string(),
            "xf86audioplay" => "Play/Pause".to_string(),
            "xf86audioprev" => "Previous Track".to_string(),
            "xf86audionext" => "Next Track".to_string(),
            "xf86audiostream" => "Stop".to_string(),
            "xf86monbrightnessup" => "Brightness Up".to_string(),
            "xf86monbrightnessdown" => "Brightness Down".to_string(),
            "print" => "Print".to_string(),
            _ => part.to_string(),
        })
        .collect()
}

/// One row of the keyboard list: the key combo parts and the action title.
type Binding = (Vec<String>, String);

/// A named group of bindings.
struct KeySection {
    title: String,
    bindings: Vec<Binding>,
}

/// Split a KDL argument list into its quoted string parts.
fn quoted_parts(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut part = String::new();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        part.push(escaped);
                    }
                }
                '"' => break,
                _ => part.push(ch),
            }
        }
        out.push(part);
    }
    out
}

/// Give known shell/command invocations a readable description.
fn describe_shell_command(cmd: &str) -> Option<String> {
    let lower = cmd.to_ascii_lowercase();

    if lower.contains("pkill -usr1 capsule") {
        return Some("Show desktop".to_string());
    }
    if lower.contains("pkill -usr2 altdock") {
        return Some("Switch between open applications".to_string());
    }
    if lower.contains("pkill -winch altdock") {
        return Some("Cycle through all open applications".to_string());
    }
    if lower.contains("pkill -winch capsule") {
        return Some("Lock screen".to_string());
    }
    if lower.contains("altdot.search") || lower.contains("pkill -usr2 altdot") {
        return Some("Open clipboard history".to_string());
    }
    if lower.contains("terminatee") {
        return Some("Open power menu".to_string());
    }
    if lower.contains("wpctl set-volume") {
        return Some(if lower.contains('+') {
            "Volume up".to_string()
        } else {
            "Volume down".to_string()
        });
    }
    if lower.contains("wpctl set-mute @default_audio_source@") {
        return Some("Mute microphone".to_string());
    }
    if lower.contains("wpctl set-mute @default_audio_sink@") {
        return Some("Mute volume".to_string());
    }
    if lower.contains("playerctl play-pause") {
        return Some("Play/pause media".to_string());
    }
    if lower.contains("playerctl stop") {
        return Some("Stop media".to_string());
    }
    if lower.contains("playerctl previous") {
        return Some("Previous track".to_string());
    }
    if lower.contains("playerctl next") {
        return Some("Next track".to_string());
    }
    if lower.contains("brightnessctl") {
        if lower.contains("+10%") {
            return Some("Brightness up".to_string());
        }
        if lower.contains("-10%") || lower.contains("10%-") {
            return Some("Brightness down".to_string());
        }
    }
    None
}

/// Niri actions that do nothing unless the focused workspace is in the
/// tiled layout (focus mode).
fn is_tiled_only(action: &str) -> bool {
    matches!(
        action,
        "focus-window-in-column"
            | "move-column-to-first"
            | "move-column-to-last"
            | "move-column-to-index"
            | "consume-or-expel-window-left"
            | "consume-or-expel-window-right"
            | "consume-window-into-column"
            | "expel-window-from-column"
            | "swap-window-left"
            | "swap-window-right"
            | "toggle-column-tabbed-display"
            | "set-column-display"
            | "center-visible-columns"
            | "maximize-column"
            | "expand-column-to-available-width"
            | "reset-window-height"
    )
}

/// Turn a niri action into a short readable line.
fn describe_action(action: &str) -> String {
    let a = action.trim().trim_end_matches(';').trim();
    if let Some(rest) = a.strip_prefix("spawn-sh ") {
        let shell = quoted_parts(rest).join(" ");
        return describe_shell_command(&shell).unwrap_or_else(|| "Run a shell command".to_string());
    }
    if let Some(rest) = a.strip_prefix("spawn ") {
        let args = quoted_parts(rest);
        let full = args.join(" ");
        if let Some(desc) = describe_shell_command(&full) {
            return desc;
        }
        let cmd = args.first().map(String::as_str).unwrap_or("");
        if !cmd.is_empty() {
            return format!("Open {cmd}");
        }
        return "Open a program".to_string();
    }

    let action_name = a.split_whitespace().next().unwrap_or(a);
    let words = a.replace('-', " ");
    let mut chars = words.chars();
    let desc = match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => words,
    };
    if is_tiled_only(action_name) {
        format!("{desc} (focus)")
    } else {
        desc
    }
}

/// Read the key bindings from the niri key file, grouped by the comment
/// section headers in that file (`// ====` / `// Title` / `// ====`).
fn read_sections() -> Result<Vec<KeySection>, String> {
    let text = fs::read_to_string(KEYS_FILE).map_err(|_| format!("Could not read {KEYS_FILE}"))?;

    let mut sections: Vec<KeySection> = Vec::new();
    let mut in_binds = false;
    let mut after_rule = false;
    let mut next_title: Option<String> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if !in_binds {
            if line.starts_with("binds") && line.contains('{') {
                in_binds = true;
            }
            continue;
        }
        if line == "}" {
            break;
        }
        if line.starts_with("//") {
            let content = line.trim_start_matches('/').trim();
            if !content.is_empty() && content.chars().all(|c| c == '=') {
                if !after_rule {
                    after_rule = true;
                }
            } else if after_rule {
                next_title = Some(content.to_string());
                after_rule = false;
            }
            continue;
        }
        let Some(open) = line.find('{') else {
            continue;
        };
        let Some(close) = line.rfind('}') else {
            continue;
        };
        let head = &line[..open];
        let Some(combo) = head.split_whitespace().next() else {
            continue;
        };
        let action = &line[open + 1..close];

        let title = prop_value(head, "hotkey-overlay-title")
            .map(str::to_string)
            .unwrap_or_else(|| describe_action(action));
        let binding = (combo_keys(combo), title);

        if let Some(t) = next_title.take() {
            sections.push(KeySection {
                title: t,
                bindings: vec![binding],
            });
        } else if let Some(last) = sections.last_mut() {
            last.bindings.push(binding);
        } else {
            sections.push(KeySection {
                title: "Other".to_string(),
                bindings: vec![binding],
            });
        }
    }

    Ok(sections)
}

/// One styled keycap per part of the combo.
pub(crate) fn keycap_row(keys: &[String]) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 6);
    row.add_css_class("key-combo");
    row.set_halign(Align::Start);
    row.set_valign(Align::Center);
    row.set_size_request(230, -1);

    for key in keys {
        let cap = Label::new(Some(key));
        cap.add_css_class("keycap");
        cap.set_valign(Align::Center);
        row.append(&cap);
    }
    row
}

fn build_keyboard_page() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 16);

    match read_sections() {
        Ok(sections) if !sections.is_empty() => {
            page.append(&section_head(
                "Keyboard",
                "Key bindings built in cynageos - Application windows are also refferd to as columns.",
            ));

            for section in sections {
                let head = Label::new(Some(&section.title));
                head.add_css_class("frame-title");
                head.set_halign(Align::Start);
                head.set_xalign(0.0);
                head.set_margin_top(10);
                head.set_margin_start(20);
                page.append(&head);

                let frame = Frame::new(None);
                let list = GtkBox::new(Orientation::Vertical, 0);

                let total = section.bindings.len();
                for (i, (keys, desc)) in section.bindings.into_iter().enumerate() {
                    let row = GtkBox::new(Orientation::Horizontal, 16);
                    row.set_margin_top(10);
                    row.set_margin_bottom(10);
                    row.set_margin_start(14);
                    row.set_margin_end(14);

                    let key_row = keycap_row(&keys);

                    let desc_lbl = caption(&desc);
                    desc_lbl.set_hexpand(true);
                    desc_lbl.set_valign(Align::Center);

                    row.append(&key_row);
                    row.append(&desc_lbl);
                    list.append(&row);

                    if i != total - 1 {
                        list.append(&Separator::new(Orientation::Horizontal));
                    }
                }

                frame.set_child(Some(&list));
                page.append(&frame);
            }
        }
        Ok(_) => {
            page.append(&section_head("Keyboard", ""));
            page.append(&placeholder_card("Keyboard", "No key bindings found."));
        }
        Err(msg) => {
            page.append(&section_head("Keyboard", ""));
            page.append(&placeholder_card("Keyboard", &msg));
        }
    }

    page
}

// ───────────────────────────── mouse ─────────────────────────────

/// A card that lists "gesture -> action" rows.
fn info_rows_card() -> (Frame, GtkBox) {
    let frame = Frame::new(None);
    let list = GtkBox::new(Orientation::Vertical, 0);
    frame.set_child(Some(&list));
    (frame, list)
}

fn add_info_row(list: &GtkBox, keys: &[&str], action: &str, sep: bool) {
    let row = GtkBox::new(Orientation::Horizontal, 16);
    row.set_margin_top(10);
    row.set_margin_bottom(10);
    row.set_margin_start(14);
    row.set_margin_end(14);

    let key_row = keycap_row(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>());

    let a = caption(action);
    a.set_hexpand(true);
    a.set_valign(Align::Center);

    row.append(&key_row);
    row.append(&a);
    list.append(&row);

    if sep {
        list.append(&Separator::new(Orientation::Horizontal));
    }
}

fn text_rgb(area: &DrawingArea) -> (f64, f64, f64) {
    #[allow(deprecated)]
    let c = area.style_context().color();
    (c.red() as f64, c.green() as f64, c.blue() as f64)
}

/// Draw one small touchpad with `fingers` dots and an up/down arrow.
fn draw_touchpad(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fingers: usize,
    (tr, tg, tb): (f64, f64, f64),
) {
    // pad body
    rounded_rect(cr, x, y, w, h, 10.0);
    cr.set_source_rgba(tr, tg, tb, 0.08);
    let _ = cr.fill();
    rounded_rect(cr, x, y, w, h, 10.0);
    cr.set_source_rgba(tr, tg, tb, 0.35);
    cr.set_line_width(1.5);
    let _ = cr.stroke();

    // finger dots in a row
    let r = 4.0;
    let gap = 16.0;
    let total_w = gap * (fingers as f64 - 1.0);
    let start_x = x + w / 2.0 - total_w / 2.0;
    let dot_y = y + h * 0.30;
    cr.set_source_rgba(tr, tg, tb, 0.75);
    for i in 0..fingers {
        cr.arc(
            start_x + gap * i as f64,
            dot_y,
            r,
            0.0,
            std::f64::consts::TAU,
        );
        let _ = cr.fill();
    }

    // up and down arrows in the middle
    let cx = x + w / 2.0;
    let mid = y + h * 0.60;
    let a = 7.0;
    let len = 14.0;
    cr.set_source_rgba(0.30, 0.70, 0.95, 0.95);
    cr.set_line_width(2.0);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    cr.move_to(cx, mid - len);
    cr.line_to(cx, mid + len);
    cr.move_to(cx - a, mid - len + a);
    cr.line_to(cx, mid - len);
    cr.line_to(cx + a, mid - len + a);
    cr.move_to(cx - a, mid + len - a);
    cr.line_to(cx, mid + len);
    cr.line_to(cx + a, mid + len - a);
    let _ = cr.stroke();
}

/// Diagram of the touchpad gestures.
fn build_touchpad_diagram() -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(420);
    area.set_content_height(210);
    area.set_hexpand(true);
    area.set_halign(Align::Fill);
    area.set_valign(Align::Center);

    area.set_draw_func(move |area, cr, w, h| {
        let rgb = text_rgb(area);
        let (tr, tg, tb) = rgb;
        let (w, h) = (w as f64, h as f64);

        cr.select_font_face(
            "Sans",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        cr.set_font_size(10.0);

        let pad_w = 150.0;
        let pad_h = 100.0;
        let top = 8.0;
        let gap = 40.0;
        let left_x = w / 2.0 - pad_w - gap / 2.0;
        let right_x = w / 2.0 + gap / 2.0;

        draw_touchpad(cr, left_x, top, pad_w, pad_h, 3, rgb);
        draw_touchpad(cr, right_x, top, pad_w, pad_h, 4, rgb);

        // labels under each pad
        let center_text = |text: &str, cx: f64, y: f64| {
            if let Ok(e) = cr.text_extents(text) {
                cr.set_source_rgba(tr, tg, tb, 0.75);
                cr.move_to(cx - e.width() / 2.0, y);
                let _ = cr.show_text(text);
            }
        };
        center_text(
            "3 fingers: switch workspace",
            left_x + pad_w / 2.0,
            top + pad_h + 18.0,
        );
        center_text(
            "4 fingers: workspace view",
            right_x + pad_w / 2.0,
            top + pad_h + 18.0,
        );
        center_text("scroll up / down", left_x + pad_w / 2.0, top + pad_h + 34.0);
        center_text(
            "scroll up / down",
            right_x + pad_w / 2.0,
            top + pad_h + 34.0,
        );

        let _ = h;
    });

    area
}

fn build_mouse_page() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 16);

    page.append(&section_head(
        "Mouse",
        "Mouse gestures that work with Super held.",
    ));
    let (mouse_card, mouse_rows) = info_rows_card();
    add_info_row(&mouse_rows, &["Super", "Drag"], "Move windows", true);
    add_info_row(
        &mouse_rows,
        &["Super", "Scroll"],
        "Switch workspaces",
        false,
    );
    page.append(&mouse_card);

    page.append(&section_head(
        "Touchpad",
        "Touchpad gestures for switching workspaces.",
    ));
    let (touch_card, touch_rows) = info_rows_card();

    touch_rows.set_margin_top(10);
    touch_rows.set_margin_bottom(10);
    touch_rows.append(&build_touchpad_diagram());
    page.append(&touch_card);

    page
}

pub fn build_keymap_page() -> ScrolledWindow {
    let content = GtkBox::new(Orientation::Vertical, 16);

    // header card
    let card = GtkBox::new(Orientation::Vertical, 10);
    card.add_css_class("shortcut-card");
    card.add_css_class("detail-card");
    card.set_margin_top(10);
    card.set_hexpand(true);

    let icon = Image::from_icon_name("input-keyboard-symbolic");
    icon.set_pixel_size(54);
    icon.set_halign(Align::Center);
    icon.set_css_classes(&["card-icons"]);

    let title = Label::new(Some("Keymap"));
    title.add_css_class("shortcut-title");
    title.set_halign(Align::Center);

    let subtitle = Label::new(Some("Cheatsheat for the global shortcuts"));
    subtitle.add_css_class("shortcut-desc");
    subtitle.set_halign(Align::Center);

    card.append(&icon);
    card.append(&title);
    card.append(&subtitle);
    content.append(&card);

    // the three main tabs
    let tabs = Stack::new();
    tabs.set_transition_type(StackTransitionType::SlideLeftRight);
    tabs.set_hexpand(true);
    tabs.add_titled(&build_keyboard_page(), Some("keyboard"), "Keyboard");
    tabs.add_titled(&build_mouse_page(), Some("mouse"), "Mouse");
    tabs.add_titled(&build_controller_page(), Some("controller"), "Controller");

    let switcher = StackSwitcher::builder()
        .stack(&tabs)
        .halign(Align::Start)
        .margin_start(20)
        .build();

    content.append(&switcher);
    content.append(&tabs);

    page_scroller(&content)
}
