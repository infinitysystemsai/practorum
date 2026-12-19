// Background mode: an agent works in the user's other apps. The gate decides which acts ask first.
#![allow(dead_code)] // until the gate and the drivers use these

pub mod driver;
pub mod gate;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod risk;
