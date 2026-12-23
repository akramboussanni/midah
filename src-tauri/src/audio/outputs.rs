//! Linux: the outputs PipeWire knows, by the names people see in their system settings.
//!
//! cpal lists every ALSA alias (surround51:CARD=..., iec958:...), dozens of entries for a few
//! real devices. Instead the UI gets PipeWire's sinks. Playback still goes through cpal, using
//! the `pipewire` ALSA device; PIPEWIRE_ALSA tells that plugin which sink to connect to. Only the
//! ALSA plugin reads it, so the pacat and pw-loopback processes Midah starts are unaffected.

use serde_json::Value;
use std::process::Command;
use std::sync::Mutex;

pub const SYSTEM_DEFAULT: &str = "default";
pub const ALSA_DEVICE: &str = "pipewire";
const TARGET_VAR: &str = "PIPEWIRE_ALSA";

static CHOSEN: Mutex<Option<String>> = Mutex::new(None);

#[derive(Debug, PartialEq)]
pub struct Sink {
    pub name: String,
    pub label: String,
}

fn parse(json: &str) -> Option<Vec<Sink>> {
    let all: Value = serde_json::from_str(json).ok()?;
    Some(
        all.as_array()?
            .iter()
            .filter_map(|s| {
                let name = s["name"].as_str()?.to_string();
                let label = s["description"].as_str().filter(|d| !d.is_empty() && *d != "(null)").unwrap_or(&name).to_string();
                Some(Sink { name, label })
            })
            .filter(|s| s.name != crate::external::pipewire::MIX_NAME)
            .collect(),
    )
}

/// None when this isn't PipeWire or pactl can't answer; callers then use cpal's list.
pub fn sinks() -> Option<Vec<Sink>> {
    let pactl = |args: &[&str]| {
        let out = Command::new("pactl").args(args).env("LC_ALL", "C.UTF-8").output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    if !pactl(&["info"])?.contains("PipeWire") {
        return None;
    }
    parse(&pactl(&["--format=json", "list", "sinks"])?).filter(|s| !s.is_empty())
}

pub fn chosen() -> Option<String> {
    CHOSEN.lock().unwrap().clone()
}

/// Sends new playback to `sink`, or back to the system default.
pub fn choose(sink: Option<&str>) {
    let mut chosen = CHOSEN.lock().unwrap();
    match sink {
        Some(name) => std::env::set_var(TARGET_VAR, format!("{{ target.object={} }}", Value::from(name))),
        // Leave a value the user started Midah with alone.
        None if chosen.is_some() => std::env::remove_var(TARGET_VAR),
        None => {}
    }
    *chosen = sink.map(str::to_string);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_real_outputs_only() {
        let json = r#"[
            {"name": "alsa_output.usb", "description": "Headset"},
            {"name": "midah_mix", "description": "Midah"},
            {"name": "bare", "description": "(null)"}
        ]"#;
        let got = parse(json).unwrap();
        assert_eq!(got.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Headset", "bare"]);
    }
}
