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
//! Vorlage: `crates/garwerk/garwerk.example.toml`. Spindeln mit Kalibrierung kommen
//! in Phase 2 dazu, wenn der Server sie auch verwendet.

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use clap::Parser;
use serde::Deserialize;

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

/// Fertige, geprüfte Server-Konfiguration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConfig {
    pub listen: SocketAddr,
    pub accept_sim_time: bool,
    pub db_path: PathBuf,
    /// Filter für das Logging: eine Stufe (`info`) oder Direktiven
    /// (`info,sqlx=warn`). `RUST_LOG` hat Vorrang.
    pub log_level: String,
    pub source: ConfigSource,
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
}

// ---- Dateiformat ----

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ConfigFile {
    server: ServerSection,
    database: DatabaseSection,
    log: LogSection,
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
        Ok(Self {
            listen: cli.listen.unwrap_or(file.server.listen),
            accept_sim_time: cli.accept_sim_time || file.server.accept_sim_time,
            db_path: cli.db.clone().unwrap_or(file.database.path),
            log_level: file.log.level,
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
