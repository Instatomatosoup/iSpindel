//! Gibt die Gärkurve eines Profils als CSV aus, z. B. zum Anschauen in einer Tabellenkalkulation.
//!
//! Start: `cargo run -p spindel-sim --example kurve > kurve.csv`
//! Profil anpassen: die Konstanten unten ändern.

use std::time::Duration;

use garwerk_core::units::Plato;
use spindel_sim::model::fermentation::FermentationProfile;

const OG: f64 = 12.0;
const FG: f64 = 2.5;
const LAG_DAYS: f64 = 1.0;
const DURATION_DAYS: f64 = 10.0;
/// Wie weit die Kurve ausgegeben wird
const SHOW_DAYS: u64 = 10;
const STEP_HOURS: u64 = 4;

fn main() -> anyhow::Result<()> {
    let days = |n: f64| Duration::from_secs_f64(n * 86_400.0);
    let profile =
        FermentationProfile::new(Plato(OG), Plato(FG), days(LAG_DAYS), days(DURATION_DAYS))?;

    println!("tag,extrakt_plato,rate_plato_pro_tag,aktivitaet,fortschritt");
    for hour in (0..=SHOW_DAYS * 24).step_by(STEP_HOURS as usize) {
        let t = Duration::from_secs(hour * 3600);
        println!(
            "{:.3},{:.3},{:.3},{:.3},{:.3}",
            hour as f64 / 24.0,
            profile.gravity_at(t).value(),
            profile.rate_at(t),
            profile.activity_at(t),
            profile.progress_at(t),
        );
    }
    Ok(())
}
