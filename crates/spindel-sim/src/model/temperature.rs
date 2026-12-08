//! Sudtemperatur im Gärtank: Gärungswärme, Wärmeaustausch mit dem Keller,
//! Eintauchkühler und Heizdecke.
//!
//! Simuliert wird die **Sudtemperatur**, also das, was die Spindel misst.
//! Kellertemperatur, Kühler und Heizdecke sind nur Randbedingungen.
//!
//! # Wärmebilanz
//!
//! ```text
//! C · dT/dt = P_gärung(t) − (C / τ) · (T − T_keller) − P_kühlen · kühlt(t) + P_heizen · heizt(t)
//! ```
//!
//! - `C`: Wärmekapazität des Suds (Volumen · Dichte · spez. Wärmekapazität)
//! - `τ`: passive Zeitkonstante des Tanks: wie schnell sich der Sud ohne Regelung
//!   und ohne Gärung an die Kellertemperatur angleicht
//! - `P_gärung`: proportional zur Abbaurate in °P/Tag und zum Volumen
//! - Kühlen/Heizen: ein Regler wie die üblichen Hobby-Regler (STC-1000, Inkbird):
//!   Kühlen ab `Soll + d`, Heizen ab `Soll − d`, beides aus, sobald der Sollwert
//!   erreicht ist. Kühlen und Heizen laufen nie gleichzeitig.
//!
//! # Integration
//!
//! [`WortTemperature::step`] rechnet intern in Teilschritten von höchstens 60 s.
//! Pro Teilschritt ist der Reglerzustand fest, die Gleichung damit linear, und es
//! wird die exakte Exponential-Lösung verwendet. Das ist stabil, auch wenn der
//! Zeitraffer große Schritte macht.
//!
//! # Bewusste Vereinfachungen
//!
//! - Kellertemperatur konstant, Sud gut durchmischt (keine Temperaturschichtung)
//! - Kühler und Heizdecke wirken sofort mit ihrer effektiven Leistung
//!   (keine Trägheit von Kühlschlange oder Tankwand)
//! - Keine Rückwirkung der Temperatur auf die Gärgeschwindigkeit
//! - Sensor-Effekte der Spindel (Rauschen, Auflösung) gehören nach `noise.rs`

use std::fmt;
use std::ops::RangeInclusive;
use std::time::Duration;

const SECS_PER_DAY: f64 = 86_400.0;

/// Dichte der Würze in kg/L (Näherung, 12–16 °P ≈ 1.048–1.065).
const WORT_DENSITY_KG_PER_L: f64 = 1.05;

/// Spezifische Wärmekapazität der Würze in J/(kg·K) (Näherung, Wasser: 4186).
const WORT_SPECIFIC_HEAT: f64 = 4000.0;

/// Gärungswärme pro kg **scheinbar** vergorenem Extrakt, in J/kg.
///
/// Näherung, noch nicht gegen eine Quelle geprüft: ca. 590 kJ je kg *wirklich*
/// vergorenem Extrakt. Der wirkliche Extraktabbau beträgt ca. 82 % des scheinbaren.
const HEAT_PER_KG_APPARENT_EXTRACT: f64 = 590_000.0 * 0.82;

/// Maximale Länge eines internen Rechenschritts (Auflösung des Reglers).
const MAX_SUBSTEP: Duration = Duration::from_secs(60);

/// Hefetyp mit der in der eigenen Brauerei üblichen Gärtemperatur.
///
/// Typische Werte der Hefetypen (allgemeine Brauliteratur):
///
/// | | obergärig | untergärig |
/// |---|---|---|
/// | Gärtemperatur | 18–22 °C | 4–9 °C, teilweise bis 14 °C |
/// | Gärdauer bis Gärende | 4 Tage bis 2 Wochen | 2 bis 6 Wochen (inkl. Nachgärung) |
/// | Hefe | steigt auf, wird oben abgeschöpft | sinkt ab |
/// | Beispiele | Altbier, Kölsch, Weizen, Ale | Pils, Helles, Märzen, Bock |
///
/// In der eigenen Brauerei: untergärig 14 °C, obergärig 21 °C (Standard-Sollwert).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
pub enum YeastType {
    /// Untergärig: 14 °C
    #[serde(rename = "untergaerig")]
    BottomFermenting,
    /// Obergärig: 21 °C
    #[serde(rename = "obergaerig")]
    TopFermenting,
}

