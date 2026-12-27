//! Linux: Midah's sounds in your microphone.
//!
//! Two ways, picked automatically:
//!
//! **Filter mode** (WirePlumber 0.5+, most current distros). Like the Windows effect: your mic
//! keeps its name and stays the default, and WirePlumber quietly routes every app recording
//! from it through Midah first. Built from a `pw-loopback` smart filter:
//!
//!   your mic ──▶ midah_filter_in ─┐
//!   Midah sounds ─▶ midah_mix ────┴──▶ midah_filter  (filter.smart, target = your mic)
//!
//! Apps that ask for your mic get `midah_filter` instead. If Midah stops, the filter goes away
//! and apps get the plain mic again.
//!
//! **Virtual mic mode** (older WirePlumber, or PulseAudio). A "Midah Microphone" that carries
//! your mic plus the sounds, made the default input while Midah runs:
//!
//!   your mic ──loopback──┐
//!                        ├──▶ midah_mix (null sink) ── monitor ──▶ midah_mic ("Midah Microphone")
//!   Midah sounds ────────┘
//!
//! Streams can only be pointed at sinks by name, so in both modes the sounds go into the
//! `midah_mix` sink. Set MIDAH_LINUX_MIC=virtual or =filter to force a mode.

use serde::Serialize;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tracing::{info, warn};

pub const SOURCE_NAME: &str = "midah_mic";
pub const MIX_NAME: &str = "midah_mix";
pub const FILTER_NAME: &str = "midah_filter";
/// What Midah's sound stream is called in the system's volume mixer.
pub const STREAM_NAME: &str = "Midah sounds";
const FILTER_IN_NAME: &str = "midah_filter_in";
const LOOPBACK_GROUP: &str = "midah-filter";
const SOURCE_DESCRIPTION: &str = "Midah Microphone";
const MIX_DESCRIPTION: &str = "Midah sounds (internal)";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Smart filter in front of the real mic.
    Filter,
    /// "Midah Microphone" as the default input.
    Virtual,
}

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: String,
    pub label: String,
    pub is_default: bool,
}

