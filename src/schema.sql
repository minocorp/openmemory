-- A second place for copies belongs to one memory.
CREATE TABLE identity (id TEXT NOT NULL) STRICT;
INSERT INTO identity VALUES (lower(hex(randomblob(16))));

CREATE TABLE person (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  handle TEXT NOT NULL UNIQUE,
  owner INTEGER NOT NULL DEFAULT 0,
  seen_at TEXT,
  seen_before TEXT,
  removed_at TEXT
) STRICT;

CREATE TABLE change (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  person INTEGER NOT NULL REFERENCES person (id),
  agent TEXT NOT NULL,
  at TEXT NOT NULL,
  undone_at TEXT
) STRICT;

CREATE TABLE line (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  subject TEXT NOT NULL,
  label TEXT NOT NULL,
  text TEXT NOT NULL,
  why TEXT,
  unfinished INTEGER NOT NULL DEFAULT 0,
  person INTEGER NOT NULL REFERENCES person (id),
  agent TEXT NOT NULL,
  at TEXT NOT NULL,
  change INTEGER NOT NULL REFERENCES change (id),
  forgotten_by INTEGER REFERENCES change (id),
  filename TEXT,
  file BLOB
) STRICT;

CREATE INDEX line_change ON line (change);
CREATE INDEX line_forgotten_by ON line (forgotten_by) WHERE forgotten_by IS NOT NULL;

CREATE TABLE ending (
  line INTEGER NOT NULL,
  by INTEGER NOT NULL,
  PRIMARY KEY (line, by)
) STRICT, WITHOUT ROWID;

CREATE VIRTUAL TABLE word USING fts5 (
  subject, label, body, content = '', tokenize = 'porter unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE vocabulary USING fts5vocab (word, 'row');
INSERT INTO word (word, rank) VALUES ('secure-delete', 1);

CREATE TABLE connection (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  person INTEGER NOT NULL REFERENCES person (id),
  agent TEXT NOT NULL,
  place TEXT NOT NULL,
  token_hash TEXT UNIQUE,
  limited INTEGER NOT NULL DEFAULT 0,
  made_at TEXT NOT NULL,
  used_at TEXT
) STRICT;

CREATE TABLE connection_subject (
  connection INTEGER NOT NULL REFERENCES connection (id) ON DELETE CASCADE,
  subject TEXT NOT NULL,
  PRIMARY KEY (connection, subject)
) STRICT, WITHOUT ROWID;

CREATE TABLE browser (
  token_hash TEXT PRIMARY KEY,
  person INTEGER NOT NULL REFERENCES person (id),
  made_at TEXT NOT NULL,
  used_at TEXT NOT NULL
) STRICT, WITHOUT ROWID;
