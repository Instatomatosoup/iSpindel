//! Server-Konfiguration: TOML-Datei plus Kommandozeile.
//!
//! Vorrang: **Kommandozeile > Datei > Standardwert**. Ohne `-c` wird
//! `garwerk.toml` im aktuellen Verzeichnis gelesen, falls vorhanden; sonst gelten
//! die Standardwerte. Eine mit `-c` angegebene Datei muss existieren.
//!
//! Relative Pfade **in der Datei** gelten relativ zum Verzeichnis der Datei, nicht
//! zum Startverzeichnis: als systemd-Dienst auf dem Pi läuft der Server sonst in `/`.
//! Relative Pfade auf der Kommandozeile gelten wie üblich relativ zum
//! Startverzeichnis.
//!
//! Vorlage: `crates/garwerk/garwerk.example.toml`.
//!
//! **Filter-Einstellwerte** stehen nur hier (Standardwerte) und in der Datei, nie im
//! Filtercode: sie werden mit der echten Spindel noch angepasst (README: Wassermessung).

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use clap::Parser;
use garwerk_core::payload::DeviceId;
use garwerk_core::units::GravityUnit;
use serde::Deserialize;

use crate::processing::ProcessingParams;
use crate::processing::kalman::{FilterParams, FilterParamsError};

/// Wird ohne `-c` gelesen, falls vorhanden.
pub const DEFAULT_CONFIG_FILE: &str = "garwerk.toml";

/// Log-Stufen, die als einzelnes Wort erlaubt sind.
const LOG_LEVELS: [&str; 6] = ["error", "warn", "info", "debug", "trace", "off"];

/// Kommandozeile des Servers. Jede Angabe überschreibt die Datei.
#[derive(Debug, Clone, Default, Parser)]
#[command(
    name = "garwerk",
    about = "Gärwerk-Server: empfängt und speichert iSpindel-Messwerte"
)]
pub struct Cli {
    /// Konfigurationsdatei (TOML). Ohne Angabe: `garwerk.toml` im aktuellen
    /// Verzeichnis, falls vorhanden, sonst Standardwerte.
    #[arg(short, long)]
    pub config: Option<PathBuf>,
    /// Adresse und Port, z. B. `0.0.0.0:8080` (alle Netzwerkschnittstellen, nötig
    /// für die echte Spindel im WLAN) oder `127.0.0.1:8080` (nur dieser Rechner).
    #[arg(short, long)]
    pub listen: Option<SocketAddr>,
    /// `sim_time` aus den Paketen als Zeitstempel übernehmen, statt der
    /// Empfangszeit. Nur für den Simulator im Zeitraffer; echte Spindeln senden
    /// kein `sim_time`. Schaltet nur ein, nie aus.
    #[arg(long)]
    pub accept_sim_time: bool,
    /// SQLite-Datenbankdatei; wird angelegt, falls sie fehlt.
    #[arg(long)]
    pub db: Option<PathBuf>,
}

/// Woher die Einstellungen stammen (fürs Log beim Start).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    File(PathBuf),
    /// Keine Datei angegeben und `garwerk.toml` nicht vorhanden
    Defaults,
}

/// Einstellungen einer Spindel (`[[spindle]]`).
#[derive(Debug, Clone, PartialEq)]
pub struct SpindleConfig {
    /// ID wie im Paket (Zahl oder bei GravityMon Hex-Text), als Text
    pub id: String,
    /// Einheit von `gravity` im Paket
    pub gravity_unit: GravityUnit,
    /// Messrauschen dieser Spindel; `None` = Wert aus `[filter]`
    pub measurement_sd_plato: Option<f64>,
}

/// Anzeige im Dashboard und im Bericht (`[dashboard]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DashboardConfig {
    /// So viele Stunden am rechten Rand der Kurve gelten als vorläufig
    /// (gestrichelt); 0 = nie gestrichelt
    pub provisional_hours: f64,
    /// Alle so viele Sekunden lädt die Seite neue Werte; 0 = nie
    pub refresh_seconds: u32,
}

/// Fertige, geprüfte Server-Konfiguration.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerConfig {
    pub listen: SocketAddr,
    pub accept_sim_time: bool,
    pub db_path: PathBuf,
    /// Filter für das Logging: eine Stufe (`info`) oder Direktiven
    /// (`info,sqlx=warn`). `RUST_LOG` hat Vorrang.
    pub log_level: String,
    /// Filter-Einstellwerte für alle Spindeln (`[filter]`)
    pub processing: ProcessingParams,
    /// Konfigurierte Spindeln; nicht aufgeführte senden in °P und nutzen `[filter]`
    pub spindles: Vec<SpindleConfig>,
    pub dashboard: DashboardConfig,
    pub source: ConfigSource,
}

