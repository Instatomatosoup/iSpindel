//! Verarbeitung: Kalman-Filter mit Ausreißer-Erkennung, Temperaturglättung,
//! abgeleitete Werte. Später: Gärende-Erkennung.
//!
//! Gefilterte Werte werden **nicht gespeichert**, sondern bei jeder Abfrage aus
//! den Rohdaten neu gerechnet (ein Sud von 3 Wochen sind ca. 2000 Messungen: ca.
//! 70 µs auf einem Apple M3, auf dem Pi wenige Millisekunden, dort noch nicht
//! gemessen; siehe `examples/filter_abstimmung.rs`). Bessere Einstellwerte gelten
//! damit sofort auch für alte Sude.
//!
//! # Zwei Sichten auf denselben Filter
//!
//! - **Vorwärts gefiltert** (`gravity_plato`, `rate_plato_per_day`): so, wie es zum
//!   jeweiligen Zeitpunkt live zu sehen war. Für die Zahlen „jetzt“ und den Stand an
//!   Tag n. Ändert sich nachträglich nicht.
//! - **Rückwärts geglättet** (`gravity_smoothed_plato`, `rate_smoothed_plato_per_day`):
//!   ruhige Kurve ohne Verzögerung, **für alle Diagramme** (live, Zwischenberichte,
//!   Endreport). Ein Zwischenbericht an Tag n ist die Auswertung aller Messungen bis
//!   Tag n. Am letzten Punkt sind beide Sichten gleich, die Zusammenfassung passt
//!   also immer zum rechten Ende der Kurve.
//!
//! Alle Einstellwerte kommen aus [`ProcessingParams`] (Server-Konfiguration
//! `[filter]`), keiner steht im Code.

pub mod kalman;

use chrono::{DateTime, Utc};
use garwerk_core::units::{GravityUnit, Plato, abv, apparent_attenuation};
use kalman::{FilterParams, Outcome, filter_and_smooth};
use serde::Serialize;

use crate::ingest::Measurement;

/// Alle Einstellwerte der Verarbeitung (Server-Konfiguration `[filter]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProcessingParams {
    pub gravity: FilterParams,
    /// Zeitkonstante der Temperaturglättung in Minuten; 0 = keine Glättung
    pub temperature_smoothing_minutes: f64,
}

/// Ein ausgewerteter Messpunkt.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Point {
    pub timestamp: DateTime<Utc>,
    /// Gesendeter Extrakt, in °P umgerechnet
    pub gravity_measured_plato: f64,
    /// Gefilterter Extrakt
    pub gravity_plato: f64,
    /// Unsicherheit des gefilterten Extrakts (Standardabweichung)
    pub gravity_sd_plato: f64,
    /// Abbaurate, positiv = Extrakt sinkt
    pub rate_plato_per_day: f64,
    /// Unsicherheit der Abbaurate (Standardabweichung)
    pub rate_sd_plato_per_day: f64,
    /// Rückwärts geglätteter Extrakt (für Diagramme)
    pub gravity_smoothed_plato: f64,
    /// Unsicherheit des geglätteten Extrakts
    pub gravity_smoothed_sd_plato: f64,
    /// Rückwärts geglättete Abbaurate (für Diagramme), positiv = Extrakt sinkt
    pub rate_smoothed_plato_per_day: f64,
    /// Unsicherheit der geglätteten Abbaurate; am rechten Rand am größten
    pub rate_smoothed_sd_plato_per_day: f64,
    pub outcome: Outcome,
    pub temperature_c: f64,
    pub temperature_smoothed_c: f64,
    pub angle_deg: f64,
    pub battery_v: f64,
    pub rssi_dbm: i32,
}

/// Woher die Stammwürze stammt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OgSource {
    /// Handmessung, beim Sud eingetragen
    Manual,
    /// Erste Messung der Spindel im Sud (ungenauer)
    FirstMeasurement,
}

/// Stand eines Suds nach der letzten Messung.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub measurement_count: usize,
    pub rejected_count: usize,
    pub restart_count: usize,
    pub first_timestamp: DateTime<Utc>,
    pub last_timestamp: DateTime<Utc>,
    pub og_plato: f64,
    pub og_source: OgSource,
    pub gravity_plato: f64,
    pub rate_plato_per_day: f64,
    /// Unsicherheit der aktuellen Abbaurate (Standardabweichung, °P/Tag)
    pub rate_sd_plato_per_day: f64,
    /// Scheinbarer Vergärungsgrad in Prozent
    pub apparent_attenuation_percent: Option<f64>,
    /// Alkohol in Vol.-% (Näherung)
    pub abv_percent: f64,
    pub temperature_c: f64,
    pub battery_v: f64,
    /// Streuung der angenommenen Messwerte um die gefilterte Kurve (°P). Richtwert
    /// für `measurement_sd_plato`, siehe README „Filter einstellen“.
    pub residual_sd_plato: Option<f64>,
}

