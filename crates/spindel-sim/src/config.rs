//! Konfiguration: TOML-Datei mit mehreren `[[spindle]]`-Einträgen plus CLI-Overrides.
//!
//! Beim Laden wird **alles** geprüft und in fertige Modellparameter übersetzt
//! ([`SpindleSetup`]). Fehler fallen damit beim Start auf, nicht mitten in der
//! Simulation. Unbekannte Felder werden abgelehnt (Tippfehler).
//!
//! Format siehe `sim.example.toml`. Kurzfassung:
//!
//! ```toml
//! target_url = "http://127.0.0.1:8080/api/ispindel"
//! time_lapse = 1440          # 1 = Echtzeit
//! seed = 1                   # optional, sonst zufällig
//!
//! [[spindle]]
//! name = "Altbier"
//! id = 1001
//! interval = "15m"           # optional
//!
//! [spindle.fermentation]
//! yeast = "obergaerig"       # oder "untergaerig"
//! og_plato = 11.5
//! fg_plato = 2.8
//! lag = "12h"
//! duration = "5d"
//!
//! [spindle.tank]             # optional, Standard = eigene Anlage
//! [spindle.controller]       # optional, fehlt = ungeregelt
//! [spindle.sensor]           # optional
//! ```

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use clap::Parser;
use garwerk_core::calibration::{Calibration, CalibrationError, FULL_TILT_RANGE};
use garwerk_core::units::Plato;
use reqwest::Url;
use serde::{Deserialize, Deserializer};

use crate::model::fermentation::{FermentationProfile, ProfileError};
use crate::model::noise::{NoiseError, NoiseParams, SensorNoise};
use crate::model::temperature::{
    ControllerParams, ThermalError, VesselParams, WortTemperature, YeastType,
};

/// Kommandozeile. Werte hier überschreiben die Datei.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "spindel-sim",
    about = "Digitale iSpindel: simuliert Gärungen und sendet Messwerte wie eine echte Spindel"
)]
pub struct Cli {
    /// Konfigurationsdatei (Vorlage: crates/spindel-sim/sim.example.toml)
    #[arg(short, long, default_value = "sim.toml")]
    pub config: PathBuf,
    /// Ziel-URL des Servers, überschreibt `target_url`
    #[arg(long)]
    pub target_url: Option<String>,
    /// Zeitraffer-Faktor, überschreibt `time_lapse` (1 = Echtzeit, 1440 = ein Tag pro Minute)
    #[arg(long)]
    pub time_lapse: Option<f64>,
    /// Startwert für den Zufall, überschreibt `seed`
    #[arg(long)]
    pub seed: Option<u64>,
}

/// Geprüfte Konfiguration, fertig für den Simulator.
#[derive(Debug, Clone)]
pub struct SimConfig {
    pub target_url: Url,
    /// Simulationszeit pro echter Zeit (1 = Echtzeit)
    pub time_lapse: f64,
    /// Startwert, aus dem die Zufallsfolgen der Spindeln abgeleitet sind
    pub seed: u64,
    pub spindles: Vec<SpindleSetup>,
    /// Unplausible, aber erlaubte Werte (z. B. Gärtemperatur untypisch für den Hefetyp)
    pub warnings: Vec<String>,
}

/// Alles, was eine digitale Spindel zum Simulieren braucht.
#[derive(Debug, Clone)]
pub struct SpindleSetup {
    pub name: String,
    pub id: u32,
    pub token: Option<String>,
    pub interval: Duration,
    /// Simulationsdauer, nach der die Spindel aufhört; `None` = bis Ctrl-C
    pub stop_after: Option<Duration>,
    pub yeast: YeastType,
    pub profile: FermentationProfile,
    pub vessel: VesselParams,
    /// `None` = ungeregelt
    pub controller: Option<ControllerParams>,
    /// Abfülltemperatur in °C
    pub pitch_c: f64,
    pub noise: NoiseParams,
    pub calibration: Calibration,
    /// Eigener Startwert für den Zufall dieser Spindel
    pub seed: u64,
}

