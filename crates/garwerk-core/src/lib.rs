//! Gemeinsame Domänenlogik für Simulator (`spindel-sim`) und Server (`garwerk`).
//!
//! Alles, was beide Seiten identisch rechnen müssen, lebt hier, damit sie nicht
//! auseinanderlaufen (z. B. Kalibrierpolynom Winkel <-> Dichte).

pub mod calibration;
pub mod payload;
pub mod units;
