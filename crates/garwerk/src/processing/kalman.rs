//! Kalman-Filter für den Extrakt mit Ausreißer-Erkennung.
//!
//! # Modell
//!
//! Zustand `x = [Extrakt g (°P), Änderung g' (°P/Tag)]`. Zwischen zwei Messungen
//! (Abstand `dt` in Tagen) gilt `g ← g + g'·dt`, `g' ← g'`; dass sich die Gärrate
//! ändert, steckt im Prozessrauschen (Modell „konstante Geschwindigkeit“ mit weißem
//! Rauschen auf der Beschleunigung):
//!
//! ```text
//! F = [1 dt]      Q = q · [dt³/3  dt²/2]      q = rate_change_sd²
//!     [0  1]              [dt²/2  dt   ]
//! H = [1 0]       R = measurement_sd²
//! ```
//!
//! Unregelmäßige Abstände und Lücken sind kein Sonderfall: `dt` ist der
//! tatsächliche Abstand, nach einer Lücke ist der Filter einfach unsicherer.
//!
//! # Ausreißer
//!
//! Weicht eine Messung um mehr als `outlier_sigma` Standardabweichungen von der
//! Vorhersage ab (Vorhersage-Unsicherheit + Messrauschen), wird sie verworfen. Nach
//! `max_rejected_in_row` verworfenen Messungen in Folge glaubt der Filter den
//! Messungen wieder und startet bei der aktuellen neu: dann hat sich wirklich etwas
//! geändert (Spindel bewegt, Filter hinkt einer sehr schnellen Gärung hinterher).
//!
//! # Rückwärtsglättung (RTS)
//!
//! [`filter_and_smooth`] lässt den Filter vorwärts laufen und danach einmal
//! rückwärts (Rauch-Tung-Striebel). Für jeden vergangenen Zeitpunkt fließen so auch
//! die späteren Messungen ein: ruhige Kurve **ohne Verzögerung**. Am letzten Punkt
//! ist die geglättete Schätzung gleich der vorwärts gefilterten (es gibt keine
//! späteren Messungen); weiter links wird sie nachgebessert, sobald neue Messungen
//! kommen. Über einen Neustart hinweg wird nicht geglättet.
//!
//! # Einstellwerte
//!
//! Alle Einstellwerte kommen über [`FilterParams`] von außen (Server-Konfiguration).
//! Hier im Code steht bewusst keiner.

use chrono::{DateTime, Utc};
use serde::Serialize;

const SECONDS_PER_DAY: f64 = 86_400.0;

/// Einstellwerte des Filters. Bedeutung und Standardwerte: Server-Konfiguration,
/// Abschnitt `[filter]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterParams {
    /// Messrauschen der Spindel (Standardabweichung in °P). Eigenschaft der Spindel,
    /// am besten gemessen: Spindel einen Tag in Wasser, Streuung der Werte.
    pub measurement_sd_plato: f64,
    /// Wie schnell sich die Abbaurate ändern kann (°P/Tag pro √Tag). Klein =
    /// glatter, aber träger bei schnellen Gärungen.
    pub rate_change_sd: f64,
    /// Ausreißer-Grenze in Standardabweichungen der Vorhersage
    pub outlier_sigma: f64,
    /// Nach so vielen verworfenen Messungen in Folge Neustart bei der aktuellen
    pub max_rejected_in_row: u32,
    /// Unsicherheit der Abbaurate beim Start (°P/Tag); unkritisch, groß wählen
    pub initial_rate_sd: f64,
}

/// Ungültige [`FilterParams`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FilterParamsError {
    #[error("{name} muss eine Zahl > 0 sein, war {value}")]
    NotPositive { name: &'static str, value: f64 },
    #[error("max_rejected_in_row muss mindestens 1 sein")]
    ZeroRejectLimit,
}