/// Auswertung einer Messreihe.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evaluation {
    pub summary: Option<Summary>,
    pub points: Vec<Point>,
}

/// Wertet die Messungen eines Suds aus (zeitlich sortiert, wie aus der Datenbank).
///
/// - `unit`: Einheit, in der die Spindel `gravity` sendet
/// - `og_plato`: Stammwürze per Handmessung, falls eingetragen
pub fn evaluate(
    measurements: &[Measurement],
    unit: GravityUnit,
    og_plato: Option<f64>,
    params: &ProcessingParams,
) -> Evaluation {
    let samples: Vec<_> = measurements
        .iter()
        .map(|m| (m.timestamp, unit.to_plato(m.payload.gravity).value()))
        .collect();
    let smoothed = filter_and_smooth(params.gravity, &samples);
    let mut temperature = Smoother::new(params.temperature_smoothing_minutes);
    let points: Vec<Point> = measurements
        .iter()
        .zip(samples.iter().zip(&smoothed))
        .map(|(m, (&(_, measured), s))| {
            let p = &m.payload;
            let e = s.forward;
            Point {
                timestamp: m.timestamp,
                gravity_measured_plato: measured,
                gravity_plato: e.gravity_plato,
                gravity_sd_plato: e.gravity_sd_plato,
                rate_plato_per_day: e.rate_plato_per_day,
                rate_sd_plato_per_day: e.rate_sd_plato_per_day,
                gravity_smoothed_plato: s.gravity_plato,
                gravity_smoothed_sd_plato: s.gravity_sd_plato,
                rate_smoothed_plato_per_day: s.rate_plato_per_day,
                rate_smoothed_sd_plato_per_day: s.rate_sd_plato_per_day,
                outcome: e.outcome,
                temperature_c: p.temperature_c(),
                temperature_smoothed_c: temperature.update(m.timestamp, p.temperature_c()),
                angle_deg: p.angle_deg,
                battery_v: p.battery_v,
                rssi_dbm: p.rssi_dbm,
            }
        })
        .collect();
    Evaluation::from_points(points, og_plato)
}

impl Evaluation {
    /// Zusammenfassung zu fertigen Punkten (auch für Tests der Anzeige).
    pub fn from_points(points: Vec<Point>, og_plato: Option<f64>) -> Self {
        let summary = summarize(&points, og_plato);
        Self { summary, points }
    }
}

fn summarize(points: &[Point], og_manual: Option<f64>) -> Option<Summary> {
    let (first, last) = (points.first()?, points.last()?);
    let (og, og_source) = match og_manual {
        Some(og) => (og, OgSource::Manual),
        None => (first.gravity_plato, OgSource::FirstMeasurement),
    };
    let count = |o: Outcome| points.iter().filter(|p| p.outcome == o).count();
    Some(Summary {
        measurement_count: points.len(),
        rejected_count: count(Outcome::Rejected),
        restart_count: count(Outcome::Restart),
        first_timestamp: first.timestamp,
        last_timestamp: last.timestamp,
        og_plato: og,
        og_source,
        gravity_plato: last.gravity_plato,
        rate_plato_per_day: last.rate_plato_per_day,
        rate_sd_plato_per_day: last.rate_sd_plato_per_day,
        apparent_attenuation_percent: apparent_attenuation(Plato(og), Plato(last.gravity_plato))
            .map(|a| a * 100.0),
        abv_percent: abv(Plato(og), Plato(last.gravity_plato)),
        temperature_c: last.temperature_smoothed_c,
        battery_v: last.battery_v,
        residual_sd_plato: residual_sd(points),
    })
}

