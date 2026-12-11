//! Gärbericht als PDF, mit Typst als Bibliothek erzeugt (reines Rust, kein
//! Browser, keine Installation auf dem Pi). Vorlage: `bericht.typ`.
//!
//! Zwischenbericht und Endbericht sind dieselbe Vorlage: Ein Zwischenbericht ist
//! der Stand aller Messungen bis jetzt, mit vorläufigem rechten Rand.
//! Ziel ist **eine Seite**; ein Test sichert das ab.

use chrono::{DateTime, Utc};
use typst::foundations::{Bytes, Dict, IntoValue, Value};
use typst_as_lib::{TypstEngine, TypstTemplateMainFile};
use typst_layout::PagedDocument;

use crate::charts;
use crate::display::{BatchView, date_time};

const TEMPLATE: &str = include_str!("bericht.typ");

#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("Bericht-Vorlage: {0}")]
    Template(String),
    #[error("PDF erzeugen: {0}")]
    Pdf(String),
}

/// Einmal anlegen (lädt die Schriften), dann für jeden Bericht wiederverwenden.
pub struct Report {
    engine: TypstEngine<TypstTemplateMainFile>,
}

impl std::fmt::Debug for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Report")
    }
}

impl Default for Report {
    fn default() -> Self {
        Self::new()
    }
}

impl Report {
    pub fn new() -> Self {
        let engine = TypstEngine::builder()
            .main_file(TEMPLATE)
            // Schriften aus typst-assets, im Programm eingebettet
            .fonts(typst_assets::fonts())
            .build();
        Self { engine }
    }

    /// Der Bericht als PDF. `spindle` ist der Name der Spindel für die Kopfzeile.
    pub fn pdf(
        &self,
        view: &BatchView,
        spindle: &str,
        created: DateTime<Utc>,
    ) -> Result<Vec<u8>, ReportError> {
        let doc = self.document(view, spindle, created)?;
        typst_pdf::pdf(&doc, &Default::default()).map_err(|e| ReportError::Pdf(format!("{e:?}")))
    }

    /// Gesetztes Dokument (für Tests: Seitenzahl).
    pub fn document(
        &self,
        view: &BatchView,
        spindle: &str,
        created: DateTime<Utc>,
    ) -> Result<PagedDocument, ReportError> {
        self.engine
            .compile_with_input(inputs(view, spindle, created))
            .output
            .map_err(|e| ReportError::Template(e.to_string()))
    }
}