impl SpindleSetup {
    /// Sollwert des Reglers, falls geregelt.
    pub fn setpoint_c(&self) -> Option<f64> {
        self.controller.as_ref().map(|c| c.setpoint_c)
    }
}

impl fmt::Display for SpindleSetup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "„{}“ (ID {}): {}, {:.1} → {:.1}, Anlauf {}, 95 % nach {}, ",
            self.name,
            self.id,
            self.yeast,
            self.profile.og(),
            self.profile.fg(),
            humantime::format_duration(self.profile.lag()),
            humantime::format_duration(self.profile.duration()),
        )?;
        match self.setpoint_c() {
            Some(sp) => write!(f, "Soll {sp:.1} °C")?,
            None => write!(f, "ungeregelt")?,
        }
        write!(
            f,
            ", abgefüllt mit {:.1} °C, alle {}",
            self.pitch_c,
            humantime::format_duration(self.interval)
        )
    }
}

/// Fehler beim Laden der Konfiguration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(
        "Konfiguration {} nicht lesbar (Vorlage: crates/spindel-sim/sim.example.toml)",
        path.display()
    )]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// Bewusst ohne `#[from]`/`source`: die TOML-Meldung steht schon im Text
    #[error("Konfiguration fehlerhaft: {0}")]
    Parse(toml::de::Error),
    #[error("ungültige Ziel-URL „{url}“: {reason}")]
    InvalidUrl { url: String, reason: String },
    #[error("time_lapse muss eine Zahl > 0 sein, war {0}")]
    InvalidTimeLapse(f64),
    #[error("keine [[spindle]] konfiguriert")]
    NoSpindles,
    #[error("Spindel-Name „{0}“ ist doppelt vergeben")]
    DuplicateName(String),
    #[error("Spindel-ID {0} ist doppelt vergeben")]
    DuplicateId(u32),
    /// `error` bewusst nicht als `source`: steht schon in der Meldung
    #[error("Spindel „{name}“: {error}")]
    Spindle { name: String, error: SpindleError },
}

impl From<toml::de::Error> for ConfigError {
    fn from(e: toml::de::Error) -> Self {
        Self::Parse(e)
    }
}

/// Ungültige Werte in einem `[[spindle]]`-Eintrag.
#[derive(Debug, thiserror::Error)]
pub enum SpindleError {
    #[error("Messintervall muss größer als 0 sein")]
    ZeroInterval,
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Thermal(#[from] ThermalError),
    #[error(transparent)]
    Noise(#[from] NoiseError),
    #[error("Kalibrierung: {0}")]
    Calibration(#[from] CalibrationError),
}

impl SimConfig {
    /// Liest die Datei aus `cli.config` und wendet die Overrides an.
    pub fn load(cli: &Cli) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(&cli.config).map_err(|source| ConfigError::Read {
            path: cli.config.clone(),
            source,
        })?;
        Self::from_toml(&text, cli)
    }

    /// Prüft eine Konfiguration im TOML-Format und wendet die Overrides aus `cli` an.
    pub fn from_toml(text: &str, cli: &Cli) -> Result<Self, ConfigError> {
        let file: ConfigFile = toml::from_str(text)?;

        let url_text = cli.target_url.clone().unwrap_or(file.target_url);
        let target_url = parse_target_url(&url_text)?;

        let time_lapse = cli.time_lapse.unwrap_or(file.time_lapse);
        if !(time_lapse.is_finite() && time_lapse > 0.0) {
            return Err(ConfigError::InvalidTimeLapse(time_lapse));
        }

        if file.spindles.is_empty() {
            return Err(ConfigError::NoSpindles);
        }
        let mut names = HashSet::new();
        let mut ids = HashSet::new();
        for s in &file.spindles {
            if !names.insert(s.name.as_str()) {
                return Err(ConfigError::DuplicateName(s.name.clone()));
            }
            if !ids.insert(s.id) {
                return Err(ConfigError::DuplicateId(s.id));
            }
        }

        let seed = cli.seed.or(file.seed).unwrap_or_else(rand::random);
        let mut warnings = Vec::new();
        let spindles = file
            .spindles
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let name = s.name.clone();
                s.into_setup(seed.wrapping_add(i as u64), &mut warnings)
                    .map_err(|error| ConfigError::Spindle { name, error })
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Self {
            target_url,
            time_lapse,
            seed,
            spindles,
            warnings,
        })
    }
}

/// Die iSpindel spricht nur HTTP, und der Simulator ist ohne TLS gebaut.
fn parse_target_url(text: &str) -> Result<Url, ConfigError> {
    let invalid = |reason: String| ConfigError::InvalidUrl {
        url: text.to_owned(),
        reason,
    };
    let url = Url::parse(text).map_err(|e| invalid(e.to_string()))?;
    if url.scheme() != "http" {
        return Err(invalid(
            "nur http:// wird unterstützt (wie bei der echten iSpindel)".into(),
        ));
    }
    Ok(url)
}

// ---------------------------------------------------------------------------
// Dateiformat (1:1 wie in der TOML-Datei)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {
    target_url: String,
    #[serde(default = "default_time_lapse")]
    time_lapse: f64,
    seed: Option<u64>,
    #[serde(rename = "spindle", default)]
    spindles: Vec<SpindleFile>,
}

