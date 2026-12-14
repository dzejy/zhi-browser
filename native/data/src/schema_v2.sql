-- Applied atomically after checking v1 in the same profile. No reindex is
-- needed: only source references, never copies of page bodies, are added.
ALTER TABLE citations RENAME COLUMN updated TO note_version;

CREATE TABLE excerpt_origins (
    copy INTEGER PRIMARY KEY REFERENCES records(id) ON DELETE CASCADE,
    source INTEGER REFERENCES records(id) ON DELETE SET NULL,
    version INTEGER NOT NULL
) STRICT;
CREATE INDEX by_origin ON excerpt_origins(source);

CREATE TABLE watches (
    source INTEGER PRIMARY KEY REFERENCES records(id) ON DELETE CASCADE,
    config TEXT NOT NULL,
    state TEXT NOT NULL
) STRICT;

CREATE TABLE local_files (
    source INTEGER PRIMARY KEY REFERENCES records(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL,
    filename TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    page INTEGER NOT NULL
) STRICT;

CREATE TABLE exclusions (
    workspace INTEGER NOT NULL,
    environment INTEGER NOT NULL,
    host TEXT NOT NULL,
    PRIMARY KEY(workspace,environment,host)
) STRICT, WITHOUT ROWID;
CREATE INDEX by_host ON records(workspace,environment,host);

-- Revocation invalidates all locators immediately. An independent, explicitly
-- created copy is searchable until its owner chooses to remove it too.
CREATE TRIGGER detach_origins AFTER UPDATE OF purging ON records
WHEN new.purging=1 AND old.purging=0
BEGIN
    UPDATE citations SET source=NULL,version=0,start=0,end=0 WHERE source=old.id;
    UPDATE excerpt_origins SET source=NULL,version=0 WHERE source=old.id;
    DELETE FROM watches WHERE source=old.id;
    DELETE FROM local_files WHERE source=old.id;
END;
PRAGMA user_version=2;
