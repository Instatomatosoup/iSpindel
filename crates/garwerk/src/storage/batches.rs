//! Sude: eine Spindel in einem Zeitraum (Migration `0002_batches.sql`).
//!
//! Regeln, geprüft beim Anlegen und Beenden:
//! - Höchstens ein laufender Sud pro Spindel.
//! - Sude derselben Spindel überlappen sich nicht. Aneinandergrenzen ist erlaubt
//!   (Ende des alten = Beginn des neuen).
//! - Ende liegt nach dem Beginn.
//!
//! Zu einem Sud gehören alle Messungen seiner Spindel mit
//! `started_at <= timestamp <= ended_at` (bzw. ohne Ende, solange er läuft).

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use super::{Storage, StorageError, format_timestamp, measurement_from_row, parse_timestamp};
use crate::ingest::Measurement;

/// Spätester darstellbarer Zeitpunkt im Textformat der Datenbank; steht für
/// „läuft noch“ bei Zeitraum-Vergleichen.
const OPEN_END: &str = "9999-12-31T23:59:59.999Z";

/// Ein Sud, wie gespeichert.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Batch {
    pub id: i64,
    pub spindle_id: String,
    pub name: String,
    pub started_at: DateTime<Utc>,
    /// `None` = läuft noch
    pub ended_at: Option<DateTime<Utc>>,
    /// Stammwürze per Handmessung (Refraktometer, Aräometer), falls eingetragen
    pub og_plato: Option<f64>,
}

impl Batch {
    pub fn is_running(&self) -> bool {
        self.ended_at.is_none()
    }
}

/// Angaben zum Anlegen eines Suds.
#[derive(Debug, Clone, PartialEq)]
pub struct NewBatch {
    pub spindle_id: String,
    pub name: String,
    pub started_at: DateTime<Utc>,
    pub og_plato: Option<f64>,
}

/// Verletzte Sud-Regel. Fehler der Eingabe, nicht der Datenbank.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum BatchError {
    #[error("Sud #{0} gibt es nicht")]
    NotFound(i64),
    #[error("Spindel {spindle_id} hat schon einen laufenden Sud: #{id} „{name}“")]
    AlreadyRunning {
        spindle_id: String,
        id: i64,
        name: String,
    },
    #[error("überschneidet sich mit Sud #{id} „{name}“ derselben Spindel")]
    Overlaps { id: i64, name: String },
    #[error("Sud #{0} ist schon beendet")]
    AlreadyEnded(i64),
    #[error("Ende {ended_at} liegt nicht nach dem Beginn {started_at}")]
    EndNotAfterStart {
        started_at: DateTime<Utc>,
        ended_at: DateTime<Utc>,
    },
    #[error("Name darf nicht leer sein")]
    EmptyName,
    #[error("Spindel-ID darf nicht leer sein")]
    EmptySpindleId,
    #[error("Stammwürze muss zwischen 0 und 40 °P liegen, war {0}")]
    InvalidOg(f64),
}

impl Storage {
    /// Legt einen laufenden Sud an.
    pub async fn create_batch(&self, new: &NewBatch) -> Result<Batch, StorageError> {
        if new.name.trim().is_empty() {
            return Err(BatchError::EmptyName.into());
        }
        if new.spindle_id.trim().is_empty() {
            return Err(BatchError::EmptySpindleId.into());
        }
        if let Some(og) = new.og_plato
            && !(og.is_finite() && og > 0.0 && og <= 40.0)
        {
            return Err(BatchError::InvalidOg(og).into());
        }

        let mut tx = self.pool.begin().await?;
        if let Some(open) =
            sqlx::query("SELECT id, name FROM batches WHERE spindle_id = ? AND ended_at IS NULL")
                .bind(&new.spindle_id)
                .fetch_optional(&mut *tx)
                .await?
        {
            return Err(BatchError::AlreadyRunning {
                spindle_id: new.spindle_id.clone(),
                id: open.try_get("id")?,
                name: open.try_get("name")?,
            }
            .into());
        }
        // Ein beendeter Sud, der nach dem neuen Beginn endet, überschneidet sich
        if let Some(clash) = sqlx::query(
            "SELECT id, name FROM batches WHERE spindle_id = ? AND ended_at > ? \
             ORDER BY started_at LIMIT 1",
        )
        .bind(&new.spindle_id)
        .bind(format_timestamp(new.started_at))
        .fetch_optional(&mut *tx)
        .await?
        {
            return Err(BatchError::Overlaps {
                id: clash.try_get("id")?,
                name: clash.try_get("name")?,
            }
            .into());
        }
        let id = sqlx::query(
            "INSERT INTO batches (spindle_id, name, started_at, og_plato) VALUES (?, ?, ?, ?)",
        )
        .bind(&new.spindle_id)
        .bind(new.name.trim())
        .bind(format_timestamp(new.started_at))
        .bind(new.og_plato)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
        tx.commit().await?;
        self.batch(id).await?.ok_or(BatchError::NotFound(id).into())
    }

