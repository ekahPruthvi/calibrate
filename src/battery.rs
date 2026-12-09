use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerKey, Frame, GestureClick,
    GestureDrag, Image, Label, Orientation, Overlay, Revealer, RevealerTransitionType,
    ScrolledWindow, gdk, gio, glib,
};
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use crate::home::page_scroller;

// ───────────────────────────── toast ─────────────────────────────

#[derive(Clone)]
struct Toast {
    revealer: Revealer,
    label: Label,
    generation: Rc<RefCell<u32>>,
}

impl Toast {
    fn new() -> Self {
        let label = Label::new(None);
        label.add_css_class("shell-toast-label");
        label.set_wrap(true);
        label.set_max_width_chars(60);

        let bubble = GtkBox::new(Orientation::Horizontal, 0);
        bubble.add_css_class("shell-toast");
        bubble.append(&label);

        let revealer = Revealer::new();
        revealer.set_transition_type(RevealerTransitionType::SlideUp);
        revealer.set_transition_duration(200);
        revealer.set_halign(Align::Center);
        revealer.set_valign(Align::End);
        revealer.set_margin_bottom(24);
        revealer.set_can_target(false);
        revealer.set_child(Some(&bubble));

        Self {
            revealer,
            label,
            generation: Rc::new(RefCell::new(0)),
        }
    }

    fn show(&self, text: &str) {
        self.label.set_text(text);
        self.revealer.set_reveal_child(true);

        let id = {
            let mut g = self.generation.borrow_mut();
            *g += 1;
            *g
        };
        let this = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(3500), move || {
            if *this.generation.borrow() == id {
                this.revealer.set_reveal_child(false);
            }
        });
    }
}

// ───────────────────────────── helpers ─────────────────────────────

fn caption(text: &str) -> Label {
    let l = Label::new(Some(text));
    l.add_css_class("row-caption");
    l.set_halign(Align::Start);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

// ───────────────────────────── battery percentage & health ─────────────────────────────

/// seconds between refreshes while the page is open
const REFRESH_SECS: u32 = 5;

struct BatteryInfo {
    /// current charge, 0..=100
    charge: f64,
    charging: bool,
    /// full-charge capacity as a share of design capacity, 0..=100
    health: Option<f64>,
}

fn read_num(dir: &Path, file: &str) -> Option<f64> {
    fs::read_to_string(dir.join(file))
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()
}

fn find_battery_dir() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let is_battery = fs::read_to_string(p.join("type"))
                .map(|t| t.trim() == "Battery")
                .unwrap_or(false);
            // skip batteries of peripherals (mice, keyboards, ...)
            let is_device = fs::read_to_string(p.join("scope"))
                .map(|s| s.trim() == "Device")
                .unwrap_or(false);
            is_battery && !is_device
        })
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

/// Energy in Wh. Uses energy_* when the driver has it, otherwise charge_* (µAh)
/// times the nominal voltage.
fn energy_wh(dir: &Path, kind: &str) -> Option<f64> {
    if let Some(e) = read_num(dir, &format!("energy_{kind}")) {
        return Some(e / 1e6);
    }
    let charge = read_num(dir, &format!("charge_{kind}"))? / 1e6;
    let volts = read_num(dir, "voltage_min_design").or_else(|| read_num(dir, "voltage_now"))? / 1e6;
    Some(charge * volts)
}

fn load_battery() -> Result<BatteryInfo, &'static str> {
    let dir = find_battery_dir().ok_or("No battery detected")?;

    let full = energy_wh(&dir, "full");
    let design = energy_wh(&dir, "full_design");

    let charge = read_num(&dir, "capacity")
        .or_else(|| match (energy_wh(&dir, "now"), full) {
            (Some(n), Some(f)) if f > 0.0 => Some(n / f * 100.0),
            _ => None,
        })
        .ok_or("This battery doesn't report its charge")?;

    let health = match (full, design) {
        (Some(f), Some(d)) if d > 0.0 => Some((f / d * 100.0).clamp(0.0, 100.0)),
        _ => None,
    };

    let charging = fs::read_to_string(dir.join("status"))
        .map(|s| s.trim().eq_ignore_ascii_case("charging"))
        .unwrap_or(false);

    Ok(BatteryInfo {
        charge: charge.clamp(0.0, 100.0),
        charging,
        health,
    })
}

