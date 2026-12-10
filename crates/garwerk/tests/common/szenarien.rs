//! Simulierte Gärungen mit bekannter wahrer Kurve, zum Abstimmen und Prüfen des
//! Kalman-Filters. Genutzt von `tests/filter_gegen_simulator.rs` und
//! `examples/filter_abstimmung.rs`.
//!
//! Die Messwerte kommen direkt aus `DigitalSpindle::measure` (ohne Netz und Uhr):
//! gleiches Rauschen, gleiche Ausreißer, gleiche Kalibrierung wie im Simulator.

#![allow(dead_code)]

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use clap::Parser;
use garwerk::processing::kalman::{FilterParams, GravityFilter, Outcome, filter_and_smooth};
use garwerk_core::units::Plato;
use spindel_sim::config::{Cli, SimConfig, SpindleSetup};
use spindel_sim::model::fermentation::FermentationProfile;
use spindel_sim::spindle::DigitalSpindle;

const EXAMPLE: &str = include_str!("../../../spindel-sim/sim.example.toml");
const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(86_400);

/// Eine Messung mit Wahrheit.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub timestamp: DateTime<Utc>,
    pub measured: f64,
    pub true_gravity: f64,
    /// °P/Tag, positiv = sinkt
    pub true_rate: f64,
}

#[derive(Debug, Clone)]
pub struct Scenario {
    pub name: &'static str,
    pub samples: Vec<Sample>,
}

/// Ergebnis des Filters auf einem Szenario.
#[derive(Debug, Clone, Copy)]
pub struct Score {
    /// Mittlerer Fehler des Rohwerts gegen die Wahrheit (°P)
    pub raw_rmse: f64,
    /// Mittlerer Fehler des gefilterten Werts (°P)
    pub rmse: f64,
    /// Größter Fehler des gefilterten Werts (°P), ohne die erste Stunde
    pub max_error: f64,
    /// Mittlerer Fehler der Abbaurate (°P/Tag), ohne die ersten 6 h
    pub rate_rmse: f64,
    pub rejected: usize,
    pub restarts: usize,
    /// Streuung der angenommenen Messungen um die gefilterte Kurve (°P), wie sie
    /// der Server als `residual_sd_plato` ausgibt
    pub residual_sd: f64,
}

fn base(index: usize) -> SpindleSetup {
    let cli = Cli::parse_from(["spindel-sim", "--seed", "42"]);
    SimConfig::from_toml(EXAMPLE, &cli)
        .unwrap()
        .spindles
        .remove(index)
}

fn altbier() -> SpindleSetup {
    base(0)
}

fn pils() -> SpindleSetup {
    base(1)
}

fn with_profile(mut s: SpindleSetup, lag: Duration, duration: Duration) -> SpindleSetup {
    let p = &s.profile;
    s.profile = FermentationProfile::new(Plato(p.og().value()), p.fg(), lag, duration).unwrap();
    s
}

/// Misst über die ganze Gärung plus 3 Tage; `keep` entscheidet, ob eine Messung
/// beim Server ankommt (Lücken).
fn run(
    name: &'static str,
    setup: SpindleSetup,
    keep: impl Fn(usize, Duration) -> bool,
) -> Scenario {
    let start: DateTime<Utc> = "2026-12-01T12:00:00Z".parse().unwrap();
    let interval = setup.interval;
    let end = setup.profile.duration() + 3 * DAY;
    let profile = setup.profile.clone();
    let mut spindle = DigitalSpindle::new(setup).unwrap();
    let mut samples = Vec::new();
    let mut n = 0usize;
    loop {
        let t = interval * n as u32;
        if t > end {
            break;
        }
        // Messen auch bei Lücken, damit das Rauschen gleich bleibt
        let p = spindle.measure(t, None);
        if keep(n, t) {
            samples.push(Sample {
                timestamp: start + TimeDelta::from_std(t).unwrap(),
                measured: p.gravity,
                true_gravity: profile.gravity_at(t).value(),
                true_rate: profile.rate_at(t),
            });
        }
        n += 1;
    }
    Scenario { name, samples }
}

/// Alle Szenarien: verschiedene Hefen, Geschwindigkeiten, Rauschen, Lücken.
pub fn all() -> Vec<Scenario> {
    let mut noisy = pils();
    noisy.noise.scale = 2.0;
    let gap_altbier = altbier();
    let peak = gap_altbier.profile.peak_at();
    vec![
        run("Altbier (5 d)", altbier(), |_, _| true),
        run("Pils (10 d)", pils(), |_, _| true),
        run(
            "Altbier schnell (2,5 d)",
            with_profile(altbier(), 6 * HOUR, 60 * HOUR),
            |_, _| true,
        ),
        run(
            "Pils langsam (21 d)",
            with_profile(pils(), 2 * DAY, 21 * DAY),
            |_, _| true,
        ),
        run("Pils doppeltes Rauschen", noisy, |_, _| true),
        run("Altbier mit Lücken", gap_altbier, move |n, t| {
            // 12 h Funkstille rund um den Höhepunkt, sonst jede 7. Messung verloren
            let in_gap = t + 6 * HOUR >= peak && t <= peak + 6 * HOUR;
            !in_gap && n % 7 != 3
        }),
    ]
}