    /// Beendet einen laufenden Sud.
    pub async fn end_batch(&self, id: i64, ended_at: DateTime<Utc>) -> Result<Batch, StorageError> {
        let batch = self.batch(id).await?.ok_or(BatchError::NotFound(id))?;
        if !batch.is_running() {
            return Err(BatchError::AlreadyEnded(id).into());
        }
        if ended_at <= batch.started_at {
            return Err(BatchError::EndNotAfterStart {
                started_at: batch.started_at,
                ended_at,
            }
            .into());
        }
        sqlx::query("UPDATE batches SET ended_at = ? WHERE id = ? AND ended_at IS NULL")
            .bind(format_timestamp(ended_at))
            .bind(id)
            .execute(&self.pool)
            .await?;
        self.batch(id).await?.ok_or(BatchError::NotFound(id).into())
    }

    pub async fn batch(&self, id: i64) -> Result<Option<Batch>, StorageError> {
        let row = sqlx::query("SELECT * FROM batches WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(batch_from_row).transpose()
    }

    /// Alle Sude, der neueste zuerst.
    pub async fn batches(&self) -> Result<Vec<Batch>, StorageError> {
        let rows = sqlx::query("SELECT * FROM batches ORDER BY started_at DESC, id DESC")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(batch_from_row).collect()
    }

    /// Alle Messungen eines Suds, zeitlich sortiert.
    pub async fn batch_measurements(
        &self,
        batch: &Batch,
    ) -> Result<Vec<Measurement>, StorageError> {
        let end = batch
            .ended_at
            .map(format_timestamp)
            .unwrap_or_else(|| OPEN_END.to_owned());
        let rows = sqlx::query(
            "SELECT id, timestamp, timestamp_source, raw_json FROM measurements
             WHERE spindle_id = ? AND timestamp >= ? AND timestamp <= ?
             ORDER BY timestamp, id",
        )
        .bind(&batch.spindle_id)
        .bind(format_timestamp(batch.started_at))
        .bind(end)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(measurement_from_row).collect()
    }
}

fn batch_from_row(row: &SqliteRow) -> Result<Batch, StorageError> {
    let id: i64 = row.try_get("id")?;
    let started: String = row.try_get("started_at")?;
    let ended: Option<String> = row.try_get("ended_at")?;
    Ok(Batch {
        id,
        spindle_id: row.try_get("spindle_id")?,
        name: row.try_get("name")?,
        started_at: parse_timestamp(id, &started)?,
        ended_at: ended.map(|t| parse_timestamp(id, &t)).transpose()?,
        og_plato: row.try_get("og_plato")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use garwerk_core::payload::{DeviceId, IspindelPayload, TempUnit};

    fn at(t: &str) -> DateTime<Utc> {
        t.parse().unwrap()
    }

    fn new(spindle: &str, name: &str, start: &str) -> NewBatch {
        NewBatch {
            spindle_id: spindle.into(),
            name: name.into(),
            started_at: at(start),
            og_plato: Some(11.5),
        }
    }

    async fn store(s: &Storage, id: u32, t: &str) {
        let p = IspindelPayload {
            name: "S".into(),
            id: DeviceId::Number(id),
            token: None,
            angle_deg: 48.0,
            temperature: 18.0,
            temp_units: TempUnit::Celsius,
            battery_v: 4.0,
            gravity: 11.0,
            interval_s: 900,
            rssi_dbm: -70,
            sim_time: None,
        };
        let raw = serde_json::to_string(&p).unwrap();
        s.insert(&Measurement::new(p, at(t), false), &raw)
            .await
            .unwrap();
    }

    fn batch_error(e: StorageError) -> BatchError {
        match e {
            StorageError::Batch(b) => b,
            other => panic!("erwartet Sud-Fehler, war {other}"),
        }
    }

    #[tokio::test]
    async fn anlegen_beenden_auflisten() {
        let s = Storage::open_in_memory().await.unwrap();
        let b = s
            .create_batch(&new("1001", "Altbier 1", "2026-12-01T10:00:00Z"))
            .await
            .unwrap();
        assert_eq!(b.id, 1);
        assert!(b.is_running());
        assert_eq!(b.og_plato, Some(11.5));

        let b = s.end_batch(1, at("2026-12-09T10:00:00Z")).await.unwrap();
        assert_eq!(b.ended_at, Some(at("2026-12-09T10:00:00Z")));
        s.create_batch(&new("1001", "Altbier 2", "2026-12-09T10:00:00Z"))
            .await
            .unwrap();
        let names: Vec<String> = s
            .batches()
            .await
            .unwrap()
            .into_iter()
            .map(|b| b.name)
            .collect();
        assert_eq!(names, ["Altbier 2", "Altbier 1"]);
    }

    #[tokio::test]
    async fn nur_ein_laufender_sud_pro_spindel() {
        let s = Storage::open_in_memory().await.unwrap();
        s.create_batch(&new("1001", "A", "2026-12-01T10:00:00Z"))
            .await
            .unwrap();
        let err = s
            .create_batch(&new("1001", "B", "2026-12-05T10:00:00Z"))
            .await
            .unwrap_err();
        assert!(matches!(
            batch_error(err),
            BatchError::AlreadyRunning { id: 1, .. }
        ));
        // andere Spindel geht
        s.create_batch(&new("1002", "C", "2026-12-05T10:00:00Z"))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn keine_ueberschneidung_mit_beendetem_sud() {
        let s = Storage::open_in_memory().await.unwrap();
        s.create_batch(&new("1001", "A", "2026-12-01T10:00:00Z"))
            .await
            .unwrap();
        s.end_batch(1, at("2026-12-09T10:00:00Z")).await.unwrap();
        let err = s
            .create_batch(&new("1001", "B", "2026-12-08T10:00:00Z"))
            .await
            .unwrap_err();
        assert!(matches!(
            batch_error(err),
            BatchError::Overlaps { id: 1, .. }
        ));
    }

    #[tokio::test]
    async fn ungueltige_eingaben() {
        let s = Storage::open_in_memory().await.unwrap();
        let mut b = new("1001", " ", "2026-12-01T10:00:00Z");
        assert_eq!(
            batch_error(s.create_batch(&b).await.unwrap_err()),
            BatchError::EmptyName
        );
        b.name = "A".into();
        b.og_plato = Some(-1.0);
        assert!(matches!(
            batch_error(s.create_batch(&b).await.unwrap_err()),
            BatchError::InvalidOg(_)
        ));
        b.og_plato = None;
        s.create_batch(&b).await.unwrap();
        assert!(matches!(
            batch_error(
                s.end_batch(1, at("2026-12-01T10:00:00Z"))
                    .await
                    .unwrap_err()
            ),
            BatchError::EndNotAfterStart { .. }
        ));
        s.end_batch(1, at("2026-12-02T10:00:00Z")).await.unwrap();
        assert_eq!(
            batch_error(
                s.end_batch(1, at("2026-12-03T10:00:00Z"))
                    .await
                    .unwrap_err()
            ),
            BatchError::AlreadyEnded(1)
        );
        assert_eq!(
            batch_error(
                s.end_batch(99, at("2026-12-03T10:00:00Z"))
                    .await
                    .unwrap_err()
            ),
            BatchError::NotFound(99)
        );
    }

    #[tokio::test]
    async fn messungen_eines_suds() {
        let s = Storage::open_in_memory().await.unwrap();
        store(&s, 1001, "2026-11-30T10:00:00Z").await; // davor
        store(&s, 1001, "2026-12-01T10:00:00Z").await; // Beginn, gehört dazu
        store(&s, 1002, "2026-12-02T10:00:00Z").await; // andere Spindel
        store(&s, 1001, "2026-12-03T10:00:00Z").await;
        store(&s, 1001, "2026-12-20T10:00:00Z").await; // nach dem Ende

        let b = s
            .create_batch(&new("1001", "A", "2026-12-01T10:00:00Z"))
            .await
            .unwrap();
        // laufend: alles ab Beginn
        assert_eq!(s.batch_measurements(&b).await.unwrap().len(), 3);
        let b = s.end_batch(b.id, at("2026-12-10T10:00:00Z")).await.unwrap();
        let times: Vec<_> = s
            .batch_measurements(&b)
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.timestamp)
            .collect();
        assert_eq!(
            times,
            [at("2026-12-01T10:00:00Z"), at("2026-12-03T10:00:00Z")]
        );
    }
}