fn default_time_lapse() -> f64 {
    1.0
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpindleFile {
    name: String,
    id: u32,
    token: Option<String>,
    #[serde(default = "default_interval", deserialize_with = "duration")]
    interval: Duration,
    #[serde(default, deserialize_with = "optional_duration")]
    stop_after: Option<Duration>,
    fermentation: FermentationFile,
    #[serde(default)]
    tank: TankFile,
    controller: Option<ControllerFile>,
    #[serde(default)]
    sensor: SensorFile,
}

fn default_interval() -> Duration {
    Duration::from_secs(15 * 60)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FermentationFile {
    yeast: YeastType,
    og_plato: f64,
    fg_plato: f64,
    #[serde(deserialize_with = "duration")]
    lag: Duration,
    #[serde(deserialize_with = "duration")]
    duration: Duration,
}

/// Standard = eigene Anlage: 190 L im gedämmten Milchtank, Raum ca. 18 °C.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct TankFile {
    volume_l: f64,
    ambient_temp: f64,
    /// `None` = Sollwert des Reglers bzw. Standardtemperatur des Hefetyps
    pitch_temp: Option<f64>,
    #[serde(deserialize_with = "duration")]
    passive_lag: Duration,
}

impl Default for TankFile {
    fn default() -> Self {
        Self {
            volume_l: 190.0,
            ambient_temp: 18.0,
            pitch_temp: None,
            passive_lag: Duration::from_secs(96 * 3600),
        }
    }
}

/// Standard = eigene Anlage (Leistungen geschätzt, siehe README).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct ControllerFile {
    /// `None` = Standardtemperatur des Hefetyps
    setpoint: Option<f64>,
    switching_diff: f64,
    cooling_power_w: f64,
    heating_power_w: f64,
    sensor_offset: f64,
}