/// wording and colour for a health percentage
fn health_word(p: f64) -> (&'static str, (f64, f64, f64)) {
    if p >= 90.0 {
        ("Excellent", (0.30, 0.78, 0.47))
    } else if p >= 80.0 {
        ("Good", (0.30, 0.78, 0.47))
    } else if p >= 60.0 {
        ("Fair", (0.95, 0.70, 0.25))
    } else if p >= 40.0 {
        ("Poor", (0.90, 0.30, 0.30))
    } else {
        ("Very poor", (0.90, 0.30, 0.30))
    }
}

// ───────────────────────────── device battery cards ─────────────────────────────

struct Device {
    name: String,
    icon: &'static str,
    /// charge, 0..=100 (None when the device doesn't report it)
    level: Option<f64>,
    charging: bool,
}

/// marketing names that firmware leaves behind instead of a real model
fn is_placeholder(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    s.len() < 3
        || l.contains("o.e.m")
        || l.contains("not specified")
        || l.contains("system version")
        || l.contains("system product")
        || l == "none"
        || l == "default string"
}

fn laptop_name() -> String {
    ["product_version", "product_name"]
        .iter()
        .filter_map(|f| fs::read_to_string(format!("/sys/class/dmi/id/{f}")).ok())
        .map(|s| s.trim().to_string())
        .find(|s| !is_placeholder(s))
        .unwrap_or_else(|| "This Laptop".to_string())
}

/// pick a themed icon from the device's name
fn peripheral_icon(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));

    if has(&["mouse", "trackball", "trackpad", "mx master", "mx anywhere"]) {
        "input-mouse-symbolic"
    } else if has(&["keyboard", "keys"]) {
        "input-keyboard-symbolic"
    } else if has(&[
        "controller",
        "gamepad",
        "dualsense",
        "dualshock",
        "xbox",
        "joy-con",
    ]) {
        "input-gaming-symbolic"
    } else if has(&["headphone", "headset", "buds", "airpods"]) {
        "audio-headphones-symbolic"
    } else if has(&["pen", "stylus"]) {
        "input-tablet-symbolic"
    } else {
        "battery-level-50-symbolic"
    }
}

fn status_is_charging(dir: &Path) -> bool {
    fs::read_to_string(dir.join("status"))
        .map(|s| s.trim().eq_ignore_ascii_case("charging"))
        .unwrap_or(false)
}

// ───────────── bluetooth batteries (same source as the Bluetooth page) ─────────────
//
// /sys/class/power_supply entries for bluetooth peripherals are often stale or stuck at 0 %
// (the kernel only knows the last HID report), and headphones don't show up there at all.
// BlueZ has the real value, so ask it and prefer it.