impl YeastType {
    /// Übliche Abfüll- und Gärtemperatur in °C.
    pub fn standard_temp_c(self) -> f64 {
        match self {
            Self::BottomFermenting => 14.0,
            Self::TopFermenting => 21.0,
        }
    }

    /// Typischer Gärtemperaturbereich in °C (siehe Tabelle oben).
    ///
    /// Dient nur als Plausibilitätsprüfung: Werte außerhalb sind erlaubt, die
    /// Konfiguration gibt dann eine Warnung aus.
    pub fn typical_temp_range_c(self) -> RangeInclusive<f64> {
        match self {
            Self::BottomFermenting => 4.0..=14.0,
            Self::TopFermenting => 18.0..=22.0,
        }
    }
}

impl fmt::Display for YeastType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BottomFermenting => "untergärig",
            Self::TopFermenting => "obergärig",
        })
    }
}

/// Gärtank und Umgebung.
#[derive(Debug, Clone, PartialEq)]
pub struct VesselParams {
    /// Sudvolumen in Litern
    pub volume_l: f64,
    /// Kellertemperatur in °C (konstant)
    pub ambient_c: f64,
    /// Passive Zeitkonstante τ des Tanks (ohne Regelung)
    pub passive_lag: Duration,
}

/// Temperaturregler mit Eintauchkühler und Heizdecke (Hobby-Niveau).
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerParams {
    /// Solltemperatur in °C
    pub setpoint_c: f64,
    /// Schaltdifferenz `d` in K: Kühlen ab `Soll + d`, Heizen ab `Soll − d`, aus bei `Soll`
    pub switching_diff_k: f64,
    /// Effektive Kühlleistung in W, solange der Kühler läuft (0 = kein Kühler)
    pub cooling_power_w: f64,
    /// Effektive Heizleistung in W, die im Sud ankommt (0 = keine Heizung)
    pub heating_power_w: f64,
    /// Messfehler des Reglerfühlers in K (Fühler zeigt `T + Offset`)
    pub sensor_offset_k: f64,
}

/// Was der Regler gerade tut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlMode {
    #[default]
    Off,
    Cooling,
    Heating,
}

/// Ungültige Parameter für [`WortTemperature`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ThermalError {
    #[error("Temperaturen und Fühler-Offset müssen endliche Zahlen sein")]
    NonFiniteTemperature,
    #[error("Sudvolumen muss größer als 0 L sein, war {0} L")]
    InvalidVolume(f64),
    #[error("Passive Zeitkonstante τ des Tanks muss größer als 0 sein")]
    ZeroPassiveLag,
    #[error("Kühl- und Heizleistung müssen ≥ 0 W sein, war {0} W")]
    InvalidPower(f64),
    #[error("Schaltdifferenz muss ≥ 0 K sein, war {0} K")]
    InvalidSwitchingDiff(f64),
}

/// Sudtemperatur mit Zustand (Temperatur, Reglerzustand, Laufzeiten).
#[derive(Debug, Clone, PartialEq)]
pub struct WortTemperature {
    vessel: VesselParams,
    controller: Option<ControllerParams>,
    current_c: f64,
    mode: ControlMode,
    cooling_runtime: Duration,
    heating_runtime: Duration,
    /// Wärmekapazität des Suds in J/K
    heat_capacity: f64,
}

impl WortTemperature {
    /// Startet bei der Abfülltemperatur `pitch_c` (°C). Ohne `controller` gärt der Sud ungeregelt.
    pub fn new(
        vessel: VesselParams,
        controller: Option<ControllerParams>,
        pitch_c: f64,
    ) -> Result<Self, ThermalError> {
        if !vessel.ambient_c.is_finite() || !pitch_c.is_finite() {
            return Err(ThermalError::NonFiniteTemperature);
        }
        if !(vessel.volume_l.is_finite() && vessel.volume_l > 0.0) {
            return Err(ThermalError::InvalidVolume(vessel.volume_l));
        }
        if vessel.passive_lag.is_zero() {
            return Err(ThermalError::ZeroPassiveLag);
        }
        if let Some(c) = &controller {
            if !c.setpoint_c.is_finite() || !c.sensor_offset_k.is_finite() {
                return Err(ThermalError::NonFiniteTemperature);
            }
            for power in [c.cooling_power_w, c.heating_power_w] {
                if !is_non_negative_finite(power) {
                    return Err(ThermalError::InvalidPower(power));
                }
            }
            if !is_non_negative_finite(c.switching_diff_k) {
                return Err(ThermalError::InvalidSwitchingDiff(c.switching_diff_k));
            }
        }

        let heat_capacity = vessel.volume_l * WORT_DENSITY_KG_PER_L * WORT_SPECIFIC_HEAT;
        let mut temp = Self {
            vessel,
            controller,
            current_c: pitch_c,
            mode: ControlMode::Off,
            cooling_runtime: Duration::ZERO,
            heating_runtime: Duration::ZERO,
            heat_capacity,
        };
        temp.update_mode();
        Ok(temp)
    }

