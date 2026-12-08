//! Gibt Gärkurve und Sudtemperatur eines Profils als CSV aus (Test- und Debug-Hilfe).
//!
//! ```text
//! cargo run -p spindel-sim --example kurve > kurve.csv                     # untergärig, 14 °C
//! cargo run -p spindel-sim --example kurve -- --obergaerig > kurve_og.csv  # obergärig, 21 °C
//! ```
//!
//! Profil anpassen: die Konstanten unten ändern.
//!
//! Die Sudtemperatur wird zweimal gerechnet: mit Regler (Kühler + Heizdecke,
//! `temperatur_c`) und zum Vergleich ohne Regelung (`ungeregelt_c`). Auf stderr
//! steht eine Zusammenfassung, damit sie nicht in der CSV landet.

use std::time::Duration;

use garwerk_core::units::Plato;
use spindel_sim::model::fermentation::FermentationProfile;
use spindel_sim::model::temperature::{
    ControlMode, ControllerParams, VesselParams, WortTemperature, YeastType,
};

// Gärprofil
const OG: f64 = 12.0;
const FG: f64 = 2.5;
const LAG_HOURS: f64 = 24.0;
const DURATION_HOURS: f64 = 240.0;

// Tank und Keller
const VOLUME_L: f64 = 190.0;
const AMBIENT_C: f64 = 18.0; // Garage/Feierraum, grober Mittelwert
const PASSIVE_LAG_HOURS: f64 = 96.0; // Schätzung, gedämmter Milchtank

// Regler mit Eintauchkühler und Heizdecke
const COOLING_POWER_W: f64 = 400.0; // Schätzung, Alfa-Laval MK 403 L unbekannt
const HEATING_POWER_W: f64 = 30.0; // Schätzung, kommt durch die Dämmung im Sud an
const SWITCHING_DIFF_K: f64 = 0.5;
const SENSOR_OFFSET_K: f64 = 0.0;

// Ausgabe
const SHOW_HOURS: u64 = 240;
const STEP_MINUTES: u64 = 15;
/// Ab hier gilt die Temperatur als eingeregelt (für die Zusammenfassung)
const SETTLED_AFTER_HOURS: f64 = 24.0;

fn hours(n: f64) -> Duration {
    Duration::from_secs_f64(n * 3600.0)
}

fn main() -> anyhow::Result<()> {
    // Abfülltemperatur: untergärig etwas zu warm (Kühler zieht runter),
    // obergärig mit Kellertemperatur (Heizdecke zieht hoch)
    let (yeast, pitch_c) = if std::env::args().any(|a| a == "--obergaerig") {
        (YeastType::TopFermenting, 18.0)
    } else {
        (YeastType::BottomFermenting, 16.0)
    };

    let profile = FermentationProfile::new(
        Plato(OG),
        Plato(FG),
        hours(LAG_HOURS),
        hours(DURATION_HOURS),
    )?;
    let vessel = VesselParams {
        volume_l: VOLUME_L,
        ambient_c: AMBIENT_C,
        passive_lag: hours(PASSIVE_LAG_HOURS),
    };
    let controller = ControllerParams {
        setpoint_c: yeast.standard_temp_c(),
        switching_diff_k: SWITCHING_DIFF_K,
        cooling_power_w: COOLING_POWER_W,
        heating_power_w: HEATING_POWER_W,
        sensor_offset_k: SENSOR_OFFSET_K,
    };
    let mut controlled = WortTemperature::new(vessel.clone(), Some(controller), pitch_c)?;
    let mut uncontrolled = WortTemperature::new(vessel, None, pitch_c)?;

    let dt = Duration::from_secs(STEP_MINUTES * 60);
    let end = Duration::from_secs(SHOW_HOURS * 3600);
    let mut t = Duration::ZERO;
    let mut uncontrolled_peak = (Duration::ZERO, f64::MIN);
    let mut controlled_range = (f64::MAX, f64::MIN);

    println!(
        "tag,extrakt_plato,rate_plato_pro_tag,aktivitaet,fortschritt,temperatur_c,ungeregelt_c,kuehlen,heizen,gaerwaerme_w"
    );
    loop {
        let rate = profile.rate_at(t);
        println!(
            "{:.4},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{},{},{:.1}",
            t.as_secs_f64() / 86_400.0,
            profile.gravity_at(t).value(),
            rate,
            profile.activity_at(t),
            profile.progress_at(t),
            controlled.current_c(),
            uncontrolled.current_c(),
            u8::from(controlled.mode() == ControlMode::Cooling),
            u8::from(controlled.mode() == ControlMode::Heating),
            controlled.fermentation_heat_w(rate),
        );
        if uncontrolled.current_c() > uncontrolled_peak.1 {
            uncontrolled_peak = (t, uncontrolled.current_c());
        }
        if t >= hours(SETTLED_AFTER_HOURS) {
            let c = controlled.current_c();
            controlled_range = (controlled_range.0.min(c), controlled_range.1.max(c));
        }
        if t >= end {
            break;
        }
        // Rate zur Schrittmitte, siehe WortTemperature::step
        let mid_rate = profile.rate_at(t + dt / 2);
        controlled.step(dt, mid_rate);
        uncontrolled.step(dt, mid_rate);
        t += dt;
    }

    let h = |d: Duration| d.as_secs_f64() / 3600.0;
    let share = |d: Duration| h(d) / h(end) * 100.0;
    let sp = yeast.standard_temp_c();
    eprintln!(
        "Szenario:             {yeast:?}, Soll {sp:.1} °C, abgefüllt mit {pitch_c:.1} °C, Keller {AMBIENT_C:.1} °C"
    );
    eprintln!(
        "Gärpeak:              {:.1} h, {:.1} W Gärungswärme",
        h(profile.peak_at()),
        controlled.fermentation_heat_w(profile.rate_at(profile.peak_at()))
    );
    eprintln!(
        "Ungeregelt:           Peak {:.2} °C nach {:.1} h ({:.1} h nach Gärpeak)",
        uncontrolled_peak.1,
        h(uncontrolled_peak.0),
        h(uncontrolled_peak.0) - h(profile.peak_at())
    );
    eprintln!(
        "Geregelt (ab {SETTLED_AFTER_HOURS:.0} h):   {:.2} … {:.2} °C (Kühlen ab {:.1}, Heizen ab {:.1} °C)",
        controlled_range.0,
        controlled_range.1,
        sp + SWITCHING_DIFF_K,
        sp - SWITCHING_DIFF_K
    );
    eprintln!(
        "Laufzeiten:           Kühler {:.1} h ({:.1} %), Heizdecke {:.1} h ({:.1} %)",
        h(controlled.cooling_runtime()),
        share(controlled.cooling_runtime()),
        h(controlled.heating_runtime()),
        share(controlled.heating_runtime())
    );
    Ok(())
}
