-- 버전 4 프로그램이 만든 DB. 이미 쓰는 PC에 있는 모양이므로 고치지 않는다.
CREATE TABLE roots (
    id     INTEGER PRIMARY KEY,
    path   TEXT NOT NULL UNIQUE,
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1))
) STRICT;
CREATE TABLE files (
    id            INTEGER PRIMARY KEY,
    root_id       INTEGER NOT NULL REFERENCES roots (id),
    path          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    name_key      TEXT NOT NULL,
    path_key      TEXT NOT NULL,
    size          INTEGER NOT NULL,
    modified_ms   INTEGER NOT NULL, -- 유닉스 시각(밀리초)
    volume_serial INTEGER,
    file_id       BLOB,             -- Windows 파일 ID는 128비트까지 있다
    missing       INTEGER NOT NULL DEFAULT 0 CHECK (missing IN (0, 1)),
    memo          TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE TABLE tags (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE file_tags (
    file_id INTEGER NOT NULL REFERENCES files (id),
    tag_id  INTEGER NOT NULL REFERENCES tags (id),
    PRIMARY KEY (file_id, tag_id)
) STRICT, WITHOUT ROWID;
CREATE TABLE folders (
    id        INTEGER PRIMARY KEY,
    uid       BLOB NOT NULL UNIQUE DEFAULT (randomblob(16)),
    parent_id INTEGER REFERENCES folders (id), -- 맨 위 폴더는 NULL
    name      TEXT NOT NULL
) STRICT;
CREATE TABLE folder_files (
    folder_id INTEGER NOT NULL REFERENCES folders (id),
    file_id   INTEGER NOT NULL REFERENCES files (id),
    PRIMARY KEY (folder_id, file_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX folder_files_by_file ON folder_files (file_id);
CREATE TABLE notes (
    id        INTEGER PRIMARY KEY,
    uid       BLOB NOT NULL UNIQUE DEFAULT (randomblob(16)),
    title     TEXT NOT NULL,
    body      TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE TABLE folder_notes (
    folder_id INTEGER NOT NULL REFERENCES folders (id),
    note_id   INTEGER NOT NULL REFERENCES notes (id),
    PRIMARY KEY (folder_id, note_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX folder_notes_by_note ON folder_notes (note_id);
CREATE TABLE not_same (
    old_id INTEGER NOT NULL REFERENCES files (id),
    new_id INTEGER NOT NULL REFERENCES files (id),
    PRIMARY KEY (old_id, new_id)
) STRICT, WITHOUT ROWID;
PRAGMA application_id = 0x46544459;
PRAGMA user_version = 4;

-- 파일 `a`에 태그 '계약'과 메모가 있고, 폴더 '안'에 들어 있다. 노트는 '안'에 둘, '위'에 하나다.
INSERT INTO roots (id, path) VALUES (1, 'r');
INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms, memo)
VALUES (1, 1, 'a', 'a', 'a', 'a', 1, 1, '메모');
INSERT INTO tags (id, name, name_key) VALUES (1, '계약', '계약');
INSERT INTO file_tags (file_id, tag_id) VALUES (1, 1);
INSERT INTO folders (id, uid, parent_id, name)
VALUES (5, x'05', NULL, '위'), (2, x'02', 5, '안');
INSERT INTO folder_files (folder_id, file_id) VALUES (2, 1);
INSERT INTO notes (id, uid, title, body)
VALUES (3, x'13', '회의', '첫 줄'), (4, x'14', '할 일', ''), (7, x'17', '예산', '표');
INSERT INTO folder_notes (folder_id, note_id) VALUES (2, 3), (5, 4), (2, 7), (5, 7);
