//! Server-Konfiguration: Listen-Adresse, Datenbankpfad, Kalibrierung je Spindel.
//!
//! Aktueller Stand: nur die Kommandozeile. Die TOML-Datei folgt, sobald es mehr
//! einzustellen gibt (Spindeln, Kalibrierung).

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::Parser;

/// Kommandozeile des Servers.
#[derive(Debug, Clone, Parser)]
#[command(
    name = "garwerk",
    about = "Gärwerk-Server: empfängt iSpindel-Messwerte"
)]
pub struct Cli {
    /// Adresse und Port, auf denen der Server lauscht.
    /// `0.0.0.0` = alle Netzwerkschnittstellen (nötig, damit eine echte Spindel
    /// im WLAN ihn erreicht); `127.0.0.1` = nur dieser Rechner.
    #[arg(short, long, default_value = "0.0.0.0:8080")]
    pub listen: SocketAddr,
    /// `sim_time` aus den Paketen als Zeitstempel übernehmen, statt der
    /// Empfangszeit. Nur für den Simulator im Zeitraffer; echte Spindeln senden
    /// kein `sim_time`.
    #[arg(long)]
    pub accept_sim_time: bool,
    /// SQLite-Datenbankdatei; wird angelegt, falls sie fehlt.
    #[arg(long, default_value = "garwerk.db")]
    pub db: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_und_override() {
        assert_eq!(
            Cli::parse_from(["garwerk"]).listen,
            "0.0.0.0:8080".parse().unwrap()
        );
        assert_eq!(
            Cli::parse_from(["garwerk", "--listen", "127.0.0.1:9000"]).listen,
            "127.0.0.1:9000".parse().unwrap()
        );
        assert!(Cli::try_parse_from(["garwerk", "--listen", "kein-port"]).is_err());
    }

    #[test]
    fn sim_time_standardmaessig_aus() {
        assert!(!Cli::parse_from(["garwerk"]).accept_sim_time);
        assert!(Cli::parse_from(["garwerk", "--accept-sim-time"]).accept_sim_time);
    }

    #[test]
    fn datenbankpfad() {
        assert_eq!(Cli::parse_from(["garwerk"]).db, PathBuf::from("garwerk.db"));
        assert_eq!(
            Cli::parse_from(["garwerk", "--db", "/var/lib/garwerk/sim.db"]).db,
            PathBuf::from("/var/lib/garwerk/sim.db")
        );
    }
}
