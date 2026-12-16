use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, DrawingArea, Frame, Image, Label, Orientation, ScrolledWindow,
    Separator, Stack, StackSwitcher, StackTransitionType,
};
use std::fs;

use crate::home::{page_scroller, rounded_rect};

const KEYS_FILE: &str = "/var/lib/cynager/niri/keys.kdl";

fn section_head(title: &str, subtitle: &str) -> GtkBox {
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
    l.add_css_class("row-caption");
    l.set_halign(Align::Start);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

/// A card with a title and a short message.
fn placeholder_card(title: &str, message: &str) -> Frame {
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

/// Make a key combo easy to read: `Mod+Ctrl+T` -> `Super + Ctrl + T`.
fn format_combo(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "mod" => "Super".to_string(),
            "ctrl" => "Ctrl".to_string(),
            "shift" => "Shift".to_string(),
            "alt" => "Alt".to_string(),
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Turn a niri action into a short readable line.
fn describe_action(action: &str) -> String {
    let a = action.trim().trim_end_matches(';').trim();
    if a.starts_with("spawn-sh ") {
        return "Run a shell command".to_string();
    }
    if let Some(rest) = a.strip_prefix("spawn ") {
        if let Some(cmd) = rest.split('"').nth(1) {
            return format!("Open {cmd}");
        }
        return "Open a program".to_string();
    }
    let words = a.replace('-', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => words,
    }
}

/// Read the key bindings from the niri key file.
fn read_bindings() -> Result<Vec<(String, String)>, String> {
    let text = fs::read_to_string(KEYS_FILE)
        .map_err(|_| format!("Could not read {KEYS_FILE}"))?;

    let mut out = Vec::new();
    let mut in_binds = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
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
        out.push((format_combo(combo), title));
    }

    Ok(out)
}

fn build_keyboard_page() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 16);

    match read_bindings() {
        Ok(bindings) if !bindings.is_empty() => {
            page.append(&section_head(
                "Keyboard",
                "Key bindings from your niri key file.",
            ));

            let frame = Frame::new(None);
            let list = GtkBox::new(Orientation::Vertical, 0);

            let total = bindings.len();
            for (i, (combo, desc)) in bindings.into_iter().enumerate() {
                let row = GtkBox::new(Orientation::Horizontal, 16);
                row.set_margin_top(10);
                row.set_margin_bottom(10);
                row.set_margin_start(14);
                row.set_margin_end(14);

                let key_lbl = Label::new(Some(&combo));
                key_lbl.add_css_class("row-label");
                key_lbl.set_halign(Align::Start);
                key_lbl.set_xalign(0.0);
                key_lbl.set_wrap(true);
                key_lbl.set_width_chars(22);
                key_lbl.set_max_width_chars(26);

                let desc_lbl = caption(&desc);
                desc_lbl.set_hexpand(true);

                row.append(&key_lbl);
                row.append(&desc_lbl);
                list.append(&row);

                if i != total - 1 {
                    list.append(&Separator::new(Orientation::Horizontal));
                }
            }

            frame.set_child(Some(&list));
            page.append(&frame);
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

fn add_info_row(list: &GtkBox, gesture: &str, action: &str, sep: bool) {
    let row = GtkBox::new(Orientation::Horizontal, 16);
    row.set_margin_top(10);
    row.set_margin_bottom(10);
    row.set_margin_start(14);
    row.set_margin_end(14);

    let g = Label::new(Some(gesture));
    g.add_css_class("row-label");
    g.set_halign(Align::Start);
    g.set_xalign(0.0);
    g.set_wrap(true);
    g.set_width_chars(22);
    g.set_max_width_chars(26);

    let a = caption(action);
    a.set_hexpand(true);

    row.append(&g);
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
        cr.arc(start_x + gap * i as f64, dot_y, r, 0.0, std::f64::consts::TAU);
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

        let pad_w = 105.0_f64.min((w - 60.0) / 2.0);
        let pad_h = 120.0;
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
        center_text("3 fingers: switch workspace", left_x + pad_w / 2.0, top + pad_h + 18.0);
        center_text("4 fingers: workspace view", right_x + pad_w / 2.0, top + pad_h + 18.0);
        center_text("scroll up / down", left_x + pad_w / 2.0, top + pad_h + 34.0);
        center_text("scroll up / down", right_x + pad_w / 2.0, top + pad_h + 34.0);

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
    add_info_row(&mouse_rows, "Super + drag", "Move windows", true);
    add_info_row(&mouse_rows, "Super + scroll", "Switch workspaces", false);
    page.append(&mouse_card);

    page.append(&section_head(
        "Touchpad",
        "Touchpad gestures for switching workspaces.",
    ));
    let (touch_card, touch_rows) = info_rows_card();
    add_info_row(
        &touch_rows,
        "Three finger scroll up / down",
        "Move between workspaces",
        true,
    );
    add_info_row(
        &touch_rows,
        "Four finger scroll up / down",
        "Open the workspace view",
        false,
    );
    touch_rows.set_margin_bottom(10);
    touch_rows.append(&build_touchpad_diagram());
    page.append(&touch_card);

    page
}

fn build_controller_page() -> GtkBox {
    let page = GtkBox::new(Orientation::Vertical, 16);
    page.append(&section_head("Controller", ""));
    page.append(&placeholder_card(
        "Controller",
        "Controller button assignments will be listed here.",
    ));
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

    let subtitle = Label::new(Some("Set key assignments for your devices"));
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