struct BtBattery {
    mac: String,
    name: String,
    icon: String,
    level: f64,
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for n in chars.by_ref() {
                        if n.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            '\x01' | '\x02' | '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

fn bt_run(args: &[&str]) -> String {
    Command::new("bluetoothctl")
        .env("LC_ALL", "C")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| strip_ansi(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

fn bt_field(info: &str, key: &str) -> Option<String> {
    info.lines().find_map(|l| {
        l.trim()
            .strip_prefix(key)
            .and_then(|r| r.strip_prefix(':'))
            .map(|v| v.trim().to_string())
    })
}

/// Finds an `AA:BB:CC:DD:EE:FF` (or dash separated) address anywhere in `s`.
fn find_mac(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.len() < 17 {
        return None;
    }
    for i in 0..=b.len() - 17 {
        let ok = b[i..i + 17].iter().enumerate().all(|(j, c)| {
            if j % 3 == 2 {
                *c == b':' || *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
        if ok {
            return Some(s[i..i + 17].replace('-', ":").to_ascii_uppercase());
        }
    }
    None
}

fn bt_icon(icon: &str, name: &str) -> &'static str {
    match icon {
        "audio-headset" => "audio-headset-symbolic",
        "audio-headphones" => "audio-headphones-symbolic",
        "audio-card" => "audio-speakers-symbolic",
        "input-keyboard" => "input-keyboard-symbolic",
        "input-mouse" => "input-mouse-symbolic",
        "input-gaming" => "input-gaming-symbolic",
        "input-tablet" => "input-tablet-symbolic",
        "phone" => "phone-symbolic",
        _ => peripheral_icon(name),
    }
}

/// Connected bluetooth devices that report a battery level.
fn load_bt_batteries() -> Vec<BtBattery> {
    let mut list = bt_run(&["devices", "Connected"]);
    if !list.lines().any(|l| l.trim().starts_with("Device ")) {
        // older bluez has no filter argument
        list = bt_run(&["devices"]);
    }

    let mut out = Vec::new();
    for line in list.lines() {
        let Some(rest) = line.trim().strip_prefix("Device ") else {
            continue;
        };
        let mut it = rest.splitn(2, ' ');
        let mac = it.next().unwrap_or("").to_string();
        let fallback = it.next().unwrap_or("").trim().to_string();
        if mac.is_empty() {
            continue;
        }

        let info = bt_run(&["info", &mac]);
        if bt_field(&info, "Connected").as_deref() != Some("yes") {
            continue;
        }
        // "Battery Percentage: 0x2d (45)"
        let Some(level) = bt_field(&info, "Battery Percentage").and_then(|b| {
            let s = b.find('(')? + 1;
            let e = b.find(')')?;
            b[s..e].trim().parse::<f64>().ok()
        }) else {
            continue;
        };

        let name = bt_field(&info, "Alias")
            .or_else(|| bt_field(&info, "Name"))
            .filter(|n| !n.is_empty())
            .unwrap_or(fallback);

        out.push(BtBattery {
            mac: mac.to_ascii_uppercase(),
            name,
            icon: bt_field(&info, "Icon").unwrap_or_default(),
            level: level.clamp(0.0, 100.0),
        });
    }
    out
}

/// this laptop first, then every wireless mouse / keyboard / pad / headset
fn load_devices() -> Vec<Device> {
    let mut devices = Vec::new();

    if let Ok(b) = load_battery() {
        devices.push(Device {
            name: laptop_name(),
            icon: "computer-laptop-symbolic",
            level: Some(b.charge),
            charging: b.charging,
        });
    }

    let bt = load_bt_batteries();
    let mut used: Vec<String> = Vec::new();

    let mut dirs: Vec<PathBuf> = fs::read_dir("/sys/class/power_supply")
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    dirs.sort();

    for dir in dirs {
        let is_battery = fs::read_to_string(dir.join("type"))
            .map(|t| t.trim() == "Battery")
            .unwrap_or(false);
        let is_device = fs::read_to_string(dir.join("scope"))
            .map(|s| s.trim() == "Device")
            .unwrap_or(false);
        if !(is_battery && is_device) {
            continue;
        }

        let model = fs::read_to_string(dir.join("model_name"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let dir_name = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        // is this a bluetooth device? (hid-AA:BB:..-battery, serial_number or uevent carry the address)
        let serial = fs::read_to_string(dir.join("serial_number")).unwrap_or_default();
        let uevent = fs::read_to_string(dir.join("uevent")).unwrap_or_default();
        let mac = [dir_name.as_str(), serial.as_str(), uevent.as_str()]
            .iter()
            .find_map(|s| find_mac(s));

        let bt_match = bt.iter().find(|b| {
            mac.as_deref() == Some(b.mac.as_str())
                || model
                    .as_deref()
                    .map(|m| m.eq_ignore_ascii_case(&b.name))
                    .unwrap_or(false)
        });

        let name = model
            .clone()
            .or_else(|| bt_match.map(|b| b.name.clone()))
            .unwrap_or_else(|| {
                if dir_name.is_empty() {
                    "Unknown device".to_string()
                } else {
                    dir_name.clone()
                }
            });

        // BlueZ's value wins; sysfs is only the fallback
        let level = match bt_match {
            Some(b) => {
                used.push(b.mac.clone());
                Some(b.level)
            }
            None => read_num(&dir, "capacity").map(|c| c.clamp(0.0, 100.0)),
        };

        devices.push(Device {
            icon: bt_match
                .map(|b| bt_icon(&b.icon, &name))
                .unwrap_or_else(|| peripheral_icon(&name)),
            level,
            charging: status_is_charging(&dir),
            name,
        });
    }

    // bluetooth devices the kernel doesn't expose at all (most headphones / earbuds)
    for b in &bt {
        if used.contains(&b.mac) {
            continue;
        }
        devices.push(Device {
            icon: bt_icon(&b.icon, &b.name),
            level: Some(b.level),
            charging: false,
            name: b.name.clone(),
        });
    }

    devices
}

fn build_device_card(d: &Device) -> GtkBox {
    let card = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(18)
        .hexpand(false)
        .width_request(200)
        .css_classes(["deviceCard"])
        .build();

    let icon = Image::from_icon_name(d.icon);
    icon.set_pixel_size(72);
    icon.set_valign(Align::Center);
    icon.add_css_class("deviceIcon");

    let name = Label::new(Some(&d.name));
    name.add_css_class("deviceName");
    name.set_halign(Align::Start);
    name.set_xalign(0.0);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    name.set_max_width_chars(22);

    let level = Label::new(None);
    level.add_css_class("deviceLevel");
    level.set_halign(Align::Start);
    level.set_xalign(0.0);
    match d.level {
        Some(p) => {
            let suffix = if d.charging { " · Charging" } else { "" };
            level.set_text(&format!("Battery level: {p:.0}%{suffix}"));
            if p <= 15.0 && !d.charging {
                level.add_css_class("low");
            }
        }
        None => level.set_text("Battery level: Unknown"),
    }

    let side = GtkBox::new(Orientation::Vertical, 8);
    side.set_valign(Align::Center);
    side.set_hexpand(true);
    side.append(&name);
    // side.append(&gtk4::Separator::new(Orientation::Horizontal));
    side.append(&level);

    card.append(&icon);
    card.append(&side);
    card
}

fn build_devices_scroller() -> Frame {
    let frame = Frame::new(None);
    let cards_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(20)
        .margin_start(20)
        .margin_end(20)
        .build();

    let scroller = ScrolledWindow::builder()
        .vscrollbar_policy(gtk4::PolicyType::Never)
        .hscrollbar_policy(gtk4::PolicyType::Always)
        .hexpand(true)
        .child(&cards_box)
        .build();

    {
        let hadj = scroller.hadjustment();
        let start = Rc::new(Cell::new(0.0_f64));

        let drag = GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        {
            let hadj = hadj.clone();
            let start = start.clone();
            drag.connect_drag_begin(move |_, _, _| start.set(hadj.value()));
        }
        {
            let hadj = hadj.clone();
            let start = start.clone();
            drag.connect_drag_update(move |_, dx, _| {
                let max = (hadj.upper() - hadj.page_size()).max(hadj.lower());
                hadj.set_value((start.get() - dx).clamp(hadj.lower(), max));
            });
        }
        scroller.add_controller(drag);
    }

    // load_devices() runs bluetoothctl, so keep it off the GTK thread
    let busy = Rc::new(Cell::new(false));
    let refresh: Rc<dyn Fn()> = {
        let cards_box = cards_box.clone();
        let busy = busy.clone();
        Rc::new(move || {
            if busy.get() {
                return; // previous refresh still running
            }
            busy.set(true);
            let cards_box = cards_box.clone();
            let busy = busy.clone();
            glib::spawn_future_local(async move {
                let res = gio::spawn_blocking(load_devices).await;
                busy.set(false);
                let Ok(devices) = res else {
                    return;
                };

                while let Some(child) = cards_box.first_child() {
                    cards_box.remove(&child);
                }
                if devices.is_empty() {
                    cards_box.append(&caption("No battery-powered devices found"));
                }
                for d in &devices {
                    cards_box.append(&build_device_card(d));
                }
            });
        })
    };

    {
        let refresh = refresh.clone();
        scroller.connect_map(move |_| refresh());
    }

    {
        let weak = cards_box.downgrade();
        glib::timeout_add_seconds_local(REFRESH_SECS, move || match weak.upgrade() {
            Some(_) => {
                refresh();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    frame.set_child(Some(&scroller));

    frame
}

// ───────────────────────────── charge control ─────────────────────────────

/// the only charge limits that can be picked
const THRESHOLDS: [f64; 3] = [60.0, 80.0, 100.0];
/// height of the pill and the health badge
const PILL_H: i32 = 76;

fn tlp_installed() -> bool {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    dirs.extend(["/usr/sbin", "/sbin", "/usr/bin", "/bin"].map(PathBuf::from));
    dirs.iter().any(|d| d.join("tlp").is_file())
}

/// `tlp setcharge 0 <stop> <bat>` as root. A GUI has no terminal for sudo to ask a
/// password on, so pkexec (graphical prompt) goes first and `sudo -n` is the fallback.
fn set_charge_limit(bat: &str, stop: u32) -> Result<(), String> {
    let stop = stop.to_string();
    let tlp_args = ["tlp", "setcharge", "0", stop.as_str(), bat];

    let run = |prog: &str, pre: &[&str]| {
        Command::new(prog)
            .args(pre)
            .args(tlp_args)
            .stdin(Stdio::null())
            .output()
    };

    let out = match run("pkexec", &[]) {
        Ok(o) => o,
        Err(_) => run("sudo", &["-n"]).map_err(|e| format!("couldn't run pkexec or sudo: {e}"))?,
    };

    if out.status.success() {
        return Ok(());
    }
    match out.status.code() {
        Some(126) | Some(127) => Err("authentication cancelled".to_string()),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = err.trim();
            Err(if err.is_empty() {
                format!("tlp exited with {}", out.status)
            } else {
                err.to_string()
            })
        }
    }
}

fn nearest_stop(v: f64) -> f64 {
    THRESHOLDS
        .iter()
        .copied()
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or(100.0)
}

fn stop_hint(v: f64) -> &'static str {
    if v <= 60.0 {
        "Longest battery lifespan. Charging stops at 60 %."
    } else if v <= 80.0 {
        "Balanced. Charging stops at 80 %."
    } else {
        "No limit. Charges to full, for maximum runtime."
    }
}

fn current_limit(dir: &Path) -> Option<f64> {
    read_num(dir, "charge_control_end_threshold").map(|v| v.clamp(0.0, 100.0))
}

fn stop_index(v: f64) -> usize {
    let n = nearest_stop(v);
    THRESHOLDS
        .iter()
        .position(|t| *t == n)
        .unwrap_or(THRESHOLDS.len() - 1)
}

/// theme text colour, plus whether the theme is a light one (dark text)
fn text_rgb(area: &DrawingArea) -> (f64, f64, f64, bool) {
    #[allow(deprecated)]
    let c = area.style_context().color();
    let (r, g, b) = (c.red() as f64, c.green() as f64, c.blue() as f64);
    (r, g, b, 0.299 * r + 0.587 * g + 0.114 * b < 0.5)
}

fn center_text(cr: &gtk4::cairo::Context, text: &str, cx: f64, cy: f64) {
    if let Ok(e) = cr.text_extents(text) {
        cr.move_to(
            cx - (e.width() / 2.0 + e.x_bearing()),
            cy - (e.height() / 2.0 + e.y_bearing()),
        );
        let _ = cr.show_text(text);
    }
}

/// Slides the highlight to wherever `selected` points, one frame at a time.
fn start_slide(
    area: &DrawingArea,
    pos: &Rc<Cell<f64>>,
    running: &Rc<Cell<bool>>,
    selected: &Rc<Cell<f64>>,
) {
    if running.replace(true) {
        return; // already animating, it re-reads `selected` every frame
    }
    let (area, pos, running, selected) =
        (area.clone(), pos.clone(), running.clone(), selected.clone());
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let target = stop_index(selected.get()) as f64;
        let d = target - pos.get();
        if d.abs() < 0.01 {
            pos.set(target);
            area.queue_draw();
            running.set(false);
            return glib::ControlFlow::Break;
        }
        pos.set(pos.get() + d * 0.25);
        area.queue_draw();
        glib::ControlFlow::Continue
    });
}

/// Outline-only selector: 60 % / 80 % / 100 %. The selected segment has a thicker border.
/// `pos` is the highlight's position in segments (0.0 ..= 2.0) so it can slide.
fn build_limit_pill(pos: Rc<Cell<f64>>, enabled: bool) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(380);
    area.set_content_height(PILL_H);
    area.set_hexpand(false);
    area.set_halign(Align::Start);
    area.set_focusable(enabled);
    if enabled {
        area.set_cursor_from_name(Some("pointer"));
    }

    area.set_draw_func(move |area, cr, w, h| {
        let (tr, tg, tb, _) = text_rgb(area);
        let (w, h) = (w as f64, h as f64);
        let a = if enabled { 1.0 } else { 0.5 };
        let seg_w = w / THRESHOLDS.len() as f64;
        let radius = 10.0; // only the container is rounded
        let hx = pos.get() * seg_w; // left edge of the selected segment

        // container: border only, no fill
        crate::home::rounded_rect(cr, 0.5, 0.5, w - 1.0, h - 1.0, radius);
        cr.set_source_rgba(tr, tg, tb, 0.28 * a);
        cr.set_line_width(1.0);
        let _ = cr.stroke();

        // selected segment: same border, 1px thicker (2px vs 1px). Square corners of its own,
        // it only follows the container's rounding where it touches it.
        let _ = cr.save();
        cr.rectangle(hx, 0.0, seg_w, h);
        cr.clip();
        crate::home::rounded_rect(cr, 1.0, 1.0, w - 2.0, h - 2.0, (radius - 0.5).max(0.0));
        cr.set_source_rgba(tr, tg, tb, 0.9 * a);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();

        // its inner (straight) edges, kept inside the container's outline
        let _ = cr.save();
        crate::home::rounded_rect(cr, 0.0, 0.0, w, h, radius);
        cr.clip();
        cr.set_source_rgba(tr, tg, tb, 0.9 * a);
        cr.set_line_width(1.0);
        for x in [hx, hx + seg_w] {
            if x > 1.0 && x < w - 1.0 {
                cr.move_to(x, 0.0);
                cr.line_to(x, h);
                let _ = cr.stroke();
            }
        }
        let _ = cr.restore();

        // labels
        cr.select_font_face(
            "Sans",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        cr.set_font_size(17.0);
        for (i, stop) in THRESHOLDS.iter().enumerate() {
            let active = (pos.get() - i as f64).abs() < 0.5;
            cr.set_source_rgba(tr, tg, tb, (if active { 0.95 } else { 0.55 }) * a);
            center_text(
                cr,
                &format!("{stop:.0}%"),
                seg_w * (i as f64 + 0.5),
                h / 2.0,
            );
        }
    });

    area
}

/// Round badge to the right of the pill: battery health as a ring + percentage.
fn build_health_badge(health: Rc<Cell<Option<f64>>>) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(PILL_H);
    area.set_content_height(PILL_H);
    area.set_hexpand(false);
    area.set_halign(Align::Center);
    area.set_valign(Align::Center);

    area.set_draw_func(move |area, cr, w, h| {
        let (tr, tg, tb, _) = text_rgb(area);
        let (w, h) = (w as f64, h as f64);
        let (cx, cy) = (w / 2.0, h / 2.0);
        let r = w.min(h) / 2.0 - 1.0;
        let tau = std::f64::consts::TAU;

        // border only, no fill (matches the pill)
        cr.new_sub_path();
        cr.arc(cx, cy, r, 0.0, tau);
        cr.set_source_rgba(tr, tg, tb, 0.28);
        cr.set_line_width(1.0);
        let _ = cr.stroke();

        match health.get() {
            Some(hp) => {
                let (hr, hg, hb) = health_word(hp).1;
                let rr = r - 7.0;

                // ring: track, then the health share on top
                cr.set_line_width(4.0);
                cr.new_sub_path();
                cr.arc(cx, cy, rr, 0.0, tau);
                cr.set_source_rgba(tr, tg, tb, 0.12);
                let _ = cr.stroke();

                cr.set_line_cap(gtk4::cairo::LineCap::Round);
                cr.new_sub_path();
                let top = -std::f64::consts::FRAC_PI_2;
                cr.arc(cx, cy, rr, top, top + tau * (hp / 100.0).clamp(0.01, 1.0));
                cr.set_source_rgb(hr, hg, hb);
                let _ = cr.stroke();
                cr.set_line_cap(gtk4::cairo::LineCap::Butt);

                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Bold,
                );
                cr.set_font_size(15.0);
                cr.set_source_rgba(tr, tg, tb, 0.95);
                center_text(cr, &format!("{hp:.0}%"), cx, cy - 4.0);

                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Normal,
                );
                cr.set_font_size(9.0);
                cr.set_source_rgba(tr, tg, tb, 0.6);
                center_text(cr, "health", cx, cy + 11.0);
            }
            None => {
                cr.select_font_face(
                    "Sans",
                    gtk4::cairo::FontSlant::Normal,
                    gtk4::cairo::FontWeight::Bold,
                );
                cr.set_font_size(18.0);
                cr.set_source_rgba(tr, tg, tb, 0.5);
                center_text(cr, "–", cx, cy);
            }
        }
    });

    area
}

fn build_limit_card(toast: &Toast) -> Frame {
    let frame = Frame::new(None);
    let outer = GtkBox::new(Orientation::Vertical, 8);
    outer.set_margin_top(20);
    outer.set_margin_bottom(20);
    outer.set_margin_start(20);
    outer.set_margin_end(20);

    let bat_dir = find_battery_dir();
    let bat_name = bat_dir
        .as_ref()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "BAT0".to_string());

    let installed = tlp_installed();
    let enabled = installed && bat_dir.is_some();

    // starts on whatever limit TLP has set right now
    let initial = bat_dir.as_deref().and_then(current_limit).unwrap_or(100.0);
    let selected = Rc::new(Cell::new(initial));
    let applied = Rc::new(Cell::new(initial));
    let health: Rc<Cell<Option<f64>>> = Rc::new(Cell::new(None));
    let pos = Rc::new(Cell::new(stop_index(initial) as f64));
    let running = Rc::new(Cell::new(false));

    let hint_lbl = Label::new(Some(stop_hint(initial)));
    hint_lbl.add_css_class("row-caption");
    hint_lbl.set_halign(Align::Start);
    hint_lbl.set_xalign(0.0);
    hint_lbl.set_margin_start(20);
    hint_lbl.set_wrap(true);

    let pill = build_limit_pill(pos.clone(), enabled);
    let badge = build_health_badge(health.clone());

    let control = GtkBox::new(Orientation::Horizontal, 14);
    control.set_halign(Align::Start);
    control.set_margin_top(6);
    control.append(&pill);
    control.append(&badge);

    let apply = Button::with_label("Apply");
    apply.add_css_class("sub-btn");
    apply.set_halign(Align::End);
    apply.set_sensitive(false);
    apply.set_cursor_from_name(Some("pointer"));

    // one place that changes the limit and keeps the label, highlight and button in step
    let set_value: Rc<dyn Fn(f64)> = {
        let selected = selected.clone();
        let applied = applied.clone();
        let hint_lbl = hint_lbl.clone();
        let apply = apply.clone();
        let pill = pill.clone();
        let pos = pos.clone();
        let running = running.clone();
        Rc::new(move |v: f64| {
            selected.set(v);
            hint_lbl.set_text(stop_hint(v));
            apply.set_sensitive(enabled && (v - applied.get()).abs() > 0.5);
            start_slide(&pill, &pos, &running, &selected);
        })
    };

    if enabled {
        // click a segment to pick that limit
        let click = GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        {
            let pill = pill.clone();
            let set_value = set_value.clone();
            click.connect_pressed(move |_, _, x, _| {
                pill.grab_focus();
                let w = (pill.width() as f64).max(1.0);
                let idx = ((x / w * THRESHOLDS.len() as f64).floor().max(0.0) as usize)
                    .min(THRESHOLDS.len() - 1);
                set_value(THRESHOLDS[idx]);
            });
        }
        pill.add_controller(click);

        // arrow keys step between the allowed limits
        let keys = EventControllerKey::new();
        {
            let selected = selected.clone();
            let set_value = set_value.clone();
            keys.connect_key_pressed(move |_, key, _, _| {
                let idx = stop_index(selected.get());
                let next = match key {
                    gdk::Key::Left | gdk::Key::Down => idx.saturating_sub(1),
                    gdk::Key::Right | gdk::Key::Up => (idx + 1).min(THRESHOLDS.len() - 1),
                    _ => return glib::Propagation::Proceed,
                };
                set_value(THRESHOLDS[next]);
                glib::Propagation::Stop
            });
        }
        pill.add_controller(keys);
    }

    {
        let selected = selected.clone();
        let applied = applied.clone();
        let toast = toast.clone();
        apply.connect_clicked(move |btn| {
            let target = nearest_stop(selected.get());
            btn.set_sensitive(false);
            toast.show("Waiting for authentication…");

            let btn = btn.clone();
            let applied = applied.clone();
            let toast = toast.clone();
            let name = bat_name.clone();

            glib::spawn_future_local(async move {
                let res = gio::spawn_blocking(move || set_charge_limit(&name, target as u32)).await;
                match res {
                    Ok(Ok(())) => {
                        applied.set(target);
                        toast.show(&format!("Charge limit set to {target:.0} %"));
                    }
                    Ok(Err(e)) => {
                        eprintln!("[calibrate] tlp setcharge failed: {e}");
                        toast.show(&format!("Couldn't set charge limit: {e}"));
                        btn.set_sensitive(true);
                    }
                    Err(_) => {
                        toast.show("Couldn't set charge limit");
                        btn.set_sensitive(true);
                    }
                }
            });
        });
    }

    outer.append(&control);
    outer.append(&hint_lbl);

    if !installed {
        let note = caption(
            "TLP isn't installed, so the charge limit can't be changed. Install the tlp package to use this.",
        );
        note.set_margin_top(6);
        outer.append(&note);
    } else if bat_dir.is_none() {
        let note = caption("No battery detected.");
        note.set_margin_top(6);
        outer.append(&note);
    }

    let row = GtkBox::new(Orientation::Horizontal, 0);
    row.set_margin_top(10);
    row.set_halign(Align::End);
    row.append(&apply);
    outer.append(&row);

    frame.set_child(Some(&outer));

    let refresh: Rc<dyn Fn()> = {
        let pill = pill.clone();
        let badge = badge.clone();
        let health = health.clone();
        let selected = selected.clone();
        let applied = applied.clone();
        let set_value = set_value.clone();
        Rc::new(move || {
            // battery health
            let hp = load_battery().ok().and_then(|b| b.health);
            health.set(hp);
            match hp {
                Some(p) => {
                    badge.set_tooltip_text(Some(&format!("Battery health {p:.0}%")));
                }
                None => {
                    badge.set_tooltip_text(Some("Battery health isn't reported"));
                }
            }

            if (selected.get() - applied.get()).abs() < 0.5 {
                if let Some(cur) = bat_dir.as_deref().and_then(current_limit) {
                    applied.set(cur);
                    set_value(cur);
                }
            }
            pill.queue_draw();
            badge.queue_draw();
        })
    };

    {
        let refresh = refresh.clone();
        frame.connect_map(move |_| refresh());
    }

    frame
}

// ───────────────────────────── page ─────────────────────────────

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

fn build_no_battery_card() -> Frame {
    let frame = Frame::new(None);

    let inner = GtkBox::new(Orientation::Vertical, 8);
    inner.set_margin_top(40);
    inner.set_margin_bottom(40);
    inner.set_margin_start(20);
    inner.set_margin_end(20);
    inner.set_halign(Align::Center);
    inner.set_valign(Align::Center);

    let title = Label::new(Some("No battery found"));
    title.add_css_class("shortcut-title");
    title.set_halign(Align::Center);

    let msg = Label::new(Some("Power storage capacitor device might not be present"));
    msg.add_css_class("shortcut-desc");
    msg.set_halign(Align::Center);
    msg.set_justify(gtk4::Justification::Center);
    msg.set_wrap(true);

    inner.append(&title);
    inner.append(&msg);
    frame.set_child(Some(&inner));
    frame
}

pub fn build_battery_page() -> Overlay {
    let content = GtkBox::new(Orientation::Vertical, 16);

    // header card
    let card = GtkBox::new(Orientation::Vertical, 10);
    card.add_css_class("shortcut-card");
    card.add_css_class("detail-card");
    card.set_margin_top(10);
    card.set_hexpand(true);

    let infoicon = Image::from_file("/var/lib/cynager/icons/battfull.svg");
    infoicon.set_pixel_size(54);
    infoicon.set_halign(Align::Center);
    infoicon.set_css_classes(&["card-icons"]);

    let title = Label::new(Some("Battery"));
    title.add_css_class("shortcut-title");
    title.set_halign(Align::Center);

    let subtitle = Label::new(Some("Manage Your Power Source in Laptops"));
    subtitle.add_css_class("shortcut-desc");
    subtitle.set_halign(Align::Center);

    card.append(&infoicon);
    card.append(&title);
    card.append(&subtitle);
    content.append(&card);

    let toast = Toast::new();

    if find_battery_dir().is_none() {
        content.append(&build_no_battery_card());
    } else {
        content.append(&section_head(
            "Battery Levels",
            "Charge level of this laptop and any wireless devices connected to it.",
        ));
        content.append(&build_devices_scroller());

        content.append(&section_head(
            "Charge Control",
            "Stop charging before 100 % to slow down battery ageing. Applied with TLP.",
        ));
        content.append(&build_limit_card(&toast));
    }

    let overlay = Overlay::new();
    let scroller: ScrolledWindow = page_scroller(&content);
    overlay.set_child(Some(&scroller));
    overlay.add_overlay(&toast.revealer);
    overlay
}
