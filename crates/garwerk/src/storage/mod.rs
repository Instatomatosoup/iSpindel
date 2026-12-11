//! Speicherung: SQLite über sqlx. Migrationen in `crates/garwerk/migrations/`,
//! beim Kompilieren eingebettet und beim Öffnen automatisch angewendet.
//!
//! Gespeichert werden **Rohdaten**, so wie sie ankommen. Filter, Kalibrierung und
//! Sude kommen später und ändern an der Tabelle `measurements` nichts. Ein Sud ist
//! dann einfach Spindel + Zeitraum, siehe [`Storage::between`].
//!
//! Abfragen sind normale sqlx-Abfragen (keine `query!`-Makros): die bräuchten beim
//! Bauen eine Datenbank, was das Cross-Compile für den Pi verkompliziert. Abgesichert
//! werden die Abfragen durch Tests gegen eine In-Memory-Datenbank.
//!
//! Zeitstempel werden als Text in fester Breite gespeichert
//! (`2026-12-08T17:32:11.000Z`): sortierbar und mit `sqlite3` direkt lesbar.

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use garwerk_core::payload::IspindelPayload;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow};
use sqlx::{Row, SqlitePool};

use crate::ingest::{Measurement, TimestampSource};

mod batches;
pub use batches::{Batch, BatchError, NewBatch};

/// Fehler beim Zugriff auf die Datenbank.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("Datenbank: {0}")]
    Db(#[from] sqlx::Error),
    #[error("Datenbank-Migration: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("gespeicherter Eintrag #{id} ist unlesbar: {reason}")]
    Corrupt { id: i64, reason: String },
    /// Eingabe verletzt eine Sud-Regel (kein Datenbankfehler)
    #[error(transparent)]
    Batch(#[from] BatchError),
}

/// Zugriff auf die Datenbank. Günstig zu klonen (gemeinsamer Verbindungspool).
#[derive(Debug, Clone)]
pub struct Storage {
    pool: SqlitePool,
}

impl Storage {
    /// Öffnet (oder erstellt) die Datenbankdatei und bringt das Schema auf Stand.
    pub async fn open(path: &Path) -> Result<Self, StorageError> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            // WAL: Lesen (Dashboard) blockiert das Schreiben (Ingest) nicht
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;
        Self::migrate(pool).await
    }

    /// Leere Datenbank im Arbeitsspeicher, für Tests.
    pub async fn open_in_memory() -> Result<Self, StorageError> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
        // Genau eine Verbindung, die nie geschlossen wird: jede neue Verbindung
        // hätte sonst ihre eigene, leere In-Memory-Datenbank
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await?;
        Self::migrate(pool).await
    }

    async fn migrate(pool: SqlitePool) -> Result<Self, StorageError> {
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }

    /// Speichert eine Messung, `raw_json` ist das Paket im Original. Liefert die neue ID.
    pub async fn insert(&self, m: &Measurement, raw_json: &str) -> Result<i64, StorageError> {
        let p = &m.payload;
        let result = sqlx::query(
            "INSERT INTO measurements (
                timestamp, timestamp_source, spindle_id, spindle_name, angle_deg,
                temperature_c, gravity, battery_v, rssi_dbm, interval_s, raw_json
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(format_timestamp(m.timestamp))
        .bind(source_to_db(m.source))
        .bind(p.id.to_string())
        .bind(&p.name)
        .bind(p.angle_deg)
        .bind(p.temperature_c())
        .bind(p.gravity)
        .bind(p.battery_v)
        .bind(p.rssi_dbm)
        .bind(i64::from(p.interval_s))
        .bind(raw_json)
        .execute(&self.pool)
        .await?;
        Ok(result.last_insert_rowid())
    }

    /// Schließt alle Verbindungen (beim Beenden des Servers). Danach schlägt jeder
    /// Zugriff fehl.
    pub async fn close(&self) {
        self.pool.close().await;
    }

    /// Anzahl aller gespeicherten Messungen.
    pub async fn count(&self) -> Result<i64, StorageError> {
        Ok(sqlx::query_scalar("SELECT COUNT(*) FROM measurements")
            .fetch_one(&self.pool)
            .await?)
    }

    /// Alle Messungen einer Spindel mit `from <= timestamp <= to`, zeitlich sortiert.
    pub async fn between(
        &self,
        spindle_id: &str,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<Measurement>, StorageError> {
        let rows = sqlx::query(
            "SELECT id, timestamp, timestamp_source, raw_json FROM measurements
             WHERE spindle_id = ? AND timestamp >= ? AND timestamp <= ?
             ORDER BY timestamp, id",
        )
        .bind(spindle_id)
        .bind(format_timestamp(from))
        .bind(format_timestamp(to))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(measurement_from_row).collect()
    }
}

/// Eine Spindel, die schon gesendet hat (für die Auswahl beim Sud anlegen).
#[derive(Debug, Clone, PartialEq)]
pub struct SpindleSeen {
    pub spindle_id: String,
    /// Name aus der letzten Messung
    pub name: String,
    pub last_seen: DateTime<Utc>,
    pub battery_v: f64,
}

impl Storage {
    /// Alle Spindeln, die je gesendet haben, zuletzt gehörte zuerst.
    pub async fn spindles(&self) -> Result<Vec<SpindleSeen>, StorageError> {
        // SQLite: Bei genau einem MAX() stammen die übrigen Spalten aus der Zeile
        // mit dem Maximum, also Name und Akku der letzten Messung
        let rows = sqlx::query(
            "SELECT spindle_id, spindle_name, MAX(timestamp) AS last_seen, battery_v
             FROM measurements GROUP BY spindle_id ORDER BY last_seen DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                let last_seen: String = row.try_get("last_seen")?;
                Ok(SpindleSeen {
                    spindle_id: row.try_get("spindle_id")?,
                    name: row.try_get("spindle_name")?,
                    last_seen: parse_timestamp(0, &last_seen)?,
                    battery_v: row.try_get("battery_v")?,
                })
            })
            .collect()
    }

    /// Letzte Messung einer Spindel bis `until` (z. B. für ihr Sendeintervall).
    pub async fn last_measurement(
        &self,
        spindle_id: &str,
        until: DateTime<Utc>,
    ) -> Result<Option<Measurement>, StorageError> {
        let row = sqlx::query(
            "SELECT id, timestamp, timestamp_source, raw_json FROM measurements
             WHERE spindle_id = ? AND timestamp <= ? ORDER BY timestamp DESC, id DESC LIMIT 1",
        )
        .bind(spindle_id)
        .bind(format_timestamp(until))
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(measurement_from_row).transpose()
    }
}

