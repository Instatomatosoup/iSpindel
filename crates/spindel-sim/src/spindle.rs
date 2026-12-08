//! Eine digitale Spindel: setzt Gärkurve, Sudtemperatur, Rauschen und Kalibrierung
//! zu Messpaketen zusammen und sendet sie im Takt des Zeitraffers.
//!
//! Pro Messung, genau wie in der echten Spindel:
//!
//! ```text
//! Gärkurve (°P) → Winkel (Kalibrierung umgekehrt) → Rauschen → Kalibrierung → °P
//! Sudtemperatur → DS18B20 (Rauschen, 0,0625-°C-Schritte)
//! ```
//!
//! [`DigitalSpindle::measure`] ist rein (keine Uhr, kein Netz) und damit direkt
//! testbar. [`run`] ist der Ablauf als tokio-Task: warten, messen, senden.

use std::time::Duration;

use chrono::{DateTime, Utc};
use garwerk_core::payload::{DeviceId, IspindelPayload, TempUnit};
use garwerk_core::units::Plato;

use crate::clock::SimClock;
use crate::config::{SpindleError, SpindleSetup};
use crate::model::noise::SensorNoise;
use crate::model::temperature::{ControlMode, WortTemperature};
use crate::sender::HttpSender;

/// Größter Rechenschritt der Temperatur zwischen zwei Messungen (Genauigkeit
/// der Gärungswärme bei langen Messintervallen).
const MAX_THERMAL_STEP: Duration = Duration::from_secs(15 * 60);

const DAY: Duration = Duration::from_secs(86_400);

/// Zustand einer simulierten Spindel im Tank.
#[derive(Debug)]
pub struct DigitalSpindle {
    setup: SpindleSetup,
    temperature: WortTemperature,
    noise: SensorNoise,
    /// Simulationszeit, bis zu der die Temperatur gerechnet ist
    simulated_until: Duration,
}

impl DigitalSpindle {
    pub fn new(setup: SpindleSetup) -> Result<Self, SpindleError> {
        let temperature = WortTemperature::new(
            setup.vessel.clone(),
            setup.controller.clone(),
            setup.pitch_c,
        )?;
        let noise = SensorNoise::new(setup.noise.clone(), setup.seed)?;
        Ok(Self {
            setup,
            temperature,
            noise,
            simulated_until: Duration::ZERO,
        })
    }

    pub fn setup(&self) -> &SpindleSetup {
        &self.setup
    }

    /// Wahre Sudtemperatur (ohne Sensor-Effekte) zum zuletzt gemessenen Zeitpunkt.
    pub fn wort_temperature_c(&self) -> f64 {
        self.temperature.current_c()
    }

    /// Was der Regler gerade tut.
    pub fn control_mode(&self) -> ControlMode {
        self.temperature.mode()
    }

    /// Misst zur Simulationszeit `t`. Zeitpunkte müssen aufsteigen; ein früherer
    /// Zeitpunkt rechnet die Temperatur nicht zurück.
    pub fn measure(&mut self, t: Duration, sim_time: Option<DateTime<Utc>>) -> IspindelPayload {
        self.advance_temperature(t);

        let profile = &self.setup.profile;
        let calibration = &self.setup.calibration;
        let true_angle = true_tilt(self, profile.gravity_at(t));
        let angle = round3(self.noise.angle(true_angle, profile.activity_at(t)));
        let gravity = round3(calibration.gravity_at(angle).value());

        IspindelPayload {
            name: self.setup.name.clone(),
            id: DeviceId::Number(self.setup.id),
            token: self.setup.token.clone(),
            angle_deg: angle,
            temperature: self.noise.temperature(self.temperature.current_c()),
            temp_units: TempUnit::Celsius,
            battery_v: round3(self.noise.battery(t)),
            gravity,
            interval_s: u32::try_from(self.setup.interval.as_secs()).unwrap_or(u32::MAX),
            rssi_dbm: self.noise.rssi(),
            sim_time,
        }
    }

    /// Rechnet die Temperatur bis `t` weiter, in Schritten von höchstens 15 min
    /// mit der Abbaurate zur Schrittmitte.
    fn advance_temperature(&mut self, t: Duration) {
        while self.simulated_until < t {
            let step = (t - self.simulated_until).min(MAX_THERMAL_STEP);
            let rate = self.setup.profile.rate_at(self.simulated_until + step / 2);
            self.temperature.step(step, rate);
            self.simulated_until += step;
        }
    }
}

