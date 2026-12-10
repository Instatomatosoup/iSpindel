//! Der Kalman-Filter mit den Standardwerten aus `[filter]` gegen simulierte
//! Gärungen mit bekannter wahrer Kurve. Details und Raster über die Einstellwerte:
//! `cargo run -p garwerk --release --example filter_abstimmung`.

#[path = "common/szenarien.rs"]
mod szenarien;

use garwerk::config::default_processing_params;

#[test]
fn standardwerte_sind_in_allen_szenarien_brauchbar() {
    let params = default_processing_params().gravity;
    for s in szenarien::all() {
        let r = szenarien::score(&s, params);
        let name = s.name;
        assert_eq!(r.restarts, 0, "{name}: {r:?}");
        // Mindestens halbiert gegenüber den Rohwerten, absolut klein
        assert!(r.rmse < 0.5 * r.raw_rmse, "{name}: {r:?}");
        assert!(r.rmse < 0.12, "{name}: {r:?}");
        assert!(r.max_error < 0.6, "{name}: {r:?}");
        assert!(r.rate_rmse < 0.7, "{name}: {r:?}");
    }
}

#[test]
fn ueberschaetztes_messrauschen_schadet_wenig() {
    // 1,5-fach zu groß: etwas glatter und träger, aber weiter brauchbar
    let mut params = default_processing_params().gravity;
    params.measurement_sd_plato *= 1.5;
    for s in szenarien::all() {
        let r = szenarien::score(&s, params);
        assert_eq!(r.restarts, 0, "{}: {r:?}", s.name);
        assert!(r.rmse < 0.15, "{}: {r:?}", s.name);
    }
}

#[test]
fn geglaettete_kurve_ist_in_allen_szenarien_genauer() {
    let params = default_processing_params().gravity;
    for s in szenarien::all() {
        let forward = szenarien::score(&s, params);
        let smoothed = szenarien::score_smoothed(&s, params);
        let name = s.name;
        assert!(
            smoothed.rmse < forward.rmse,
            "{name}: {smoothed:?} vs {forward:?}"
        );
        assert!(smoothed.rate_rmse < forward.rate_rmse, "{name}");
        assert!(smoothed.max_error < 0.2, "{name}: {smoothed:?}");
        assert!(smoothed.rate_rmse < 0.2, "{name}: {smoothed:?}");
    }
}

#[test]
fn zwischenbericht_und_endreport_unterscheiden_sich_nur_am_rand() {
    // 12 h vor dem Ende eines Zwischenberichts ist die Kurve praktisch endgültig
    let params = default_processing_params().gravity;
    for s in szenarien::all() {
        let ((g_max, _), (r_max, _)) = szenarien::edge_revision(&s, params, 12);
        assert!(g_max < 0.05, "{}: Extrakt {g_max}", s.name);
        assert!(r_max < 0.2, "{}: Rate {r_max}", s.name);
    }
}

#[test]
fn unsicherheit_der_geglaetteten_rate_ist_ehrlich() {
    // Wahre Rate liegt in mindestens 90 % der Punkte innerhalb ±2σ
    let params = default_processing_params().gravity;
    for s in szenarien::all() {
        let (_, smoothed) = szenarien::rate_coverage(&s, params);
        assert!(smoothed > 0.9, "{}: {smoothed}", s.name);
    }
}