struct Running {
    mode: Mode,
    modules: Vec<u32>,
    filter: Option<Child>,
    mic: String,
    previous_default: Option<String>,
    /// Voice isolation: Midah records the mic itself and sends back the isolated voice.
    isolate: bool,
    /// Filter mode with isolation: Midah's own recording joins the filter's link group, so
    /// WirePlumber doesn't route it through the filter it feeds.
    link_group: Option<String>,
    /// Why filter mode isn't in use although this system should support it.
    fallback_reason: Option<String>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn pactl(args: &[&str]) -> Result<String, String> {
    let out = Command::new("pactl")
        .args(args)
        .output()
        .map_err(|e| format!("pactl isn't available ({}). Install pipewire-pulse (or pulseaudio-utils).", e))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// One sink or stream from `pactl list`: what decides whether sound gets through it.
#[derive(Default)]
struct Level {
    index: String,
    name: String,
    media: String,
    sink: String,
    muted: bool,
    /// Volume turned all the way down, which sounds the same as muted.
    zero: bool,
}

/// Reads `pactl list sinks` or `pactl list sink-inputs` (untranslated).
fn parse_levels(text: &str) -> Vec<Level> {
    let mut out: Vec<Level> = Vec::new();
    for line in text.lines() {
        if let Some(i) = line.strip_prefix("Sink #").or_else(|| line.strip_prefix("Sink Input #")) {
            out.push(Level { index: i.trim().to_string(), ..Default::default() });
            continue;
        }
        let Some(cur) = out.last_mut() else { continue };
        let t = line.trim();
        if let Some(v) = t.strip_prefix("Name: ") {
            cur.name = v.to_string();
        } else if let Some(v) = t.strip_prefix("Sink: ") {
            cur.sink = v.to_string();
        } else if let Some(v) = t.strip_prefix("media.name = ") {
            cur.media = v.trim_matches('"').to_string();
        } else if let Some(v) = t.strip_prefix("Mute: ") {
            cur.muted = v == "yes";
        } else if let Some(v) = t.strip_prefix("Volume: ") {
            let mut levels = v.split_whitespace().filter_map(|w| w.strip_suffix('%')).peekable();
            cur.zero = levels.peek().is_some() && levels.all(|w| w == "0");
        }
    }
    out
}

/// The sink called `sink_name` and Midah's stream into it.
fn sound_path(sink_name: &str) -> Result<(Option<Level>, Vec<Level>), String> {
    let list = |what: &str| -> Result<Vec<Level>, String> {
        let out = Command::new("pactl").args(["list", what]).env("LC_ALL", "C").output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(parse_levels(&String::from_utf8_lossy(&out.stdout)))
    };
    let sink = list("sinks")?.into_iter().find(|s| s.name == sink_name);
    let Some(id) = sink.as_ref().map(|s| s.index.clone()) else { return Ok((None, Vec::new())) };
    let streams = list("sink-inputs")?.into_iter().filter(|s| s.sink == id && s.media == STREAM_NAME).collect();
    Ok((sink, streams))
}

fn muted_in(sink_name: &str) -> Result<bool, String> {
    let (sink, streams) = sound_path(sink_name)?;
    Ok(sink.iter().chain(&streams).any(|l| l.muted || l.zero))
}

fn unmute_in(sink_name: &str) -> Result<(), String> {
    let (sink, streams) = sound_path(sink_name)?;
    let fix = |kind: &str, l: &Level| -> Result<(), String> {
        if l.muted {
            pactl(&[&format!("set-{}-mute", kind), &l.index, "0"])?;
        }
        if l.zero {
            pactl(&[&format!("set-{}-volume", kind), &l.index, "100%"])?;
        }
        Ok(())
    };
    if let Some(s) = &sink {
        fix("sink", s)?;
    }
    streams.iter().try_for_each(|s| fix("sink-input", s))
}

/// The system's volume mixer has Midah's sounds muted (or at 0%), so the mic gets silence
/// while everything in Midah looks fine. The system remembers it across restarts.
pub fn sounds_muted() -> Result<bool, String> {
    if !is_running() {
        return Ok(false);
    }
    muted_in(MIX_NAME)
}

pub fn unmute_sounds() -> Result<(), String> {
    unmute_in(MIX_NAME)
}

fn ok(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// A sound server answers on the Pulse API (pipewire-pulse or PulseAudio).
pub fn pipewire_running() -> Result<(), String> {
    pactl(&["info"]).map(|_| ()).map_err(|e| {
        if e.contains("isn't available") { e } else { format!("No sound server is answering ({}). Is PipeWire running?", e) }
    })
}

/// "Compiled with libwireplumber 0.5.11" -> (0, 5)
fn wireplumber_version() -> Option<(u32, u32)> {
    let out = Command::new("wireplumber").arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let v = text.split_whitespace().find(|w| w.chars().next().map_or(false, |c| c.is_ascii_digit()) && w.contains('.'))?;
    let mut parts = v.split('.').map(|p| p.parse::<u32>().ok());
    Some((parts.next()??, parts.next()??))
}

pub fn pick_mode() -> Mode {
    match std::env::var("MIDAH_LINUX_MIC").as_deref() {
        Ok("virtual") => return Mode::Virtual,
        Ok("filter") => return Mode::Filter,
        _ => {}
    }
    let info = pactl(&["info"]).unwrap_or_default().to_lowercase();
    let wp_ok = wireplumber_version().map_or(false, |v| v >= (0, 5));
    let tools = ok("pw-loopback", &["--help"]) && ok("pw-link", &["--help"]);
    if info.contains("pipewire") && wp_ok && tools { Mode::Filter } else { Mode::Virtual }
}

pub fn default_source() -> Option<String> {
    pactl(&["get-default-source"]).ok().filter(|s| !s.is_empty())
}

fn is_ours(name: &str) -> bool {
    name == SOURCE_NAME || name == MIX_NAME || name == FILTER_NAME || name == FILTER_IN_NAME
}

/// Microphones to wrap: everything but monitors of outputs and Midah's own. Virtual sources
/// stay in, so a processed mic (EasyEffects, NoiseTorch) can be the one Midah carries.
pub fn list_sources() -> Vec<Source> {
    let default = default_source();
    let running_mic = RUNNING.lock().unwrap().as_ref().map(|r| r.mic.clone());
    // When Midah's mic is the default, the real default is the one Midah wraps.
    let effective_default = match default.as_deref() {
        Some(n) if is_ours(n) => running_mic,
        _ => default,
    };
    let Ok(text) = pactl(&["list", "sources"]) else { return Vec::new() };
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    let mut is_monitor = false;
    let flush = |name: &mut Option<String>, desc: Option<String>, is_monitor: bool, out: &mut Vec<Source>| {
        if let Some(n) = name.take() {
            if !is_monitor && !is_ours(&n) && !n.ends_with(".monitor") {
                out.push(Source {
                    is_default: effective_default.as_deref() == Some(n.as_str()),
                    label: desc.unwrap_or_else(|| n.clone()),
                    id: n,
                });
            }
        }
    };
    let mut desc: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Source #") {
            flush(&mut name, desc.take(), is_monitor, &mut out);
            is_monitor = false;
        } else if let Some(v) = t.strip_prefix("Name: ") {
            name = Some(v.to_string());
        } else if let Some(v) = t.strip_prefix("Description: ") {
            desc = Some(v.to_string());
        } else if let Some(v) = t.strip_prefix("Monitor of Sink: ") {
            is_monitor = v != "n/a";
        }
    }
    flush(&mut name, desc.take(), is_monitor, &mut out);
    out
}

fn load_module(args: &[&str]) -> Result<u32, String> {
    let mut all = vec!["load-module"];
    all.extend_from_slice(args);
    let out = pactl(&all)?;
    out.parse::<u32>().map_err(|_| format!("Unexpected answer from pactl: {}", out))
}

fn unload(modules: &[u32]) {
    for m in modules.iter().rev() {
        let _ = pactl(&["unload-module", &m.to_string()]);
    }
}

/// Leftovers from a Midah that didn't quit cleanly.
fn clean_stale() {
    if let Ok(list) = pactl(&["list", "short", "modules"]) {
        for line in list.lines() {
            if line.contains(SOURCE_NAME) || line.contains(MIX_NAME) {
                if let Some(id) = line.split_whitespace().next() {
                    let _ = pactl(&["unload-module", id]);
                }
            }
        }
    }
    let _ = Command::new("pkill").args(["-f", &format!("pw-loopback -n {}", LOOPBACK_GROUP)]).status();
}

pub fn is_running() -> bool {
    RUNNING.lock().unwrap().is_some()
}

pub fn running_mic() -> Option<String> {
    RUNNING.lock().unwrap().as_ref().map(|r| r.mic.clone())
}

pub fn running_mode() -> Option<Mode> {
    RUNNING.lock().unwrap().as_ref().map(|r| r.mode)
}

pub fn fallback_reason() -> Option<String> {
    RUNNING.lock().unwrap().as_ref().and_then(|r| r.fallback_reason.clone())
}

fn mix_sink(mono: bool) -> Result<u32, String> {
    load_module(&[
        "module-null-sink",
        &format!("sink_name={}", MIX_NAME),
        "rate=48000",
        if mono { "channels=1" } else { "channels=2" },
        if mono { "channel_map=mono" } else { "channel_map=front-left,front-right" },
        &format!("sink_properties=device.description=\"{}\"", MIX_DESCRIPTION),
    ])
}

/// The filter's input channels ("FL", "FR", or just "MONO") in `pw-link -i` output.
fn filter_channels(ports: &str) -> Vec<String> {
    let prefix = format!("{}:input_", FILTER_IN_NAME);
    ports.lines().filter_map(|l| l.trim().strip_prefix(prefix.as_str())).map(str::to_string).collect()
}

/// Waits for the filter's inputs. WirePlumber shapes them like the mic, so a mono mic gives a
/// single MONO input; wait until they stop changing. Err says what went wrong.
fn wait_for_filter(child: &mut Child, timeout: Duration) -> Result<Vec<String>, String> {
    let start = Instant::now();
    let mut last: Vec<String> = Vec::new();
    let mut since = Instant::now();
    while start.elapsed() < timeout {
        if let Ok(Some(status)) = child.try_wait() {
            let mut text = String::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut err, &mut text);
            }
            let text = text.trim();
            return Err(if text.is_empty() { format!("pw-loopback stopped ({})", status) } else { format!("pw-loopback stopped: {}", text) });
        }
        if let Ok(out) = Command::new("pw-link").arg("-i").output() {
            let now = filter_channels(&String::from_utf8_lossy(&out.stdout));
            if now != last {
                last = now;
                since = Instant::now();
            } else if !last.is_empty() && since.elapsed() > Duration::from_millis(400) {
                return Ok(last);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("PipeWire didn't create the filter's inputs within {} seconds", timeout.as_secs()))
}

/// Filter mode: a smart filter in front of `real`, fed by the mic and the sounds sink.
fn start_filter(real: &str, label: &str, isolate: bool) -> Result<(Vec<u32>, Child), String> {
    // With isolation the raw mic must not reach the filter: Midah records it and puts the
    // isolated voice into the mix instead.
    let capture = format!(
        "{{ node.name={} node.description=\"Midah input\" audio.position=[FL FR]{} }}",
        FILTER_IN_NAME,
        if isolate { " node.autoconnect=false" } else { "" }
    );
    let playback = format!(
        "{{ node.name={} node.description=\"{} (with Midah)\" media.class=Audio/Source audio.position=[FL FR] \
         filter.smart=true filter.smart.name=midah filter.smart.target={{ node.name=\"{}\" }} }}",
        FILTER_NAME,
        label.replace('"', "'"),
        real
    );
    let mut child = Command::new("pw-loopback")
        .args(["-n", LOOPBACK_GROUP, "--capture-props", &capture, "--playback-props", &playback])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start pw-loopback: {}", e))?;
    match link_filter(&mut child) {
        Ok(mix) => {
            // Nobody reads its errors from here on; drain them so the pipe can't fill up.
            if let Some(mut err) = child.stderr.take() {
                std::thread::spawn(move || std::io::copy(&mut err, &mut std::io::sink()));
            }
            Ok((vec![mix], child))
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

/// Links two ports, giving a node that was just created a moment to get its ports.
fn link_ports(from: &str, to: &str) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let out = Command::new("pw-link").args([from, to]).env("LC_ALL", "C").output().map_err(|e| format!("Couldn't run pw-link: {}", e))?;
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        // WirePlumber may have made the same link already.
        if out.status.success() || err.contains("File exists") {
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(2) {
            return Err(format!("{} -> {}: {}", from, to, err));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Puts the sounds sink in front of the filter's inputs.
fn link_filter(child: &mut Child) -> Result<u32, String> {
    let channels = wait_for_filter(child, Duration::from_secs(3))?;
    let mono = channels.len() == 1;
    // A mono sink, so stereo sounds are mixed down once instead of doubling in the one input.
    let mix = mix_sink(mono)?;
    for ch in &channels {
        let from = if mono { "MONO" } else { ch.as_str() };
        // Input ports mix everything linked to them: the mic (linked by WirePlumber) and this.
        if let Err(e) = link_ports(&format!("{}:monitor_{}", MIX_NAME, from), &format!("{}:input_{}", FILTER_IN_NAME, ch)) {
            unload(&[mix]);
            return Err(format!("PipeWire didn't connect Midah's sounds to the filter: {}", e));
        }
    }
    Ok(mix)
}

/// Virtual mic mode: "Midah Microphone" made of `real` plus the sounds.
fn start_virtual(real: Option<&str>, isolate: bool) -> Result<Vec<u32>, String> {
    let mut modules = vec![mix_sink(false)?];
    match load_module(&[
        "module-remap-source",
        &format!("master={}.monitor", MIX_NAME),
        &format!("source_name={}", SOURCE_NAME),
        "channels=2",
        "channel_map=front-left,front-right",
        &format!("source_properties=device.description=\"{}\"", SOURCE_DESCRIPTION),
    ]) {
        Ok(m) => modules.push(m),
        Err(e) => {
            unload(&modules);
            return Err(format!("Couldn't create Midah Microphone: {}", e));
        }
    }
    if let Some(real) = real.filter(|_| !isolate) {
        match load_module(&[
            "module-loopback",
            &format!("source={}", real),
            &format!("sink={}", MIX_NAME),
            "latency_msec=20",
            "source_dont_move=true",
            "sink_dont_move=true",
            "sink_input_properties=media.name=\"Midah mic passthrough\" node.description=\"Midah mic passthrough\"",
        ]) {
            Ok(m) => modules.push(m),
            Err(e) => warn!("Couldn't route {} into Midah Microphone: {}", real, e),
        }
    } else if real.is_none() {
        warn!("No microphone found; Midah Microphone will carry sounds only");
    }
    if let Err(e) = pactl(&["set-default-source", SOURCE_NAME]) {
        warn!("Couldn't make Midah Microphone the default input: {}", e);
    }
    Ok(modules)
}

/// The link group pw-loopback gave the filter (pw-dump), for Midah's own recording.
fn filter_link_group() -> Option<String> {
    let out = Command::new("pw-dump").output().ok()?;
    let all: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    all.as_array()?.iter().find_map(|o| {
        let p = o.get("info")?.get("props")?;
        if p.get("node.name")?.as_str()? == FILTER_NAME {
            Some(p.get("node.link-group")?.as_str()?.to_string())
        } else {
            None
        }
    })
}

/// Where Midah records the real mic for voice isolation: the device and extra stream
/// properties. None when isolation is off or nothing runs.
pub fn voice_capture() -> Option<(String, Vec<String>)> {
    let r = RUNNING.lock().unwrap();
    let r = r.as_ref()?;
    if !r.isolate || r.mic.is_empty() {
        return None;
    }
    let mut props = Vec::new();
    if let Some(g) = &r.link_group {
        props.push(format!("node.link-group={}", g));
    }
    Some((r.mic.clone(), props))
}

pub fn start(mic: Option<String>) -> Result<(), String> {
    start_with(mic, crate::audio::voice::enabled_setting())
}

/// Puts Midah's sounds into `mic` (or the current default mic); with `isolate`, the mic goes
/// through Midah's voice isolation first.
pub fn start_with(mic: Option<String>, isolate: bool) -> Result<(), String> {
    pipewire_running()?;
    // Detach the voice stream before removing its sink. Otherwise the audio
    // server can move that stream to the default speakers during reconfiguration.
    crate::audio::mic::mic_mixer().set_sink(None);
    let previous_default = match RUNNING.lock().unwrap().take() {
        Some(mut r) => {
            if let Some(mut c) = r.filter.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            unload(&r.modules);
            r.previous_default
        }
        None => default_source().filter(|s| !is_ours(s)),
    };
    clean_stale();

    let sources = list_sources();
    let real_mic = mic
        .filter(|m| !m.is_empty() && !is_ours(m))
        .or_else(|| previous_default.clone())
        .or_else(|| sources.first().map(|s| s.id.clone()));

    let mut mode = pick_mode();
    let mut filter = None;
    let mut fallback_reason = None;
    let modules = match (mode, real_mic.as_deref()) {
        (Mode::Filter, Some(real)) => {
            let label = sources.iter().find(|s| s.id == real).map(|s| s.label.clone()).unwrap_or_else(|| real.to_string());
            match start_filter(real, &label, isolate) {
                Ok((m, child)) => {
                    filter = Some(child);
                    m
                }
                Err(e) => {
                    warn!("Filter mode failed ({}), using Midah Microphone instead", e);
                    fallback_reason = Some(e);
                    mode = Mode::Virtual;
                    start_virtual(Some(real), isolate)?
                }
            }
        }
        _ => {
            mode = Mode::Virtual;
            start_virtual(real_mic.as_deref(), isolate)?
        }
    };

    crate::audio::mic::mic_mixer().set_sink(Some(Box::new(crate::audio::mic::linux_sink::PipeSink::new(MIX_NAME))));
    info!("Midah is in the mic ({:?} mode, mic: {:?})", mode, real_mic);
    let link_group = if isolate && mode == Mode::Filter { filter_link_group() } else { None };
    if isolate && mode == Mode::Filter && link_group.is_none() {
        warn!("Couldn't find the filter's link group; voice isolation may loop");
    }
    *RUNNING.lock().unwrap() = Some(Running {
        mode,
        modules,
        filter,
        mic: real_mic.unwrap_or_default(),
        previous_default,
        isolate,
        link_group,
        fallback_reason,
    });
    Ok(())
}

/// Takes Midah out of the mic and gives back anything it changed.
pub fn stop() {
    crate::audio::mic::mic_mixer().set_sink(None);
    let Some(mut r) = RUNNING.lock().unwrap().take() else { return };
    if let Some(mut c) = r.filter.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    if r.mode == Mode::Virtual && default_source().as_deref() == Some(SOURCE_NAME) {
        if let Some(prev) = r.previous_default.as_deref() {
            let _ = pactl(&["set-default-source", prev]);
        }
    }
    unload(&r.modules);
    info!("Midah taken out of the mic");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_filter_inputs_of_stereo_and_mono_mics() {
        let stereo = "midah_mix:playback_FL\nmidah_filter_in:input_FL\nmidah_filter_in:input_FR\n";
        assert_eq!(filter_channels(stereo), ["FL", "FR"]);
        assert_eq!(filter_channels("other:input_FL\nmidah_filter_in:input_MONO\n"), ["MONO"]);
        assert!(filter_channels("other:input_FL\n").is_empty());
    }

    #[test]
    fn reads_mute_and_volume() {
        let text = "Sink Input #7\n\tSink: 3\n\tMute: yes\n\tVolume: front-left: 65536 / 100% / 0.00 dB,   front-right: 65536 / 100% / 0.00 dB\n\t\tmedia.name = \"Midah sounds\"\n\nSink Input #8\n\tSink: 3\n\tMute: no\n\tVolume: mono: 0 /   0% / -inf dB\n\nSink #9\n\tName: midah_mix\n\tMute: no\n\tVolume: mono: 6554 /  10% / -60.00 dB\n\tBase Volume: 65536 / 100% / 0.00 dB\n";
        let l = parse_levels(text);
        assert_eq!(l.len(), 3);
        assert_eq!((l[0].index.as_str(), l[0].sink.as_str(), l[0].media.as_str()), ("7", "3", "Midah sounds"));
        assert!(l[0].muted && !l[0].zero);
        assert!(!l[1].muted && l[1].zero);
        assert!(l[2].name == "midah_mix" && !l[2].muted && !l[2].zero);
    }

    /// Needs a running PipeWire. Uses its own silent sink, so it's safe beside a running Midah.
    #[test]
    #[ignore]
    fn notices_and_undoes_a_mute() {
        const SINK: &str = "midah_mute_test";
        let module = load_module(&["module-null-sink", &format!("sink_name={}", SINK)]).unwrap();
        // Another client name: the system remembers mutes per name, and "Midah" is the real one.
        let mut player = Command::new("pacat")
            .args(["--playback", "--raw", "--device", SINK, "--client-name=midah-mute-test", &format!("--stream-name={}", STREAM_NAME), "/dev/zero"])
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let result = std::panic::catch_unwind(|| {
            let (_, streams) = sound_path(SINK).unwrap();
            assert_eq!(streams.len(), 1);
            let id = streams[0].index.clone();
            assert!(!muted_in(SINK).unwrap());
            for (cmd, on) in [("set-sink-input-mute", "1"), ("set-sink-input-volume", "0%")] {
                pactl(&[cmd, &id, on]).unwrap();
                std::thread::sleep(Duration::from_millis(200));
                assert!(muted_in(SINK).unwrap(), "{} not noticed", cmd);
                unmute_in(SINK).unwrap();
                std::thread::sleep(Duration::from_millis(200));
                assert!(!muted_in(SINK).unwrap(), "{} not undone", cmd);
            }
            pactl(&["set-sink-mute", SINK, "1"]).unwrap();
            assert!(muted_in(SINK).unwrap());
            unmute_in(SINK).unwrap();
            assert!(!muted_in(SINK).unwrap());
        });
        let _ = player.kill();
        let _ = player.wait();
        unload(&[module]);
        result.unwrap();
    }

    /// The stand-in mic for the tests below; MIDAH_TEST_MONO=1 makes it mono, like most headsets.
    fn fake_mic() -> u32 {
        let mono = std::env::var_os("MIDAH_TEST_MONO").is_some();
        let map = if mono { "channel_map=mono" } else { "channel_map=front-left,front-right" };
        let channels = if mono { "channels=1" } else { "channels=2" };
        load_module(&["module-null-sink", "media.class=Audio/Source/Virtual", "sink_name=fake_mic", channels, map]).unwrap()
    }

    use std::io::Read;
    use std::process::Stdio;

    fn tone_wav(path: &std::path::Path, freq: f32, secs: f32) {
        let spec = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..(44_100.0 * secs) as usize {
            let s = ((i as f32 / 44_100.0 * freq * std::f32::consts::TAU).sin() * 0.4 * i16::MAX as f32) as i16;
            w.write_sample(s).unwrap();
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
    }

    /// Strength of one frequency in a mono 48 kHz signal.
    fn goertzel(samples: &[f32], freq: f32) -> f32 {
        let k = 2.0 * (std::f32::consts::TAU * freq / 48_000.0).cos();
        let (mut s1, mut s2) = (0.0f32, 0.0f32);
        for &x in samples {
            let s0 = x + k * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        (s1 * s1 + s2 * s2 - k * s1 * s2).sqrt() / samples.len() as f32
    }

    fn record(source: &str, secs: f32) -> Vec<f32> {
        let mut child = Command::new("pacat")
            .args(["--record", "--raw", &format!("--device={}", source), "--format=float32le", "--rate=48000", "--channels=1", "--latency-msec=10"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // Drain while recording, or pacat stalls once the pipe buffer fills.
        let mut stdout = child.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes);
            bytes
        });
        std::thread::sleep(std::time::Duration::from_secs_f32(secs));
        let _ = child.kill();
        let _ = child.wait();
        let bytes = reader.join().unwrap();
        bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    }

    fn strengths(got: &[f32]) -> (f32, f32, f32) {
        let tail = &got[got.len() / 4..];
        (goertzel(tail, 440.0), goertzel(tail, 1000.0), goertzel(tail, 700.0))
    }

    fn default_record(secs: f32) -> Vec<f32> {
        let mut child = Command::new("pacat")
            .args(["--record", "--raw", "--format=float32le", "--rate=48000", "--channels=1", "--latency-msec=10"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes);
            bytes
        });
        std::thread::sleep(std::time::Duration::from_secs_f32(secs));
        let _ = child.kill();
        let _ = child.wait();
        reader.join().unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    }

    fn assert_both(label: &str, got: &[f32]) {
        assert!(got.len() > 24_000, "{}: recorded {} samples", label, got.len());
        let (mic, sound, off) = strengths(got);
        println!("{:<28} 440 Hz (mic) {:.4}  1000 Hz (sound) {:.4}  700 Hz (none) {:.4}", label, mic, sound, off);
        assert!(mic > off * 10.0, "{}: mic voice missing", label);
        assert!(sound > off * 10.0, "{}: Midah sound missing", label);
    }

    /// Needs a running PipeWire with pipewire-pulse. Run with `--ignored`; set
    /// MIDAH_LINUX_MIC=virtual to test the fallback.
    #[test]
    #[ignore]
    fn midah_sounds_reach_the_mic() {
        // A stand-in hardware mic humming at 440 Hz (a plain node, like a real alsa_input).
        let fake = fake_mic();
        pactl(&["set-default-source", "fake_mic"]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let hum = dir.path().join("hum.wav");
        tone_wav(&hum, 440.0, 14.0);
        let mut hum_player = Command::new("pw-play").args(["--target", "fake_mic", hum.to_str().unwrap()]).spawn().unwrap();

        start(None).unwrap();
        pin_player();
        let mode = running_mode().unwrap();
        println!("mode: {:?} {}", mode, fallback_reason().unwrap_or_default());
        assert_eq!(running_mic().as_deref(), Some("fake_mic"));
        assert!(list_sources().iter().any(|s| s.id == "fake_mic" && s.is_default), "the wrapped mic reads as default");
        assert!(!list_sources().iter().any(|s| is_ours(&s.id)), "Midah's own nodes aren't offered as mics");

        let beep = dir.path().join("beep.wav");
        tone_wav(&beep, 1000.0, 12.0);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let src = crate::audio::SymphoniaAudioSource::new(beep.to_str().unwrap(), 0.0).unwrap();
        crate::audio::mic::mic_mixer().play("beep", src, 1.0);
        std::thread::sleep(std::time::Duration::from_millis(300));

        match mode {
            Mode::Filter => {
                assert_eq!(default_source().as_deref(), Some("fake_mic"), "filter mode leaves the default alone");
                assert_both("app asking for fake_mic", &record("fake_mic", 3.0));
                assert_both("app using the default mic", &default_record(3.0));
            }
            Mode::Virtual => {
                assert_eq!(default_source().as_deref(), Some(SOURCE_NAME), "Midah Microphone is the default input");
                assert_both("app using Midah Microphone", &record(SOURCE_NAME, 3.0));
                assert_both("app using the default mic", &default_record(3.0));
            }
        }

        stop();
        assert_eq!(default_source().as_deref(), Some("fake_mic"), "default input restored");
        let modules = pactl(&["list", "short", "modules"]).unwrap();
        assert!(!modules.contains(SOURCE_NAME) && !modules.contains(MIX_NAME), "modules removed");
        // With Midah gone, the mic is plain again.
        // WirePlumber may re-place the stand-in hum when the graph changes.
        pin_player();
        let (mic, sound, off) = strengths(&record("fake_mic", 2.0));
        println!("after stop: 440 {:.4} 1000 {:.4} 700 {:.4}", mic, sound, off);
        assert!(mic > off * 10.0 && sound < mic / 10.0, "after stop the mic carries no sounds");

        let _ = hum_player.kill();
        let _ = pactl(&["unload-module", &fake.to_string()]);
    }

    /// A real mic has no player feeding it; pin the stand-in's player to the fake mic by port,
    /// away from wherever WirePlumber put it.
    fn pin_player() {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let links = String::from_utf8_lossy(&Command::new("pw-link").arg("-l").output().unwrap().stdout).to_string();
        let mut cur = None;
        for line in links.lines() {
            if !line.starts_with(' ') {
                cur = line.starts_with("pw-play:").then(|| line.to_string());
            } else if let (Some(src), Some(dst)) = (cur.as_ref(), line.trim().strip_prefix("|-> ")) {
                let _ = Command::new("pw-link").args(["-d", src, dst]).status();
            }
        }
        let inputs = String::from_utf8_lossy(&Command::new("pw-link").arg("-i").output().unwrap().stdout).to_string();
        for ch in ["FL", "FR"] {
            if let Some(port) = inputs.lines().map(str::trim).find(|l| l.starts_with("fake_mic:") && (l.ends_with(ch) || l.ends_with("MONO"))) {
                // The player has one MONO output if it was last linked to something mono.
                for out in [ch, "MONO"] {
                    let _ = Command::new("pw-link").args([&format!("pw-play:output_{out}"), port]).stderr(Stdio::null()).status();
                }
            }
        }
    }

    fn dump(path: &str, x: &[f32]) {
        let bytes: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, bytes).unwrap();
    }

    /// Needs MIDAH_VOXLOCK_DIR (runtime, model, mix.f32) and MIDAH_TEST_OUT. Writes the two
    /// recordings for analysis; checks here that the soundboard beep survives isolation.
    #[test]
    #[ignore]
    fn voice_isolation_keeps_sounds_and_drops_other_voices() {
        let vx = std::env::var("MIDAH_VOXLOCK_DIR").unwrap();
        let out_dir = std::env::var("MIDAH_TEST_OUT").unwrap();
        let mix: Vec<f32> = std::fs::read(format!("{vx}/mix.f32")).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mix.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for _ in 0..2 {
            for v in &mix {
                w.write_sample((v.clamp(-1.0, 1.0) * 32000.0) as i16).unwrap();
            }
        }
        w.finalize().unwrap();
        let fake = fake_mic();
        pactl(&["set-default-source", "fake_mic"]).unwrap();

        std::env::set_var("MIDAH_VOICE_ISOLATION", "1");
        start_with(None, true).unwrap();
        crate::audio::voice::start(None);
        let t0 = std::time::Instant::now();
        let mut player = Command::new("pw-play").args(["--target", "fake_mic", wav.to_str().unwrap()]).spawn().unwrap();
        pin_player();
        while crate::audio::voice::status().state != "on" {
            if t0.elapsed().as_secs() >= 12 {
                println!("{}", String::from_utf8_lossy(&Command::new("pw-link").arg("-l").output().unwrap().stdout));
                println!("capture: {:?}", voice_capture());
                panic!("isolation never came on: {:?}", crate::audio::voice::status());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        println!("isolation on after {:.1} s, mode {:?}", t0.elapsed().as_secs_f32(), running_mode());
        let beep = dir.path().join("beep.wav");
        tone_wav(&beep, 1000.0, 40.0);
        crate::audio::mic::mic_mixer().play("beep", crate::audio::SymphoniaAudioSource::new(beep.to_str().unwrap(), 0.0).unwrap(), 0.3);
        while t0.elapsed().as_secs_f32() < 6.0 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("{}", String::from_utf8_lossy(&Command::new("pw-link").arg("-l").output().unwrap().stdout));
        // What apps listen to: the mic itself, or Midah Microphone in virtual mode.
        let heard = if running_mode() == Some(Mode::Virtual) { SOURCE_NAME } else { "fake_mic" };
        let on = record(heard, 7.0);
        dump(&format!("{out_dir}/rec_on.f32"), &on);
        let (_, beep_on, off_band) = strengths(&on);
        println!("isolation on : 1 kHz (sound) {:.4}  700 Hz {:.4}", beep_on, off_band);

        crate::audio::voice::stop();
        std::env::set_var("MIDAH_VOICE_ISOLATION", "0");
        start_with(None, false).unwrap();
        pin_player();
        crate::audio::mic::mic_mixer().play("beep", crate::audio::SymphoniaAudioSource::new(beep.to_str().unwrap(), 0.0).unwrap(), 0.3);
        while t0.elapsed().as_secs_f32() < 26.0 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let off = record(heard, 7.0);
        dump(&format!("{out_dir}/rec_off.f32"), &off);
        let (_, beep_off, _) = strengths(&off);
        println!("isolation off: 1 kHz (sound) {:.4}", beep_off);
        stop();
        let _ = player.kill();
        let _ = pactl(&["unload-module", &fake.to_string()]);
        assert!(beep_off > 0.01, "the sound never reached the mic");
        assert!(beep_on > beep_off * 0.7, "the sound must not go through isolation ({beep_on} vs {beep_off})");
    }

    /// Records steady tones on their way through the mic, for measuring quality.
    /// Needs MIDAH_TEST_OUT; MIDAH_TEST_MONO=1 for a mono mic.
    #[test]
    #[ignore]
    fn record_tones_through_the_mic() {
        let out = std::env::var("MIDAH_TEST_OUT").unwrap();
        let fake = fake_mic();
        pactl(&["set-default-source", "fake_mic"]).unwrap();
        start_with(None, false).unwrap();
        println!("mode: {:?}", running_mode());
        let heard = if running_mode() == Some(Mode::Virtual) { SOURCE_NAME } else { "fake_mic" };
        let dir = tempfile::tempdir().unwrap();
        for freq in [1000.0, 5000.0, 10000.0] {
            let wav = dir.path().join("tone.wav");
            tone_wav(&wav, freq, 6.0);
            crate::audio::mic::mic_mixer().play("tone", crate::audio::SymphoniaAudioSource::new(wav.to_str().unwrap(), 0.0).unwrap(), 1.0);
            std::thread::sleep(std::time::Duration::from_millis(500));
            dump(&format!("{out}/tone_{freq}.f32"), &record(heard, 4.0));
            crate::audio::mic::mic_mixer().stop_all();
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        stop();
        let _ = pactl(&["unload-module", &fake.to_string()]);
    }
}