/// Liest eine Messung zurück: Zeitstempel aus der Tabelle, Paket aus dem Original-JSON.
fn measurement_from_row(row: &SqliteRow) -> Result<Measurement, StorageError> {
    let id: i64 = row.try_get("id")?;
    let corrupt = |reason: String| StorageError::Corrupt { id, reason };

    let timestamp: String = row.try_get("timestamp")?;
    let timestamp = parse_timestamp(id, &timestamp)?;
    let source: String = row.try_get("timestamp_source")?;
    let source = source_from_db(&source).ok_or_else(|| corrupt(format!("Quelle „{source}“")))?;
    let raw: String = row.try_get("raw_json")?;
    let payload: IspindelPayload =
        serde_json::from_str(&raw).map_err(|e| corrupt(format!("raw_json: {e}")))?;

    Ok(Measurement {
        timestamp,
        source,
        payload,
    })
}

/// Zeitstempel aus der Datenbank; `id` nur für die Fehlermeldung.
fn parse_timestamp(id: i64, text: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| StorageError::Corrupt {
            id,
            reason: format!("Zeitstempel „{text}“: {e}"),
        })
}

/// UTC, Millisekunden, feste Breite: `2026-12-08T17:32:11.000Z`
fn format_timestamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn source_to_db(source: TimestampSource) -> &'static str {
    match source {
        TimestampSource::Received => "received",
        TimestampSource::SimTime => "sim_time",
    }
}

