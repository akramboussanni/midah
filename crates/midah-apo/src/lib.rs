//! Midah's microphone effect.
//!
//! This is the same approach Soundpad takes: instead of a virtual cable, Windows' own audio
//! engine (audiodg.exe) loads this DLL as an Audio Processing Object on the recording device,
//! and it adds Midah's sounds to the microphone signal before any app reads it. Every app that
//! records from that microphone hears the sounds, with no device to pick.
//!
//! The driver's own effect (noise suppression and the like) keeps working: the installer saves
//! the effect it replaced, and this one runs it first, then mixes on top.

/// CLSID of the effect. Must match the app's installer.
pub const CLSID_STR: &str = "{8F3C2A61-5B7D-4E19-A6C4-3D2E9B71F0A5}";
/// Where the installer records the effect each endpoint had before Midah: value name is the
/// endpoint's GUID (as in the MMDevices key), data is the original CLSID.
pub const CHAIN_KEY: &str = "SOFTWARE\\Midah\\MicEffect\\Chain";

#[cfg(windows)]
mod apo;

#[cfg(windows)]
pub use apo::*;
