CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT
CREATE TABLE import_sources (seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, project TEXT NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL) STRICT
CREATE TABLE snapshots (seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, project TEXT NOT NULL, kind TEXT NOT NULL, parent TEXT REFERENCES snapshots(id), import_source TEXT REFERENCES import_sources(id), payload TEXT NOT NULL, created_at TEXT NOT NULL) STRICT
CREATE TABLE locks (project TEXT NOT NULL, ordinal INTEGER NOT NULL, snapshot_id TEXT NOT NULL UNIQUE REFERENCES snapshots(id), reason TEXT NOT NULL, locked_at TEXT NOT NULL, PRIMARY KEY (project, ordinal)) STRICT
CREATE INDEX snapshots_project_seq ON snapshots (project, seq)
CREATE INDEX import_sources_project_seq ON import_sources (project, seq)
CREATE TRIGGER meta_no_update BEFORE UPDATE ON meta BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER meta_no_delete BEFORE DELETE ON meta BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER import_sources_no_update BEFORE UPDATE ON import_sources BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER import_sources_no_delete BEFORE DELETE ON import_sources BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER snapshots_no_update BEFORE UPDATE ON snapshots BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER snapshots_no_delete BEFORE DELETE ON snapshots BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER locks_no_update BEFORE UPDATE ON locks BEGIN SELECT RAISE(ABORT, 'append-only'); END
CREATE TRIGGER locks_no_delete BEFORE DELETE ON locks BEGIN SELECT RAISE(ABORT, 'append-only'); END