/// Lässt den Filter über ein Szenario laufen.
pub fn score(scenario: &Scenario, params: FilterParams) -> Score {
    let mut filter = GravityFilter::new(params);
    let first = scenario.samples[0].timestamp;
    let (mut raw_sq, mut sq, mut rate_sq) = (0.0, 0.0, 0.0);
    let (mut n, mut rate_n) = (0usize, 0usize);
    let mut max_error: f64 = 0.0;
    let (mut rejected, mut restarts) = (0, 0);
    let mut residuals = Vec::new();
    for s in &scenario.samples {
        let e = filter.update(s.timestamp, s.measured);
        match e.outcome {
            Outcome::Rejected => rejected += 1,
            Outcome::Restart => restarts += 1,
            Outcome::Accepted => residuals.push(s.measured - e.gravity_plato),
            Outcome::Start => {}
        }
        let err = e.gravity_plato - s.true_gravity;
        raw_sq += (s.measured - s.true_gravity).powi(2);
        sq += err * err;
        n += 1;
        let age = s.timestamp - first;
        if age >= TimeDelta::hours(1) {
            max_error = max_error.max(err.abs());
        }
        if age >= TimeDelta::hours(6) {
            rate_sq += (e.rate_plato_per_day - s.true_rate).powi(2);
            rate_n += 1;
        }
    }
    Score {
        raw_rmse: (raw_sq / n as f64).sqrt(),
        rmse: (sq / n as f64).sqrt(),
        max_error,
        rate_rmse: (rate_sq / rate_n as f64).sqrt(),
        rejected,
        restarts,
        residual_sd: sd(&residuals),
    }
}

fn sd(values: &[f64]) -> f64 {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt()
}

/// Fehler der rückwärts geglätteten Kurve (gleiche Kennzahlen wie [`score`]).
pub fn score_smoothed(scenario: &Scenario, params: FilterParams) -> Score {
    let samples: Vec<_> = scenario
        .samples
        .iter()
        .map(|s| (s.timestamp, s.measured))
        .collect();
    let smoothed = filter_and_smooth(params, &samples);
    let first = scenario.samples[0].timestamp;
    let (mut raw_sq, mut sq, mut rate_sq, mut rate_n) = (0.0, 0.0, 0.0, 0usize);
    let mut max_error: f64 = 0.0;
    for (s, e) in scenario.samples.iter().zip(&smoothed) {
        let err = e.gravity_plato - s.true_gravity;
        raw_sq += (s.measured - s.true_gravity).powi(2);
        sq += err * err;
        let age = s.timestamp - first;
        if age >= TimeDelta::hours(1) {
            max_error = max_error.max(err.abs());
        }
        if age >= TimeDelta::hours(6) {
            rate_sq += (e.rate_plato_per_day - s.true_rate).powi(2);
            rate_n += 1;
        }
    }
    let n = smoothed.len() as f64;
    Score {
        raw_rmse: (raw_sq / n).sqrt(),
        rmse: (sq / n).sqrt(),
        max_error,
        rate_rmse: (rate_sq / rate_n as f64).sqrt(),
        rejected: smoothed
            .iter()
            .filter(|e| e.forward.outcome == Outcome::Rejected)
            .count(),
        restarts: smoothed
            .iter()
            .filter(|e| e.forward.outcome == Outcome::Restart)
            .count(),
        residual_sd: f64::NAN,
    }
}

/// Größte Änderung des rechten Randes: Zwischenbericht (alle Messungen bis zum
/// Schnitt) gegen Endreport, für Punkte `hours_back` vor dem Schnitt. Geschnitten
/// wird alle 6 h ab Tag 1. Liefert (Extrakt °P, Rate °P/Tag) als (größte, mittlere).
pub fn edge_revision(
    scenario: &Scenario,
    params: FilterParams,
    hours_back: i64,
) -> ((f64, f64), (f64, f64)) {
    let samples: Vec<_> = scenario
        .samples
        .iter()
        .map(|s| (s.timestamp, s.measured))
        .collect();
    let full = filter_and_smooth(params, &samples);
    let first = samples[0].0;
    let (mut gmax, mut rmax, mut gsum, mut rsum, mut n) = (0.0f64, 0.0f64, 0.0, 0.0, 0usize);
    let mut cut_time = first + TimeDelta::days(1);
    while cut_time < samples.last().unwrap().0 {
        let cut = samples.iter().position(|s| s.0 > cut_time).unwrap();
        let partial = filter_and_smooth(params, &samples[..cut]);
        let target = samples[cut - 1].0 - TimeDelta::hours(hours_back);
        if let Some(i) = samples[..cut].iter().rposition(|s| s.0 <= target) {
            let dg = (partial[i].gravity_plato - full[i].gravity_plato).abs();
            let dr = (partial[i].rate_plato_per_day - full[i].rate_plato_per_day).abs();
            gmax = gmax.max(dg);
            rmax = rmax.max(dr);
            gsum += dg;
            rsum += dr;
            n += 1;
        }
        cut_time += TimeDelta::hours(6);
    }
    ((gmax, gsum / n as f64), (rmax, rsum / n as f64))
}

/// Anteil der Punkte (ab 6 h), bei denen die wahre Rate innerhalb ±2σ der
/// Schätzung liegt: (vorwärts, geglättet).
pub fn rate_coverage(scenario: &Scenario, params: FilterParams) -> (f64, f64) {
    let samples: Vec<_> = scenario
        .samples
        .iter()
        .map(|s| (s.timestamp, s.measured))
        .collect();
    let smoothed = filter_and_smooth(params, &samples);
    let first = samples[0].0;
    let (mut fw, mut sm, mut n) = (0usize, 0usize, 0usize);
    for (s, e) in scenario.samples.iter().zip(&smoothed) {
        if s.timestamp - first < TimeDelta::hours(6) {
            continue;
        }
        n += 1;
        if (e.forward.rate_plato_per_day - s.true_rate).abs()
            <= 2.0 * e.forward.rate_sd_plato_per_day
        {
            fw += 1;
        }
        if (e.rate_plato_per_day - s.true_rate).abs() <= 2.0 * e.rate_sd_plato_per_day {
            sm += 1;
        }
    }
    (fw as f64 / n as f64, sm as f64 / n as f64)
}
