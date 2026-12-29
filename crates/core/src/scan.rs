//! 다시 훑기. 훑은 결과를 DB와 맞추고, 태그와 메모가 같은 파일에 남게 한다.
//! 파일 행과 태그, 메모는 어떤 경우에도 지우지 않는다.

use std::{
    collections::HashMap,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, TransactionBehavior, params};

use crate::{
    Result,
    platform::FileIds,
    roots::{self, Root},
    text::search_key,
    walk::{FileEntry, Unseen, Walk, walk},
};

/// 다시 훑은 결과 중 사용자가 알아야 할 것.
#[derive(Debug, Default)]
pub struct Report {
    /// 확인하지 못한 곳. 이 아래의 파일은 사라진 것으로 표시하지 않았다.
    pub unseen: Vec<Unseen>,
    /// 태그와 메모가 다른 파일의 것일 수 있는 경로.
    pub unsure: Vec<String>,
}

/// 등록된 폴더를 모두 훑어 DB에 반영한다. 취소하거나 실패하면 DB는 그대로다.
pub fn rescan(
    conn: &mut Connection,
    ids: FileIds,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Report> {
    let mut scanned = Vec::new();
    // 오래 걸릴 수 있으므로 훑는 동안에는 DB를 잠그지 않는다.
    for root in roots::list(conn)? {
        let walk = walk(Path::new(&root.path), ids, &mut cancelled)?;
        scanned.push((root, walk));
    }
    apply(conn, scanned)
}

/// 훑은 결과를 한 트랜잭션으로 반영한다. 파일 시스템은 건드리지 않는다.
pub fn apply(conn: &mut Connection, scanned: Vec<(Root, Walk)>) -> Result<Report> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // 훑는 동안 뺀 폴더의 파일은 이미 다른 폴더 소속일 수 있다.
    let active = roots::list(&tx)?;
    let scanned: Vec<_> = scanned
        .into_iter()
        .filter(|(root, _)| active.contains(root))
        .collect();
    let mut rows = read_rows(&tx)?;
    let files: Vec<_> = scanned
        .iter()
        .flat_map(|(root, walk)| walk.files.iter().map(|file| (root.id, file)))
        .collect();

    let mut pairs = Pairs::new(files.len(), rows.len());
    pairs.match_paths(&files, &rows);

    let hidden: Vec<&Path> = scanned
        .iter()
        .flat_map(|(_, walk)| {
            let unseen = walk.unseen.iter().map(|u| u.path.as_path());
            unseen.chain(walk.links.iter().map(PathBuf::as_path))
        })
        .collect();
    // 그 자리에 파일이 없다는 것을 이번에 확인했는지.
    let is_gone = |row: &Row| {
        let path = Path::new(&row.path);
        let in_root = |(root, _): &(Root, Walk)| {
            root.id == row.root_id && within(path, Path::new(&root.path))
        };
        scanned.iter().any(in_root) && !hidden.iter().any(|h| within(path, h))
    };

    let ids = Ids {
        files: index_ids(files.iter().map(|(_, file)| id_of(file))),
        rows: index_ids(rows.iter().map(|row| row.file_id)),
    };
    let moved = pairs.match_cycles(&files, &rows, &ids);
    pairs.match_ids(&files, &rows, &ids, is_gone);

    let mut report = Report {
        unsure: unsure_paths(&files, &rows, &pairs, &ids),
        ..Report::default()
    };
    // 경로는 겹칠 수 없으므로, 서로 맞바꿀 행은 먼저 임시 경로로 비켜 둔다.
    for r in moved {
        let row = &mut rows[r];
        row.path = format!("moving:{}", row.id);
        tx.execute(
            "UPDATE files SET path = ?1 WHERE id = ?2",
            params![row.path, row.id],
        )?;
    }
    write_files(&tx, &files, &rows, &pairs)?;
    for (root, walk) in &scanned {
        let lost = rows.iter().zip(&pairs.file_of).filter(|(row, file)| {
            file.is_none() && row.root_id == root.id && !row.missing && is_gone(row)
        });
        let lost: Vec<i64> = lost.map(|(row, _)| row.id).collect();
        // 드라이브가 빠진 자리에 빈 폴더만 남아 있을 수 있다.
        let is_empty = walk.files.is_empty() && walk.unseen.is_empty() && walk.links.is_empty();
        if is_empty && !lost.is_empty() {
            let reason = "등록된 폴더가 비어 있습니다. 드라이브가 연결되어 있는지 확인하세요";
            report.unseen.push(Unseen {
                path: PathBuf::from(&root.path),
                reason: io::Error::new(ErrorKind::NotFound, reason).into(),
            });
            continue;
        }
        for id in lost {
            tx.execute("UPDATE files SET missing = 1 WHERE id = ?1", [id])?;
        }
    }
    tx.commit()?;
    let unseen = scanned.into_iter().flat_map(|(_, walk)| walk.unseen);
    report.unseen.extend(unseen);
    Ok(report)
}