impl FilterParams {
    pub fn validate(&self) -> Result<(), FilterParamsError> {
        for (name, value) in [
            ("measurement_sd_plato", self.measurement_sd_plato),
            ("rate_change_sd", self.rate_change_sd),
            ("outlier_sigma", self.outlier_sigma),
            ("initial_rate_sd", self.initial_rate_sd),
        ] {
            if !(value.is_finite() && value > 0.0) {
                return Err(FilterParamsError::NotPositive { name, value });
            }
        }
        if self.max_rejected_in_row == 0 {
            return Err(FilterParamsError::ZeroRejectLimit);
        }
        Ok(())
    }
}

/// Was mit einer Messung passiert ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Erste Messung: Filter startet hier
    Start,
    /// Normal verarbeitet
    Accepted,
    /// Als Ausreißer verworfen; der Schätzwert ist nur die Vorhersage
    Rejected,
    /// Zu viele Ausreißer in Folge: Neustart bei dieser Messung
    Restart,
}

/// Schätzung nach einer Messung.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    /// Geschätzter Extrakt in °P
    pub gravity_plato: f64,
    /// Unsicherheit des Extrakts (Standardabweichung in °P)
    pub gravity_sd_plato: f64,
    /// Abbaurate in °P pro Tag, **positiv = Extrakt sinkt**
    pub rate_plato_per_day: f64,
    /// Unsicherheit der Abbaurate (Standardabweichung in °P/Tag)
    pub rate_sd_plato_per_day: f64,
    pub outcome: Outcome,
}

/// Kalman-Filter für eine Messreihe (einen Sud).
#[derive(Debug, Clone)]
pub struct GravityFilter {
    params: FilterParams,
    /// `[g, g']`
    x: [f64; 2],
    p: [[f64; 2]; 2],
    last: Option<DateTime<Utc>>,
    rejected_in_row: u32,
    /// Vorhersage des letzten Schritts (für die Rückwärtsglättung); `None` nach
    /// Start oder Neustart
    last_prediction: Option<Prediction>,
}

/// Vorhersage vor einer Messung: Zustand, Kovarianz, Zeitschritt in Tagen.
#[derive(Debug, Clone, Copy)]
struct Prediction {
    x: [f64; 2],
    p: [[f64; 2]; 2],
    dt: f64,
}

impl GravityFilter {
    /// `params` sollten mit [`FilterParams::validate`] geprüft sein.
    pub fn new(params: FilterParams) -> Self {
        Self {
            params,
            x: [0.0, 0.0],
            p: [[0.0; 2]; 2],
            last: None,
            rejected_in_row: 0,
            last_prediction: None,
        }
    }

    /// Verarbeitet eine Messung `z` (°P) zum Zeitpunkt `t`. Zeitpunkte müssen
    /// aufsteigen; ein früherer Zeitpunkt zählt wie `dt = 0`.
    pub fn update(&mut self, t: DateTime<Utc>, z: f64) -> Estimate {
        let Some(last) = self.last else {
            self.restart(t, z);
            return self.estimate(Outcome::Start);
        };
        let dt = ((t - last).num_milliseconds() as f64 / 1000.0 / SECONDS_PER_DAY).max(0.0);
        self.last = Some(t);
        self.predict(dt);
        self.last_prediction = Some(Prediction {
            x: self.x,
            p: self.p,
            dt,
        });

        let r = self.params.measurement_sd_plato.powi(2);
        let innovation = z - self.x[0];
        let s = self.p[0][0] + r;
        if innovation.abs() > self.params.outlier_sigma * s.sqrt() {
            self.rejected_in_row += 1;
            if self.rejected_in_row >= self.params.max_rejected_in_row {
                self.restart(t, z);
                return self.estimate(Outcome::Restart);
            }
            return self.estimate(Outcome::Rejected);
        }
        self.rejected_in_row = 0;

        // Verstärkung K = P·Hᵀ / S, H = [1 0]
        let k = [self.p[0][0] / s, self.p[1][0] / s];
        self.x[0] += k[0] * innovation;
        self.x[1] += k[1] * innovation;
        // P ← (I − K·H)·P, danach symmetrisch halten
        let p = self.p;
        self.p = [
            [(1.0 - k[0]) * p[0][0], (1.0 - k[0]) * p[0][1]],
            [p[1][0] - k[1] * p[0][0], p[1][1] - k[1] * p[0][1]],
        ];
        let off = (self.p[0][1] + self.p[1][0]) / 2.0;
        self.p[0][1] = off;
        self.p[1][0] = off;
        self.estimate(Outcome::Accepted)
    }

