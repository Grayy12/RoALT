CREATE TABLE timetable (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    account_ids   TEXT NOT NULL,
    favourite_ids TEXT NOT NULL,
    minute_of_day INTEGER NOT NULL CHECK (minute_of_day BETWEEN 0 AND 1439),
    every_days    INTEGER NOT NULL CHECK (every_days BETWEEN 1 AND 30),
    starts_on     INTEGER NOT NULL,
    start_closed  INTEGER NOT NULL,
    enabled       INTEGER NOT NULL,
    last_run_day  INTEGER,
    last_note     TEXT
);
