//! Plays the PC's sound on several Bluetooth headphones at once.
//!
//! Windows sends its sound to a "source" output that nobody hears. The app records that output and
//! plays it on every device, each with its own delay.

pub mod config;
pub mod device;
pub mod engine;
pub mod timeline;