    fn predict(&mut self, dt: f64) {
        let q = self.params.rate_change_sd.powi(2);
        let [g, rate] = self.x;
        self.x = [g + rate * dt, rate];
        let p = self.p;
        // F·P·Fᵀ
        let p00 = p[0][0] + dt * (p[1][0] + p[0][1]) + dt * dt * p[1][1];
        let p01 = p[0][1] + dt * p[1][1];
        let p11 = p[1][1];
        self.p = [
            [p00 + q * dt.powi(3) / 3.0, p01 + q * dt.powi(2) / 2.0],
            [p01 + q * dt.powi(2) / 2.0, p11 + q * dt],
        ];
    }

    fn restart(&mut self, t: DateTime<Utc>, z: f64) {
        self.x = [z, 0.0];
        self.p = [
            [self.params.measurement_sd_plato.powi(2), 0.0],
            [0.0, self.params.initial_rate_sd.powi(2)],
        ];
        self.last = Some(t);
        self.rejected_in_row = 0;
        self.last_prediction = None;
    }

    fn estimate(&self, outcome: Outcome) -> Estimate {
        Estimate {
            gravity_plato: self.x[0],
            gravity_sd_plato: self.p[0][0].max(0.0).sqrt(),
            rate_plato_per_day: -self.x[1],
            rate_sd_plato_per_day: self.p[1][1].max(0.0).sqrt(),
            outcome,
        }
    }
}

/// Vorwärts- und rückwärts geglättete Schätzung zu einer Messung.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smoothed {
    /// Nur vorwärts gefiltert: so, wie es zu diesem Zeitpunkt live zu sehen war
    pub forward: Estimate,
    /// Rückwärts geglätteter Extrakt in °P
    pub gravity_plato: f64,
    /// Unsicherheit des geglätteten Extrakts (Standardabweichung in °P)
    pub gravity_sd_plato: f64,
    /// Rückwärts geglättete Abbaurate in °P/Tag, positiv = Extrakt sinkt
    pub rate_plato_per_day: f64,
    /// Unsicherheit der geglätteten Abbaurate (Standardabweichung in °P/Tag)
    pub rate_sd_plato_per_day: f64,
}

