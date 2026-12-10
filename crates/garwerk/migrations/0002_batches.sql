-- Ein Sud = eine Spindel in einem Zeitraum. Die Messungen werden über
-- (spindle_id, Zeitraum) zugeordnet, die Messtabelle bleibt unverändert.
CREATE TABLE batches (
    id          INTEGER PRIMARY KEY,
    spindle_id  TEXT    NOT NULL,          -- wie measurements.spindle_id
    name        TEXT    NOT NULL,
    started_at  TEXT    NOT NULL,          -- UTC, Format wie measurements.timestamp
    ended_at    TEXT,                      -- NULL = läuft noch
    og_plato    REAL,                      -- Stammwürze per Handmessung, optional
    CHECK (ended_at IS NULL OR ended_at > started_at)
);

-- Höchstens ein laufender Sud pro Spindel
CREATE UNIQUE INDEX batches_one_open_per_spindle ON batches (spindle_id) WHERE ended_at IS NULL;
