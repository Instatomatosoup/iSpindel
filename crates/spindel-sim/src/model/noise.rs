//! Sensor-Effekte der Spindel: Rauschen, Ausreißer, Auflösung, Akku, WLAN.
//!
//! Gerauscht wird der **Neigungswinkel**, nicht der Extrakt. Die echte Spindel
//! misst nur den Winkel und rechnet erst danach mit dem Kalibrierpolynom °P aus.
//! Der Ablauf im Simulator ist deshalb:
//!
//! ```text
//! Gärkurve (°P) → Winkel (Kalibrierung umgekehrt) → SensorNoise::angle → Kalibrierung → °P
//! ```
//!
//! Alle Streuwerte sind **Schätzungen** (keine echten Spindeldaten vorhanden).
//! Belegt ist nur die Auflösung des DS18B20 im 12-Bit-Modus: 0,0625 °C.
//!
//! Der Zufall läuft über einen Startwert (`seed`): gleicher Startwert, gleiche Folge.
//! Damit sind Tests und Simulationsläufe reproduzierbar.

use std::time::Duration;

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use rand_distr::{Distribution, Normal};

/// Auflösung des DS18B20 im 12-Bit-Modus (Datenblatt).
pub const DS18B20_RESOLUTION_C: f64 = 0.0625;

const SECS_PER_DAY: f64 = 86_400.0;

/// Stärke der einzelnen Sensor-Effekte.
#[derive(Debug, Clone, PartialEq)]
pub struct NoiseParams {
    /// Multiplikator für alle Streuungen und die Ausreißer-Häufigkeit
    /// (`noise` in der Konfiguration). 0 = ohne Zufall.
    pub scale: f64,
    /// Streuung des Winkels in Ruhe, in Grad (1σ)
    pub angle_sd_deg: f64,
    /// Zusätzliche Streuung bei voller Gäraktivität (CO₂-Bläschen), in Grad (1σ)
    pub angle_sd_activity_deg: f64,
    /// Wahrscheinlichkeit eines Ausreißers pro Messung
    pub outlier_probability: f64,
    /// Größter Ausreißer in Grad; Ausreißer liegen zwischen halbem und vollem Wert
    pub outlier_max_deg: f64,
    /// Streuung der Temperatur in °C (1σ), vor der Rundung auf die Sensorauflösung
    pub temp_sd_c: f64,
    /// Fester Messfehler des Temperaturfühlers in °C (DS18B20: bis ±0,5 °C laut Datenblatt)
    pub temp_offset_c: f64,
    /// Akkuspannung beim Start in V
    pub battery_start_v: f64,
    /// Spannungsverlust pro Tag in V
    pub battery_drain_v_per_day: f64,
    /// Streuung der Akkumessung in V (1σ)
    pub battery_sd_v: f64,
    /// Mittlere WLAN-Signalstärke in dBm
    pub rssi_mean_dbm: f64,
    /// Streuung der Signalstärke in dB (1σ)
    pub rssi_sd_db: f64,
}

impl Default for NoiseParams {
    /// Schätzwerte, siehe Moduldoku.
    fn default() -> Self {
        Self {
            scale: 1.0,
            angle_sd_deg: 0.1,
            angle_sd_activity_deg: 0.4,
            outlier_probability: 0.01,
            outlier_max_deg: 3.0,
            temp_sd_c: 0.03,
            temp_offset_c: 0.0,
            battery_start_v: 4.1,
            battery_drain_v_per_day: 0.02,
            battery_sd_v: 0.01,
            rssi_mean_dbm: -70.0,
            rssi_sd_db: 2.0,
        }
    }
}

