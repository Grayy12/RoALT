ALTER TABLE remote_devices ADD COLUMN scope TEXT;
CREATE TABLE remote_schedules (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id  TEXT NOT NULL REFERENCES remote_devices(id) ON DELETE CASCADE,
    at         INTEGER NOT NULL,
    action     TEXT NOT NULL,
    target     BLOB,
    state      TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'running', 'done', 'missed')),
    note       TEXT,
    created_at INTEGER NOT NULL
);
