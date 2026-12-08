//! JSON-Payload der iSpindel (HTTP POST), als serde-Struct.
//!
//! Feldnamen und Reihenfolge wie in der Original-Firmware (`iSpindel.cpp`,
//! generischer HTTP-Sender): `name`, `ID`, `token` (nur wenn gesetzt), `angle`,
//! `temperature`, `temp_units`, `battery`, `gravity`, `interval`, `RSSI`.
//!
//! Beim Einlesen wird auch die kompatible Firmware **GravityMon** akzeptiert:
//! Sie schreibt `rssi` klein und sendet die ID als Text (Hex). Ihre zusätzlichen
//! Felder (`corr-gravity`, `gravity-unit`, `run-time`) werden ignoriert.
//!
//! # Zusatzfeld `sim_time` (nur Simulator)
//!
//! Die echte iSpindel sendet keinen Zeitstempel; der Server nimmt die Empfangszeit.
//! Der Simulator schickt im Zeitraffer zusätzlich `sim_time` (RFC 3339, UTC) mit,
//! die simulierte Uhrzeit der Messung. Der Server darf sie nur verwenden, wenn das
//! in seiner Konfiguration erlaubt ist. Echte Spindeln senden das Feld nie.
//!
//! # Achtung: Einheit von `gravity`
//!
//! `gravity` ist einfach das Ergebnis der Kalibrierformel, die in der Spindel
//! hinterlegt ist. Ob das °P oder SG ist, hängt allein von dieser Formel ab und
//! steht **nicht** im Payload. Bei uns ist die Formel auf °P kalibriert; der Server
//! muss die Einheit je Spindel aus seiner Konfiguration kennen.

use std::fmt;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Messpaket einer iSpindel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IspindelPayload {
    /// Frei vergebener Name der Spindel
    pub name: String,
    /// Chip-ID des ESP8266
    #[serde(rename = "ID")]
    pub id: DeviceId,
    /// Optionales Token, wird nur gesendet, wenn es konfiguriert ist
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Neigungswinkel in Grad (Rohmesswert, Grundlage der Dichte)
    #[serde(rename = "angle")]
    pub angle_deg: f64,
    /// Temperatur in der Einheit [`Self::temp_units`]
    pub temperature: f64,
    pub temp_units: TempUnit,
    /// Akkuspannung in Volt
    #[serde(rename = "battery")]
    pub battery_v: f64,
    /// Ergebnis der Kalibrierformel, Einheit siehe Moduldoku (bei uns °P)
    pub gravity: f64,
    /// Messintervall in Sekunden
    #[serde(rename = "interval")]
    pub interval_s: u32,
    /// WLAN-Signalstärke in dBm
    #[serde(rename = "RSSI", alias = "rssi")]
    pub rssi_dbm: i32,
    /// Simulierte Uhrzeit der Messung, nur vom Simulator gesendet (siehe Moduldoku)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sim_time: Option<DateTime<Utc>>,
}

impl IspindelPayload {
    /// Temperatur in °C, egal in welcher Einheit die Spindel sendet.
    pub fn temperature_c(&self) -> f64 {
        self.temp_units.to_celsius(self.temperature)
    }

    /// Messintervall als [`Duration`].
    pub fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_s))
    }
}

/// Geräte-ID: Original-Firmware sendet eine Zahl, GravityMon einen Hex-Text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeviceId {
    Number(u32),
    Text(String),
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Text(s) => f.write_str(s),
        }
    }
}

/// Temperatureinheit im Feld `temp_units`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TempUnit {
    #[default]
    #[serde(rename = "C")]
    Celsius,
    #[serde(rename = "F")]
    Fahrenheit,
    #[serde(rename = "K")]
    Kelvin,
}

impl TempUnit {
    /// Rechnet einen Wert in dieser Einheit nach °C um.
    pub fn to_celsius(self, value: f64) -> f64 {
        match self {
            Self::Celsius => value,
            Self::Fahrenheit => (value - 32.0) / 1.8,
            Self::Kelvin => value - 273.15,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> IspindelPayload {
        IspindelPayload {
            name: "iSpindel001".into(),
            id: DeviceId::Number(1_234_567),
            token: None,
            angle_deg: 48.25,
            temperature: 14.0625,
            temp_units: TempUnit::Celsius,
            battery_v: 4.05,
            gravity: 11.8,
            interval_s: 900,
            rssi_dbm: -71,
            sim_time: None,
        }
    }

    #[test]
    fn feldnamen_und_reihenfolge_wie_original_firmware() {
        let json = serde_json::to_string(&sample()).unwrap();
        assert_eq!(
            json,
            r#"{"name":"iSpindel001","ID":1234567,"angle":48.25,"temperature":14.0625,"temp_units":"C","battery":4.05,"gravity":11.8,"interval":900,"RSSI":-71}"#
        );
    }

    #[test]
    fn token_nur_wenn_gesetzt() {
        let mut p = sample();
        p.token = Some("geheim".into());
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""ID":1234567,"token":"geheim","angle""#));
    }

    #[test]
    fn sim_time_nur_wenn_gesetzt() {
        let mut p = sample();
        p.sim_time = Some("2026-12-08T10:15:00Z".parse().unwrap());
        let json = serde_json::to_string(&p).unwrap();
        assert!(
            json.ends_with(r#""RSSI":-71,"sim_time":"2026-12-08T10:15:00Z"}"#),
            "{json}"
        );
        let back: IspindelPayload = serde_json::from_str(&json).unwrap();
        assert_eq!(back.sim_time, p.sim_time);
        // Ohne sim_time (echte Spindel): Feld fehlt ganz
        assert!(
            !serde_json::to_string(&sample())
                .unwrap()
                .contains("sim_time")
        );
    }

    #[test]
    fn hin_und_zurueck() {
        let p = sample();
        let back: IspindelPayload =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn gravitymon_format_wird_akzeptiert() {
        // Beispiel aus der GravityMon-Doku (Format "iSpindle"), gekürzt formatiert
        let json = r#"{
            "name": "gravmon", "ID": "2E6753", "token": "gravmon", "interval": 900,
            "temperature": 20.5, "temp_units": "C", "gravity": 1.0050, "angle": 45.34,
            "battery": 3.67, "rssi": -12, "corr-gravity": 1.0050, "gravity-unit": "G",
            "run-time": 6
        }"#;
        let p: IspindelPayload = serde_json::from_str(json).unwrap();
        assert_eq!(p.id, DeviceId::Text("2E6753".into()));
        assert_eq!(p.id.to_string(), "2E6753");
        assert_eq!(p.rssi_dbm, -12);
        assert_eq!(p.interval(), Duration::from_secs(900));
    }

    #[test]
    fn temperatur_wird_nach_celsius_umgerechnet() {
        let mut p = sample();
        p.temp_units = TempUnit::Fahrenheit;
        p.temperature = 68.0;
        assert!((p.temperature_c() - 20.0).abs() < 1e-9);
        p.temp_units = TempUnit::Kelvin;
        p.temperature = 293.15;
        assert!((p.temperature_c() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn unbekannte_temperatureinheit_wird_abgelehnt() {
        let json = serde_json::to_string(&sample())
            .unwrap()
            .replace(r#""C""#, r#""X""#);
        assert!(serde_json::from_str::<IspindelPayload>(&json).is_err());
    }
}