/// Filtert eine ganze Messreihe vorwärts und glättet sie danach rückwärts (RTS).
/// `samples`: Zeitpunkt und Messwert in °P, zeitlich sortiert.
pub fn filter_and_smooth(params: FilterParams, samples: &[(DateTime<Utc>, f64)]) -> Vec<Smoothed> {
    let mut filter = GravityFilter::new(params);
    let mut forward = Vec::with_capacity(samples.len());
    // Pro Schritt: gefilterter Zustand, Kovarianz, Vorhersage davor
    let mut states = Vec::with_capacity(samples.len());
    for &(t, z) in samples {
        let e = filter.update(t, z);
        forward.push(e);
        states.push((filter.x, filter.p, filter.last_prediction));
    }

    let Some(&(x_last, p_last, _)) = states.last() else {
        return Vec::new();
    };
    let mut xs = vec![[0.0; 2]; states.len()];
    let mut ps = vec![[[0.0; 2]; 2]; states.len()];
    let n = states.len();
    xs[n - 1] = x_last;
    ps[n - 1] = p_last;
    for i in (0..n - 1).rev() {
        let (x_f, p_f, _) = states[i];
        // Beginnt mit dem nächsten Schritt ein neuer Abschnitt (Neustart), endet
        // hier einer: nicht über die Grenze glätten
        let Some(pred) = states[i + 1].2 else {
            xs[i] = x_f;
            ps[i] = p_f;
            continue;
        };
        match rts_gain(p_f, pred) {
            Some(c) => {
                let dx = [xs[i + 1][0] - pred.x[0], xs[i + 1][1] - pred.x[1]];
                xs[i] = [
                    x_f[0] + c[0][0] * dx[0] + c[0][1] * dx[1],
                    x_f[1] + c[1][0] * dx[0] + c[1][1] * dx[1],
                ];
                // P_s = P_f + C·(P_s(i+1) − P_pred)·Cᵀ
                let d = sub(ps[i + 1], pred.p);
                ps[i] = add(p_f, mul(mul(c, d), transpose(c)));
            }
            None => {
                xs[i] = x_f;
                ps[i] = p_f;
            }
        }
    }

    forward
        .into_iter()
        .zip(xs.iter().zip(&ps))
        .map(|(forward, (x, p))| Smoothed {
            forward,
            gravity_plato: x[0],
            gravity_sd_plato: p[0][0].max(0.0).sqrt(),
            rate_plato_per_day: -x[1],
            rate_sd_plato_per_day: p[1][1].max(0.0).sqrt(),
        })
        .collect()
}

type M2 = [[f64; 2]; 2];

/// RTS-Verstärkung C = P_f · Fᵀ · P_pred⁻¹; `None`, falls P_pred nicht invertierbar.
fn rts_gain(p_f: M2, pred: Prediction) -> Option<M2> {
    let f_t = [[1.0, 0.0], [pred.dt, 1.0]];
    let pp = pred.p;
    let det = pp[0][0] * pp[1][1] - pp[0][1] * pp[1][0];
    if !(det.is_finite() && det.abs() > f64::EPSILON) {
        return None;
    }
    let inv = [
        [pp[1][1] / det, -pp[0][1] / det],
        [-pp[1][0] / det, pp[0][0] / det],
    ];
    Some(mul(mul(p_f, f_t), inv))
}

fn mul(a: M2, b: M2) -> M2 {
    [
        [
            a[0][0] * b[0][0] + a[0][1] * b[1][0],
            a[0][0] * b[0][1] + a[0][1] * b[1][1],
        ],
        [
            a[1][0] * b[0][0] + a[1][1] * b[1][0],
            a[1][0] * b[0][1] + a[1][1] * b[1][1],
        ],
    ]
}

fn add(a: M2, b: M2) -> M2 {
    [
        [a[0][0] + b[0][0], a[0][1] + b[0][1]],
        [a[1][0] + b[1][0], a[1][1] + b[1][1]],
    ]
}

fn sub(a: M2, b: M2) -> M2 {
    [
        [a[0][0] - b[0][0], a[0][1] - b[0][1]],
        [a[1][0] - b[1][0], a[1][1] - b[1][1]],
    ]
}