fn inputs(view: &BatchView, spindle: &str, created: DateTime<Utc>) -> Dict {
    let mut d = Dict::new();
    let mut put = |key: &str, value: Value| {
        d.insert(key.into(), value);
    };
    put("name", view.batch.name.clone().into_value());
    put("subtitle", view.subtitle(spindle).into_value());
    put("notice", view.notice().unwrap_or_default().into_value());
    put("end_note", view.end_note().unwrap_or_default().into_value());
    let tiles: Vec<Value> = view
        .tiles()
        .into_iter()
        .map(|t| {
            let mut tile = Dict::new();
            tile.insert("label".into(), t.label.into_value());
            tile.insert("value".into(), t.value.into_value());
            tile.insert("unit".into(), t.unit.into_value());
            tile.insert("note".into(), t.note.into_value());
            Value::Dict(tile)
        })
        .collect();
    put("tiles", tiles.into_value());
    let charts: Vec<Value> = if view.summary().is_some() {
        view.charts()
            .into_iter()
            .map(|c| {
                let mut chart = Dict::new();
                chart.insert("title".into(), c.title.into_value());
                let svg = charts::render(&c.chart, &charts::PDF);
                chart.insert("svg".into(), Bytes::new(svg.into_bytes()).into_value());
                Value::Dict(chart)
            })
            .collect()
    } else {
        Vec::new()
    };
    put("charts", charts.into_value());
    put("legend", view.legend().into_value());
    let counts = view
        .summary()
        .map(|s| {
            format!(
                " · {} Messungen, davon {} als Ausreißer verworfen",
                s.measurement_count, s.rejected_count
            )
        })
        .unwrap_or_default();
    put(
        "footer",
        format!("Gärwerk · erstellt {}{counts}", date_time(created)).into_value(),
    );
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_processing_params;
    use crate::ingest::Measurement;
    use crate::processing::{Evaluation, evaluate};
    use crate::storage::Batch;
    use chrono::TimeDelta;
    use garwerk_core::payload::{DeviceId, IspindelPayload, TempUnit};
    use garwerk_core::units::GravityUnit;

    fn start() -> DateTime<Utc> {
        "2026-12-01T10:00:00Z".parse().unwrap()
    }

    /// Gärung über `days` Tage, alle 15 min, mit etwas Rauschen
    fn measurements(days: i64) -> Vec<Measurement> {
        (0..days * 96)
            .map(|i| {
                let d = i as f64 / 96.0;
                let gravity =
                    3.0 + 9.0 / (1.0 + (1.2 * (d - 3.0)).exp()) + 0.1 * (i as f64 * 1.7).sin();
                let p = IspindelPayload {
                    name: "Spindel".into(),
                    id: DeviceId::Number(1),
                    token: None,
                    angle_deg: 40.0,
                    temperature: 14.0 + 0.3 * (d * 6.0).sin(),
                    temp_units: TempUnit::Celsius,
                    battery_v: 3.95,
                    gravity,
                    interval_s: 900,
                    rssi_dbm: -60,
                    sim_time: None,
                };
                Measurement::new(p, start() + TimeDelta::minutes(15 * i), false)
            })
            .collect()
    }

    fn batch(name: &str, ended: Option<DateTime<Utc>>) -> Batch {
        Batch {
            id: 1,
            spindle_id: "1".into(),
            name: name.into(),
            started_at: start(),
            ended_at: ended,
            og_plato: Some(12.1),
        }
    }

    fn pages(report: &Report, batch: &Batch, e: &Evaluation, now: DateTime<Utc>) -> usize {
        let view = BatchView {
            batch,
            evaluation: e,
            interval: Some(TimeDelta::minutes(15)),
            now,
            provisional_hours: 12.0,
            as_of_day: None,
        };
        report
            .document(&view, "Spindel", now)
            .unwrap()
            .pages()
            .len()
    }

    #[test]
    fn bericht_passt_auf_eine_seite() {
        let report = Report::new();
        let params = default_processing_params();
        for days in [1, 4, 21] {
            let e = evaluate(&measurements(days), GravityUnit::Plato, Some(12.1), &params);
            let end = start() + TimeDelta::days(days);
            // Zwischenbericht (läuft, Spindel meldet sich nicht: mit Hinweis) und Endbericht
            let running = batch("Pils", None);
            assert_eq!(
                pages(&report, &running, &e, end + TimeDelta::hours(5)),
                1,
                "{days} d laufend"
            );
            let ended = batch(
                "Ein ziemlich langer Sudname: Dunkles Weizen mit Kandis, Tank 3 (zweiter Versuch)",
                Some(end),
            );
            assert_eq!(pages(&report, &ended, &e, end), 1, "{days} d beendet");
            if days == 21 {
                // längster Fall mit Hinweis „Extrakt war vor dem Abfüllen stabil“
                let view = BatchView {
                    batch: &ended,
                    evaluation: &e,
                    interval: Some(TimeDelta::minutes(15)),
                    now: end,
                    provisional_hours: 12.0,
                    as_of_day: None,
                };
                assert!(view.end_note().is_some());
            }
        }
    }

    #[test]
    fn pdf_ohne_messungen() {
        let report = Report::new();
        let e = Evaluation::from_points(Vec::new(), None);
        let b = batch("Leer", None);
        let view = BatchView {
            batch: &b,
            evaluation: &e,
            interval: None,
            now: start(),
            provisional_hours: 12.0,
            as_of_day: None,
        };
        let pdf = report.pdf(&view, "Spindel", start()).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }
}