impl ServerConfig {
    pub fn spindle(&self, id: &str) -> Option<&SpindleConfig> {
        self.spindles.iter().find(|s| s.id == id)
    }

    /// Einheit, in der die Spindel `gravity` sendet (Standard: °P).
    pub fn gravity_unit(&self, spindle_id: &str) -> GravityUnit {
        self.spindle(spindle_id)
            .map(|s| s.gravity_unit)
            .unwrap_or_default()
    }

    /// Einstellwerte für die Spindel: `[filter]`, ggf. mit ihrem eigenen Messrauschen.
    pub fn processing_for(&self, spindle_id: &str) -> ProcessingParams {
        let mut params = self.processing;
        if let Some(sd) = self
            .spindle(spindle_id)
            .and_then(|s| s.measurement_sd_plato)
        {
            params.gravity.measurement_sd_plato = sd;
        }
        params
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(
        "Konfiguration {} nicht lesbar (Vorlage: crates/garwerk/garwerk.example.toml)",
        path.display()
    )]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// Bewusst ohne `source`: die TOML-Meldung steht schon im Text
    #[error("Konfiguration {} fehlerhaft: {error}", path.display())]
    Parse {
        path: PathBuf,
        error: toml::de::Error,
    },
    #[error(
        "[log] level „{0}“ ungültig: erlaubt sind error, warn, info, debug, trace, off \
         oder Direktiven wie „info,sqlx=warn“"
    )]
    InvalidLogLevel(String),
    #[error("[database] path darf nicht leer sein")]
    EmptyDbPath,
    #[error("[filter]: {0}")]
    Filter(FilterParamsError),
    #[error("[filter] temperature_smoothing_minutes muss ≥ 0 sein, war {0}")]
    InvalidTemperatureSmoothing(f64),
    #[error("[dashboard] provisional_hours muss ≥ 0 sein, war {0}")]
    InvalidProvisionalHours(f64),
    #[error("[[spindle]] id {0} ist doppelt eingetragen")]
    DuplicateSpindle(String),
    #[error("[[spindle]] id {id}: {error}")]
    SpindleFilter {
        id: String,
        error: FilterParamsError,
    },
}