fn source_from_db(text: &str) -> Option<TimestampSource> {
    match text {
        "received" => Some(TimestampSource::Received),
        "sim_time" => Some(TimestampSource::SimTime),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garwerk_core::payload::{DeviceId, TempUnit};

    fn at(t: &str) -> DateTime<Utc> {
        t.parse().unwrap()
    }

    fn payload(id: u32, gravity: f64) -> IspindelPayload {
        IspindelPayload {
            name: format!("Spindel{id}"),
            id: DeviceId::Number(id),
            token: None,
            angle_deg: 48.3,
            temperature: 14.0625,
            temp_units: TempUnit::Celsius,
            battery_v: 4.05,
            gravity,
            interval_s: 900,
            rssi_dbm: -71,
            sim_time: None,
        }
    }

    async fn store(s: &Storage, id: u32, gravity: f64, t: &str) {
        let p = payload(id, gravity);
        let raw = serde_json::to_string(&p).unwrap();
        s.insert(&Measurement::new(p, at(t), false), &raw)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn speichern_und_zuruecklesen() {
        let s = Storage::open_in_memory().await.unwrap();
        let p = payload(1002, 12.41);
        let raw = serde_json::to_string(&p).unwrap();
        let m = Measurement::new(p, at("2026-12-08T17:32:11.123Z"), false);
        let id = s.insert(&m, &raw).await.unwrap();
        assert_eq!(id, 1);
        assert_eq!(s.count().await.unwrap(), 1);

        let back = s
            .between(
                "1002",
                at("2026-12-08T00:00:00Z"),
                at("2026-12-09T00:00:00Z"),
            )
            .await
            .unwrap();
        assert_eq!(back, vec![m]);
    }

    #[tokio::test]
    async fn abfrage_nach_spindel_und_zeitraum_sortiert() {
        let s = Storage::open_in_memory().await.unwrap();
        // absichtlich nicht in zeitlicher Reihenfolge gespeichert
        store(&s, 1, 11.0, "2026-12-08T12:00:00Z").await;
        store(&s, 1, 12.0, "2026-12-08T10:00:00Z").await;
        store(&s, 2, 9.0, "2026-12-08T11:00:00Z").await;
        store(&s, 1, 10.0, "2026-12-09T10:00:00Z").await;

        let day = s
            .between("1", at("2026-12-08T00:00:00Z"), at("2026-12-08T23:59:59Z"))
            .await
            .unwrap();
        let gravities: Vec<f64> = day.iter().map(|m| m.payload.gravity).collect();
        assert_eq!(gravities, vec![12.0, 11.0]);
        assert_eq!(s.count().await.unwrap(), 4);
    }

    #[tokio::test]
    async fn grenzen_sind_eingeschlossen_auch_bei_millisekunden() {
        let s = Storage::open_in_memory().await.unwrap();
        store(&s, 1, 12.0, "2026-12-08T10:00:00Z").await;
        store(&s, 1, 11.9, "2026-12-08T10:00:00.500Z").await;
        store(&s, 1, 11.8, "2026-12-08T10:00:01Z").await;
        let hits = s
            .between(
                "1",
                at("2026-12-08T10:00:00Z"),
                at("2026-12-08T10:00:00.500Z"),
            )
            .await
            .unwrap();
        assert_eq!(hits.len(), 2);
    }

    #[tokio::test]
    async fn quelle_sim_time_bleibt_erhalten() {
        let s = Storage::open_in_memory().await.unwrap();
        let mut p = payload(1, 12.0);
        p.sim_time = Some(at("2027-01-20T15:36:00Z"));
        let raw = serde_json::to_string(&p).unwrap();
        s.insert(&Measurement::new(p, at("2026-12-08T17:00:00Z"), true), &raw)
            .await
            .unwrap();
        let back = s
            .between("1", at("2027-01-20T00:00:00Z"), at("2027-01-21T00:00:00Z"))
            .await
            .unwrap();
        assert_eq!(back[0].source, TimestampSource::SimTime);
        assert_eq!(back[0].timestamp, at("2027-01-20T15:36:00Z"));
    }

    #[tokio::test]
    async fn original_json_wird_unveraendert_gespeichert() {
        // GravityMon: Hex-ID und Zusatzfelder; raw_json behält alles
        let s = Storage::open_in_memory().await.unwrap();
        let raw = r#"{"name":"gravmon","ID":"2E6753","interval":900,"temperature":20.5,"temp_units":"C","gravity":1.005,"angle":45.34,"battery":3.67,"rssi":-12,"run-time":6}"#;
        let p: IspindelPayload = serde_json::from_str(raw).unwrap();
        s.insert(&Measurement::new(p, at("2026-12-08T17:00:00Z"), false), raw)
            .await
            .unwrap();
        let stored: String = sqlx::query_scalar("SELECT raw_json FROM measurements")
            .fetch_one(&s.pool)
            .await
            .unwrap();
        assert_eq!(stored, raw);
        let id: String = sqlx::query_scalar("SELECT spindle_id FROM measurements")
            .fetch_one(&s.pool)
            .await
            .unwrap();
        assert_eq!(id, "2E6753");
    }

    #[tokio::test]
    async fn datei_bleibt_nach_neuem_oeffnen_erhalten() {
        let dir = std::env::temp_dir().join(format!("garwerk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");
        let _ = std::fs::remove_file(&path);

        let s = Storage::open(&path).await.unwrap();
        store(&s, 1, 12.0, "2026-12-08T10:00:00Z").await;
        drop(s);
        // Zweites Öffnen: Migration läuft nicht doppelt, Daten sind noch da
        let s = Storage::open(&path).await.unwrap();
        assert_eq!(s.count().await.unwrap(), 1);
        drop(s);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn zeitstempel_feste_breite() {
        assert_eq!(
            format_timestamp(at("2026-12-08T17:32:11Z")),
            "2026-12-08T17:32:11.000Z"
        );
        assert_eq!(
            format_timestamp(at("2026-12-08T17:32:11.123456Z")),
            "2026-12-08T17:32:11.123Z"
        );
    }

    #[tokio::test]
    async fn gesehene_spindeln_und_letzte_messung() {
        let s = Storage::open_in_memory().await.unwrap();
        assert!(s.spindles().await.unwrap().is_empty());
        store(&s, 1, 11.0, "2026-12-08T10:00:00Z").await;
        store(&s, 2, 9.0, "2026-12-08T11:00:00Z").await;
        store(&s, 1, 10.5, "2026-12-08T12:00:00Z").await;
        let seen = s.spindles().await.unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].spindle_id, "1");
        assert_eq!(seen[0].name, "Spindel1");
        assert_eq!(seen[0].last_seen, at("2026-12-08T12:00:00Z"));
        assert_eq!(seen[1].spindle_id, "2");

        let last = s
            .last_measurement("1", at("2026-12-08T11:30:00Z"))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(last.payload.gravity, 11.0);
        assert!(
            s.last_measurement("3", at("2026-12-09T00:00:00Z"))
                .await
                .unwrap()
                .is_none()
        );
    }
}