/// Winkel zum wahren Extrakt. Die Konfiguration stellt sicher, dass OG und FG im
/// Kalibrierbereich liegen; zur Sicherheit wird trotzdem auf den Bereich begrenzt.
fn true_tilt(spindle: &DigitalSpindle, gravity: Plato) -> f64 {
    let cal = &spindle.setup.calibration;
    let range = cal.tilt_range();
    let min = cal.gravity_at(*range.start()).value();
    let max = cal.gravity_at(*range.end()).value();
    let clamped = Plato(gravity.value().clamp(min, max));
    cal.tilt_for(clamped).unwrap_or(*range.start())
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Ergebnis eines Spindel-Laufs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunSummary {
    pub sent: u64,
    pub failed: u64,
}

/// Ablauf einer Spindel: im Takt des Zeitraffers messen und senden, bis
/// `stop_after` erreicht ist (oder endlos, bis der Task abgebrochen wird).
///
/// Schlägt das Senden fehl, ist die Messung verloren, wie bei der echten Spindel.
/// Gewarnt wird nur beim Wechsel erreichbar → nicht erreichbar, nicht bei jeder Messung.
pub async fn run(mut spindle: DigitalSpindle, clock: SimClock, sender: HttpSender) -> RunSummary {
    let interval = spindle.setup.interval;
    let stop_after = spindle.setup.stop_after;
    let name = spindle.setup.name.clone();
    let mut summary = RunSummary::default();
    let mut online = true;
    let mut logged_day = None;

    for n in 0u32.. {
        let Some(t) = interval.checked_mul(n) else {
            break;
        };
        if stop_after.is_some_and(|stop| t > stop) {
            break;
        }
        clock.sleep_until(t).await;

        let payload = spindle.measure(t, Some(DateTime::from(clock.wall_time_at(t))));
        match sender.send(&payload).await {
            Ok(()) => {
                summary.sent += 1;
                if !online {
                    tracing::info!("„{name}“: Server wieder erreichbar");
                    online = true;
                }
            }
            Err(e) => {
                summary.failed += 1;
                if online {
                    tracing::warn!("„{name}“: Messung verloren, {e}");
                    online = false;
                } else {
                    tracing::debug!("„{name}“: Messung verloren, {e}");
                }
            }
        }

        // Einmal pro simuliertem Tag ein Lebenszeichen
        let day = t.as_secs() / DAY.as_secs();
        if logged_day != Some(day) {
            logged_day = Some(day);
            tracing::info!(
                "„{name}“ Tag {day}: {:.2} °P (wahr {:.2}), {:.2} °C, Regler {:?}, gesendet {}, verloren {}",
                payload.gravity,
                spindle.setup.profile.gravity_at(t).value(),
                payload.temperature,
                spindle.control_mode(),
                summary.sent,
                summary.failed,
            );
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Cli, SimConfig};
    use clap::Parser;

    const EXAMPLE: &str = include_str!("../sim.example.toml");
    const MINUTE: Duration = Duration::from_secs(60);

    /// Altbier aus der Beispielkonfiguration, mit festem Seed
    fn altbier(noise: f64) -> SpindleSetup {
        let cli = Cli::parse_from(["spindel-sim", "--seed", "1"]);
        let mut setup = SimConfig::from_toml(EXAMPLE, &cli)
            .unwrap()
            .spindles
            .remove(0);
        setup.noise.scale = noise;
        setup
    }

    #[test]
    fn ohne_rauschen_misst_die_spindel_die_wahre_kurve() {
        let mut spindle = DigitalSpindle::new(altbier(0.0)).unwrap();
        for day in [0u32, 1, 2, 3, 5, 8] {
            let t = DAY * day;
            let p = spindle.measure(t, None);
            let truth = spindle.setup().profile.gravity_at(t).value();
            assert!(
                (p.gravity - truth).abs() < 0.002,
                "Tag {day}: {} vs {truth}",
                p.gravity
            );
        }
    }

    #[test]
    fn payload_felder() {
        let mut spindle = DigitalSpindle::new(altbier(1.0)).unwrap();
        let when: DateTime<Utc> = "2026-12-08T10:00:00Z".parse().unwrap();
        let p = spindle.measure(Duration::ZERO, Some(when));
        assert_eq!(p.name, "Altbier");
        assert_eq!(p.id, DeviceId::Number(1001));
        assert_eq!(p.interval_s, 900);
        assert_eq!(p.temp_units, TempUnit::Celsius);
        assert_eq!(p.sim_time, Some(when));
        // Abgefüllt mit 18 °C, gemessen in DS18B20-Schritten
        assert!((p.temperature - 18.0).abs() < 0.2, "{}", p.temperature);
        assert!((p.temperature / 0.0625 - (p.temperature / 0.0625).round()).abs() < 1e-9);
        // Beispielkalibrierung: 11,5 °P bei ca. 48°
        assert!((46.0..=50.0).contains(&p.angle_deg), "{}", p.angle_deg);
    }

    #[test]
    fn temperatur_folgt_dem_modell_unabhaengig_vom_messintervall() {
        // Eine Messung nach 3 Tagen vs. 288 Messungen im 15-min-Takt: gleiche Sudtemperatur
        let mut once = DigitalSpindle::new(altbier(0.0)).unwrap();
        once.measure(3 * DAY, None);
        let mut often = DigitalSpindle::new(altbier(0.0)).unwrap();
        for n in 0..=288u32 {
            often.measure(15 * MINUTE * n, None);
        }
        let diff = (once.wort_temperature_c() - often.wort_temperature_c()).abs();
        assert!(diff < 1e-9, "Abweichung {diff}");
    }

    #[test]
    fn gleicher_seed_gleiche_messwerte() {
        let mut a = DigitalSpindle::new(altbier(1.0)).unwrap();
        let mut b = DigitalSpindle::new(altbier(1.0)).unwrap();
        for n in 0..50u32 {
            let t = 15 * MINUTE * n;
            assert_eq!(a.measure(t, None), b.measure(t, None));
        }
    }

    #[test]
    fn zeit_rueckwaerts_rechnet_temperatur_nicht_zurueck() {
        let mut spindle = DigitalSpindle::new(altbier(0.0)).unwrap();
        spindle.measure(DAY, None);
        let after_day = spindle.wort_temperature_c();
        spindle.measure(Duration::ZERO, None);
        assert_eq!(spindle.wort_temperature_c(), after_day);
    }
}
