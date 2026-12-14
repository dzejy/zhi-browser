-- Created inside an immediate transaction. A fresh DB receives both tags together.
PRAGMA application_id = 0x5A484935;
PRAGMA user_version = 1;

CREATE TABLE profile (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    identity TEXT NOT NULL,
    state_revision INTEGER NOT NULL DEFAULT 0,
    state_json TEXT,
    sha256 TEXT,
    erase_epoch INTEGER NOT NULL DEFAULT 0,
    pending_checkpoint INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO profile(singleton,identity) VALUES(1,lower(hex(randomblob(16))));

CREATE TABLE records (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    workspace INTEGER NOT NULL, environment INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    tab INTEGER NOT NULL, document INTEGER NOT NULL,
    title TEXT NOT NULL, url TEXT NOT NULL, host TEXT NOT NULL,
    body TEXT NOT NULL, anchor TEXT NOT NULL, folder TEXT NOT NULL,
    position INTEGER NOT NULL,
    created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK(version>0),
    -- An import key is an opaque hash, never a URL or a legacy path.
    import_key TEXT,
    batch TEXT,
    purging INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX by_kind ON records(workspace,environment,kind,updated_ms DESC,id DESC);
CREATE INDEX by_scope ON records(workspace,environment,updated_ms DESC,id DESC);
CREATE INDEX by_url ON records(workspace,environment,kind,url);
CREATE INDEX by_batch ON records(batch) WHERE batch IS NOT NULL;
CREATE INDEX by_erase ON records(purging) WHERE purging=1;
CREATE UNIQUE INDEX by_import ON records(workspace,environment,import_key)
    WHERE import_key IS NOT NULL;
CREATE TABLE removed (
    workspace INTEGER NOT NULL, environment INTEGER NOT NULL, import_key TEXT NOT NULL,
    PRIMARY KEY(workspace,environment,import_key)
) STRICT, WITHOUT ROWID;

-- Active entries only. Queries always join records again to enforce scope & revocation.
CREATE VIRTUAL TABLE words USING fts5(
    title, url, body, anchor, folder,
    content='records', content_rowid='id', tokenize='trigram'
);
INSERT INTO words(words,rank) VALUES('secure-delete',1);
CREATE TRIGGER insert_index AFTER INSERT ON records
BEGIN
    INSERT INTO words(rowid,title,url,body,anchor,folder)
      VALUES(new.id,new.title,new.url,new.body,new.anchor,new.folder);
END;
CREATE TRIGGER update_index AFTER UPDATE OF title,url,body,anchor,folder ON records
BEGIN
    INSERT INTO words(words,rowid,title,url,body,anchor,folder)
      VALUES('delete',old.id,old.title,old.url,old.body,old.anchor,old.folder);
    INSERT INTO words(rowid,title,url,body,anchor,folder)
      VALUES(new.id,new.title,new.url,new.body,new.anchor,new.folder);
END;
CREATE TRIGGER remove_index AFTER DELETE ON records
BEGIN
    INSERT INTO words(words,rowid,title,url,body,anchor,folder)
      VALUES('delete',old.id,old.title,old.url,old.body,old.anchor,old.folder);
END;

-- Historical versions of intentionally saved material, never passive visit entries.
CREATE TABLE revisions (
    id INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    version INTEGER NOT NULL,
    payload TEXT NOT NULL,
    PRIMARY KEY(id,version)
) STRICT, WITHOUT ROWID;

-- A conclusion links to an exact source version and a slice of the saved passage.
-- Keep the conclusion after a source is removed, discarding all locator material.
CREATE TABLE citations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    note INTEGER NOT NULL REFERENCES records(id) ON DELETE CASCADE,
    source INTEGER REFERENCES records(id) ON DELETE SET NULL,
    version INTEGER NOT NULL, start INTEGER NOT NULL, end INTEGER NOT NULL,
    note_line INTEGER NOT NULL,
    updated INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX by_note ON citations(note);
CREATE INDEX by_source ON citations(source);

CREATE TABLE imports (
    batch TEXT PRIMARY KEY, format TEXT NOT NULL,
    workspace INTEGER NOT NULL, environment INTEGER NOT NULL,
    created_ms INTEGER NOT NULL, count INTEGER NOT NULL
) STRICT;
