//! Digitale iSpindel als Bibliothek. `main.rs` ist nur der Einstiegspunkt.
//!
//! Die Aufteilung in lib + bin hält die Logik testbar (auch aus `tests/`)
//! und vermeidet `dead_code`-Warnungen für noch nicht verdrahtete Module.

pub mod clock;
pub mod config;
pub mod model;
pub mod sender;
pub mod spindle;
