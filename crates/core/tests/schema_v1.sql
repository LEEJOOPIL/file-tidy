-- 버전 1 프로그램이 만든 DB. 이미 쓰는 PC에 있는 모양이므로 고치지 않는다.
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
PRAGMA application_id = 0x46544459;
PRAGMA user_version = 1;

-- 파일 `a`에 태그 '계약'과 메모가 있다.
INSERT INTO roots (id, path) VALUES (1, 'r');
INSERT INTO files (id, root_id, path, name, name_key, path_key, size, modified_ms, memo)
VALUES (1, 1, 'a', 'a', 'a', 'a', 1, 1, '메모');
INSERT INTO tags (id, name, name_key) VALUES (1, '계약', '계약');
INSERT INTO file_tags (file_id, tag_id) VALUES (1, 1);