/// Ungültige [`NoiseParams`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum NoiseError {
    #[error("Rauschparameter „{0}“ muss eine endliche Zahl ≥ 0 sein")]
    Negative(&'static str),
    #[error("Rauschparameter „{0}“ muss eine endliche Zahl sein")]
    NonFinite(&'static str),
    #[error("Ausreißer-Wahrscheinlichkeit · scale muss zwischen 0 und 1 liegen, war {0}")]
    InvalidProbability(f64),
}

/// Zufallsquelle für die Sensor-Effekte einer Spindel.
#[derive(Debug)]
pub struct SensorNoise {
    params: NoiseParams,
    rng: StdRng,
}

impl SensorNoise {
    pub fn new(params: NoiseParams, seed: u64) -> Result<Self, NoiseError> {
        let non_negative = [
            ("scale", params.scale),
            ("angle_sd_deg", params.angle_sd_deg),
            ("angle_sd_activity_deg", params.angle_sd_activity_deg),
            ("outlier_probability", params.outlier_probability),
            ("outlier_max_deg", params.outlier_max_deg),
            ("temp_sd_c", params.temp_sd_c),
            ("battery_drain_v_per_day", params.battery_drain_v_per_day),
            ("battery_sd_v", params.battery_sd_v),
            ("rssi_sd_db", params.rssi_sd_db),
        ];
        for (name, value) in non_negative {
            if !(value.is_finite() && value >= 0.0) {
                return Err(NoiseError::Negative(name));
            }
        }
        let finite = [
            ("temp_offset_c", params.temp_offset_c),
            ("battery_start_v", params.battery_start_v),
            ("rssi_mean_dbm", params.rssi_mean_dbm),
        ];
        for (name, value) in finite {
            if !value.is_finite() {
                return Err(NoiseError::NonFinite(name));
            }
        }
        let p = params.outlier_probability * params.scale;
        if p > 1.0 {
            return Err(NoiseError::InvalidProbability(p));
        }

        Ok(Self {
            params,
            rng: StdRng::seed_from_u64(seed),
        })
    }

    pub fn params(&self) -> &NoiseParams {
        &self.params
    }

    /// Gemessener Winkel in Grad. `activity` (0–1) aus der Gärkurve verstärkt das Rauschen.
    pub fn angle(&mut self, true_deg: f64, activity: f64) -> f64 {
        let p = &self.params;
        let sd = (p.angle_sd_deg + p.angle_sd_activity_deg * activity.clamp(0.0, 1.0)) * p.scale;
        let outlier_p = p.outlier_probability * p.scale;
        let outlier_max = p.outlier_max_deg;

        let mut measured = true_deg + self.gaussian(sd);
        if outlier_p > 0.0 && self.rng.random_bool(outlier_p) {
            let size = self.rng.random_range(outlier_max / 2.0..=outlier_max);
            let sign = if self.rng.random_bool(0.5) { 1.0 } else { -1.0 };
            measured += sign * size;
        }
        measured.clamp(0.0, 90.0)
    }

    /// Gemessene Temperatur in °C, gerundet auf die Auflösung des DS18B20.
    pub fn temperature(&mut self, true_c: f64) -> f64 {
        let sd = self.params.temp_sd_c * self.params.scale;
        let raw = true_c + self.params.temp_offset_c + self.gaussian(sd);
        (raw / DS18B20_RESOLUTION_C).round() * DS18B20_RESOLUTION_C
    }

    /// Akkuspannung in V nach `elapsed` Laufzeit (sinkt linear, nicht unter 3,0 V).
    pub fn battery(&mut self, elapsed: Duration) -> f64 {
        let p = &self.params;
        let days = elapsed.as_secs_f64() / SECS_PER_DAY;
        let nominal = (p.battery_start_v - p.battery_drain_v_per_day * days).max(3.0);
        let sd = p.battery_sd_v * p.scale;
        nominal + self.gaussian(sd)
    }

    /// WLAN-Signalstärke in ganzen dBm (zwischen −100 und −30).
    pub fn rssi(&mut self) -> i32 {
        let sd = self.params.rssi_sd_db * self.params.scale;
        let value = self.params.rssi_mean_dbm + self.gaussian(sd);
        value.round().clamp(-100.0, -30.0) as i32
    }

    /// Normalverteilter Wert mit Mittel 0. Bei `sd = 0` ohne Zufall.
    fn gaussian(&mut self, sd: f64) -> f64 {
        if sd == 0.0 {
            return 0.0;
        }
        Normal::new(0.0, sd)
            .expect("sd ist endlich und > 0")
            .sample(&mut self.rng)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = 20_000;

    fn quiet() -> NoiseParams {
        NoiseParams {
            scale: 0.0,
            ..NoiseParams::default()
        }
    }

    fn without_outliers() -> NoiseParams {
        NoiseParams {
            outlier_probability: 0.0,
            ..NoiseParams::default()
        }
    }

    fn std_dev(values: &[f64]) -> f64 {
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        (values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64).sqrt()
    }

    #[test]
    fn ohne_rauschen_bleiben_werte_exakt() {
        let mut n = SensorNoise::new(quiet(), 1).unwrap();
        assert_eq!(n.angle(48.3, 1.0), 48.3);
        assert_eq!(n.rssi(), -70);
        assert!((n.battery(Duration::from_secs(5 * 86_400)) - 4.0).abs() < 1e-12);
        // Temperatur wird trotzdem auf die Sensorauflösung gerundet
        assert_eq!(n.temperature(14.03), 14.0);
        assert_eq!(n.temperature(14.04), 14.0625);
    }

    #[test]
    fn gleicher_startwert_gleiche_folge() {
        let mut a = SensorNoise::new(NoiseParams::default(), 42).unwrap();
        let mut b = SensorNoise::new(NoiseParams::default(), 42).unwrap();
        for _ in 0..100 {
            assert_eq!(a.angle(48.0, 0.5), b.angle(48.0, 0.5));
            assert_eq!(a.temperature(14.0), b.temperature(14.0));
        }
        let mut c = SensorNoise::new(NoiseParams::default(), 43).unwrap();
        assert_ne!(a.angle(48.0, 0.5), c.angle(48.0, 0.5));
    }

    #[test]
    fn winkelrauschen_waechst_mit_gaeraktivitaet() {
        let mut n = SensorNoise::new(without_outliers(), 7).unwrap();
        let calm: Vec<f64> = (0..N).map(|_| n.angle(48.0, 0.0)).collect();
        let active: Vec<f64> = (0..N).map(|_| n.angle(48.0, 1.0)).collect();
        let (sd_calm, sd_active) = (std_dev(&calm), std_dev(&active));
        assert!((sd_calm - 0.1).abs() < 0.01, "Ruhe σ = {sd_calm}");
        assert!((sd_active - 0.5).abs() < 0.03, "Gärung σ = {sd_active}");
    }

    #[test]
    fn scale_verdoppelt_streuung() {
        let params = NoiseParams {
            scale: 2.0,
            ..without_outliers()
        };
        let mut n = SensorNoise::new(params, 7).unwrap();
        let calm: Vec<f64> = (0..N).map(|_| n.angle(48.0, 0.0)).collect();
        assert!((std_dev(&calm) - 0.2).abs() < 0.02);
    }

    #[test]
    fn ausreisser_selten_und_gross() {
        let mut n = SensorNoise::new(NoiseParams::default(), 3).unwrap();
        let outliers = (0..N)
            .map(|_| n.angle(48.0, 0.0))
            .filter(|a| (a - 48.0).abs() > 1.0)
            .count();
        // erwartet 1 % von 20 000 = 200
        assert!((140..=260).contains(&outliers), "{outliers} Ausreißer");
    }

    #[test]
    fn winkel_bleibt_im_physikalischen_bereich() {
        let mut n = SensorNoise::new(NoiseParams::default(), 5).unwrap();
        for _ in 0..1000 {
            assert!((0.0..=90.0).contains(&n.angle(89.9, 1.0)));
            assert!((0.0..=90.0).contains(&n.angle(0.1, 1.0)));
        }
    }

    #[test]
    fn temperatur_in_sensorschritten_mit_offset() {
        let params = NoiseParams {
            temp_offset_c: 0.3,
            ..NoiseParams::default()
        };
        let mut n = SensorNoise::new(params, 9).unwrap();
        let values: Vec<f64> = (0..N).map(|_| n.temperature(14.0)).collect();
        for v in &values {
            let steps = v / DS18B20_RESOLUTION_C;
            assert!(
                (steps - steps.round()).abs() < 1e-9,
                "{v} kein Sensorschritt"
            );
        }
        let mean = values.iter().sum::<f64>() / N as f64;
        assert!((mean - 14.3).abs() < 0.01, "Mittel {mean}");
    }

    #[test]
    fn akku_sinkt_und_bleibt_ueber_3_volt() {
        let mut n = SensorNoise::new(quiet(), 1).unwrap();
        let day = Duration::from_secs(86_400);
        assert!(n.battery(10 * day) < n.battery(day));
        assert_eq!(n.battery(1000 * day), 3.0);
    }

    #[test]
    fn rssi_streut_um_mittelwert() {
        let mut n = SensorNoise::new(NoiseParams::default(), 11).unwrap();
        let values: Vec<f64> = (0..N).map(|_| f64::from(n.rssi())).collect();
        let mean = values.iter().sum::<f64>() / N as f64;
        assert!((mean + 70.0).abs() < 0.1, "Mittel {mean}");
        assert!((std_dev(&values) - 2.0).abs() < 0.1);
    }

    #[test]
    fn ungueltige_parameter() {
        let p = NoiseParams {
            angle_sd_deg: -0.1,
            ..NoiseParams::default()
        };
        assert_eq!(
            SensorNoise::new(p, 0).unwrap_err(),
            NoiseError::Negative("angle_sd_deg")
        );
        let p = NoiseParams {
            temp_offset_c: f64::NAN,
            ..NoiseParams::default()
        };
        assert_eq!(
            SensorNoise::new(p, 0).unwrap_err(),
            NoiseError::NonFinite("temp_offset_c")
        );
        let p = NoiseParams {
            scale: 200.0,
            ..NoiseParams::default()
        };
        assert!(matches!(
            SensorNoise::new(p, 0),
            Err(NoiseError::InvalidProbability(_))
        ));
    }
}