/// 드라이브 번호와 그 안의 파일 번호. 드라이브가 다르면 파일 번호가 같아도 다른 파일이다.
type Id = (i64, [u8; 16]);

/// 파일을 버려도 ID는 그대로다. 휴지통의 파일은 옮긴 파일이 아니므로 모르는 것으로 본다.
fn id_of(file: &FileEntry) -> Option<Id> {
    let in_bin = |path: &str| {
        let mut parts = Path::new(path).components();
        parts.any(|part| part.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
    };
    if in_bin(&file.path) {
        return None;
    }
    file.file_id.map(|id| (id.volume_serial, id.id))
}

/// ID마다 그 ID를 가진 것의 순번. 여럿이면 어느 것인지 알 수 없으므로 `None`이다.
type IdIndex = HashMap<Id, Option<usize>>;

fn index_ids(ids: impl Iterator<Item = Option<Id>>) -> IdIndex {
    let mut index = HashMap::new();
    for (i, id) in ids.enumerate() {
        if let Some(id) = id {
            index
                .entry(id)
                .and_modify(|only| *only = None)
                .or_insert(Some(i));
        }
    }
    index
}

struct Ids {
    files: IdIndex,
    rows: IdIndex,
}

/// DB의 파일 행.
struct Row {
    id: i64,
    root_id: i64,
    path: String,
    size: i64,
    modified_ms: i64,
    file_id: Option<Id>,
    missing: bool,
}

/// 뺀 폴더의 행까지 모두 읽는다. 경로와 파일 ID가 겹치는지 알려면 모두 봐야 한다.
fn read_rows(conn: &Connection) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT id, root_id, path, size, modified_ms, volume_serial, file_id, missing FROM files",
    )?;
    let rows = stmt.query_map([], |r| {
        let (volume, file_id): (Option<i64>, Option<[u8; 16]>) = (r.get(5)?, r.get(6)?);
        Ok(Row {
            id: r.get(0)?,
            root_id: r.get(1)?,
            path: r.get(2)?,
            size: r.get(3)?,
            modified_ms: r.get(4)?,
            file_id: volume.zip(file_id),
            missing: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 훑은 파일과 DB 행의 짝. 값은 서로의 순번이고, `None`이면 아직 짝이 없다.
struct Pairs {
    row_of: Vec<Option<usize>>,
    file_of: Vec<Option<usize>>,
}

impl Pairs {
    fn new(files: usize, rows: usize) -> Self {
        Self {
            row_of: vec![None; files],
            file_of: vec![None; rows],
        }
    }

    fn join(&mut self, file: usize, row: usize) {
        self.row_of[file] = Some(row);
        self.file_of[row] = Some(file);
    }

    fn match_paths(&mut self, files: &[(i64, &FileEntry)], rows: &[Row]) {
        let by_path: HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .map(|(r, row)| (row.path.as_str(), r))
            .collect();
        for (f, (_, file)) in files.iter().enumerate() {
            if let Some(&r) = by_path.get(file.path.as_str()) {
                self.join(f, r);
            }
        }
        if IGNORE_CASE {
            self.match_paths_ignoring_case(files, rows);
        }
    }

    /// 경로로 이은 것 중 파일끼리 자리를 맞바꾼 것을 찾아 ID를 따라 다시 잇고,
    /// 자리가 바뀐 행을 돌려준다. 한 바퀴 돌아 제자리로 오지 않으면 저장하면서
    /// ID만 바뀐 것일 수 있으므로 경로로 이은 그대로 둔다.
    fn match_cycles(&mut self, files: &[(i64, &FileEntry)], rows: &[Row], ids: &Ids) -> Vec<usize> {
        // 이 행의 경로에 지금 있는 파일과, 그 파일의 원래 행. ID가 하나씩만 있을 때만
        // 따라가므로 서로 다른 행이 같은 행으로 이어지지 않는다.
        let next = |r: usize| {
            let f = self.file_of[r]?;
            let id = id_of(files[f].1)?;
            if rows[r].file_id? == id {
                return None;
            }
            ids.files[&id]?;
            let original = (*ids.rows.get(&id)?)?;
            Some((f, original))
        };
        let mut seen = vec![false; rows.len()];
        let mut moves = Vec::new();
        for start in 0..rows.len() {
            let mut steps = Vec::new();
            let mut at = start;
            while !seen[at] {
                seen[at] = true;
                let Some(step) = next(at) else {
                    break;
                };
                steps.push(step);
                at = step.1;
            }
            if at == start {
                moves.extend(steps);
            }
        }
        for &(f, r) in &moves {
            self.join(f, r);
        }
        moves.into_iter().map(|(_, r)| r).collect()
    }

    /// 옮기거나 이름을 바꾼 파일을 옛 행에 잇는다.
    /// 옛 자리를 확인하지 못했으면 파일이 아직 거기 있을 수 있으므로 잇지 않는다.
    fn match_ids(
        &mut self,
        files: &[(i64, &FileEntry)],
        rows: &[Row],
        ids: &Ids,
        is_gone: impl Fn(&Row) -> bool,
    ) {
        for (f, (_, file)) in files.iter().enumerate() {
            if self.row_of[f].is_none()
                && let Some(id) = id_of(file)
                && ids.files[&id].is_some()
                && let Some(&Some(r)) = ids.rows.get(&id)
                && self.file_of[r].is_none()
                && is_gone(&rows[r])
            {
                self.join(f, r);
            }
        }
    }

    /// 대소문자만 다른 경로를 잇는다. 후보가 여럿이면 잇지 않는다.
    fn match_paths_ignoring_case(&mut self, files: &[(i64, &FileEntry)], rows: &[Row]) {
        let mut groups: HashMap<String, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (f, _) in self.row_of.iter().enumerate().filter(|(_, r)| r.is_none()) {
            let key = search_key(&files[f].1.path);
            groups.entry(key).or_default().0.push(f);
        }
        for (r, _) in self.file_of.iter().enumerate().filter(|(_, f)| f.is_none()) {
            if let Some((_, group)) = groups.get_mut(&search_key(&rows[r].path)) {
                group.push(r);
            }
        }
        for (group_files, group_rows) in groups.values() {
            for &f in group_files {
                // 검색 키는 정규화 형태까지 무시하므로 경로로 다시 비교한다.
                let path = Path::new(&files[f].1.path);
                let same = |other: &str| {
                    let other = Path::new(other);
                    within(path, other) && within(other, path)
                };
                let mut same_rows = group_rows.iter().filter(|&&r| same(&rows[r].path));
                let same_files = group_files.iter().filter(|&&f| same(&files[f].1.path));
                if let (Some(&r), None, 1) =
                    (same_rows.next(), same_rows.next(), same_files.count())
                {
                    self.join(f, r);
                }
            }
        }
    }
}

/// 태그와 메모가 다른 파일의 것일 수 있는 경로. 파일 ID와 DB의 기록이 어긋나는데
/// 어느 쪽이 맞는지 정할 수 없어 행을 옮기지 않은 경우다.
fn unsure_paths(
    files: &[(i64, &FileEntry)],
    rows: &[Row],
    pairs: &Pairs,
    ids: &Ids,
) -> Vec<String> {
    let is_unsure = |file: &FileEntry, row: Option<usize>| {
        let Some(id) = id_of(file) else {
            return false;
        };
        let id_is_known = ids.rows.contains_key(&id);
        match row.map(|r| rows[r].file_id) {
            None | Some(None) => id_is_known,
            Some(Some(old)) => old != id && (id_is_known || ids.files.contains_key(&old)),
        }
    };
    let pairs = files.iter().zip(&pairs.row_of);
    pairs
        .filter(|((_, file), row)| is_unsure(file, **row))
        .map(|((_, file), _)| file.path.clone())
        .collect()
}

/// 짝이 있는 행은 값이 달라졌을 때만 고치고, 짝이 없는 파일은 새 행으로 넣는다.
fn write_files(
    conn: &Connection,
    files: &[(i64, &FileEntry)],
    rows: &[Row],
    pairs: &Pairs,
) -> Result<()> {
    let mut insert = conn.prepare(
        "INSERT INTO files
         (root_id, path, name, name_key, path_key, size, modified_ms, volume_serial, file_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    let mut update = conn.prepare(
        "UPDATE files SET root_id = ?1, path = ?2, name = ?3, name_key = ?4, path_key = ?5,
         size = ?6, modified_ms = ?7, volume_serial = ?8, file_id = ?9, missing = 0
         WHERE id = ?10",
    )?;
    for (&(root_id, file), row) in files.iter().zip(&pairs.row_of) {
        let row = row.map(|r| &rows[r]);
        // 이번에 ID를 얻지 못했어도 저장해 둔 ID는 지우지 않는다.
        let file_id = id_of(file).or(row.and_then(|row| row.file_id));
        if let Some(row) = row
            && row.root_id == root_id
            && row.path == file.path
            && row.size == file.size
            && row.modified_ms == file.modified_ms
            && row.file_id == file_id
            && !row.missing
        {
            continue;
        }
        let (volume, id) = file_id.unzip();
        let (name_key, path_key) = (search_key(&file.name), search_key(&file.path));
        let (path, name, size, time) = (&file.path, &file.name, file.size, file.modified_ms);
        match row {
            Some(row) => update.execute(params![
                root_id, path, name, name_key, path_key, size, time, volume, id, row.id
            ])?,
            None => insert.execute(params![
                root_id, path, name, name_key, path_key, size, time, volume, id
            ])?,
        };
    }
    Ok(())
}

/// 현재 운영체제의 규칙으로 비교한다. Windows는 대소문자를 구별하지 않는다.
const IGNORE_CASE: bool = cfg!(windows);

/// `path`가 `folder`와 같거나 그 아래에 있는지.
fn within(path: &Path, folder: &Path) -> bool {
    roots::is_within(path, folder, IGNORE_CASE)
}