    pub fn vessel(&self) -> &VesselParams {
        &self.vessel
    }

    pub fn controller(&self) -> Option<&ControllerParams> {
        self.controller.as_ref()
    }

    /// Aktuelle Sudtemperatur in °C.
    pub fn current_c(&self) -> f64 {
        self.current_c
    }

    /// Kühlt, heizt oder ruht der Regler gerade?
    pub fn mode(&self) -> ControlMode {
        self.mode
    }

    /// Gesamtlaufzeit des Kühlers seit dem Abfüllen.
    pub fn cooling_runtime(&self) -> Duration {
        self.cooling_runtime
    }

    /// Gesamtlaufzeit der Heizdecke seit dem Abfüllen.
    pub fn heating_runtime(&self) -> Duration {
        self.heating_runtime
    }

    /// Gärungswärme in W bei einer Abbaurate in °P/Tag.
    pub fn fermentation_heat_w(&self, rate_plato_per_day: f64) -> f64 {
        let wort_kg = self.vessel.volume_l * WORT_DENSITY_KG_PER_L;
        let extract_kg_per_day = rate_plato_per_day.max(0.0) / 100.0 * wort_kg;
        extract_kg_per_day * HEAT_PER_KG_APPARENT_EXTRACT / SECS_PER_DAY
    }

    /// Rechnet die Temperatur um `dt` weiter und gibt den neuen Wert zurück.
    ///
    /// `rate_plato_per_day` gilt als konstant über den Schritt. Am genauesten ist
    /// die Rate zur **Schrittmitte**, z. B. `profile.rate_at(t + dt / 2)`.
    pub fn step(&mut self, dt: Duration, rate_plato_per_day: f64) -> f64 {
        let tau = self.vessel.passive_lag.as_secs_f64();
        // Wärmeverlust an den Keller pro K Temperaturdifferenz
        let loss_w_per_k = self.heat_capacity / tau;
        let fermentation_w = self.fermentation_heat_w(rate_plato_per_day);

        let mut remaining = dt;
        while !remaining.is_zero() {
            let sub = remaining.min(MAX_SUBSTEP);
            self.update_mode();

            let control_w = match (&self.controller, self.mode) {
                (Some(c), ControlMode::Cooling) => -c.cooling_power_w,
                (Some(c), ControlMode::Heating) => c.heating_power_w,
                _ => 0.0,
            };
            // Gleichgewichtstemperatur bei festem Reglerzustand
            let equilibrium = self.vessel.ambient_c + (fermentation_w + control_w) / loss_w_per_k;
            let alpha = 1.0 - (-sub.as_secs_f64() / tau).exp();
            self.current_c += (equilibrium - self.current_c) * alpha;

            match self.mode {
                ControlMode::Cooling => self.cooling_runtime += sub,
                ControlMode::Heating => self.heating_runtime += sub,
                ControlMode::Off => {}
            }
            remaining -= sub;
        }
        self.current_c
    }