/// Streuung der angenommenen Messungen um die gefilterte Kurve.
fn residual_sd(points: &[Point]) -> Option<f64> {
    let residuals: Vec<f64> = points
        .iter()
        .filter(|p| p.outcome == Outcome::Accepted)
        .map(|p| p.gravity_measured_plato - p.gravity_plato)
        .collect();
    if residuals.len() < 2 {
        return None;
    }
    let n = residuals.len() as f64;
    let mean = residuals.iter().sum::<f64>() / n;
    Some((residuals.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt())
}

/// Exponentielle Glättung mit Zeitkonstante, für unregelmäßige Abstände.
#[derive(Debug, Clone)]
struct Smoother {
    tau_minutes: f64,
    state: Option<(DateTime<Utc>, f64)>,
}

impl Smoother {
    fn new(tau_minutes: f64) -> Self {
        Self {
            tau_minutes,
            state: None,
        }
    }

    fn update(&mut self, t: DateTime<Utc>, value: f64) -> f64 {
        let smoothed = match self.state {
            Some((last_t, last)) if self.tau_minutes > 0.0 => {
                let dt = ((t - last_t).num_milliseconds() as f64 / 60_000.0).max(0.0);
                let alpha = 1.0 - (-dt / self.tau_minutes).exp();
                last + alpha * (value - last)
            }
            _ => value,
        };
        self.state = Some((t, smoothed));
        smoothed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_processing_params;
    use chrono::TimeDelta;
    use garwerk_core::payload::{DeviceId, IspindelPayload, TempUnit};

    fn t(minutes: i64) -> DateTime<Utc> {
        "2026-12-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + TimeDelta::minutes(minutes)
    }

    fn m(minutes: i64, gravity: f64, temperature: f64) -> Measurement {
        let payload = IspindelPayload {
            name: "S".into(),
            id: DeviceId::Number(1),
            token: None,
            angle_deg: 40.0,
            temperature,
            temp_units: TempUnit::Celsius,
            battery_v: 4.0,
            gravity,
            interval_s: 900,
            rssi_dbm: -70,
            sim_time: None,
        };
        Measurement::new(payload, t(minutes), false)
    }

    #[test]
    fn leere_messreihe() {
        let e = evaluate(&[], GravityUnit::Plato, None, &default_processing_params());
        assert_eq!(e.summary, None);
        assert!(e.points.is_empty());
    }

    #[test]
    fn stammwuerze_von_hand_oder_aus_erster_messung() {
        let ms = [m(0, 12.0, 18.0), m(15, 11.9, 18.0), m(30, 11.8, 18.0)];
        let params = default_processing_params();
        let s = evaluate(&ms, GravityUnit::Plato, None, &params)
            .summary
            .unwrap();
        assert_eq!(s.og_source, OgSource::FirstMeasurement);
        assert_eq!(s.og_plato, 12.0);
        let s = evaluate(&ms, GravityUnit::Plato, Some(12.5), &params)
            .summary
            .unwrap();
        assert_eq!(s.og_source, OgSource::Manual);
        assert_eq!(s.og_plato, 12.5);
        assert_eq!(s.measurement_count, 3);
    }

    #[test]
    fn vergaerungsgrad_und_alkohol() {
        // Konstant 3 °P bei Stammwürze 12 °P: 75 % scheinbar vergoren
        let ms: Vec<_> = (0..50).map(|i| m(15 * i, 3.0, 18.0)).collect();
        let s = evaluate(
            &ms,
            GravityUnit::Plato,
            Some(12.0),
            &default_processing_params(),
        )
        .summary
        .unwrap();
        assert!(
            (s.apparent_attenuation_percent.unwrap() - 75.0).abs() < 0.5,
            "{s:?}"
        );
        // (1.0484 − 1.0118) · 131.25 ≈ 4.8 %
        assert!((s.abv_percent - 4.8).abs() < 0.2, "{s:?}");
    }

    #[test]
    fn sg_wird_in_plato_umgerechnet() {
        let ms = [m(0, 1.048, 18.0)];
        let e = evaluate(&ms, GravityUnit::Sg, None, &default_processing_params());
        assert!((e.points[0].gravity_measured_plato - 11.9).abs() < 0.1);
    }

    #[test]
    fn temperatur_wird_geglaettet() {
        let mut params = default_processing_params();
        params.temperature_smoothing_minutes = 30.0;
        // Sprung von 18 auf 20 °C: nach 30 min ca. 63 % des Sprungs
        let ms = [m(0, 12.0, 18.0), m(30, 12.0, 20.0)];
        let e = evaluate(&ms, GravityUnit::Plato, None, &params);
        let smoothed = e.points[1].temperature_smoothed_c;
        assert!((smoothed - (18.0 + 2.0 * 0.632)).abs() < 0.01, "{smoothed}");
        assert_eq!(e.points[1].temperature_c, 20.0);

        params.temperature_smoothing_minutes = 0.0;
        let e = evaluate(&ms, GravityUnit::Plato, None, &params);
        assert_eq!(e.points[1].temperature_smoothed_c, 20.0);
    }

    /// Gärverlauf über 6 Tage mit Rauschen, einem Ausreißer, einer 8-h-Lücke und
    /// einem Sprung (Neustart des Filters).
    fn verlauf() -> Vec<Measurement> {
        (0..576)
            .filter(|i| !(200..232).contains(i)) // 8 h Funkstille
            .map(|i| {
                let days = (15 * i) as f64 / 1440.0;
                let wobble = [0.12, -0.05, 0.08, -0.15, 0.02][i as usize % 5];
                let mut g = 3.0 + 9.0 / (1.0 + (2.0 * (days - 2.0)).exp()) + wobble;
                if i == 100 {
                    g += 2.0; // Ausreißer
                }
                if i >= 500 {
                    g += 5.0; // Sprung, z. B. Spindel umgesetzt
                }
                m(15 * i, g, 18.0 + days.min(1.0) * 2.0)
            })
            .collect()
    }

    #[test]
    fn zwischenstand_mitten_in_der_gaerung_aendert_sich_spaeter_nicht() {
        // Die Vorwärts-Werte: Was man an Tag 1 abfragt, steht später genauso in der
        // Gesamtauswertung. Kein Wert hängt vom Sudende oder von der Gesamtdauer ab.
        // Die geglättete Kurve eines Zwischenstands endet beim Live-Wert.
        let ms = verlauf();
        let params = default_processing_params();
        let full = evaluate(&ms, GravityUnit::Plato, Some(12.0), &params);
        assert!(full.points.iter().any(|p| p.outcome == Outcome::Rejected));
        assert!(full.points.iter().any(|p| p.outcome == Outcome::Restart));

        for n in [1, 2, 10, 96, 150, 192, 300, 480, 520, ms.len()] {
            let partial = evaluate(&ms[..n], GravityUnit::Plato, Some(12.0), &params);
            // Vorwärts-Werte: identisch mit der Gesamtauswertung
            for (a, b) in partial.points.iter().zip(&full.points[..n]) {
                assert_eq!(
                    (
                        a.timestamp,
                        a.gravity_plato,
                        a.gravity_sd_plato,
                        a.rate_plato_per_day,
                        a.outcome
                    ),
                    (
                        b.timestamp,
                        b.gravity_plato,
                        b.gravity_sd_plato,
                        b.rate_plato_per_day,
                        b.outcome
                    ),
                    "nach {n} Messungen"
                );
                assert_eq!(a.temperature_smoothed_c, b.temperature_smoothed_c);
            }
            // Geglättete Kurve des Zwischenstands endet genau beim Live-Wert
            let end = partial.points.last().unwrap();
            assert_eq!(end.gravity_smoothed_plato, end.gravity_plato);
            assert_eq!(end.rate_smoothed_plato_per_day, end.rate_plato_per_day);
            let s = partial.summary.unwrap();
            let last = &full.points[n - 1];
            assert_eq!(s.measurement_count, n);
            assert_eq!(s.last_timestamp, last.timestamp);
            assert_eq!(s.gravity_plato, last.gravity_plato);
            assert_eq!(s.rate_plato_per_day, last.rate_plato_per_day);
            assert_eq!(s.temperature_c, last.temperature_smoothed_c);
        }
    }

    #[test]
    fn mitten_in_der_gaerung_ist_die_rate_deutlich_positiv() {
        // Nach 2 Tagen (Höhepunkt): der Zwischenstand zeigt laufende Gärung, nicht
        // "fertig", obwohl die Daten hier enden
        let ms = verlauf();
        let n = ms.iter().position(|m| m.timestamp >= t(2 * 1440)).unwrap();
        let s = evaluate(
            &ms[..n],
            GravityUnit::Plato,
            Some(12.0),
            &default_processing_params(),
        )
        .summary
        .unwrap();
        assert!(s.rate_plato_per_day > 3.0, "{s:?}");
        assert!((s.gravity_plato - 7.5).abs() < 0.5, "{s:?}");
    }

    #[test]
    fn streuung_um_die_kurve() {
        // ±0.1 im Wechsel um 5 °P
        let ms: Vec<_> = (0..200)
            .map(|i| m(15 * i, 5.0 + if i % 2 == 0 { 0.1 } else { -0.1 }, 18.0))
            .collect();
        let s = evaluate(&ms, GravityUnit::Plato, None, &default_processing_params())
            .summary
            .unwrap();
        let sd = s.residual_sd_plato.unwrap();
        assert!((0.08..=0.11).contains(&sd), "{sd}");
    }
}