fn transpose(a: M2) -> M2 {
    [[a[0][0], a[1][0]], [a[0][1], a[1][1]]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    /// Feste Testwerte (nicht die Standardwerte der Konfiguration)
    fn params() -> FilterParams {
        FilterParams {
            measurement_sd_plato: 0.1,
            rate_change_sd: 1.0,
            outlier_sigma: 4.0,
            max_rejected_in_row: 4,
            initial_rate_sd: 5.0,
        }
    }

    fn t0() -> DateTime<Utc> {
        "2026-12-01T00:00:00Z".parse().unwrap()
    }

    fn minutes(n: i64) -> DateTime<Utc> {
        t0() + TimeDelta::minutes(n)
    }

    /// Kleine deterministische Störung ohne Zufallsgenerator: ±0.1 im Wechsel
    fn wobble(i: i64) -> f64 {
        if i % 2 == 0 { 0.1 } else { -0.1 }
    }

    #[test]
    fn konstanter_wert_wird_geglaettet() {
        let mut f = GravityFilter::new(params());
        let mut last = None;
        for i in 0..200 {
            last = Some(f.update(minutes(15 * i), 5.0 + wobble(i)));
        }
        let e = last.unwrap();
        assert!((e.gravity_plato - 5.0).abs() < 0.05, "{e:?}");
        assert!(e.rate_plato_per_day.abs() < 0.3, "{e:?}");
        assert!(e.gravity_sd_plato < 0.1);
    }

    #[test]
    fn lineare_abnahme_rate_wird_gefunden() {
        // 3 °P pro Tag, alle 15 min
        let mut f = GravityFilter::new(params());
        let mut last = None;
        for i in 0..200 {
            let days = (15 * i) as f64 / 1440.0;
            last = Some(f.update(minutes(15 * i), 12.0 - 3.0 * days + wobble(i)));
        }
        let e = last.unwrap();
        let truth = 12.0 - 3.0 * (15.0 * 199.0 / 1440.0);
        assert!((e.gravity_plato - truth).abs() < 0.1, "{e:?} vs {truth}");
        assert!((e.rate_plato_per_day - 3.0).abs() < 0.3, "{e:?}");
    }

    #[test]
    fn ausreisser_wird_verworfen() {
        let mut f = GravityFilter::new(params());
        for i in 0..50 {
            f.update(minutes(15 * i), 8.0 + wobble(i));
        }
        let e = f.update(minutes(15 * 50), 10.0);
        assert_eq!(e.outcome, Outcome::Rejected);
        assert!((e.gravity_plato - 8.0).abs() < 0.1, "{e:?}");
        let e = f.update(minutes(15 * 51), 8.0);
        assert_eq!(e.outcome, Outcome::Accepted);
    }

    #[test]
    fn echter_sprung_fuehrt_nach_einigen_messungen_zum_neustart() {
        let mut f = GravityFilter::new(params());
        for i in 0..50 {
            f.update(minutes(15 * i), 1.0 + wobble(i));
        }
        let outcomes: Vec<Outcome> = (50..54)
            .map(|i| f.update(minutes(15 * i), 12.0).outcome)
            .collect();
        assert_eq!(
            outcomes,
            [
                Outcome::Rejected,
                Outcome::Rejected,
                Outcome::Rejected,
                Outcome::Restart
            ]
        );
        assert_eq!(f.update(minutes(15 * 54), 12.0).outcome, Outcome::Accepted);
    }

    #[test]
    fn nach_luecke_wird_der_filter_unsicherer_und_nimmt_die_messung() {
        let mut f = GravityFilter::new(params());
        let mut before = None;
        for i in 0..100 {
            let days = (15 * i) as f64 / 1440.0;
            before = Some(f.update(minutes(15 * i), 12.0 - 2.0 * days + wobble(i)));
        }
        // 12 h Funkstille, dann weiter auf der Geraden
        let i = 99 + 48;
        let days = (15 * i) as f64 / 1440.0;
        let after = f.update(minutes(15 * i), 12.0 - 2.0 * days);
        assert_eq!(after.outcome, Outcome::Accepted);
        assert!(after.gravity_sd_plato > 0.0);
        assert!(
            (after.gravity_plato - (12.0 - 2.0 * days)).abs() < 0.15,
            "{after:?}"
        );
        assert!(before.unwrap().gravity_sd_plato < 0.1);
    }

    #[test]
    fn erste_messung_startet() {
        let mut f = GravityFilter::new(params());
        let e = f.update(t0(), 12.3);
        assert_eq!(e.outcome, Outcome::Start);
        assert_eq!(e.gravity_plato, 12.3);
        assert_eq!(e.rate_plato_per_day, 0.0);
    }

    #[test]
    fn gleicher_zeitpunkt_und_rueckwaerts_ist_kein_fehler() {
        let mut f = GravityFilter::new(params());
        f.update(minutes(10), 12.0);
        let e = f.update(minutes(10), 12.05);
        assert!(e.gravity_plato.is_finite());
        let e = f.update(minutes(5), 12.0);
        assert!(e.gravity_plato.is_finite());
    }

    #[test]
    fn ungueltige_einstellwerte() {
        let mut p = params();
        assert!(p.validate().is_ok());
        p.measurement_sd_plato = 0.0;
        assert!(matches!(
            p.validate(),
            Err(FilterParamsError::NotPositive {
                name: "measurement_sd_plato",
                ..
            })
        ));
        p = params();
        p.rate_change_sd = f64::NAN;
        assert!(p.validate().is_err());
        p = params();
        p.max_rejected_in_row = 0;
        assert_eq!(p.validate(), Err(FilterParamsError::ZeroRejectLimit));
    }

    fn linear(n: i64, rate: f64) -> Vec<(DateTime<Utc>, f64)> {
        (0..n)
            .map(|i| {
                let days = (15 * i) as f64 / 1440.0;
                (minutes(15 * i), 12.0 - rate * days + wobble(i))
            })
            .collect()
    }

    #[test]
    fn glaettung_letzter_punkt_gleich_vorwaerts() {
        let samples = linear(200, 3.0);
        let s = filter_and_smooth(params(), &samples);
        assert_eq!(s.len(), 200);
        let last = s.last().unwrap();
        assert_eq!(last.gravity_plato, last.forward.gravity_plato);
        assert_eq!(last.rate_plato_per_day, last.forward.rate_plato_per_day);
        assert_eq!(last.gravity_sd_plato, last.forward.gravity_sd_plato);
    }

    #[test]
    fn vorwaerts_werte_sind_dieselben_wie_beim_filter_allein() {
        let samples = linear(200, 3.0);
        let mut f = GravityFilter::new(params());
        for (s, &(t, z)) in filter_and_smooth(params(), &samples).iter().zip(&samples) {
            assert_eq!(s.forward, f.update(t, z));
        }
    }

    #[test]
    fn glaettung_ist_ruhiger_und_genauer() {
        // Gerade mit 3 °P/Tag: geglättete Rate näher dran und weniger zappelig
        let samples = linear(400, 3.0);
        let s = filter_and_smooth(params(), &samples);
        let err = |f: &dyn Fn(&Smoothed) -> f64| {
            s[20..]
                .iter()
                .map(|x| (f(x) - 3.0).powi(2))
                .sum::<f64>()
                .sqrt()
        };
        let forward = err(&|x| x.forward.rate_plato_per_day);
        let smoothed = err(&|x| x.rate_plato_per_day);
        assert!(smoothed < 0.5 * forward, "{smoothed} vs {forward}");
        // Unsicherheit geglättet nie größer als vorwärts
        assert!(
            s.iter()
                .all(|x| x.gravity_sd_plato <= x.forward.gravity_sd_plato + 1e-12)
        );
    }

    #[test]
    fn keine_glaettung_ueber_einen_neustart() {
        // 1 °P, dann Sprung auf 12 °P (Neustart): vor dem Sprung bleibt die Kurve bei 1
        let mut samples: Vec<_> = (0..100)
            .map(|i| (minutes(15 * i), 1.0 + wobble(i)))
            .collect();
        samples.extend((100..160).map(|i| (minutes(15 * i), 12.0 + wobble(i))));
        let s = filter_and_smooth(params(), &samples);
        assert!(s.iter().any(|x| x.forward.outcome == Outcome::Restart));
        let before = &s[95];
        assert!((before.gravity_plato - 1.0).abs() < 0.1, "{before:?}");
        assert!(before.rate_plato_per_day.abs() < 0.5, "{before:?}");
    }

    #[test]
    fn leere_und_einzelne_messreihe() {
        assert!(filter_and_smooth(params(), &[]).is_empty());
        let s = filter_and_smooth(params(), &[(t0(), 12.0)]);
        assert_eq!(s[0].gravity_plato, 12.0);
    }
}