    /// Regler: Kühlen ab `Soll + d`, Heizen ab `Soll − d`, aus beim Erreichen von `Soll`.
    fn update_mode(&mut self) {
        let Some(c) = &self.controller else {
            self.mode = ControlMode::Off;
            return;
        };
        let measured = self.current_c + c.sensor_offset_k;
        let sp = c.setpoint_c;
        let d = c.switching_diff_k;

        // Laufendes Kühlen/Heizen hört erst am Sollwert auf. Danach ist der Regler
        // mindestens einen Teilschritt aus, er springt nie direkt Kühlen ↔ Heizen.
        self.mode = match self.mode {
            ControlMode::Cooling if measured > sp => ControlMode::Cooling,
            ControlMode::Heating if measured < sp => ControlMode::Heating,
            ControlMode::Cooling | ControlMode::Heating => ControlMode::Off,
            ControlMode::Off if c.cooling_power_w > 0.0 && measured >= sp + d => {
                ControlMode::Cooling
            }
            ControlMode::Off if c.heating_power_w > 0.0 && measured <= sp - d => {
                ControlMode::Heating
            }
            ControlMode::Off => ControlMode::Off,
        };
    }
}

fn is_non_negative_finite(x: f64) -> bool {
    x.is_finite() && x >= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::fermentation::FermentationProfile;
    use garwerk_core::units::Plato;

    const MINUTE: Duration = Duration::from_secs(60);
    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_secs(86_400);

    /// Eigener Keller: im Schnitt ca. 18 °C
    const CELLAR_C: f64 = 18.0;

    /// Gedämmter Milchtank: τ geschätzt (siehe README)
    const PASSIVE_LAG: Duration = Duration::from_secs(96 * 3600);

    /// 190 L im gedämmten, doppelwandigen Milchtank
    fn tank(ambient_c: f64) -> VesselParams {
        VesselParams {
            volume_l: 190.0,
            ambient_c,
            passive_lag: PASSIVE_LAG,
        }
    }

    /// Kühler und Heizdecke, Leistungen geschätzt
    fn controller(setpoint_c: f64) -> ControllerParams {
        ControllerParams {
            setpoint_c,
            switching_diff_k: 0.5,
            cooling_power_w: 400.0,
            heating_power_w: 30.0, // effektiv, Decke heizt durch die Dämmung
            sensor_offset_k: 0.0,
        }
    }

    fn vollbier() -> FermentationProfile {
        FermentationProfile::new(Plato(12.0), Plato(2.5), DAY, 10 * DAY).unwrap()
    }

    /// Simuliert `total` in Schritten von `dt` mit der Abbaurate zur Schrittmitte.
    /// Liefert (Zeit, Temperatur, Reglerzustand) nach jedem Schritt.
    fn simulate(
        temp: &mut WortTemperature,
        dt: Duration,
        total: Duration,
    ) -> Vec<(Duration, f64, ControlMode)> {
        let profile = vollbier();
        let mut t = Duration::ZERO;
        let mut out = Vec::new();
        while t < total {
            let rate = profile.rate_at(t + dt / 2);
            t += dt;
            let c = temp.step(dt, rate);
            out.push((t, c, temp.mode()));
        }
        out
    }

    fn min_max(series: &[(Duration, f64, ControlMode)], after: Duration) -> (f64, f64) {
        series
            .iter()
            .filter(|s| s.0 > after)
            .fold((f64::MAX, f64::MIN), |(lo, hi), s| {
                (lo.min(s.1), hi.max(s.1))
            })
    }

    #[test]
    fn standardtemperaturen_der_hefetypen() {
        assert_eq!(YeastType::BottomFermenting.standard_temp_c(), 14.0);
        assert_eq!(YeastType::TopFermenting.standard_temp_c(), 21.0);
        // Eigene Standardtemperaturen liegen im typischen Bereich
        for yeast in [YeastType::BottomFermenting, YeastType::TopFermenting] {
            assert!(
                yeast
                    .typical_temp_range_c()
                    .contains(&yeast.standard_temp_c())
            );
        }
    }

    #[test]
    fn passiv_nach_tau_ist_abstand_auf_1_durch_e() {
        let mut temp = WortTemperature::new(tank(CELLAR_C), None, 22.0).unwrap();
        let after_tau = temp.step(PASSIVE_LAG, 0.0);
        let expected = CELLAR_C + 4.0 * (-1.0f64).exp();
        assert!((after_tau - expected).abs() < 1e-9, "war {after_tau}");
    }

    #[test]
    fn gaerungswaerme_in_plausibler_groessenordnung() {
        let mut temp = WortTemperature::new(tank(CELLAR_C), None, CELLAR_C).unwrap();
        // 190 L, 1 °P/Tag ≈ 2 kg scheinbarer Extrakt pro Tag
        let heat = temp.fermentation_heat_w(1.0);
        assert!((heat - 11.2).abs() < 0.1, "war {heat} W");
        // Gleichgewicht ohne Regelung: ΔT = P · τ / C
        temp.step(60 * DAY, 1.0);
        let expected = CELLAR_C + heat * PASSIVE_LAG.as_secs_f64() / (190.0 * 1.05 * 4000.0);
        assert!((temp.current_c() - expected).abs() < 1e-3);
    }

    #[test]
    fn ohne_regelung_temperaturpeak_nach_gaerpeak() {
        let mut temp = WortTemperature::new(tank(CELLAR_C), None, CELLAR_C).unwrap();
        let series = simulate(&mut temp, 15 * MINUTE, 15 * DAY);
        let (t_max, _, _) = series
            .iter()
            .copied()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        assert!(
            t_max > vollbier().peak_at(),
            "Peak {t_max:?} vor dem Gärpeak"
        );
    }

    #[test]
    fn warm_abgefuellt_wird_heruntergekuehlt() {
        // Untergärig, mit Kellertemperatur abgefüllt: Kühler zieht auf 14 °C
        let mut temp =
            WortTemperature::new(tank(CELLAR_C), Some(controller(14.0)), CELLAR_C).unwrap();
        assert_eq!(temp.mode(), ControlMode::Cooling);
        let series = simulate(&mut temp, 15 * MINUTE, DAY);
        let reached = series.iter().find(|s| s.1 <= 14.0).map(|s| s.0);
        assert!(
            reached.is_some_and(|t| t <= 12 * HOUR),
            "Sollwert nicht in 12 h erreicht: {reached:?}"
        );
    }

    #[test]
    fn untergaerig_kuehler_haelt_zwischen_soll_und_soll_plus_d() {
        let mut temp = WortTemperature::new(tank(CELLAR_C), Some(controller(14.0)), 14.0).unwrap();
        let series = simulate(&mut temp, 15 * MINUTE, 15 * DAY);
        let (min, max) = min_max(&series, Duration::ZERO);
        assert!((14.45..=14.55).contains(&max), "max {max}");
        assert!((13.95..=14.05).contains(&min), "min {min}");

        let switch_ons = series
            .windows(2)
            .filter(|w| w[0].2 != ControlMode::Cooling && w[1].2 == ControlMode::Cooling)
            .count();
        assert!(switch_ons >= 5, "Kühler nur {switch_ons}× eingeschaltet");
        // Keller wärmer als Soll: Heizdecke darf nie anspringen
        assert_eq!(temp.heating_runtime(), Duration::ZERO);
    }

    #[test]
    fn obergaerig_heizdecke_zieht_hoch_und_haelt() {
        // Mit Kellertemperatur abgefüllt, Soll 21 °C
        let mut temp =
            WortTemperature::new(tank(CELLAR_C), Some(controller(21.0)), CELLAR_C).unwrap();
        assert_eq!(temp.mode(), ControlMode::Heating);
        let series = simulate(&mut temp, 15 * MINUTE, 15 * DAY);

        // Heizdecke schaltet am Sollwert ab
        let reached = series
            .iter()
            .find(|s| s.2 != ControlMode::Heating)
            .map(|s| s.0);
        assert!(
            reached.is_some_and(|t| t <= 36 * HOUR),
            "Sollwert nicht in 36 h erreicht: {reached:?}"
        );
        let (min, max) = min_max(&series, 2 * DAY);
        assert!(min >= 20.45 && max <= 21.55, "{min} … {max}");
        assert!(temp.heating_runtime() > 12 * HOUR);
    }

    #[test]
    fn kuehlen_und_heizen_nie_gegeneinander() {
        // Schaltdifferenz 0: härtester Fall, trotzdem kein direkter Wechsel Kühlen ↔ Heizen
        let mut c = controller(18.0);
        c.switching_diff_k = 0.0;
        let mut temp = WortTemperature::new(tank(CELLAR_C), Some(c), 18.0).unwrap();
        let series = simulate(&mut temp, MINUTE, 5 * DAY);
        let flips = series
            .windows(2)
            .filter(|w| {
                matches!(
                    (w[0].2, w[1].2),
                    (ControlMode::Cooling, ControlMode::Heating)
                        | (ControlMode::Heating, ControlMode::Cooling)
                )
            })
            .count();
        assert_eq!(flips, 0);
    }

    #[test]
    fn ohne_heizdecke_faellt_sud_unter_soll() {
        // Obergärig 21 °C, aber nur Kühler: Sud gleicht sich dem Keller an
        let mut c = controller(21.0);
        c.heating_power_w = 0.0;
        let mut temp = WortTemperature::new(tank(CELLAR_C), Some(c), 21.0).unwrap();
        let series = simulate(&mut temp, 15 * MINUTE, 15 * DAY);
        assert!(series.iter().all(|s| s.2 != ControlMode::Heating));
        assert_eq!(temp.heating_runtime(), Duration::ZERO);
        assert!(temp.current_c() < 19.0, "war {}", temp.current_c());
    }

    #[test]
    fn fuehler_offset_verschiebt_regeltemperatur() {
        // Fühler zeigt 1 K zu viel → Sud wird ca. 1 K unter Soll gehalten (13,0 … 13,5 °C)
        let mut c = controller(14.0);
        c.sensor_offset_k = 1.0;
        let mut temp = WortTemperature::new(tank(CELLAR_C), Some(c), 14.0).unwrap();
        let series = simulate(&mut temp, 15 * MINUTE, 10 * DAY);
        let settled: Vec<f64> = series.iter().filter(|s| s.0 > DAY).map(|s| s.1).collect();
        let mean = settled.iter().sum::<f64>() / settled.len() as f64;
        assert!((13.0..=13.5).contains(&mean), "Mittel {mean}");
    }

    #[test]
    fn schrittweite_aendert_ergebnis_kaum() {
        let make = || WortTemperature::new(tank(CELLAR_C), Some(controller(14.0)), 17.0).unwrap();
        let fine = simulate(&mut make(), MINUTE, 10 * DAY);
        let coarse = simulate(&mut make(), 15 * MINUTE, 10 * DAY);
        for (i, (t, coarse_c, _)) in coarse.iter().enumerate() {
            let (t_fine, fine_c, _) = fine[(i + 1) * 15 - 1];
            assert_eq!(*t, t_fine);
            assert!(
                (coarse_c - fine_c).abs() < 0.05,
                "bei {t:?}: {coarse_c} vs {fine_c}"
            );
        }
    }

    #[test]
    fn laufzeiten_werden_gezaehlt() {
        let mut temp = WortTemperature::new(tank(25.0), Some(controller(14.0)), 25.0).unwrap();
        temp.step(HOUR, 0.0);
        assert_eq!(temp.cooling_runtime(), HOUR);
        assert_eq!(temp.heating_runtime(), Duration::ZERO);

        let mut temp = WortTemperature::new(tank(5.0), Some(controller(21.0)), 5.0).unwrap();
        temp.step(HOUR, 0.0);
        assert_eq!(temp.heating_runtime(), HOUR);
        assert_eq!(temp.cooling_runtime(), Duration::ZERO);
    }

    #[test]
    fn ungueltige_parameter_werden_abgelehnt() {
        let mut v = tank(CELLAR_C);
        v.volume_l = 0.0;
        assert_eq!(
            WortTemperature::new(v, None, 16.0),
            Err(ThermalError::InvalidVolume(0.0))
        );

        let mut v = tank(CELLAR_C);
        v.passive_lag = Duration::ZERO;
        assert_eq!(
            WortTemperature::new(v, None, 16.0),
            Err(ThermalError::ZeroPassiveLag)
        );

        assert_eq!(
            WortTemperature::new(tank(CELLAR_C), None, f64::NAN),
            Err(ThermalError::NonFiniteTemperature)
        );

        let mut c = controller(14.0);
        c.cooling_power_w = -1.0;
        assert_eq!(
            WortTemperature::new(tank(CELLAR_C), Some(c), 16.0),
            Err(ThermalError::InvalidPower(-1.0))
        );

        let mut c = controller(14.0);
        c.heating_power_w = f64::INFINITY;
        assert!(matches!(
            WortTemperature::new(tank(CELLAR_C), Some(c), 16.0),
            Err(ThermalError::InvalidPower(_))
        ));

        let mut c = controller(14.0);
        c.switching_diff_k = f64::NAN;
        assert!(matches!(
            WortTemperature::new(tank(CELLAR_C), Some(c), 16.0),
            Err(ThermalError::InvalidSwitchingDiff(_))
        ));
    }
}