// ---- Dateiformat ----

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ConfigFile {
    server: ServerSection,
    database: DatabaseSection,
    log: LogSection,
    filter: FilterSection,
    dashboard: DashboardSection,
    #[serde(rename = "spindle")]
    spindles: Vec<SpindleSection>,
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ServerSection {
    listen: SocketAddr,
    accept_sim_time: bool,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([0, 0, 0, 0], 8080)),
            accept_sim_time: false,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct DatabaseSection {
    path: PathBuf,
}

impl Default for DatabaseSection {
    fn default() -> Self {
        Self {
            path: PathBuf::from("garwerk.db"),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LogSection {
    level: String,
}

impl Default for LogSection {
    fn default() -> Self {
        Self {
            level: "info".into(),
        }
    }
}

/// `[filter]`. Die Standardwerte sind am Simulator abgestimmt
/// (`cargo run -p garwerk --example filter_abstimmung`) und gelten, bis die echte
/// Spindel vermessen ist (README: Wassermessung).
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FilterSection {
    measurement_sd_plato: f64,
    rate_change_sd: f64,
    outlier_sigma: f64,
    max_rejected_in_row: u32,
    initial_rate_sd: f64,
    temperature_smoothing_minutes: f64,
}

impl Default for FilterSection {
    fn default() -> Self {
        Self {
            // Abgestimmt am Simulator (Raster über 6 Szenarien, 2026-12-10): robust auch
            // bei doppeltem Rauschen; kleinere Werte verwerfen bei starker Gärung echte
            // Messungen als Ausreißer
            measurement_sd_plato: 0.2,
            rate_change_sd: 1.0,
            outlier_sigma: 4.0,
            max_rejected_in_row: 4,
            initial_rate_sd: 5.0,
            temperature_smoothing_minutes: 30.0,
        }
    }
}

impl FilterSection {
    fn to_params(&self) -> Result<ProcessingParams, ConfigError> {
        let gravity = FilterParams {
            measurement_sd_plato: self.measurement_sd_plato,
            rate_change_sd: self.rate_change_sd,
            outlier_sigma: self.outlier_sigma,
            max_rejected_in_row: self.max_rejected_in_row,
            initial_rate_sd: self.initial_rate_sd,
        };
        gravity.validate().map_err(ConfigError::Filter)?;
        let minutes = self.temperature_smoothing_minutes;
        if !(minutes.is_finite() && minutes >= 0.0) {
            return Err(ConfigError::InvalidTemperatureSmoothing(minutes));
        }
        Ok(ProcessingParams {
            gravity,
            temperature_smoothing_minutes: minutes,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct DashboardSection {
    provisional_hours: f64,
    refresh_seconds: u32,
}

impl Default for DashboardSection {
    fn default() -> Self {
        Self {
            // Am Simulator gemessen: 12 h vor dem rechten Rand ändert sich die
            // geglättete Rate höchstens noch um 0,08 °P/Tag (README, Verarbeitung)
            provisional_hours: 12.0,
            refresh_seconds: 60,
        }
    }
}

/// `[[spindle]]`
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpindleSection {
    id: DeviceId,
    #[serde(default)]
    gravity_unit: GravityUnit,
    measurement_sd_plato: Option<f64>,
}

/// Standardwerte von `[filter]`, z. B. für Tests und Auswertungen außerhalb des Servers.
pub fn default_processing_params() -> ProcessingParams {
    FilterSection::default()
        .to_params()
        .expect("Standardwerte von [filter] sind gültig")
}

impl ServerConfig {
    /// Liest die Datei (siehe Moduldoku) und wendet die Kommandozeile an.
    pub fn load(cli: &Cli) -> Result<Self, ConfigError> {
        match &cli.config {
            Some(path) => {
                let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
                    path: path.clone(),
                    source,
                })?;
                Self::from_toml(&text, path, cli)
            }
            None => {
                let path = Path::new(DEFAULT_CONFIG_FILE);
                match std::fs::read_to_string(path) {
                    Ok(text) => Self::from_toml(&text, path, cli),
                    Err(e) if e.kind() == ErrorKind::NotFound => Self::defaults(cli),
                    Err(source) => Err(ConfigError::Read {
                        path: path.to_owned(),
                        source,
                    }),
                }
            }
        }
    }

    /// Konfiguration aus TOML-Text; `path` ist die Datei, aus der er stammt
    /// (Basis für relative Pfade).
    pub fn from_toml(text: &str, path: &Path, cli: &Cli) -> Result<Self, ConfigError> {
        let mut file: ConfigFile = toml::from_str(text).map_err(|error| ConfigError::Parse {
            path: path.to_owned(),
            error,
        })?;
        if file.database.path.as_os_str().is_empty() {
            return Err(ConfigError::EmptyDbPath);
        }
        let base = path.parent().unwrap_or(Path::new(""));
        file.database.path = base.join(&file.database.path);
        Self::resolve(file, ConfigSource::File(path.to_owned()), cli)
    }

    /// Nur Standardwerte und Kommandozeile, ohne Datei.
    pub fn defaults(cli: &Cli) -> Result<Self, ConfigError> {
        Self::resolve(ConfigFile::default(), ConfigSource::Defaults, cli)
    }

    fn resolve(file: ConfigFile, source: ConfigSource, cli: &Cli) -> Result<Self, ConfigError> {
        validate_log_level(&file.log.level)?;
        let hours = file.dashboard.provisional_hours;
        if !(hours.is_finite() && hours >= 0.0) {
            return Err(ConfigError::InvalidProvisionalHours(hours));
        }
        let processing = file.filter.to_params()?;
        let mut spindles: Vec<SpindleConfig> = Vec::new();
        for section in file.spindles {
            let id = section.id.to_string();
            if spindles.iter().any(|s| s.id == id) {
                return Err(ConfigError::DuplicateSpindle(id));
            }
            if let Some(sd) = section.measurement_sd_plato {
                let mut check = processing.gravity;
                check.measurement_sd_plato = sd;
                check
                    .validate()
                    .map_err(|error| ConfigError::SpindleFilter {
                        id: id.clone(),
                        error,
                    })?;
            }
            spindles.push(SpindleConfig {
                id,
                gravity_unit: section.gravity_unit,
                measurement_sd_plato: section.measurement_sd_plato,
            });
        }
        Ok(Self {
            listen: cli.listen.unwrap_or(file.server.listen),
            accept_sim_time: cli.accept_sim_time || file.server.accept_sim_time,
            db_path: cli.db.clone().unwrap_or(file.database.path),
            log_level: file.log.level,
            processing,
            spindles,
            dashboard: DashboardConfig {
                provisional_hours: hours,
                refresh_seconds: file.dashboard.refresh_seconds,
            },
            source,
        })
    }
}

/// Erlaubt eine Stufe (`info`) oder Direktiven mit `=` (`info,sqlx=warn`).
/// Ein einzelnes falsches Wort wie `infoo` würde der Log-Filter sonst still als
/// Modulname deuten, und es käme fast nichts mehr im Log an.
fn validate_log_level(level: &str) -> Result<(), ConfigError> {
    let invalid = || ConfigError::InvalidLogLevel(level.to_owned());
    for part in level.split(',').map(str::trim) {
        let is_level = LOG_LEVELS.contains(&part.to_ascii_lowercase().as_str());
        if !is_level && !part.contains('=') {
            return Err(invalid());
        }
    }
    tracing_subscriber::EnvFilter::try_new(level).map_err(|_| invalid())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../garwerk.example.toml");

    fn cli(args: &[&str]) -> Cli {
        Cli::parse_from(std::iter::once("garwerk").chain(args.iter().copied()))
    }

    fn from(text: &str, path: &str, args: &[&str]) -> Result<ServerConfig, ConfigError> {
        ServerConfig::from_toml(text, Path::new(path), &cli(args))
    }

    #[test]
    fn standardwerte_ohne_datei() {
        let c = ServerConfig::defaults(&cli(&[])).unwrap();
        assert_eq!(c.listen, "0.0.0.0:8080".parse().unwrap());
        assert!(!c.accept_sim_time);
        assert_eq!(c.db_path, PathBuf::from("garwerk.db"));
        assert_eq!(c.log_level, "info");
        assert_eq!(c.source, ConfigSource::Defaults);
    }

    #[test]
    fn beispieldatei_ist_gueltig_und_entspricht_den_standardwerten() {
        let c = from(EXAMPLE, "garwerk.toml", &[]).unwrap();
        let d = ServerConfig::defaults(&cli(&[])).unwrap();
        assert_eq!(c.listen, d.listen);
        assert_eq!(c.accept_sim_time, d.accept_sim_time);
        assert_eq!(c.db_path, d.db_path);
        assert_eq!(c.log_level, d.log_level);
        assert_eq!(c.processing, d.processing);
        assert_eq!(c.dashboard, d.dashboard);
    }

    #[test]
    fn dashboard_einstellungen() {
        let c = from(
            "[dashboard]\nprovisional_hours = 6\nrefresh_seconds = 0",
            "g.toml",
            &[],
        )
        .unwrap();
        assert_eq!(c.dashboard.provisional_hours, 6.0);
        assert_eq!(c.dashboard.refresh_seconds, 0);
        assert!(matches!(
            from("[dashboard]\nprovisional_hours = -1", "g.toml", &[]),
            Err(ConfigError::InvalidProvisionalHours(_))
        ));
    }

    #[test]
    fn filter_und_spindeln() {
        let text = r#"
            [filter]
            measurement_sd_plato = 0.2
            rate_change_sd = 0.5

            [[spindle]]
            id = 1001
            measurement_sd_plato = 0.05

            [[spindle]]
            id = "2E6753"
            gravity_unit = "sg"
        "#;
        let c = from(text, "g.toml", &[]).unwrap();
        // eigene Spindel-Messrauschen hat Vorrang
        assert_eq!(c.processing_for("1001").gravity.measurement_sd_plato, 0.05);
        assert_eq!(c.processing_for("1001").gravity.rate_change_sd, 0.5);
        assert_eq!(c.processing_for("2E6753").gravity.measurement_sd_plato, 0.2);
        assert_eq!(c.gravity_unit("2E6753"), GravityUnit::Sg);
        // nicht eingetragene Spindel: °P und [filter]
        assert_eq!(c.gravity_unit("999"), GravityUnit::Plato);
        assert_eq!(c.processing_for("999").gravity.measurement_sd_plato, 0.2);
        // nicht angegebene Werte bleiben Standard
        assert_eq!(
            c.processing.gravity.outlier_sigma,
            default_processing_params().gravity.outlier_sigma
        );
    }

    #[test]
    fn ungueltige_filter_und_spindeln() {
        let cases = [
            "[filter]\nmeasurement_sd_plato = 0",
            "[filter]\nrate_change_sd = -1",
            "[filter]\nmax_rejected_in_row = 0",
            "[filter]\ntemperature_smoothing_minutes = -5",
            "[[spindle]]\nid = 1\n[[spindle]]\nid = \"1\"",
            "[[spindle]]\nid = 1\nmeasurement_sd_plato = 0",
            "[[spindle]]\nid = 1\ngravity_unit = \"brix\"",
            "[[spindle]]\nid = 1\nkalibrierung = 2",
        ];
        for text in cases {
            assert!(from(text, "g.toml", &[]).is_err(), "{text}");
        }
    }

    #[test]
    fn leere_datei_gibt_standardwerte() {
        let c = from("", "garwerk.toml", &[]).unwrap();
        assert_eq!(c.listen, "0.0.0.0:8080".parse().unwrap());
        assert_eq!(c.source, ConfigSource::File("garwerk.toml".into()));
    }

    #[test]
    fn kommandozeile_hat_vorrang() {
        let text = r#"
            [server]
            listen = "0.0.0.0:9000"
            [database]
            path = "aus_datei.db"
        "#;
        let c = from(
            text,
            "garwerk.toml",
            &[
                "--listen",
                "127.0.0.1:18080",
                "--db",
                "sim.db",
                "--accept-sim-time",
            ],
        )
        .unwrap();
        assert_eq!(c.listen, "127.0.0.1:18080".parse().unwrap());
        assert_eq!(c.db_path, PathBuf::from("sim.db"));
        assert!(c.accept_sim_time);
    }

    #[test]
    fn sim_time_aus_datei_oder_schalter() {
        let on = "[server]\naccept_sim_time = true";
        assert!(from(on, "g.toml", &[]).unwrap().accept_sim_time);
        assert!(!from("", "g.toml", &[]).unwrap().accept_sim_time);
        assert!(
            from("", "g.toml", &["--accept-sim-time"])
                .unwrap()
                .accept_sim_time
        );
    }

    #[test]
    fn relativer_db_pfad_gilt_relativ_zur_datei() {
        let text = "[database]\npath = \"daten/garwerk.db\"";
        let c = from(text, "/etc/garwerk/garwerk.toml", &[]).unwrap();
        assert_eq!(c.db_path, PathBuf::from("/etc/garwerk/daten/garwerk.db"));
        // Datei im aktuellen Verzeichnis: Pfad bleibt wie er ist
        let c = from(text, "garwerk.toml", &[]).unwrap();
        assert_eq!(c.db_path, PathBuf::from("daten/garwerk.db"));
    }

    #[test]
    fn absoluter_db_pfad_bleibt() {
        let text = "[database]\npath = \"/var/lib/garwerk/garwerk.db\"";
        let c = from(text, "/etc/garwerk/garwerk.toml", &[]).unwrap();
        assert_eq!(c.db_path, PathBuf::from("/var/lib/garwerk/garwerk.db"));
    }

    #[test]
    fn leerer_db_pfad_wird_abgelehnt() {
        let err = from("[database]\npath = \"\"", "g.toml", &[]).unwrap_err();
        assert!(matches!(err, ConfigError::EmptyDbPath));
    }

    #[test]
    fn tippfehler_werden_abgelehnt() {
        for text in [
            "[server]\nlisen = \"0.0.0.0:8080\"",
            "[servr]\nlisten = \"0.0.0.0:8080\"",
            "[server]\nlisten = \"kein-port\"",
            "[server]\naccept_sim_time = \"ja\"",
        ] {
            let err = from(text, "g.toml", &[]).unwrap_err();
            assert!(matches!(err, ConfigError::Parse { .. }), "{text}: {err}");
        }
    }

    #[test]
    fn log_level() {
        for ok in [
            "info",
            "DEBUG",
            "warn",
            "off",
            "info,sqlx=warn",
            "garwerk=debug",
        ] {
            let text = format!("[log]\nlevel = \"{ok}\"");
            assert!(from(&text, "g.toml", &[]).is_ok(), "{ok}");
        }
        for bad in ["infoo", "", "info,debugg", "info,sqlx=laut"] {
            let text = format!("[log]\nlevel = \"{bad}\"");
            let err = from(&text, "g.toml", &[]).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidLogLevel(_)),
                "{bad}: {err}"
            );
        }
    }

    #[test]
    fn angegebene_datei_muss_existieren() {
        let c = cli(&["-c", "/gibt/es/nicht/garwerk.toml"]);
        assert!(matches!(
            ServerConfig::load(&c).unwrap_err(),
            ConfigError::Read { .. }
        ));
    }

    #[test]
    fn kommandozeile_ohne_angaben_ueberschreibt_nichts() {
        let c = cli(&[]);
        assert_eq!(c.listen, None);
        assert_eq!(c.db, None);
        assert_eq!(c.config, None);
        assert!(!c.accept_sim_time);
        assert!(Cli::try_parse_from(["garwerk", "--listen", "kein-port"]).is_err());
    }
}
