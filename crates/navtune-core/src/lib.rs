//! NavTune's audio engine and data model.
//!
//! `audio` holds the DSP (platform-neutral) and the Core Audio plumbing: process taps capture what every app
//! plays, the processor shapes it, and a private aggregate device plays the result. `model` holds presets,
//! per-app rules, settings and the Vietnamese / English texts.

pub mod audio;
pub mod model;
