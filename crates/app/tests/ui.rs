// 화면 파일이 문자열을 코드로 실행하거나 밖으로 연결하지 않는지 글자로 확인한다.

use std::{collections::BTreeSet, path::Path};

const FILES: [(&str, &str); 3] = [
    ("app.js", include_str!("../ui/app.js")),
    ("index.html", include_str!("../ui/index.html")),
    ("style.css", include_str!("../ui/style.css")),
];
const APP_JS: &str = FILES[0].1;
const INDEX_HTML: &str = FILES[1].1;
const MAIN: &str = include_str!("../src/main.rs");
const DRAG: &str = include_str!("../src/drag.rs");
const COMMANDS: &str = include_str!("../src/commands.rs");

/// 새 화면 파일을 더하면 아래 검사에도 넣어야 한다.
#[test]
fn every_file_is_checked() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let found: BTreeSet<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let checked = FILES.map(|(name, _)| name.to_string());
    assert_eq!(found, BTreeSet::from(checked));
}

#[test]
fn no_html_from_strings() {
    let forbidden = [
        "innerHTML",
        "outerHTML",
        "insertAdjacentHTML",
        "setHTML",
        "document.write",
        "createContextualFragment",
        "DOMParser",
        "srcdoc",
        "eval(",
        "Function(",
        "javascript:",
        "import(",
    ];
    for (name, content) in FILES {
        for word in forbidden {
            assert!(!content.contains(word), "{name}: {word}");
        }
    }
    // 화면 코드는 app.js에만 있다.
    assert_eq!(INDEX_HTML.matches("<script").count(), 1);
    assert!(INDEX_HTML.contains(r#"<script src="app.js" defer></script>"#));
}

#[test]
fn no_remote_address() {
    for (name, content) in FILES {
        for word in ["://", "\"//", "'//", "url(", "@import"] {
            assert!(!content.contains(word), "{name}: {word}");
        }
    }
}

/// 화면에서 값을 받는 명령과, 화면이 넘기는 모양, 명령이 받는 값. 경로는 어디에도 없다.
/// 파일을 여는 명령은 확인 여부도 그대로 적어, 묻지 않고 확인했다고 하는 것이 드러나게 한다.
const WITH_VALUES: [(&str, &[&str], &[&str]); 34] = [
    // 채널로는 끌고 있는 자리와 한 번만 쓰는 번호만 받는다.
    (
        "watch_drops",
        &["{ channel }"],
        &["channel: Channel<Dragged>"],
    ),
    ("forget_drop", &["{ ticket }"], &["ticket: u64"]),
    (
        "link_dropped",
        &["{ ticket, folder, epoch }"],
        &["ticket: u64", "folder: i64", "epoch: u64"],
    ),
    (
        "tidy_contents",
        &["{ id, epoch }"],
        &["id: i64", "epoch: u64"],
    ),
    // 하위 폴더는 그 안의 파일 번호와 몇 단계 안쪽인지로 가리킨다.
    (
        "computer_contents",
        &["{ root, inside, depth, epoch }"],
        &[
            "root: i64",
            "inside: Option<i64>",
            "depth: usize",
            "epoch: u64",
        ],
    ),
    // 옛 번호와 새 번호의 짝이다.
    ("moved_files", &["{ epoch }"], &["epoch: u64"]),
    (
        "link_files",
        &["{ pairs, merge, epoch }"],
        &["pairs: Vec<[i64; 2]>", "merge: bool", "epoch: u64"],
    ),
    (
        "refuse_files",
        &["{ old, new: ids, epoch }"],
        &["old: i64", "new: Vec<i64>", "epoch: u64"],
    ),
    // `parent`가 없으면 맨 위에 만든다.
    (
        "create_tidy_folder",
        &["{ parent, epoch, name }"],
        &["parent: Option<i64>", "epoch: u64", "name: String"],
    ),
    (
        "label_file",
        &["{ id, epoch, name }"],
        &["id: i64", "epoch: u64", "name: String"],
    ),
    (
        "rename_tidy_folder",
        &["{ id, epoch, name }"],
        &["id: i64", "epoch: u64", "name: String"],
    ),
    (
        "tidy_folder_size",
        &["{ id, epoch }"],
        &["id: i64", "epoch: u64"],
    ),
    (
        "delete_tidy_folder",
        &["{ id, epoch }"],
        &["id: i64", "epoch: u64"],
    ),
    (
        "create_note",
        &["{ folder, epoch, title }"],
        &["folder: i64", "epoch: u64", "title: String"],
    ),
    ("read_note", &["{ id, epoch }"], &["id: i64", "epoch: u64"]),
    // `old`와 `text`는 제목과 본문이다.
    (
        "save_note",
        &["{ id, epoch, old, text }"],
        &["id: i64", "epoch: u64", "old: NoteText", "text: NoteText"],
    ),
    // `items`는 종류와 번호의 목록이다.
    (
        "copy_items",
        &["{ items, folder, epoch }"],
        &["items: Vec<TidyItem>", "folder: i64", "epoch: u64"],
    ),
    // `from`은 원래 폴더, `folder`는 옮길 폴더다. 없으면 맨 위다.
    (
        "move_items",
        &["{ items, from, folder, epoch }"],
        &[
            "items: Vec<TidyItem>",
            "from: Option<i64>",
            "folder: Option<i64>",
            "epoch: u64",
        ],
    ),
    (
        "items_left",
        &["{ items, from, cut, epoch }"],
        &[
            "items: Vec<TidyItem>",
            "from: Option<i64>",
            "cut: bool",
            "epoch: u64",
        ],
    ),
    (
        "note_places",
        &["{ id, folder, epoch }"],
        &["id: i64", "folder: i64", "epoch: u64"],
    ),
    (
        "delete_note",
        &["{ id, folder, epoch }"],
        &["id: i64", "folder: i64", "epoch: u64"],
    ),
    (
        "file_details",
        &["{ id, epoch }"],
        &["id: i64", "epoch: u64"],
    ),
    (
        "add_tag",
        &["{ id, epoch, name }"],
        &["id: i64", "epoch: u64", "name: String"],
    ),
    (
        "remove_tag",
        &["{ id, epoch, name }"],
        &["id: i64", "epoch: u64", "name: String"],
    ),
    (
        "remove_folder",
        &["{ id, epoch }"],
        &["id: i64", "epoch: u64"],
    ),
    ("restore_backup", &["{ seen }"], &["seen: String"]),
    ("replace_backup", &["{ seen }"], &["seen: String"]),
    ("load_backup_file", &["{ seen }"], &["seen: String"]),
    (
        "search",
        &["{ query, tags, limit }"],
        &["query: String", "tags: Vec<String>", "limit: usize"],
    ),
    (
        "save_memo",
        &["{ id, epoch, old, text }"],
        &["id: i64", "epoch: u64", "old: String", "text: String"],
    ),
    ("set_unsaved", &["{ unsaved }"], &["unsaved: bool"]),
    (
        "open_file",
        &[
            "{ id, epoch, confirmed: false }",
            "{ id, epoch, confirmed: true }",
        ],
        &["id: i64", "epoch: u64", "confirmed: bool"],
    ),
    (
        "unlink_file",
        &["{ folder, id, epoch }"],
        &["folder: i64", "id: i64", "epoch: u64"],
    ),
    (
        "show_in_folder",
        &["{ id, epoch }"],
        &["id: i64", "epoch: u64"],
    ),
];

fn values_of(command: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    WITH_VALUES
        .iter()
        .find(|(name, ..)| *name == command)
        .map(|(_, sent, received)| (*sent, *received))
}

/// 화면이 부르는 명령과 등록한 명령이 같고, 화면은 정해 둔 명령에 정해 둔 값만 넘긴다.
#[test]
fn called_commands_are_registered() {
    let (_, list) = MAIN.split_once("generate_handler![").unwrap();
    let (list, _) = list.split_once(']').unwrap();
    let registered: BTreeSet<&str> = list
        .split(',')
        .map(|path| path.trim().rsplit("::").next().unwrap())
        .filter(|name| !name.is_empty())
        .collect();

    let called: BTreeSet<&str> = APP_JS
        .split("invoke(")
        .skip(1)
        .map(|rest| {
            let (name, rest) = rest
                .strip_prefix('"')
                .and_then(|rest| rest.split_once('"'))
                .unwrap_or_else(|| panic!("이름을 바로 적어야 한다: invoke({rest:.40}"));
            let allowed = match values_of(name) {
                Some((sent, _)) => sent.iter().map(|value| format!(", {value})")).collect(),
                None => vec![")".to_string()],
            };
            assert!(
                allowed.iter().any(|value| rest.starts_with(value)),
                "invoke(\"{name}\"{rest:.40}"
            );
            name
        })
        .collect();
    assert!(!called.is_empty());
    assert_eq!(called, registered);
    // 다른 이름으로 부르면 위 검사를 피해 간다.
    assert_eq!(
        APP_JS.matches("invoke").count(),
        1 + APP_JS.matches("invoke(").count()
    );
    assert!(!APP_JS.contains("__TAURI_INTERNALS__"));
}

/// Tauri가 보내는 끌어다 놓기 이벤트와 브라우저의 것에는 경로나 파일이 들어 있다. 화면은 둘 다
/// 듣지 않고, 프로그램이 경로 없이 알려 주는 채널 하나만 쓴다.
#[test]
fn page_never_gets_the_dropped_paths() {
    // 이벤트와 창을 다루는 Tauri의 다른 기능에는 손대지 않는다.
    assert_eq!(APP_JS.matches("__TAURI__").count(), 1);
    assert!(APP_JS.contains("const { invoke, Channel } = window.__TAURI__?.core ?? {};"));
    assert_eq!(APP_JS.matches("new Channel(").count(), 1);
    for word in ["listen(", "tauri:", "drag-", "dataTransfer", "dragover"] {
        assert!(!APP_JS.contains(word), "{word}");
    }
    // 프로그램도 정해 둔 채널로만 알리고, 경로를 기록으로 남기지 않는다.
    for source in [
        MAIN,
        COMMANDS,
        DRAG,
        include_str!("../src/drops.rs"),
        include_str!("../src/state.rs"),
    ] {
        for word in ["Emitter", "println!", "dbg!", "log::", "tracing"] {
            assert!(!source.contains(word), "{word}");
        }
    }
    // 창에 놓은 파일로 화면이 옮겨 가지 못하게 하는 것도 그대로다.
    assert!(MAIN.contains(".on_navigation(is_app_url)"));
}

/// Tauri는 놓은 파일의 핸들을 열므로 끌어다 놓기는 Tauri에 닿기 전에 가로챈다.
#[test]
fn tauri_never_handles_the_dropped_files() {
    assert_eq!(MAIN.matches("app.wry_plugin(DragPlugin(").count(), 1);
    // 창이 뜨기 전에 등록하고, Tauri가 넘겨주는 것은 기다리지 않는다.
    let (before, _) = MAIN.split_once("WebviewWindowBuilder::new(").unwrap();
    assert!(before.contains("app.wry_plugin(DragPlugin("));
    assert!(!MAIN.contains("DragDrop"));

    let (code, _) = DRAG.split_once("#[cfg(test)]").unwrap();
    let (_, body) = code.split_once(") -> bool {").unwrap();
    let (body, _) = body.split_once("\n    }").unwrap();
    let (other, drag) = body.split_once("};").unwrap();
    assert!(other.contains("drag_event(event) else"), "{other}");
    assert!(other.contains("return false;"), "{other}");
    assert!(drag.trim_end().ends_with("true"), "{drag}");
    // 창의 이벤트로도, 웹뷰의 이벤트로도 올 수 있다.
    for message in [
        "SynthesizedWindowEvent::DragDrop(",
        "Message::WebviewEvent(",
    ] {
        assert_eq!(code.matches(message).count(), 1, "{message}");
    }
    // 이벤트 루프 안에서 파일을 찾아보지 않는다.
    for word in ["std::fs", "is_file", "is_dir", "exists(", "metadata"] {
        assert!(!code.contains(word), "{word}");
    }
}

/// 놓을 수 없는 곳이면 넣지 않고, 놓은 번호는 어느 쪽이든 한 번에 하나의 명령에만 쓴다.
#[test]
fn refused_drop_is_forgotten() {
    let (_, body) = APP_JS.split_once("async function putFiles(").unwrap();
    let (body, _) = body.split_once("\n}").unwrap();
    let (refused, taken) = body.split_once("return;").unwrap();
    assert!(refused.contains("if (reason) {"), "{refused}");
    assert!(refused.contains(r#"invoke("forget_drop""#), "{refused}");
    assert!(taken.contains(r#"invoke("link_dropped""#), "{taken}");
    assert_eq!(APP_JS.matches("putFiles(").count(), 2);
}

/// 온라인 전용 파일은 먼저 물어야 한다. 확인했다고 하는 곳은 확인 창의 [열기]뿐이다.
#[test]
fn only_the_dialog_confirms_opening() {
    assert_eq!(APP_JS.matches("confirmed").count(), 2);
    assert_eq!(APP_JS.matches("confirmed: true").count(), 1);
    let (_, after) = APP_JS
        .split_once(r#"onPress(byId("open-confirm"), () => {"#)
        .unwrap();
    let (action, _) = after.split_once("\n});").unwrap();
    assert!(action.contains("confirmed: true"), "{action}");
    // 처음 초점은 취소에 있다.
    assert!(INDEX_HTML.contains(r#"<button id="open-cancel" type="button" autofocus>"#));
}

/// 백업을 되살리거나 덮어쓰는 명령은 무엇을 잃는지 알리는 확인 창의 단추만 부른다.
#[test]
fn only_the_dialogs_settle_the_backup() {
    for name in ["restore", "replace"] {
        let command = format!("{name}_backup");
        assert_eq!(APP_JS.matches(&command).count(), 1, "{name}");
        let passed = format!(r#"choice("{name}", (seen) => invoke("{command}", {{ seen }}));"#);
        assert!(APP_JS.contains(&passed), "{name}");
        // 처음 초점은 취소에 있다.
        let cancel = format!(r#"<button id="{name}-cancel" type="button" autofocus>취소"#);
        assert!(INDEX_HTML.contains(&cancel), "{name}");
    }
    let (_, body) = APP_JS.split_once("function choice(name, run) {").unwrap();
    let (body, _) = body.split_once("\n}").unwrap();
    assert_eq!(body.matches("run").count(), 1, "{body}");
    let (_, after) = body
        .split_once("onPress(byId(`${name}-confirm`), () => {")
        .unwrap();
    let (action, _) = after.split_once("\n  });").unwrap();
    assert!(action.contains("work(() => run(seen));"), "{action}");
}

/// 폴더와 노트를 지우는 명령은 무엇이 지워지는지 알리는 확인 창의 단추만 부른다.
#[test]
fn only_the_dialogs_delete_folders_and_notes() {
    for (name, command) in [
        ("delete-folder", "delete_tidy_folder"),
        ("delete-note", "delete_note"),
    ] {
        assert_eq!(APP_JS.matches(command).count(), 1, "{name}");
        let start = format!(r#"onPress(byId("{name}-confirm"), () => {{"#);
        let (_, after) = APP_JS.split_once(&start).unwrap();
        let (action, _) = after.split_once("\n});").unwrap();
        assert!(action.contains(command), "{action}");
        // 처음 초점은 취소에 있다.
        let cancel = format!(r#"<button id="{name}-cancel" type="button" autofocus>취소"#);
        assert!(INDEX_HTML.contains(&cancel), "{name}");
    }
}

/// 답을 기다리는 동안에도 글을 쓸 수 있으므로, 보이던 파일이나 노트를 바꾸는 곳은 모두 바로
/// 앞에서 저장하지 않은 글이 있는지 본다. 글을 버리는 것은 버릴지 물은 뒤뿐이다.
#[test]
fn unsaved_text_is_checked_right_before_closing() {
    let body = |start: &str| {
        let (_, after) = APP_JS.split_once(start).unwrap();
        after.split_once("\n}").unwrap().0
    };
    // 닫는 곳은 하나뿐이고, 쓴 글이 있으면 닫지 않는다.
    assert_eq!(APP_JS.matches("opened = null;").count(), 2);
    assert!(APP_JS.contains("let opened = null;"));
    let close = body("function closeDetails() {");
    let (before, _) = close.split_once("opened = null;").unwrap();
    assert!(
        before.contains("if (opened === null || hasUnsaved()) {"),
        "{close}"
    );
    // 다른 것을 여는 곳도 하나뿐이다.
    assert_eq!(APP_JS.matches("showItem(").count(), 2);
    let open = body("async function openDetails(");
    let (before, _) = open.split_once("showItem(").unwrap();
    assert!(
        before
            .trim_end()
            .ends_with("if (isOpened(item) || !hasUnsaved()) {"),
        "{open}"
    );
    // 버릴지 묻는 창과, 쓴 글도 사라진다고 알린 노트 지우기.
    assert_eq!(APP_JS.matches("discard()").count(), 3);
    for name in ["leave-discard", "delete-note-confirm"] {
        let start = format!(r#"onPress(byId("{name}"), "#);
        assert!(body(&start).contains("discard();"), "{name}");
    }
}

/// 글을 쓰는 칸의 내용은 정해 둔 함수만 바꾼다. 다른 곳에서 바꾸면 쓰던 글이 말없이 사라진다.
#[test]
fn written_text_is_replaced_only_by_the_agreed_functions() {
    let agreed: Vec<&str> = [
        "function discard() {",
        "function showFile(",
        "function showNote(",
        "function showItem(",
        "async function saveWrittenNote() {",
        "async function addNewTag() {",
    ]
    .iter()
    .map(|start| {
        assert_eq!(APP_JS.matches(start).count(), 1, "{start}");
        let (_, after) = APP_JS.split_once(start).unwrap();
        after.split_once("\n}").unwrap().0
    })
    .collect();
    for name in ["tagBox", "memoBox", "noteTitle", "noteBody"] {
        let change = format!("{name}.value = ");
        let inside: usize = agreed.iter().map(|b| b.matches(&change).count()).sum();
        assert!(inside > 0, "{name}");
        assert_eq!(APP_JS.matches(&change).count(), inside, "{name}");
        // 이름을 하나만 써야 위에서 센 것이 전부다.
        let id = match name {
            "tagBox" => "tag-name",
            "memoBox" => "memo",
            "noteTitle" => "note-title",
            _ => "note-body",
        };
        assert_eq!(APP_JS.matches(&format!("byId(\"{id}\")")).count(), 1);
    }
}

/// 지우기로 한 노트에는 답을 기다리는 동안 쓰지 못한다. 끝나면 지우지 못했어도 다시 쓴다.
#[test]
fn note_being_deleted_is_read_only() {
    assert_eq!(APP_JS.matches("readOnly").count(), 1);
    assert!(
        APP_JS.contains(
            r#"box.readOnly = stranded !== "" || (erasing !== null && isOpened(erasing));"#
        )
    );
    let start = r#"onPress(byId("delete-note-confirm"), () => {"#;
    let (_, after) = APP_JS.split_once(start).unwrap();
    let (action, _) = after.split_once("\n});").unwrap();
    let (before, after) = action.split_once(r#"invoke("delete_note""#).unwrap();
    assert!(before.contains("erasing = item;"), "{action}");
    let (_, ended) = after.split_once("erased.then(() => {").unwrap();
    let (_, ended) = ended.split_once("erasing = null;").unwrap();
    assert!(ended.contains("allowEdit();"), "{action}");
}

fn body_of(start: &str) -> &'static str {
    assert_eq!(APP_JS.matches(start).count(), 1, "{start}");
    let (_, after) = APP_JS.split_once(start).unwrap();
    after.split_once("\n}").unwrap().0
}

/// 항목을 복사하고 옮기는 명령은 붙여넣거나 놓았을 때만 부른다. 고르기만 해서는 바뀌지 않는다.
#[test]
fn items_change_place_only_when_put() {
    let put = body_of("async function putItems(");
    for command in [r#"invoke("copy_items""#, r#"invoke("move_items""#] {
        assert_eq!(APP_JS.matches(command).count(), 1, "{command}");
        assert!(put.contains(command), "{put}");
    }
    // 보내는 것은 종류와 번호뿐이다.
    let sent = r#"const sent = (item) => ({ kind: item.kind ?? "file", id: item.id });"#;
    assert!(APP_JS.contains(sent));
    for body in [put, body_of("async function checkClip() {")] {
        assert!(body.contains(".map(sent);"), "{body}");
    }
    // 붙여넣기와 놓기 둘뿐이고, 할 수 없는 이유가 있으면 하지 않는다.
    assert_eq!(APP_JS.matches("await putItems(").count(), 1);
    assert_eq!(APP_JS.matches("putItems(").count(), 3);
    for start in ["async function pasteItems() {", "function dropItems("] {
        let (refused, done) = body_of(start).split_once("putItems(").unwrap();
        assert!(refused.contains("reason"), "{refused}");
        assert!(refused.contains("return;"), "{refused}");
        assert!(!done.contains("return;"), "{done}");
    }
    // 백업을 되살리면 고른 항목의 번호가 다른 것에 붙을 수 있다.
    let forget = body_of("function forgetFolders() {");
    assert!(forget.contains("setClip(null);"), "{forget}");
    assert!(forget.contains("many = [];"), "{forget}");
    // 지운 번호는 새 노트에 다시 쓰이므로, 다른 것을 바꾸게 하기 전에 확인한다.
    let (before, _) = body_of("async function change(")
        .split_once("saving = false;")
        .unwrap();
    assert!(before.contains("await checkClip();"), "{before}");
}

/// 고를 수 없는 것을 골랐으면 앞서 고른 것도 잊는다. 남겨 두면 다음 붙여넣기가 옛것을 넣는다.
#[test]
fn refused_choice_forgets_the_old_one() {
    let pick = body_of("function pickItems(");
    let (_, refused) = pick.split_once("if (reason) {").unwrap();
    let (refused, chosen) = refused.split_once("return;").unwrap();
    assert!(refused.contains("setClip(null);"), "{pick}");
    assert!(chosen.contains("setClip({"), "{pick}");
    // 검색 결과에서는 어느 폴더에서 뺄지 정해지지 않고, 폴더는 복사할 수 없다.
    let why = body_of("function pickBlocked(");
    assert!(why.contains("within === undefined"), "{why}");
    assert!(why.contains("hasFolder(list) ? noFolder(list)"), "{why}");
}

/// 여럿을 고르면 보이던 것을 닫으므로, 쓰던 글이 있으면 먼저 묻는다.
#[test]
fn choosing_many_asks_about_unsaved_text() {
    let choose = body_of("function chooseItems(");
    let (before, asked) = choose.split_once("leaveThen(() => {").unwrap();
    assert!(!before.contains("many = items;"), "{choose}");
    assert!(asked.contains("many = items;"), "{choose}");
    assert!(asked.contains("closeDetails();"), "{choose}");
    // 하나를 열면 여럿은 풀린다.
    assert!(body_of("function showItem(").contains("many = [];"));
    // 두 목록 모두 여럿을 고를 수 있다고 알린다.
    for id in ["items", "files"] {
        let start = format!(r#"<table id="{id}" role="grid" aria-multiselectable="true""#);
        assert!(INDEX_HTML.contains(&start), "{id}");
    }
    let mark = body_of("function markChosen() {");
    assert!(mark.contains("itemRows") && mark.contains("fileRows"));
    assert!(mark.contains(r#"setAttribute("aria-selected""#), "{mark}");
}

/// 옮긴 뒤에도 번호가 같아 저장할 수 있으므로, 쓰던 글이 있으면 닫지 않는다.
#[test]
fn moving_an_open_item_keeps_unsaved_text() {
    let after = body_of("function afterMove(");
    let (before, _) = after.split_once("closeDetails();").unwrap();
    assert!(before.contains("if (hasUnsaved()) {"), "{after}");
    assert!(!after.contains("discard("), "{after}");
    // 닫지 않은 것은 옮긴 폴더의 것이 된다. 옛 폴더로 남으면 그 뒤에 지우거나 옮기지 못한다.
    let moved = "opened = { ...opened, within: folder };";
    assert!(before.contains(moved), "{after}");
}

/// 세는 사이에 노트를 옮기거나 복사했으면 옛 수로 지울지 묻지 않는다. 방금 옮긴 노트까지
/// 알리지 않고 지울 수 있다.
#[test]
fn delete_dialogs_never_show_old_counts() {
    let change = body_of("async function change(");
    let (before, _) = change.split_once("await request;").unwrap();
    assert!(before.contains("changes += 1;"), "{change}");
    for (start, count) in [
        (
            "async function askDeleteFolder(",
            r#"await invoke("tidy_folder_size""#,
        ),
        (
            "async function askDeleteNote(",
            r#"await invoke("note_places""#,
        ),
    ] {
        let action = body_of(start);
        let (before, after) = action.split_once(count).unwrap();
        assert!(before.contains("const counted = changes;"), "{action}");
        let (checked, _) = after.split_once(".showModal();").unwrap();
        // Windows에서 받은 파일은 줄바꿈이 CRLF라 두 줄을 한 번에 찾지 않는다.
        let old = "if (saving || counted !== changes) {";
        let (_, refused) = checked.split_once(old).unwrap();
        assert!(refused.trim_start().starts_with("return;"), "{action}");
    }
}

/// 끄는 줄은 눌러도 남은 글자 선택이 풀리지 않는다. 남겨 두면 그다음 Ctrl+C가 글자를 복사하는
/// 것이 되어, 앞서 고른 항목을 붙여넣게 된다.
#[test]
fn choosing_a_row_clears_selected_text() {
    let clear = "window.getSelection().removeAllRanges();";
    assert_eq!(APP_JS.matches(clear).count(), 1);
    assert!(body_of("function clearSelected() {").contains(clear));
    let pressed = r#"list.addEventListener("mousedown", clearSelected);"#;
    let (before, _) = APP_JS.split_once(pressed).unwrap();
    let lists = "for (const list of [tree, itemRows, fileRows]) {";
    assert!(before.trim_end().ends_with(lists));
    // 화살표로 옮길 때와 스페이스로 고를 때 저마다 푼다.
    let rows = r#"list.addEventListener("keydown", (event) => {"#;
    for (start, branch, chosen) in [
        (
            r#"tree.addEventListener("keydown", (event) => {"#,
            "if (next) {",
            "next.focus();",
        ),
        (rows, "if (next && next !== row) {", "next.focus();"),
        (rows, r#"event.key === " ") {"#, "pickRow("),
    ] {
        assert_eq!(APP_JS.matches(start).count(), 1, "{start}");
        let (_, after) = APP_JS.split_once(start).unwrap();
        let (action, _) = after.split_once("\n});").unwrap();
        let (_, taken) = action.split_once(branch).unwrap();
        let (before, _) = taken.split_once(chosen).unwrap();
        assert!(before.contains("clearSelected();"), "{action}");
    }
}

/// Ctrl+A, C, X, V는 가운데의 두 목록과 트리의 지금 폴더에서만 받는다. 글자를 선택했으면 그
/// 글자를 복사하게 둔다.
#[test]
fn copy_keys_are_left_to_text() {
    let action = body_of("function onItemKey(event) {");
    for key in ["KeyA", "KeyC", "KeyX", "KeyV"] {
        assert_eq!(APP_JS.matches(key).count(), 1, "{key}");
        let (before, _) = action.split_once(key).unwrap();
        assert!(before.contains("!takesItemKeys(event.target)"), "{action}");
    }
    let places = body_of("function takesItemKeys(target) {");
    assert!(places.contains("target === document.body"), "{places}");
    assert!(places.contains("listing.contains(target)"), "{places}");
    assert!(places.contains("results.contains(target)"), "{places}");
    assert!(places.contains(r##"target.matches('#tree [aria-selected="true"]')"##));
    let (before, _) = action.split_once("pickItems(").unwrap();
    assert!(before.contains("getSelection().isCollapsed"), "{action}");
    // 이름을 바꾸고 지우는 키도 글을 쓰는 칸에서는 받지 않고, 단추를 못 쓰는 동안에는 듣지 않는다.
    let (_, keys) = action.split_once(r#"event.key === "Delete") &&"#).unwrap();
    let (place, keys) = keys.split_once("{").unwrap();
    assert!(place.contains("takesItemKeys(event.target)"), "{action}");
    assert!(keys.contains("canRename(list)") && keys.contains("canDelete(list)"));
    // 가운데의 두 목록에는 글을 쓰는 칸이 없다.
    for id in ["listing", "results"] {
        let start = format!(r#"<section id="{id}""#);
        let (_, list) = INDEX_HTML.split_once(&start).unwrap();
        let (list, _) = list.split_once("</section>").unwrap();
        assert!(!list.contains("<input") && !list.contains("<textarea"));
    }
}

/// Tauri가 창의 끌어다 놓기를 받으므로 항목은 포인터 이벤트로 끈다. 끝낸 끌기는 누른 것으로
/// 치지 않고, 도중에 그만둘 수 있다.
#[test]
fn items_are_dragged_with_pointer_events() {
    for word in ["dragstart", "draggable", "ondrag"] {
        for (name, content) in FILES {
            assert!(!content.contains(word), "{name}: {word}");
        }
    }
    for event in [
        "pointerdown",
        "pointermove",
        "pointerup",
        "pointercancel",
        "lostpointercapture",
    ] {
        let listened = format!(r#"document.addEventListener("{event}""#);
        assert_eq!(APP_JS.matches(&listened).count(), 1, "{event}");
    }
    assert!(APP_JS.contains("setPointerCapture("));
    // 놓을 때의 Ctrl로 정한다.
    let start = r#"document.addEventListener("pointerup", (event) => {"#;
    let (_, after) = APP_JS.split_once(start).unwrap();
    let (action, _) = after.split_once("\n});").unwrap();
    assert!(action.contains("event.ctrlKey"), "{action}");
    // Escape로 그만둔 다음에는 놓아도 넣지 않는다.
    assert!(action.contains(r#"if (state === "carried") {"#), "{action}");
    let key = body_of("function onCarryKey(event) {");
    let (_, escape) = key.split_once(r#"event.key === "Escape") {"#).unwrap();
    assert!(escape.trim_start().starts_with("stopCarrying();"), "{key}");
    let stop = body_of("function stopCarrying() {");
    assert!(stop.contains(r#"press.state = "dropped";"#), "{stop}");
    let listened = r#"document.addEventListener("keydown", onCarryKey, true);"#;
    assert!(APP_JS.contains(listened));
    // 놓은 뒤의 click과 dblclick은 어느 줄에도 닿지 않는다.
    let listened = r#"document.addEventListener(name, stopClick, true);"#;
    let (before, _) = APP_JS.split_once(listened).unwrap();
    let names = r#"for (const name of ["click", "dblclick"]) {"#;
    assert!(before.trim_end().ends_with(names));
    let stop = body_of("function stopClick(event) {");
    assert!(stop.contains("event.stopPropagation();"), "{stop}");
    // 끄는 줄에서는 글자가 선택되지 않는다.
    let (rows, _) = FILES[2].1.split_once("user-select: none;").unwrap();
    let (_, rows) = rows.rsplit_once("*/").unwrap();
    for row in ["#tree .row", "#items tbody tr", "#files tbody tr"] {
        assert!(rows.contains(row), "{row}: {rows}");
    }
}

/// 검색 결과는 어느 폴더에서 빼는지 정해지지 않으므로 끌어도 넣기만 한다.
#[test]
fn found_files_are_only_added() {
    let drop = body_of("function carriesCopy(");
    assert!(drop.contains("within === undefined ||"), "{drop}");
    let start = r#"document.addEventListener("pointerup", (event) => {"#;
    let (_, after) = APP_JS.split_once(start).unwrap();
    let (action, _) = after.split_once("\n});").unwrap();
    assert!(action.contains("carriesCopy("), "{action}");
    // 폴더의 것에만 `within`을 적는다.
    assert!(!body_of("function showFiles(").contains("within"));
    assert!(body_of("function showItems() {").contains("({ ...file, within: folder })"));
}

/// 파일을 폴더에서 빼는 단추는 [삭제]이고, 어느 폴더에서 빼는지와 원본이 남는다는 말이 고른 파일
/// 옆에 늘 보인다. 쓰던 글이 있는 파일은 옮긴 뒤에도 열려 있어, 보고 있는 폴더에서 빼는 것이 아닐 수 있다.
#[test]
fn removing_a_file_says_the_original_stays() {
    let (_, button) = INDEX_HTML.split_once(r#"<button id="delete" "#).unwrap();
    let (button, _) = button.split_once('>').unwrap();
    assert!(button.contains(r#"aria-label="삭제""#), "{button}");
    assert!(
        button.contains(r#"aria-describedby="unlink-help "#),
        "{button}"
    );
    let (_, help) = INDEX_HTML.split_once(r#"<p id="unlink-help">"#).unwrap();
    let (help, _) = help.split_once("</p>").unwrap();
    for part in [
        r#"'<bdi id="unlink-folder"></bdi>' 폴더에서만"#,
        "원본 파일은 지워지지 않습니다",
        "태그",
        "메모",
    ] {
        assert!(help.contains(part), "{part}: {help}");
    }
    // 폴더에서 뺄 수 있는 파일에만 보인다.
    let show = body_of("function showUnlink() {");
    assert!(show.contains("!isPlaced()"), "{show}");
    assert!(show.contains(r#"byId("unlink-folder")"#), "{show}");
    // 옮긴 뒤에 닫지 않을 때도 다시 보인다.
    for start in ["function showAside() {", "function afterMove("] {
        assert!(body_of(start).contains("showUnlink();"), "{start}");
    }
}

/// 컴퓨터의 폴더를 등록하는 칸의 말. 진짜 폴더가 지워지는 것처럼 보이지 않게 [등록 해제]라고 한다.
#[test]
fn computer_folders_use_plain_words() {
    for part in [
        "<h2>내 컴퓨터 폴더</h2>",
        ">폴더 추가</button>",
        ">파일 목록 업데이트</button>",
        r#"<button id="remove-confirm" type="button">등록 해제</button>"#,
    ] {
        assert!(INDEX_HTML.contains(part), "{part}");
    }
    assert!(body_of("function folderRow(").contains(r#"element("button", "등록 해제")"#));
    // 주석이 아닌 곳에는 옛말이 남지 않는다.
    let page = INDEX_HTML
        .split("<!--")
        .map(|part| part.split_once("-->").map_or(part, |(_, after)| after));
    let code = [APP_JS, include_str!("../src/message.rs")]
        .into_iter()
        .flat_map(str::lines)
        .map(|line| line.trim_start())
        .filter(|line| !["//", "/*", "*"].iter().any(|mark| line.starts_with(mark)));
    for text in page.chain(code) {
        for word in ["훑", "원본 폴더", "\"빼기"] {
            assert!(!text.contains(word), "{word}: {text}");
        }
    }
}

/// 검색어도 고른 태그도 없으면 폴더 목록을 보이고 찾지 않는다.
#[test]
fn search_needs_a_query_or_a_tag() {
    assert_eq!(APP_JS.matches(r#"invoke("search""#).count(), 1);
    let (_, body) = APP_JS.split_once("async function searchNow() {").unwrap();
    let (before, _) = body.split_once(r#"invoke("search""#).unwrap();
    assert!(before.contains("if (!isSearching()) {"), "{before}");
}

/// 명령이 화면에서 받는 값은 정해 둔 것뿐이다. 나머지 인자는 Tauri가 채우고 화면의 값을
/// 받지 않는 타입이어야 한다.
#[test]
fn commands_take_only_the_agreed_values() {
    let commands: Vec<(&str, Vec<&str>)> = COMMANDS
        .split("#[tauri::command")
        .skip(1)
        .map(|rest| {
            let (_, rest) = rest.split_once(" fn ").unwrap();
            let (name, rest) = rest.split_once('(').unwrap();
            let (arguments, _) = rest.split_once(')').unwrap();
            let arguments = arguments.split(',').map(str::trim);
            (name, arguments.filter(|a| !a.is_empty()).collect())
        })
        .collect();
    assert!(!commands.is_empty());
    for (name, arguments) in commands {
        let values: Vec<&str> = arguments
            .into_iter()
            .filter(|argument| {
                ![
                    "app: AppHandle",
                    "window: WebviewWindow",
                    "state: State<'_",
                    "AppState>",
                ]
                .contains(argument)
            })
            .collect();
        let allowed = values_of(name).map_or(&[][..], |(_, received)| received);
        assert_eq!(values, allowed, "{name}");
    }
}

/// 검색어의 길이와 한 번에 보이는 수는 두 곳에 적혀 있다.
#[test]
fn numbers_written_twice_are_the_same() {
    assert!(!APP_JS.contains("matchMedia"));
    assert!(INDEX_HTML.contains(r#"maxlength="200""#));
    assert!(include_str!("../src/state.rs").contains("const MAX_QUERY: usize = 200;"));
    assert!(APP_JS.contains("const PAGE = 100;"));
    assert!(include_str!("../src/state.rs").contains("const PAGE: usize = 100;"));
}

/// 한도를 넘은 태그, 메모, 이름, 노트를 말없이 자르지 않는다. 프로그램이 거부하고 이유를
/// 알린다.
#[test]
fn long_text_is_not_cut() {
    for start in [
        r#"<input id="tag-name""#,
        r#"<textarea id="memo""#,
        r#"<input id="name-box""#,
        r#"<input id="note-title""#,
        r#"<textarea id="note-body""#,
    ] {
        let (_, input) = INDEX_HTML.split_once(start).unwrap();
        let (input, _) = input.split_once('>').unwrap();
        assert!(!input.contains("maxlength"), "{input}");
    }
    assert!(!APP_JS.contains("maxLength"));
}

/// 저장하지 않은 글이 없으면 창을 닫는 것을 막지 않는다. 막으면 측정 스크립트가 앱을 스스로
/// 닫지 못하고 강제로 끝낸다.
#[test]
fn closing_is_stopped_only_for_unsaved_text() {
    assert_eq!(MAIN.matches("prevent_close").count(), 1);
    let (_, after) = MAIN.split_once("WindowEvent::CloseRequested").unwrap();
    let (condition, _) = after.split_once("prevent_close").unwrap();
    assert!(
        condition.contains("&& window.state::<AppState>().has_unsaved()"),
        "{condition}"
    );
    // 쓴 글을 버리는 창의 처음 초점은 계속 쓰기에 있다.
    assert!(INDEX_HTML.contains(r#"<button id="leave-stay" type="button" autofocus>계속 쓰기"#));
}

/// CSP가 막는 style 속성을 화면 코드가 쓰지 않는다.
#[test]
fn no_style_attribute() {
    assert!(!INDEX_HTML.contains("style="));
    for word in [".style", "\"style\"", "cssText"] {
        assert!(!APP_JS.contains(word), "{word}");
    }
}

/// 메뉴와 단추로도 못 하는 일은 하지 않는다. 메뉴가 열려 있는 동안 달라질 수 있어 누를 때 다시
/// 본다. 메뉴의 자리는 숫자로만 정한다.
#[test]
fn menu_checks_again_when_pressed() {
    let item = body_of("function menuItem(");
    let (_, pressed) = item.split_once("onPress(item, () => {").unwrap();
    let (before, _) = pressed.split_once("run();").unwrap();
    assert!(before.contains("if (can()) {"), "{item}");
    assert_eq!(APP_JS.matches("new CSSStyleSheet(").count(), 3);
    assert_eq!(APP_JS.matches("replaceSync(").count(), 3);
    assert!(APP_JS.contains("replaceSync(`#menu { left: ${left}px; top: ${top}px; }`)"));
}

/// 목록에서는 확장자를 숨기되, 전체 이름은 도움말로 보이고 열기 전에 묻는 창에도 나온다.
#[test]
fn hidden_extension_is_still_told() {
    let row = body_of("function itemRow(");
    assert!(row.contains("pathElement(shownName(item))"), "{row}");
    assert!(row.contains("label.title = item.name;"), "{row}");
    assert!(APP_JS.contains(r#"byId("open-name").textContent = asking.file.name;"#));
    let moved = body_of("function movedFile(");
    assert!(moved.contains("pathElement(file.name)"), "{moved}");
    // 모르는 확장자는 이름의 일부일 수 있다.
    assert!(body_of("function withoutEnd(").contains("TYPES.has("));
}

/// 파일은 앱에서 보이는 이름만 바꾸고, 원본은 바뀌지 않는다고 바꾸기 전에 알린다.
#[test]
fn renaming_a_file_tells_the_original_stays() {
    let rename = body_of("function renameFile(");
    assert!(rename.contains(r#"invoke("label_file""#), "{rename}");
    assert!(
        rename.contains("원본 파일의 이름은 바뀌지 않습니다"),
        "{rename}"
    );
    // 붙인 이름을 보이는 동안에도 원래 이름을 알 수 있다.
    assert!(body_of("function showFile(").contains("원래 이름: "));
}

/// 백업 파일은 확인 창에서 고른 뒤에만 불러온다.
#[test]
fn backup_file_is_loaded_only_after_confirming() {
    assert_eq!(APP_JS.matches(r#"invoke("load_backup_file""#).count(), 1);
    let (before, _) = APP_JS.split_once(r#"invoke("load_backup_file""#).unwrap();
    let (_, handler) = before.rsplit_once("onPress(").unwrap();
    assert!(handler.starts_with(r#"byId("load-confirm")"#), "{handler}");
}

/// 옮긴 파일은 단추를 눌렀을 때만 잇고, 합쳐지는 것은 그 단추에서만 합친다.
#[test]
fn moved_files_are_linked_only_by_a_button() {
    let link = body_of("function linkMoved(");
    assert_eq!(APP_JS.matches(r#"invoke("link_files""#).count(), 1);
    assert!(link.contains(r#"invoke("link_files""#), "{link}");
    assert_eq!(APP_JS.matches("linkMoved(").count(), 3);
    // 쓰던 글이 있으면 보내지 않고, 이은 뒤에는 열어 둔 것의 번호를 바꾼다.
    let (before, after) = link.split_once(r#"invoke("link_files""#).unwrap();
    assert!(before.contains("hasUnsaved()"), "{link}");
    assert!(after.contains("followLinked("), "{link}");
    // 합치면 나눌 수 없다는 말이 단추와 함께 보인다.
    let row = body_of("function candidateRow(");
    assert!(row.contains("if (merges) {"), "{row}");
    assert!(row.contains("MERGE_HELP"), "{row}");
    assert!(
        row.contains("linkMoved([[old.id, file.id]], merges)"),
        "{row}"
    );
    let all = body_of("onPress(movedAll, ");
    assert!(all.contains("linkMoved(moved.sure, false)"), "{all}");
}

/// 컴퓨터 폴더는 보기만 한다. 그 안에 만들거나 넣지 못하고, 원본을 옮기거나 지우지 못한다.
#[test]
fn computer_folders_are_only_for_viewing() {
    assert!(body_of("function canCreate(").contains("!isElsewhere()"));
    assert!(body_of("function isElsewhere(").contains("place() !== null"));
    for name in ["function pasteBlocked(", "function dropTarget("] {
        let body = body_of(name);
        assert!(body.contains("} else if (place()) {") || body.contains("if (place()) {"));
        assert!(body.contains("NO_PLACE"), "{body}");
    }
    // 뺄 정리용 폴더가 없으므로 잘라내기와 삭제가 막힌다.
    let items = body_of("function placeItems(");
    assert!(!items.contains("within"), "{items}");
    assert!(body_of("function canCut(").contains("within !== undefined"));
    assert!(body_of("function canDelete(").contains("within !== undefined"));
    // 화면은 경로가 아니라 번호와 단계만 보낸다.
    let load = body_of("function loadContents(");
    assert!(
        load.contains("const { root, inside, depth } = away;"),
        "{load}"
    );
}

/// 창이 작아도 세 칸을 옆으로 나란히 둔다. 경계선을 끌거나 화살표 키로 칸의 폭을 바꾼다.
#[test]
fn panes_stay_side_by_side_and_resize() {
    let css = FILES[2].1;
    assert!(!css.contains("@media (max-width"));
    // 세 칸의 폭은 한 곳에서만 정한다.
    assert_eq!(css.matches("var(--side").count(), 1);
    for id in ["side-edge", "details-edge"] {
        let (_, edge) = INDEX_HTML.split_once(&format!(r#"id="{id}""#)).unwrap();
        let (edge, _) = edge.split_once('>').unwrap();
        for part in [
            r#"role="separator""#,
            r#"aria-orientation="vertical""#,
            r#"tabindex="0""#,
        ] {
            assert!(edge.contains(part), "{id}: {part}");
        }
    }
    assert!(APP_JS.contains(r#"window.addEventListener("resize", fitPanes);"#));
    // 폭은 숫자로만 정한다.
    assert!(
        APP_JS
            .contains("replaceSync(`.ready main { --side: ${side}px; --details: ${details}px; }`)")
    );
}

/// 두 목록의 제목 칸은 경계선을 끌어 폭을 바꾸고, 두 번 누르면 처음 폭으로 돌아온다. 경계선은
/// 정렬하는 단추 밖에 있어 끌어도 정렬이 바뀌지 않는다.
#[test]
fn columns_resize_without_sorting() {
    let (_, columns) = APP_JS.split_once("const COLUMNS = {").unwrap();
    let (columns, _) = columns.split_once("};").unwrap();
    for (table, count) in [("items", 4), ("files", 5)] {
        let (_, widths) = columns.split_once(&format!("{table}: [")).unwrap();
        let (widths, _) = widths.split_once(']').unwrap();
        assert_eq!(widths.split(',').count(), count, "{table}");
    }
    let watch = body_of("function watchColumn(");
    assert!(watch.contains("head.append(edge);"), "{watch}");
    for event in [
        "pointerdown",
        "pointermove",
        "lostpointercapture",
        "dblclick",
    ] {
        assert!(
            watch.contains(&format!(r#"edge.addEventListener("{event}""#)),
            "{event}"
        );
    }
    // 폭은 숫자로만 정한다.
    let show = body_of("function showColumns() {");
    assert!(show.contains("width: ${width}px;"), "{show}");
}

/// 16px로 그린 그림을 오른쪽에 크게 보여도 선이 굵어지지 않는다.
#[test]
fn large_icons_keep_thin_lines() {
    let (_, rule) = FILES[2].1.split_once(".thin {").unwrap();
    let (rule, _) = rule.split_once('}').unwrap();
    assert!(
        rule.contains("vector-effect: non-scaling-stroke;"),
        "{rule}"
    );
    for name in ["note", "slides", "pdf"] {
        let (_, icon) = INDEX_HTML
            .split_once(&format!(r#"<symbol id="icon-{name}""#))
            .unwrap();
        let (icon, _) = icon.split_once("</symbol>").unwrap();
        assert!(icon.contains("thin"), "{name}");
    }
}

/// 파일에서 태그를 없애는 단추는 [삭제]다.
#[test]
fn tag_button_says_delete() {
    let row = body_of("function tagRow(name) {");
    assert!(row.contains(r#"element("button", "삭제")"#), "{row}");
    assert!(row.contains("`${name} 태그 삭제`"), "{row}");
}

/// 화면이 그리는 그림은 모두 index.html에 있다. 없으면 빈칸으로 보인다.
#[test]
fn every_drawing_exists() {
    let has = |id: &str| INDEX_HTML.contains(&format!(r#"<symbol id="{id}""#));
    for part in INDEX_HTML.split(r##"href="#"##).skip(1) {
        let (id, _) = part.split_once('"').unwrap();
        assert!(has(id), "{id}");
    }
    for part in APP_JS.split(r#"glyph: ""#).skip(1) {
        let (name, _) = part.split_once('"').unwrap();
        assert!(has(&format!("glyph-{name}")), "{name}");
    }
    let (_, types) = APP_JS.split_once("const TYPES = new Map(").unwrap();
    let (types, _) = types.split_once("].flatMap(").unwrap();
    let names = types.split(r#"    [""#).skip(1);
    let names: Vec<&str> = names.map(|t| t.split_once('"').unwrap().0).collect();
    assert!(names.len() > 5);
    for name in names.iter().chain(&["folder", "note", "file"]) {
        assert!(has(&format!("icon-{name}")), "{name}");
    }
}
