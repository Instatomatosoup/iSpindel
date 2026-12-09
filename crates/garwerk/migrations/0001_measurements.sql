-- Eine Zeile pro empfangenem iSpindel-Paket, Rohdaten wie gesendet.
-- Filter, Kalibrierung und Sude kommen später und verändern diese Tabelle nicht.
CREATE TABLE measurements (
    id               INTEGER PRIMARY KEY,
    -- Zeitpunkt, unter dem die Messung gilt: UTC, feste Breite, sortierbar
    -- ("2026-12-08T17:32:11.000Z")
    timestamp        TEXT    NOT NULL,
    -- 'received' = Empfangszeit am Server, 'sim_time' = vom Simulator (--accept-sim-time)
    timestamp_source TEXT    NOT NULL CHECK (timestamp_source IN ('received', 'sim_time')),
    spindle_id       TEXT    NOT NULL,  -- Text: GravityMon sendet die ID als Hex
    spindle_name     TEXT    NOT NULL,
    angle_deg        REAL    NOT NULL,
    temperature_c    REAL    NOT NULL,  -- immer °C, umgerechnet falls in °F/K gesendet
    gravity          REAL    NOT NULL,  -- wie gesendet (Ergebnis der Kalibrierformel der Spindel)
    battery_v        REAL    NOT NULL,
    rssi_dbm         INTEGER NOT NULL,
    interval_s       INTEGER NOT NULL,
    raw_json         TEXT    NOT NULL   -- Paket im Original, zum späteren Neuberechnen
);

-- Typische Abfrage: alle Messungen einer Spindel in einem Zeitraum (ein Sud)
CREATE INDEX measurements_spindle_time ON measurements (spindle_id, timestamp);
