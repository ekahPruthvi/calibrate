use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, DrawingArea, DropDown, Frame, GestureDrag, Image, Label, Orientation,
    Overlay, Revealer, RevealerTransitionType, ScrolledWindow, gdk, gio, glib,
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

/// wording for a health percentage
fn health_word(p: f64) -> &'static str {
    if p >= 90.0 {
        "Excellent"
    } else if p >= 80.0 {
        "Good"
    } else if p >= 60.0 {
        "Fair"
    } else if p >= 40.0 {
        "Poor"
    } else {
        "Very poor"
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
const LIMIT_LABELS: [&str; 3] = ["60 %", "80 %", "100 %"];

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
    let applied = Rc::new(Cell::new(initial));

    let hint_lbl = Label::new(Some(stop_hint(initial)));
    hint_lbl.add_css_class("row-label");
    hint_lbl.set_halign(Align::Start);
    hint_lbl.set_xalign(0.0);
    hint_lbl.set_wrap(true);

    let label = Label::new(Some("Charge limit"));
    label.add_css_class("row-label");
    label.set_halign(Align::Start);
    label.set_xalign(0.0);

    let side = GtkBox::new(Orientation::Vertical, 4);
    side.set_hexpand(true);
    side.set_valign(Align::Center);
    side.append(&label);
    side.append(&hint_lbl);

    let dd = DropDown::from_strings(&LIMIT_LABELS);
    dd.set_valign(Align::Center);
    dd.set_halign(Align::End);
    dd.set_selected(stop_index(initial) as u32);
    dd.set_sensitive(enabled);
    if enabled {
        dd.set_cursor_from_name(Some("pointer"));
    }

    let row = GtkBox::new(Orientation::Horizontal, 16);
    row.append(&side);
    row.append(&dd);
    outer.append(&row);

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

    frame.set_child(Some(&outer));

    let updating = Rc::new(Cell::new(false));

    // picking a limit in the menu applies it right away
    {
        let dd = dd.clone();
        let applied = applied.clone();
        let toast = toast.clone();
        let name = bat_name.clone();
        let hint_lbl = hint_lbl.clone();
        let updating = updating.clone();
        dd.connect_selected_notify(move |dd| {
            if updating.get() {
                return;
            }
            let idx = dd.selected() as usize;
            let Some(&target) = THRESHOLDS.get(idx) else {
                return;
            };
            if (target - applied.get()).abs() < 0.5 {
                return;
            }

            hint_lbl.set_text(stop_hint(target));
            dd.set_sensitive(false);
            toast.show("Waiting for authentication…");

            let dd = dd.clone();
            let applied = applied.clone();
            let toast = toast.clone();
            let name = name.clone();
            let hint_lbl = hint_lbl.clone();
            let updating = updating.clone();

            glib::spawn_future_local(async move {
                let res = gio::spawn_blocking(move || set_charge_limit(&name, target as u32)).await;
                match res {
                    Ok(Ok(())) => {
                        applied.set(target);
                        toast.show(&format!("Charge limit set to {target:.0} %"));
                        dd.set_sensitive(true);
                    }
                    Ok(Err(e)) => {
                        eprintln!("[calibrate] tlp setcharge failed: {e}");
                        toast.show(&format!("Couldn't set charge limit: {e}"));
                        updating.set(true);
                        dd.set_selected(stop_index(applied.get()) as u32);
                        updating.set(false);
                        hint_lbl.set_text(stop_hint(applied.get()));
                        dd.set_sensitive(true);
                    }
                    Err(_) => {
                        toast.show("Couldn't set charge limit");
                        updating.set(true);
                        dd.set_selected(stop_index(applied.get()) as u32);
                        updating.set(false);
                        hint_lbl.set_text(stop_hint(applied.get()));
                        dd.set_sensitive(true);
                    }
                }
            });
        });
    }

    {
        let dd = dd.clone();
        let applied = applied.clone();
        let hint_lbl = hint_lbl.clone();
        let updating = updating.clone();
        frame.connect_map(move |_| {
            // keep the menu in step with what TLP has right now
            if let Some(cur) = bat_dir.as_deref().and_then(current_limit) {
                if (cur - applied.get()).abs() >= 0.5 {
                    applied.set(cur);
                    updating.set(true);
                    dd.set_selected(stop_index(cur) as u32);
                    updating.set(false);
                    hint_lbl.set_text(stop_hint(cur));
                }
            }
        });
    }

    frame
}