impl Default for ControllerFile {
    fn default() -> Self {
        Self {
            setpoint: None,
            switching_diff: 0.5,
            cooling_power_w: 400.0,
            heating_power_w: 30.0,
            sensor_offset: 0.0,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct SensorFile {
    /// Multiplikator für das Rauschen, 0 = aus
    noise: f64,
    /// Kalibrierpolynom `[c0, c1, c2, …]` in °P; `None` = Beispielkalibrierung
    calibration: Option<Vec<f64>>,
    /// Fester Messfehler des Temperaturfühlers in °C
    temp_offset: f64,
    /// Akkuspannung beim Start in V
    battery_start: f64,
    /// Mittlere WLAN-Signalstärke in dBm
    rssi: f64,
}

impl Default for SensorFile {
    fn default() -> Self {
        let noise = NoiseParams::default();
        Self {
            noise: noise.scale,
            calibration: None,
            temp_offset: noise.temp_offset_c,
            battery_start: noise.battery_start_v,
            rssi: noise.rssi_mean_dbm,
        }
    }
}

impl SpindleFile {
    fn into_setup(
        self,
        seed: u64,
        warnings: &mut Vec<String>,
    ) -> Result<SpindleSetup, SpindleError> {
        if self.interval.is_zero() {
            return Err(SpindleError::ZeroInterval);
        }

        let f = &self.fermentation;
        let profile =
            FermentationProfile::new(Plato(f.og_plato), Plato(f.fg_plato), f.lag, f.duration)?;
        let yeast = f.yeast;

        let vessel = VesselParams {
            volume_l: self.tank.volume_l,
            ambient_c: self.tank.ambient_temp,
            passive_lag: self.tank.passive_lag,
        };
        let controller = self.controller.map(|c| ControllerParams {
            setpoint_c: c.setpoint.unwrap_or(yeast.standard_temp_c()),
            switching_diff_k: c.switching_diff,
            cooling_power_w: c.cooling_power_w,
            heating_power_w: c.heating_power_w,
            sensor_offset_k: c.sensor_offset,
        });
        let setpoint = controller.as_ref().map(|c| c.setpoint_c);
        let pitch_c = self
            .tank
            .pitch_temp
            .or(setpoint)
            .unwrap_or(yeast.standard_temp_c());
        // Prüft Tank, Regler und Abfülltemperatur
        WortTemperature::new(vessel.clone(), controller.clone(), pitch_c)?;

        let noise = NoiseParams {
            scale: self.sensor.noise,
            temp_offset_c: self.sensor.temp_offset,
            battery_start_v: self.sensor.battery_start,
            rssi_mean_dbm: self.sensor.rssi,
            ..NoiseParams::default()
        };
        SensorNoise::new(noise.clone(), seed)?;

        let calibration = match self.sensor.calibration {
            Some(coeffs) => Calibration::new(coeffs, FULL_TILT_RANGE)?,
            None => Calibration::example(),
        };
        // Die Spindel muss OG und FG anzeigen können
        calibration.tilt_for(profile.og())?;
        calibration.tilt_for(profile.fg())?;

        // Plausibilität: Gärtemperatur passend zum Hefetyp?
        let typical = yeast.typical_temp_range_c();
        let fermentation_c = setpoint.unwrap_or(self.tank.ambient_temp);
        if !typical.contains(&fermentation_c) {
            let what = if setpoint.is_some() {
                "Sollwert"
            } else {
                "ungeregelt, Raumtemperatur"
            };
            warnings.push(format!(
                "Spindel „{}“: {what} {fermentation_c:.1} °C liegt außerhalb des typischen Bereichs für {yeast} ({:.0}–{:.0} °C)",
                self.name,
                typical.start(),
                typical.end()
            ));
        }

        Ok(SpindleSetup {
            name: self.name,
            id: self.id,
            token: self.token,
            interval: self.interval,
            stop_after: self.stop_after,
            yeast,
            profile,
            vessel,
            controller,
            pitch_c,
            noise,
            calibration,
            seed,
        })
    }
}

/// Dauer im humantime-Format, z. B. `"15m"`, `"12h"`, `"5d"`.
fn duration<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    let text = String::deserialize(deserializer)?;
    humantime::parse_duration(&text).map_err(|e| {
        serde::de::Error::custom(format!(
            "ungültige Dauer „{text}“ ({e}), Beispiele: \"15m\", \"12h\", \"5d\""
        ))
    })
}

fn optional_duration<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Duration>, D::Error> {
    duration(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../sim.example.toml");

    /// Kleinste gültige Konfiguration: alles andere Standardwerte
    const MINIMAL: &str = r#"
        target_url = "http://127.0.0.1:8080/api/ispindel"

        [[spindle]]
        name = "Test"
        id = 1

        [spindle.fermentation]
        yeast = "untergaerig"
        og_plato = 12.0
        fg_plato = 2.5
        lag = "1d"
        duration = "10d"
    "#;

    fn cli() -> Cli {
        Cli::parse_from(["spindel-sim"])
    }

    fn load(text: &str) -> Result<SimConfig, ConfigError> {
        SimConfig::from_toml(text, &cli())
    }

    #[test]
    fn beispielkonfiguration_ist_gueltig() {
        let config = load(EXAMPLE).unwrap();
        assert_eq!(config.spindles.len(), 2);
        assert!(config.warnings.is_empty(), "{:?}", config.warnings);

        let alt = &config.spindles[0];
        assert_eq!(alt.name, "Altbier");
        assert_eq!(alt.yeast, YeastType::TopFermenting);
        assert_eq!(alt.setpoint_c(), Some(21.0));

        let pils = &config.spindles[1];
        assert_eq!(pils.name, "Pils");
        assert_eq!(pils.yeast, YeastType::BottomFermenting);
        assert_eq!(pils.profile.og(), Plato(12.5));
        assert_eq!(pils.setpoint_c(), Some(14.0));
    }

    #[test]
    fn standardwerte_eigene_anlage() {
        let config = load(MINIMAL).unwrap();
        assert_eq!(config.time_lapse, 1.0);
        let s = &config.spindles[0];
        assert_eq!(s.interval, Duration::from_secs(900));
        assert_eq!(s.stop_after, None);
        assert_eq!(s.vessel.volume_l, 190.0);
        assert_eq!(s.vessel.ambient_c, 18.0);
        assert_eq!(s.vessel.passive_lag, Duration::from_secs(96 * 3600));
        assert!(s.controller.is_none());
        // ohne Regler und ohne pitch_temp: Standardtemperatur des Hefetyps
        assert_eq!(s.pitch_c, 14.0);
        assert_eq!(s.noise, NoiseParams::default());
        assert_eq!(s.calibration, Calibration::example());
    }

    #[test]
    fn leerer_reglerabschnitt_nimmt_standardwerte() {
        let text = format!("{MINIMAL}\n[spindle.controller]\n");
        let s = &load(&text).unwrap().spindles[0];
        let c = s.controller.as_ref().unwrap();
        assert_eq!(c.setpoint_c, 14.0);
        assert_eq!(c.switching_diff_k, 0.5);
        assert_eq!(c.cooling_power_w, 400.0);
        assert_eq!(c.heating_power_w, 30.0);
    }

    #[test]
    fn abfuelltemperatur_folgt_sollwert() {
        let text = format!("{MINIMAL}\n[spindle.controller]\nsetpoint = 12.0\n");
        assert_eq!(load(&text).unwrap().spindles[0].pitch_c, 12.0);
        let text = format!("{MINIMAL}\n[spindle.tank]\npitch_temp = 17.0\n");
        assert_eq!(load(&text).unwrap().spindles[0].pitch_c, 17.0);
    }

    #[test]
    fn kommandozeile_ueberschreibt_datei() {
        let cli = Cli::parse_from([
            "spindel-sim",
            "--target-url",
            "http://192.168.4.1/api",
            "--time-lapse",
            "60",
            "--seed",
            "7",
        ]);
        let config = SimConfig::from_toml(EXAMPLE, &cli).unwrap();
        assert_eq!(config.target_url.as_str(), "http://192.168.4.1/api");
        assert_eq!(config.time_lapse, 60.0);
        assert_eq!(config.seed, 7);
        assert_eq!(config.spindles[0].seed, 7);
        assert_eq!(config.spindles[1].seed, 8);
    }

    #[test]
    fn tippfehler_wird_abgelehnt() {
        let text = MINIMAL.replace("og_plato", "og_platto");
        let err = load(&text).unwrap_err();
        assert!(matches!(err, ConfigError::Parse(_)), "{err}");
        assert!(err.to_string().contains("og_platto"), "{err}");
    }

    #[test]
    fn stop_after_optional() {
        let text = MINIMAL.replace("id = 1\n", "id = 1\nstop_after = \"14d\"\n");
        let s = &load(&text).unwrap().spindles[0];
        assert_eq!(s.stop_after, Some(Duration::from_secs(14 * 86_400)));
    }

    #[test]
    fn ungueltige_dauer_mit_hinweis() {
        let err = load(&MINIMAL.replace(r#"lag = "1d""#, r#"lag = "1 Tag""#)).unwrap_err();
        assert!(err.to_string().contains("ungültige Dauer „1 Tag“"), "{err}");
    }

    #[test]
    fn fehler_nennt_die_spindel() {
        let err = load(&MINIMAL.replace("fg_plato = 2.5", "fg_plato = 13.0")).unwrap_err();
        assert!(matches!(err, ConfigError::Spindle { .. }));
        assert!(
            err.to_string().starts_with("Spindel „Test“: Restextrakt"),
            "{err}"
        );
    }

    #[test]
    fn doppelte_namen_und_ids() {
        let second = MINIMAL.split_once("[[spindle]]").unwrap().1;
        let twice = format!("{MINIMAL}\n[[spindle]]{second}");
        assert!(matches!(load(&twice), Err(ConfigError::DuplicateName(_))));

        let other_name = second.replace(r#"name = "Test""#, r#"name = "Test2""#);
        let twice = format!("{MINIMAL}\n[[spindle]]{other_name}");
        assert!(matches!(load(&twice), Err(ConfigError::DuplicateId(1))));
    }

    #[test]
    fn nur_http() {
        let text = MINIMAL.replace("http://", "https://");
        assert!(matches!(load(&text), Err(ConfigError::InvalidUrl { .. })));
        let text = MINIMAL.replace("http://127.0.0.1:8080/api/ispindel", "kein url");
        assert!(matches!(load(&text), Err(ConfigError::InvalidUrl { .. })));
    }

    #[test]
    fn ohne_spindeln_und_mit_falschem_zeitraffer() {
        let head = MINIMAL.split_once("[[spindle]]").unwrap().0;
        assert!(matches!(load(head), Err(ConfigError::NoSpindles)));
        let text = format!("time_lapse = 0\n{MINIMAL}");
        assert!(matches!(load(&text), Err(ConfigError::InvalidTimeLapse(_))));
    }

    #[test]
    fn og_ausserhalb_der_kalibrierung() {
        // Beispielkalibrierung reicht bei 90° bis ca. 33 °P
        let text = MINIMAL.replace("og_plato = 12.0", "og_plato = 40.0");
        let err = load(&text).unwrap_err();
        assert!(err.to_string().contains("Kalibrierbereich"), "{err}");
    }

    #[test]
    fn warnung_bei_untypischer_gaertemperatur() {
        // Untergärig mit 20 °C Sollwert: erlaubt, aber Warnung
        let text = format!("{MINIMAL}\n[spindle.controller]\nsetpoint = 20.0\n");
        let config = load(&text).unwrap();
        assert_eq!(config.warnings.len(), 1);
        assert!(
            config.warnings[0].contains("untergärig"),
            "{:?}",
            config.warnings
        );
    }

    #[test]
    fn gleicher_seed_gleiche_spindel_seeds() {
        let cli = Cli::parse_from(["spindel-sim", "--seed", "42"]);
        let a = SimConfig::from_toml(EXAMPLE, &cli).unwrap();
        let b = SimConfig::from_toml(EXAMPLE, &cli).unwrap();
        let seeds = |c: &SimConfig| c.spindles.iter().map(|s| s.seed).collect::<Vec<_>>();
        assert_eq!(seeds(&a), seeds(&b));
    }
}
