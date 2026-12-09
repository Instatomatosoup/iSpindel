//! Merkt sich den Build-Zeitpunkt (Unix-Sekunden) für die Uhrzeit-Prüfung
//! (`src/clock.rs`): Liegt die Systemuhr beim Start davor, ist sie sicher falsch.
//!
//! Ohne `rerun-if-changed` läuft das Skript bei jeder Änderung im Crate neu, der
//! Zeitpunkt ist also der des letzten Builds mit Codeänderung.

use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    println!("cargo:rustc-env=GARWERK_BUILD_UNIX={secs}");
}