// ───────────────────────────── battery health graph ─────────────────────────────

/// file that keeps graph points between runs (one row: uptime<TAB>percentage)
const HISTORY_FILE: &str = "/tmp/calibrate-battery-history.tsv";

/// read saved graph points from this boot only
fn load_history() -> Vec<(f64, f64)> {
    let now = uptime_secs();
    fs::read_to_string(HISTORY_FILE)
        .map(|text| {
            text.lines()
                .filter_map(|line| {
                    let mut parts = line.split('\t');
                    let t = parts.next()?.trim().parse::<f64>().ok()?;
                    let v = parts.next()?.trim().parse::<f64>().ok()?;
                    (t <= now && (0.0..=100.0).contains(&v)).then_some((t, v))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// write graph points to the history file
fn save_history(history: &[(f64, f64)]) {
    let mut text = String::new();
    for (t, v) in history {
        text.push_str(&format!("{t:.3}\t{v:.2}\n"));
    }
    let _ = fs::write(HISTORY_FILE, text);
}

/// seconds since the laptop booted
fn uptime_secs() -> f64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// "2h 15m" style label for a time span in seconds
fn fmt_uptime(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m")
    } else {
        format!("{s}s")
    }
}

/// draws battery charge (%) against uptime (time since boot), fed by `history`
fn build_charge_graph(history: Rc<RefCell<Vec<(f64, f64)>>>) -> DrawingArea {
    let area = DrawingArea::new();
    area.set_content_width(420);
    area.set_content_height(170);
    area.set_hexpand(true);
    area.set_halign(Align::Fill);

    area.set_draw_func(move |area, cr, w, h| {
        let (tr, tg, tb, _) = text_rgb(area);
        let (w, h) = (w as f64, h as f64);
        let left = 40.0;
        let right = 14.0;
        let top = 10.0;
        let bottom = 20.0;
        let pw = (w - left - right).max(1.0);
        let ph = (h - top - bottom).max(1.0);

        cr.select_font_face(
            "Sans",
            gtk4::cairo::FontSlant::Normal,
            gtk4::cairo::FontWeight::Normal,
        );
        cr.set_font_size(9.0);

        // y grid: battery percentage from 0 to 100
        for val in [0.0_f64, 25.0, 50.0, 75.0, 100.0] {
            let y = top + ph * (1.0 - val / 100.0);
            cr.set_source_rgba(tr, tg, tb, 0.10);
            cr.set_line_width(1.0);
            cr.move_to(left, y);
            cr.line_to(left + pw, y);
            let _ = cr.stroke();

            let text = format!("{val:.0}");
            if let Ok(e) = cr.text_extents(&text) {
                cr.set_source_rgba(tr, tg, tb, 0.5);
                cr.move_to(left - 8.0 - e.width(), y + 3.0);
                let _ = cr.show_text(&text);
            }
        }

        let hist = history.borrow();
        let Some(&(last_t, last_v)) = hist.last() else {
            let msg = "No battery data yet";
            if let Ok(e) = cr.text_extents(msg) {
                cr.set_source_rgba(tr, tg, tb, 0.5);
                cr.move_to(w / 2.0 - e.width() / 2.0, h / 2.0);
                let _ = cr.show_text(msg);
            }
            return;
        };

        // x scale: 0 to now (uptime)
        let span = last_t.max(1.0);
        let x_at = |t: f64| left + pw * (t / span).clamp(0.0, 1.0);
        let y_at = |v: f64| top + ph * (1.0 - v.clamp(0.0, 100.0) / 100.0);

        // x labels: boot, middle, now
        for (i, frac) in [0.0_f64, 0.5, 1.0].iter().enumerate() {
            let text = fmt_uptime(span * frac);
            if let Ok(e) = cr.text_extents(&text) {
                cr.set_source_rgba(tr, tg, tb, 0.5);
                let x = left + pw * frac;
                let tx = match i {
                    0 => x,
                    2 => x - e.width(),
                    _ => x - e.width() / 2.0,
                };
                cr.move_to(tx, h - 5.0);
                let _ = cr.show_text(&text);
            }
        }

        let (cr_, cg, cb) = (0.30, 0.78, 0.47);
        let n = hist.len();

        if n <= 1 {
            // just one reading: draw it as a flat line
            let y = y_at(last_v);
            cr.set_source_rgba(cr_, cg, cb, 0.35);
            cr.set_line_width(2.0);
            cr.move_to(left, y);
            cr.line_to(left + pw, y);
            let _ = cr.stroke();
        } else {
            // filled area under the line
            cr.move_to(x_at(hist[0].0), top + ph);
            for (t, v) in hist.iter() {
                cr.line_to(x_at(*t), y_at(*v));
            }
            cr.line_to(x_at(hist[n - 1].0), top + ph);
            cr.close_path();
            cr.set_source_rgba(cr_, cg, cb, 0.14);
            let _ = cr.fill();

            // the line itself
            cr.set_line_width(2.0);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_source_rgb(cr_, cg, cb);
            cr.move_to(x_at(hist[0].0), y_at(hist[0].1));
            for (t, v) in hist.iter().skip(1) {
                cr.line_to(x_at(*t), y_at(*v));
            }
            let _ = cr.stroke();
        }

        // last point dot
        cr.arc(x_at(last_t), y_at(last_v), 4.0, 0.0, std::f64::consts::TAU);
        cr.set_source_rgb(cr_, cg, cb);
        let _ = cr.fill();
    });

    area
}

fn build_health_card() -> Frame {
    let frame = Frame::new(None);
    let outer = GtkBox::new(Orientation::Vertical, 8);
    outer.set_margin_top(20);
    outer.set_margin_bottom(20);
    outer.set_margin_start(20);
    outer.set_margin_end(20);

    // (uptime in seconds, battery percentage), restored from the /tmp file
    let history: Rc<RefCell<Vec<(f64, f64)>>> = Rc::new(RefCell::new(load_history()));

    let health_lbl = Label::new(Some("Battery health: –"));
    health_lbl.add_css_class("row-label");
    health_lbl.set_halign(Align::Start);
    health_lbl.set_xalign(0.0);

    let graph = build_charge_graph(history.clone());

    outer.append(&health_lbl);
    outer.append(&graph);
    frame.set_child(Some(&outer));

    let refresh: Rc<dyn Fn()> = {
        let history = history.clone();
        let health_lbl = health_lbl.clone();
        let graph = graph.clone();
        Rc::new(move || {
            let info = load_battery().ok();
            match info.as_ref().and_then(|b| b.health) {
                Some(p) => {
                    health_lbl.set_text(&format!("Battery health: {p:.0} % ({})", health_word(p)))
                }
                None => health_lbl.set_text("Battery health isn't reported"),
            }
            if let Some(b) = info {
                let mut h = history.borrow_mut();
                h.push((uptime_secs(), b.charge));
                if h.len() > 1200 {
                    let extra = h.len() - 1200;
                    h.drain(0..extra);
                }
                save_history(&h);
            }
            graph.queue_draw();
        })
    };

    {
        let refresh = refresh.clone();
        frame.connect_map(move |_| refresh());
    }

    {
        let weak = frame.downgrade();
        glib::timeout_add_seconds_local(REFRESH_SECS, move || match weak.upgrade() {
            Some(_) => {
                refresh();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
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

        content.append(&section_head(
            "Battery Health",
            "Battery charge through time since the laptop started, plus health and cycle count.",
        ));
        content.append(&build_health_card());
    }

    let overlay = Overlay::new();
    let scroller: ScrolledWindow = page_scroller(&content);
    overlay.set_child(Some(&scroller));
    overlay.add_overlay(&toast.revealer);
    overlay
}
