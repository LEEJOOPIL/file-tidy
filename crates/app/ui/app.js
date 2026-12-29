"use strict";

// 없으면 아래 refresh에서 답이 없다고 알린다.
const { invoke, Channel } = window.__TAURI__?.core ?? {};
const byId = (id) => document.getElementById(id);

// 준비 신호. CSP가 동작하는 것을 확인하고, DB를 연 뒤의 첫 화면까지 그려야 제목을 바꾼다.

const CSP_OFF = "file-tidy-csp-off";
let cspWorks = false;
let phase = "opening";
let painted = false;

function reportReady() {
  if (cspWorks && painted && phase === "ready" && document.title !== CSP_OFF) {
    document.title = "file-tidy-ready";
  }
}

document.addEventListener("securitypolicyviolation", (event) => {
  // 아래 인라인 스크립트가 막힌 것만 센다. 연결이나 스타일이 막힌 것은 상관없다.
  if (event.blockedURI === "inline" && event.effectiveDirective.startsWith("script-src")) {
    cspWorks = true;
    reportReady();
  }
});

// CSP가 실제로 동작하는지 확인한다. 이 인라인 스크립트는 막혀야 정상이다.
// 막히지 않으면 붙이는 즉시 실행되어 제목이 file-tidy-csp-off가 된다.
const probe = document.createElement("script");
probe.textContent = `document.title = "${CSP_OFF}";`;
document.head.append(probe);

// 상태 보이기. 문구는 모두 프로그램이 보낸다.

function element(tag, text) {
  const made = document.createElement(tag);
  made.textContent = text;
  return made;
}

function folderButton() {
  const button = element("button", "데이터 폴더 열기");
  button.type = "button";
  const failure = element("p", "");
  failure.setAttribute("role", "alert");
  button.addEventListener("click", async () => {
    failure.textContent = "";
    try {
      await invoke("open_data_folder");
    } catch (text) {
      failure.textContent = text;
    }
  });
  return [button, failure];
}

/** 안내의 문단, 할 일의 순서, [데이터 폴더 열기]. */
function contents({ body, steps, openFolder }) {
  const made = body.map((line) => element("p", line));
  if (steps.length > 0) {
    const list = document.createElement("ol");
    list.append(...steps.map((step) => element("li", step)));
    made.push(list);
  }
  if (openFolder) {
    made.push(...folderButton());
  }
  return made;
}

const shown = new Map();

/** 안내를 채운다. 바뀐 것이 없으면 다시 그리지 않고 false를 돌려준다. */
function fill(box, message) {
  const key = JSON.stringify(message);
  if (shown.get(box) === key) {
    return false;
  }
  shown.set(box, key);
  box.replaceChildren();
  if (message) {
    box.append(element("h2", message.title), ...contents(message));
  }
  return true;
}

/** 바뀌었을 때만 쓴다. 같은 글을 다시 쓰면 낭독기가 또 읽을 수 있다. */
function setText(box, text) {
  if (box.textContent !== text) {
    box.textContent = text;
  }
}

/** 이름과 경로는 글자 방향이 둘레의 문장에 섞이지 않게 <bdi>에 넣는다. */
function pathElement(path) {
  return element("bdi", path);
}

function focusTo(target) {
  target.tabIndex = -1;
  target.focus();
}

/** 접어 둔 원본 폴더 칸에 있어 초점을 받지 못하면 검색칸으로 옮긴다. */
function focusOrSearch(target) {
  target?.focus();
  if (!target || document.activeElement !== target) {
    searchBox.focus();
    // 앱이 막힌 뒤에 저장하지 못한 글만 보이는 동안에는 검색칸이 없다.
    if (document.activeElement !== searchBox) {
      detailsName.focus();
    }
  }
}

function dialogIsOpen() {
  return document.querySelector("dialog[open]") !== null;
}

// 단추. 못 쓰는 동안에도 초점을 잃지 않게 disabled 대신 aria-disabled를 쓴다.
// 못 쓰는 이유는 진행 문구에 보인다.

const addFolder = byId("add-folder");
const startScan = byId("start-scan");
const cancelScan = byId("cancel-scan");

function allow(button, allowed) {
  button.setAttribute("aria-disabled", String(!allowed));
}

function onPress(button, action) {
  button.addEventListener("click", () => {
    if (button.getAttribute("aria-disabled") !== "true") {
      action();
    }
  });
}

/** 이 화면이 시킨 작업이 끝나지 않았는지. */
let working = false;
/** 프로그램이 작업을 거부했거나 답하지 않은 이유. */
let refused = "";
/** 이미 보아서 지운 지난 작업의 실패. 새 작업의 실패는 글이 같아도 보인다. */
let cleared = null;
const NO_ANSWER = byId("disconnected").textContent;

async function work(call) {
  if (working) {
    return;
  }
  working = true;
  refused = "";
  cleared = null;
  const done = call();
  refresh();
  try {
    await done;
  } catch (text) {
    refused = text;
  }
  working = false;
  refresh();
}

onPress(addFolder, async () => {
  const before = new Set(latest.folders.map(({ id }) => id));
  const spot = trail[at];
  await work(() => invoke("add_folder"));
  await refresh();
  const added = latest.folders.find(({ id }) => !before.has(id));
  // 훑는 동안 다른 일을 하고 있으면 그대로 둔다.
  if (added && trail[at] === spot && !isSearching() && !hasUnsaved() && !dialogIsOpen()) {
    goPlace({ root: added.id, inside: null, depth: 0, names: [tailOf(added.path)] });
  }
});
onPress(startScan, () => work(() => invoke("start_scan")));
onPress(cancelScan, async () => {
  refused = "";
  try {
    await invoke("cancel_scan");
  } catch {
    refused = NO_ANSWER;
  }
  refresh();
});

// 등록한 원본 폴더의 목록과 등록 해제 확인 창. 앱 안의 정리용 폴더는 아래에 따로 있다.

const folderPane = byId("folder-pane");
const folderList = byId("folders");
const removeDialog = byId("remove-dialog");
let removingId = null;

/** 백업을 되살리면 같은 번호가 다른 폴더에 붙을 수 있어 경로도 함께 본다. */
function folderKey({ id, path }) {
  return `${id} ${path}`;
}

function folderRow({ id, path }) {
  const row = document.createElement("li");
  row.dataset.key = folderKey({ id, path });
  // 누르면 가운데에 그 안의 것이 보인다.
  const open = document.createElement("button");
  open.type = "button";
  open.className = "open-root";
  open.title = path;
  const where = pathElement(path);
  where.className = "where";
  open.append(icon("folder"), pathElement(tailOf(path)), where);
  onPress(open, () => goPlace({ root: id, inside: null, depth: 0, names: [tailOf(path)] }));
  const button = element("button", "등록 해제");
  button.type = "button";
  button.className = "unregister";
  button.setAttribute("aria-label", `${path} 등록 해제`);
  button.setAttribute("aria-describedby", "progress");
  onPress(button, () => {
    removingId = id;
    byId("remove-path").textContent = path;
    // 창을 닫으면 이 단추로 초점이 돌아온다.
    button.focus();
    removeDialog.showModal();
  });
  row.append(open, button);
  return row;
}

/** 경로의 마지막 이름. 드라이브 자체면 그대로 보인다. */
function tailOf(path) {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

onPress(byId("remove-cancel"), () => removeDialog.close());
onPress(byId("remove-confirm"), () => {
  // 폴더의 번호를 받은 때가 바뀌면 이 창은 닫히므로 `epoch`는 이 번호의 것이다.
  const id = removingId;
  removeDialog.close();
  work(() => invoke("remove_folder", { id, epoch }));
});

/** 바뀐 줄만 넣고 뺀다. 남는 줄은 건드리지 않아 초점이 그대로다. */
function showFolders(folders) {
  const keys = new Set(folders.map(folderKey));
  const before = [...folderList.children];
  const focused = before.findIndex((row) => row.contains(document.activeElement));
  for (const row of before) {
    if (!keys.has(row.dataset.key)) {
      row.remove();
    }
  }
  folders.forEach((folder, index) => {
    const row = folderList.children[index];
    if (row?.dataset.key !== folderKey(folder)) {
      folderList.insertBefore(folderRow(folder), row ?? null);
    }
  });
  if (focused >= 0 && !before[focused].isConnected) {
    const rows = folderList.children;
    const next = rows[Math.min(focused, rows.length - 1)];
    (next?.querySelector(".unregister") ?? addFolder).focus();
  }
  markRoot();
}

/** 가운데에 보이는 등록한 폴더를 왼쪽에 표시한다. */
function markRoot() {
  const root = isSearching() ? undefined : place()?.root;
  for (const row of folderList.children) {
    const isHere = root !== undefined && row.dataset.key.startsWith(`${root} `);
    row.querySelector(".open-root").setAttribute("aria-current", String(isHere));
  }
}

// 멈춘 백업을 어떻게 할지 고르는 창. 문구와 고를 수 있는지는 프로그램이 정한다.

const backupDialog = byId("backup-dialog");
const decide = element("button", "결정하기");
decide.type = "button";
decide.setAttribute("aria-describedby", "progress");
// 백업하지 못했을 때 앱을 다시 켜지 않고 다시 해 본다.
const retry = element("button", "다시 백업하기");
retry.type = "button";
retry.setAttribute("aria-describedby", "progress");
onPress(retry, () => work(() => invoke("retry_backup")));

function showNotice({ notice, canChoose, canRetry }) {
  const box = byId("notice");
  const focused = box.contains(document.activeElement);
  if (fill(box, notice)) {
    const button = canChoose ? decide : canRetry ? retry : null;
    if (button) {
      box.append(button);
    }
    if (focused) {
      focusOrSearch(button);
    }
  }
}

/**
 * `name`은 화면의 id다. `run`은 확인 창에서 고른 뒤에만, 그 창에 보인 내용의 지문을 넘겨
 * 부른다.
 */
function choice(name, run) {
  const button = byId(name);
  const dialog = byId(`${name}-dialog`);
  let seen = "";
  onPress(button, () => {
    // 확인 창을 닫으면 이 단추로 초점이 돌아온다.
    button.focus();
    dialog.showModal();
  });
  onPress(byId(`${name}-cancel`), () => dialog.close());
  onPress(byId(`${name}-confirm`), () => {
    dialog.close();
    backupDialog.close();
    work(() => run(seen));
  });
  return (way, stamp) => {
    seen = stamp;
    byId(`${name}-way`).replaceChildren(...contents(way));
    byId(`${name}-detail`).replaceChildren(...(way.confirm ?? []).map((line) => element("p", line)));
    allow(button, way.confirm !== null);
  };
}

const showRestore = choice("restore", (seen) => invoke("restore_backup", { seen }));
const showReplace = choice("replace", (seen) => invoke("replace_backup", { seen }));

// 백업 파일을 저장하고 불러오기. 어디에 있는 파일인지는 프로그램만 안다.

const saveFile = byId("save-file");
const loadFile = byId("load-file");
const loadDialog = byId("load-dialog");
/** 확인 창에 보인 백업 파일의 지문. */
let fileSeen = "";

onPress(saveFile, () => work(() => invoke("save_backup_file")));
onPress(loadFile, async () => {
  let file = null;
  await work(async () => {
    file = await invoke("pick_backup_file");
  });
  if (file === null || phase !== "ready" || dialogIsOpen()) {
    return;
  }
  fileSeen = file.stamp;
  byId("load-detail").replaceChildren(...file.lines.map((line) => element("p", line)));
  byId("load-unsaved").hidden = !hasUnsaved();
  // 창을 닫으면 이 단추로 초점이 돌아온다.
  loadFile.focus();
  loadDialog.showModal();
});
onPress(byId("load-cancel"), () => loadDialog.close());
onPress(byId("load-confirm"), () => {
  const seen = fileSeen;
  loadDialog.close();
  work(() => invoke("load_backup_file", { seen }));
});

const comparing = byId("comparing");
const COMPARING = "백업을 지금 목록과 견주는 중입니다… 끝나면 고르는 창이 열립니다.";
/** 창이 열리기를 기다리는 [결정하기]의 요청. 그동안 다른 작업을 시작하지 않게 한다. */
let deciding = null;
/** 창에 보일 내용. 다른 창이 열려 있으면 닫힌 뒤에 보인다. */
let found = null;

function stopDeciding() {
  deciding = null;
  found = null;
  setText(comparing, "");
}

onPress(decide, async () => {
  const request = invoke("backup_choice");
  deciding = request;
  refused = "";
  cleared = JSON.stringify(latest.told);
  setText(comparing, COMPARING);
  showTold(latest.told);
  allowWork();
  let answer = null;
  let failure = "";
  try {
    answer = await request;
  } catch (text) {
    failure = text;
  }
  // 기다리는 사이에 막혔거나 목록이 통째로 바뀌었으면 옛 답이다.
  if (deciding !== request) {
    return;
  }
  if (answer) {
    found = answer;
    askNext();
  } else {
    stopDeciding();
    // DB의 문제로 막혔을 수 있다.
    refused = failure;
    refresh();
  }
});

function showChoice() {
  const { about, restore, replace, later, stamp } = found;
  stopDeciding();
  allowWork();
  byId("backup-about").replaceChildren(...about.map((line) => element("p", line)));
  showRestore(restore, stamp);
  showReplace(replace, stamp);
  byId("backup-later-way").textContent = later;
  byId("restore-unsaved").hidden = !hasUnsaved();
  // 창을 닫으면 이 단추로 초점이 돌아온다.
  decide.focus();
  backupDialog.showModal();
}
onPress(byId("backup-later"), () => backupDialog.close());

// 훑은 결과에서 알릴 곳의 목록. 길 수 있어 펼칠 때 받아 100개씩 보인다.

const PAGE = 100;
let reportVersion = null;

function placeRow({ path, reason }) {
  const row = document.createElement("li");
  row.append(pathElement(path));
  if (reason) {
    row.append(element("p", reason));
  }
  return row;
}

/** `name`은 화면의 id와 `scan_report`가 주는 목록의 이름이다. */
function placeList(name) {
  const box = byId(name);
  const text = byId(`${name}-text`);
  const toggle = byId(`${name}-toggle`);
  const list = byId(`${name}-list`);
  const more = byId(`${name}-more`);
  let places = [];

  /** 다음 줄들을 더하고 그 가운데 첫 줄을 돌려준다. */
  function addPage() {
    const from = list.children.length;
    list.append(...places.slice(from, from + PAGE).map(placeRow));
    const left = places.length - list.children.length;
    more.hidden = left === 0;
    more.textContent = `${Math.min(left, PAGE)}개 더 보기`;
    return list.children[from];
  }

  function close() {
    places = [];
    list.replaceChildren();
    list.hidden = true;
    more.hidden = true;
    toggle.setAttribute("aria-expanded", "false");
  }

  onPress(toggle, async () => {
    if (!list.hidden) {
      close();
      return;
    }
    refused = "";
    let report;
    try {
      report = await invoke("scan_report");
    } catch {
      refused = NO_ANSWER;
      refresh();
      return;
    }
    // 받는 사이에 새로 훑었으면 옛 목록이다. 두 번 눌러 이미 펼쳤을 수도 있다.
    if (report.version !== reportVersion || !list.hidden) {
      return;
    }
    places = report[name];
    addPage();
    list.hidden = false;
    toggle.setAttribute("aria-expanded", "true");
  });

  onPress(more, () => {
    const first = addPage();
    if (more.hidden) {
      focusTo(first);
    }
  });

  /** 새 결과를 알린다. 펼쳐 둔 목록은 옛것이므로 접는다. */
  return (summary) => {
    const focused = box.contains(document.activeElement);
    close();
    text.textContent = summary ?? "";
    box.hidden = summary === null;
    if (focused) {
      focusOrSearch(box.hidden ? startScan : toggle);
    }
  };
}

const showUnseen = placeList("unseen");
const showUnsure = placeList("unsure");

function showReport(report) {
  if (report.version === reportVersion) {
    return;
  }
  reportVersion = report.version;
  // 감추기 전에 초점을 옮겨야 잃지 않는다.
  showUnseen(report.unseen);
  showUnsure(report.unsure);
  const none = report.unseen === null && report.unsure === null;
  byId("report").hidden = none;
  if (!none) {
    // 접어 둔 칸에 있으면 알릴 점이 있는지 알 수 없다.
    folderPane.open = true;
  }
}

// 찾은 파일. 이름과 경로는 글자로만 넣는다.

const searchBox = byId("query");
const fileRows = byId("rows");
const moreFiles = byId("more-files");
const notOpened = byId("not-opened");
const openDialog = byId("open-dialog");

/** 탐색기처럼 '2026-12-28 오전 9:05'로 쓴다. */
function modifiedDay(ms) {
  const date = new Date(ms);
  // 화면이 다룰 수 없는 먼 날짜일 수 있다.
  if (Number.isNaN(date.getTime())) {
    return "알 수 없음";
  }
  const two = (number) => String(number).padStart(2, "0");
  const day = [date.getFullYear(), two(date.getMonth() + 1), two(date.getDate())].join("-");
  const hour = date.getHours();
  return `${day} ${hour < 12 ? "오전" : "오후"} ${hour % 12 || 12}:${two(date.getMinutes())}`;
}

/** Windows에 맡기고 답을 기다리는 것. 같은 단추를 거듭 눌러 여러 번 열지 않게 한다. */
const handing = new Set();

function showNotOpened(name, text) {
  byId("not-opened-name").textContent = name;
  byId("not-opened-text").textContent = text;
  notOpened.hidden = text === "";
}

/** `quiet`면 실패해도 말하지 않는다. */
async function handOver(key, name, call, quiet = false) {
  const allowButtons = () => {
    for (const button of document.querySelectorAll(`button[data-key="${key}"]`)) {
      allow(button, !handing.has(key));
    }
  };
  handing.add(key);
  allowButtons();
  showNotOpened("", "");
  try {
    return await call();
  } catch (text) {
    if (!quiet) {
      showNotOpened(name, text);
    }
    // DB의 문제로 막혔을 수 있다.
    refresh();
    return null;
  } finally {
    handing.delete(key);
    allowButtons();
  }
}

/** 열기 전에 물을 것. 다른 창이 열려 있으면 닫힌 뒤에 차례로 묻는다. */
let questions = [];
let asking = null;

function askNext() {
  if (phase !== "ready" || dialogIsOpen()) {
    return;
  }
  if (found) {
    showChoice();
    return;
  }
  if (questions.length === 0) {
    return;
  }
  asking = questions.shift();
  byId("open-name").textContent = asking.file.name;
  byId("open-detail").textContent = asking.question;
  openDialog.showModal();
}

/** 번호는 다시 쓰일 수 있어 그 번호를 받은 때(`epoch`)를 함께 보낸다. */
function fileKey(action, { id, epoch }) {
  return `${action}-${epoch}-${id}`;
}

async function openFile(file) {
  const { id, epoch, name } = file;
  const question = await handOver(fileKey("open", file), name, () =>
    invoke("open_file", { id, epoch, confirmed: false }),
  );
  if (question) {
    questions.push({ file, question });
    askNext();
  }
}

onPress(byId("open-cancel"), () => openDialog.close());
onPress(byId("open-confirm"), () => {
  const { file } = asking;
  const { id, epoch, name } = file;
  openDialog.close();
  handOver(fileKey("open", file), name, () => invoke("open_file", { id, epoch, confirmed: true }));
});

function showInFolder(file) {
  const { id, epoch, name } = file;
  handOver(fileKey("show", file), name, () => invoke("show_in_folder", { id, epoch }));
}

for (const dialog of document.querySelectorAll("dialog")) {
  dialog.addEventListener("close", () => {
    // 창을 연 단추가 그사이 사라졌으면 초점이 갈 곳이 없다.
    if (phase === "ready" && document.activeElement === document.body) {
      searchBox.focus();
    }
    askNext();
  });
}

function cell(tag, role, name, ...content) {
  const made = document.createElement(tag);
  made.setAttribute("role", role);
  made.className = name;
  made.append(...content);
  return made;
}

function addMark(name, missing) {
  if (missing) {
    const mark = element("span", missing);
    mark.className = "mark";
    name.append(" ", mark);
  }
}

/** 탭 키로는 한 줄에만 멈춘다. 줄은 위아래 화살표로 옮긴다. */
let currentRow = null;

function setCurrentRow(row) {
  if (currentRow) {
    currentRow.tabIndex = -1;
  }
  currentRow = row;
  if (row) {
    row.tabIndex = 0;
  }
}

fileRows.addEventListener("focusin", (event) => setCurrentRow(event.target.closest("tr")));

onPress(byId("not-opened-close"), () => {
  showNotOpened("", "");
  if (isSearching()) {
    focusOrSearch(currentRow);
  } else {
    focusItems();
  }
});

/** `toNew`면 새로 나온 첫 줄로 초점을 옮긴다. */
function showFiles(files, toNew) {
  const key = JSON.stringify(files);
  if (shown.get(fileRows) === key) {
    return;
  }
  shown.set(fileRows, key);
  const before = [...fileRows.children];
  const focused = before.findIndex((row) => row.contains(document.activeElement));
  const old = focused < 0 ? null : keyOfRow(before[focused]);
  fileRows.replaceChildren(...files.map((file) => itemRow(file, true)));
  const rows = [...fileRows.children];
  setCurrentRow(rows[0] ?? null);
  if (listing.hidden) {
    trimMany();
  }
  markChosen();
  if (focused >= 0) {
    const same = rows.find((row) => keyOfRow(row) === old);
    focusOrSearch(same ?? rows[Math.min(focused, rows.length - 1)]);
  } else if (toNew) {
    focusOrSearch(rows[before.length]);
  }
}

// 고른 파일의 정보와 태그, 메모, 또는 고른 노트. 고칠 수 있는지는 프로그램이 정한다.

const details = byId("details");
const detailsName = byId("details-name");
const openThis = byId("open-this");
const showThis = byId("show-this");
const tagList = byId("tags");
const tagBox = byId("tag-name");
const addTag = byId("add-tag");
const tagSaved = byId("tag-saved");
const tagFailed = byId("tag-failed");
const memoBox = byId("memo");
const saveMemo = byId("save-memo");
const memoSaved = byId("memo-saved");
const memoFailed = byId("memo-failed");
/** 마지막으로 읽었거나 저장한 메모와, 그 메모를 넣은 칸의 글. 칸은 줄바꿈을 \n으로 바꾼다. */
let memoOld = "";
let memoClean = "";
const noteTitle = byId("note-title");
const noteBody = byId("note-body");
const saveNote = byId("save-note");
const noteSaved = byId("note-saved");
const noteFailed = byId("note-failed");
/** DB에 있는 노트의 제목과 본문, 그것을 넣은 칸의 글. 메모와 같은 이유로 둘을 따로 둔다. */
let noteOld = { title: "", body: "" };
let noteClean = { title: "", body: "" };
/** 보이는 파일이나 노트. 노트에는 `kind`가 있고, 정리용 폴더에서 고른 것에는 `within`에 그 폴더의
 * 번호가 있다. 폴더에서 뺐지만 쓰던 글이 있어 남긴 파일은 `loose`다. */
let opened = null;
/** 정보를 묻고 답을 기다리는 파일이나 노트. 보이는 것과 다를 수 있다. */
let reading = null;
/** 정보를 물을 때마다 늘어난다. 늦게 온 옛 답을 버린다. */
let detailsTurn = 0;
/** 새로 열 때마다 늘어난다. 닫았다 다시 연 같은 파일이나 노트를 구별한다. */
let visit = 0;
/** 고치는 명령의 답을 기다리는지. 한 번에 하나만 고친다. */
let saving = false;
/** 지우고 답을 기다리는 노트. 곧 사라질 칸에 글을 쓰지 못하게 한다. */
let erasing = null;

/** 폴더와 노트, 파일은 번호가 같을 수 있어 종류까지 넣는다. */
function itemKey(item) {
  return fileKey(item.kind ?? "details", item);
}

function isOpened(item) {
  return opened !== null && itemKey(opened) === itemKey(item);
}

function memoChanged() {
  return memoBox.value !== memoClean;
}

function noteMemo() {
  setText(memoSaved, memoChanged() ? "아직 저장하지 않았습니다." : "");
}

function noteChanged() {
  return noteTitle.value !== noteClean.title || noteBody.value !== noteClean.body;
}

function tellNote() {
  setText(noteSaved, noteChanged() ? "아직 저장하지 않았습니다." : "");
}

function hasUnsaved() {
  if (opened === null) {
    return false;
  }
  return opened.kind === "note" ? noteChanged() : memoChanged() || tagBox.value.trim() !== "";
}

/** 보이는 것에 이제는 저장할 수 없는 이유. 저장할 수 있거나 잠시 못 할 뿐이면 비어 있다. */
function strandedReason() {
  if (phase !== "ready") {
    return "저장하지 못한 글입니다. 필요하면 복사해 두세요.";
  }
  return opened && opened.epoch !== epoch
    ? "목록이 백업의 것으로 바뀌어 여기에는 저장할 수 없습니다. 쓴 글을 복사해 둔 뒤 목록에서 다시 골라 주세요."
    : "";
}

/**
 * 도구 모음의 단추와 키가 다룰 항목. 목록에서 고른 것이고, 쓰던 글이 있어 옮긴 뒤에도 열려 있는
 * 것처럼 줄이 없으면 오른쪽에 보이는 것이다.
 */
function targets() {
  const chosen = chosenItems();
  const open = reading ?? opened;
  return chosen.length > 0 || open === null ? chosen : [open];
}

/** 폴더와 노트를 새로 만들거나 고칠 수 있는지. 저장할 수 없게 된 글이 보여도 새로 만들 수 있다. */
function canChange() {
  return phase === "ready" && !latest.editBlocked && !saving;
}

/** 고르기만 하는 것은 아무것도 고치지 않아, 고칠 수 없는 동안에도 된다. */
function canPick() {
  return !strandedReason() && !saving;
}

function canCopy(list) {
  return canPick() && list.length > 0 && !hasFolder(list);
}

function canCut(list) {
  return canPick() && list.length > 0 && list[0].within !== undefined;
}

/** 컴퓨터 폴더의 이름은 바꾸지 않는다. */
function canRename(list) {
  return canChange() && !strandedReason() && list.length === 1 && list[0].kind !== "place";
}

function canDelete(list) {
  return canChange() && !strandedReason() && list.length === 1 && list[0].within !== undefined;
}

function showCommands() {
  const list = targets();
  allow(newButton, canCreate());
  allow(cutButton, canCut(list));
  allow(copyButton, canCopy(list));
  allow(pasteButton, pasteBlocked() === "");
  allow(renameButton, canRename(list));
  allow(deleteButton, canDelete(list));
  allow(sortButton, !isSearching());
  // 못 쓰는 단추가 있으면 그 이유를 오른쪽에 보인다.
  const reasons = [
    hasFolder(many) ? noFolder(many) : "",
    many[0]?.within === undefined ? noCut() : "",
    "이름 바꾸기와 삭제는 하나씩만 할 수 있습니다.",
  ];
  setText(byId("many-help"), many.length > 0 ? reasons.filter(Boolean).join(" ") : "");
}

function allowEdit() {
  const stranded = strandedReason();
  const reason = stranded || latest.editBlocked;
  setText(byId("edit-blocked"), reason ?? "");
  const able = !reason && !saving;
  for (const button of [addTag, ...tagList.querySelectorAll("button")]) {
    allow(button, able);
  }
  allow(saveMemo, able && memoChanged());
  allow(saveNote, able && noteChanged());
  for (const box of [tagBox, memoBox, noteTitle, noteBody]) {
    box.readOnly = stranded !== "" || (erasing !== null && isOpened(erasing));
  }
  showCommands();
  allow(nameConfirm, !saving);
  allowMoved();
  tellUnsaved();
}

/** 프로그램에 마지막으로 알린 것. 새로고침한 화면은 처음에 한 번 알린다. */
let toldUnsaved = null;
let telling = false;

/** 창을 닫기 전에 물어야 하는지 프로그램에 알린다. 순서가 바뀌지 않게 하나씩 보낸다. */
async function tellUnsaved() {
  if (telling) {
    return;
  }
  telling = true;
  try {
    while (toldUnsaved !== hasUnsaved()) {
      const unsaved = hasUnsaved();
      await invoke("set_unsaved", { unsaved });
      toldUnsaved = unsaved;
    }
  } catch {
    // 다음에 상태를 받거나 글을 쓸 때 다시 알린다.
  }
  telling = false;
}

// 새로고침해도 쓴 글이 사라지므로 먼저 묻는다.
window.addEventListener("beforeunload", (event) => {
  if (hasUnsaved()) {
    event.preventDefault();
  }
});

const leaveDialog = byId("leave-dialog");
let leave = null;

/** 저장하지 않은 글이 있으면 버려도 되는지 물은 뒤에 `action`을 한다. */
function leaveThen(action) {
  if (!hasUnsaved()) {
    action();
    return;
  }
  // 열려 있는 확인 창에 답한 뒤에 다시 누르게 한다.
  if (dialogIsOpen()) {
    return;
  }
  leave = action;
  byId("leave-name").textContent = shownName(opened);
  leaveDialog.showModal();
}

/** 저장하지 않은 글을 버린다. 버려도 되는지 물은 뒤에만 부른다. */
function discard() {
  // 저장하던 글의 답이 늦게 와도 버린 칸을 고치지 않게 한다.
  visit += 1;
  tagBox.value = "";
  memoBox.value = memoClean;
  noteTitle.value = noteClean.title;
  noteBody.value = noteClean.body;
  noteMemo();
  tellNote();
  allowEdit();
}

onPress(byId("leave-stay"), () => leaveDialog.close());
onPress(byId("leave-discard"), () => {
  leaveDialog.close();
  discard();
  leave();
});

function tagRow(name) {
  const row = document.createElement("li");
  const button = element("button", "삭제");
  button.type = "button";
  button.setAttribute("aria-label", `${name} 태그 삭제`);
  button.setAttribute("aria-describedby", "edit-blocked");
  onPress(button, () => {
    // 이 단추가 사라지면 옆 단추로 초점을 옮긴다.
    button.focus();
    const { id, epoch } = opened;
    save(opened, invoke("remove_tag", { id, epoch, name }), tagSaved, tagFailed);
  });
  row.append(pathElement(name), button);
  return row;
}

function showTags(tags) {
  const key = JSON.stringify([fileKey("details", opened), tags]);
  if (shown.get(tagList) === key) {
    return;
  }
  shown.set(tagList, key);
  const focused = [...tagList.children].findIndex((row) => row.contains(document.activeElement));
  tagList.replaceChildren(...tags.map(tagRow));
  byId("no-tags").hidden = tags.length > 0;
  if (focused >= 0) {
    const next = tagList.children[Math.min(focused, tags.length - 1)];
    (next?.querySelector("button") ?? tagBox).focus();
  }
}

function showFile({ tags, memo }, isNew) {
  // 쓰던 글과 저장하는 중인 글은 덮지 않는다.
  if (isNew || (memo !== memoOld && !memoChanged() && !saving)) {
    memoBox.value = memo;
    memoOld = memo;
    memoClean = memoBox.value;
  }
  const original = byId("details-original");
  original.replaceChildren("원래 이름: ", pathElement(opened.name));
  original.hidden = !opened.label;
  byId("details-folder").replaceChildren(pathElement(opened.folder));
  for (const [button, action] of [[openThis, "open"], [showThis, "show"]]) {
    button.dataset.key = fileKey(action, opened);
    allow(button, !handing.has(button.dataset.key));
  }
  showTags(tags);
}

function showNote({ title, body }, isNew) {
  const changed = title !== noteOld.title || body !== noteOld.body;
  if (isNew || (changed && !noteChanged() && !saving)) {
    noteTitle.value = title;
    noteBody.value = body;
    noteOld = { title, body };
    noteClean = { title: noteTitle.value, body: noteBody.value };
  }
}

function showItem(item, answer) {
  const isNew = !isOpened(item);
  // 여럿을 고르는 동안에는 열린 것이 없다.
  many = [];
  opened = item.kind === "note" ? { ...item, name: answer.title } : { ...item, ...answer.file };
  if (isNew) {
    visit += 1;
    tagBox.value = "";
    for (const box of [tagSaved, tagFailed, memoSaved, memoFailed, noteSaved, noteFailed]) {
      setText(box, "");
    }
  }
  (item.kind === "note" ? showNote : showFile)(answer, isNew);
  allowEdit();
  showAside();
  if (isNew) {
    details.scrollTop = 0;
  }
}

/**
 * 파일이나 노트를 닫는다. 오른쪽에는 고른 폴더가 보인다. 저장하지 않은 글이 있으면 닫지 않는다.
 * 답을 기다리는 동안에도 쓸 수 있으므로 부르기 전에 본 것으로는 모자란다.
 */
function closeDetails() {
  // 기다리던 답이 와도 다시 열지 않는다.
  detailsTurn += 1;
  reading = null;
  if (opened === null || hasUnsaved()) {
    return;
  }
  const focused = details.contains(document.activeElement);
  const key = itemKey(opened);
  opened = null;
  allowEdit();
  showAside();
  if (focused && isSearching()) {
    focusOrSearch(currentRows().find((row) => keyOfRow(row) === key));
  } else if (focused) {
    focusItems();
  }
}

/**
 * 파일이나 노트를 열거나, 이미 열려 있으면 새로 읽는다. 다른 것이면 답을 받은 다음에 쓰던 글을
 * 버려도 되는지 물어, 답을 기다리는 사이에 쓴 글도 지킨다. 연 다음에 `then`을 한다.
 */
async function openDetails(item, then = () => {}) {
  detailsTurn += 1;
  const turn = detailsTurn;
  reading = item;
  showCommands();
  const { id, epoch, name } = item;
  const read = () =>
    item.kind === "note" ? invoke("read_note", { id, epoch }) : invoke("file_details", { id, epoch });
  // 폴더에서 뺀 파일은 목록에 없는 것이 당연하다. 저장할 수 있다는 안내만 남긴다.
  const answer = await handOver(itemKey(item), name, read, item.loose);
  if (turn !== detailsTurn) {
    return;
  }
  reading = null;
  showCommands();
  if (answer) {
    if (isOpened(item) || !hasUnsaved()) {
      showItem(item, answer);
      then();
    } else {
      leaveThen(() => openDetails(item, then));
    }
  } else if (isOpened(item)) {
    if (hasUnsaved()) {
      if (!item.loose) {
        setText(
          item.kind === "note" ? noteFailed : memoFailed,
          "새로 읽지 못했습니다. 이 폴더에서 삭제했을 수 있습니다. 쓴 글은 그대로 있습니다. 저장되지 않으면 복사해 두세요.",
        );
      }
    } else {
      if (opened.loose) {
        // 방금 저장한 글이 사라진 것으로 보이지 않게 한다.
        setText(
          changed,
          "폴더에서 삭제한 파일이라 닫았습니다. 원본 파일과 저장한 태그, 메모는 남아 있습니다.",
        );
      }
      closeDetails();
    }
  }
}

/** 저장이 끝나면 다시 읽는다. 결과는 `saved`나 `failed`에 알리고, 프로그램의 답을 준다. */
async function save(item, request, saved, failed) {
  saving = true;
  setText(saved, "저장하는 중입니다…");
  setText(failed, "");
  allowEdit();
  let answer = null;
  let failure = "";
  try {
    answer = await request;
  } catch (text) {
    failure = text;
  }
  saving = false;
  const same = isOpened(item);
  // 노트를 저장한 답에는 알릴 말이 `told`에 있다.
  setText(saved, same ? (answer?.told ?? answer ?? "") : "");
  if (same) {
    setText(failed, failure);
  } else if (failure) {
    // 그사이 닫았거나 다른 것을 열었으면 이름과 함께 알린다.
    showNotOpened(item.name, failure);
  }
  allowEdit();
  // 저장한 뒤에 백업했거나, DB의 문제로 막혔을 수 있다.
  refresh();
  if (answer) {
    if (same) {
      openDetails(reading ?? item);
    }
    if (item.kind === "note") {
      // 제목이 달라졌을 수 있다.
      loadContents();
    } else {
      // 태그나 메모로 찾은 결과가 달라질 수 있다.
      loadTags();
      searchNow();
    }
  }
  return answer;
}

async function saveWrittenNote() {
  const { id, epoch } = opened;
  const old = noteOld;
  const text = { title: noteTitle.value, body: noteBody.value };
  const from = visit;
  const request = invoke("save_note", { id, epoch, old, text });
  const saved = await save(opened, request, noteSaved, noteFailed);
  if (saved && clip !== null) {
    const key = itemKey({ kind: "note", id, epoch });
    const rename = (item) => (itemKey(item) === key ? { ...item, name: saved.title } : item);
    setClip({ ...clip, items: clip.items.map(rename) });
  }
  if (saved && visit === from) {
    // 제목은 앞뒤 공백을 빼고 저장된다. 저장된 제목을 기억해야 다음에도 저장된다.
    noteOld = { title: saved.title, body: text.body };
    noteClean = noteOld;
    if (noteTitle.value === text.title && text.title !== saved.title) {
      noteTitle.value = saved.title;
    }
    if (noteChanged()) {
      tellNote();
    }
    allowEdit();
  }
}

onPress(saveNote, saveWrittenNote);
for (const box of [noteTitle, noteBody]) {
  box.addEventListener("keydown", (event) => saveOnKey(event, saveNote));
  box.addEventListener("input", () => {
    if (!saving) {
      tellNote();
    }
    allowEdit();
  });
}

onPress(openThis, () => openFile(opened));
onPress(showThis, () => showInFolder(opened));

async function addNewTag() {
  const { id, epoch } = opened;
  const name = tagBox.value;
  const from = visit;
  const request = invoke("add_tag", { id, epoch, name });
  const saved = await save(opened, request, tagSaved, tagFailed);
  // 저장하지 못했거나 그사이 고쳐 쓴 글은 지우지 않는다.
  if (saved && visit === from && tagBox.value === name) {
    tagBox.value = "";
    allowEdit();
  }
}

async function saveWrittenMemo() {
  const { id, epoch } = opened;
  const old = memoOld;
  const text = memoBox.value;
  const from = visit;
  const request = invoke("save_memo", { id, epoch, old, text });
  const saved = await save(opened, request, memoSaved, memoFailed);
  // 다른 파일을 열었거나 닫았다 다시 열었으면 칸에 있는 것은 이 글이 아니다.
  if (saved && visit === from) {
    memoOld = text;
    memoClean = text;
    if (memoChanged()) {
      noteMemo();
    }
    allowEdit();
  }
}

/** Ctrl+S로 `button`을 누른다. */
function saveOnKey(event, button) {
  // 한글 자판에서는 key가 "ㄴ"이라 자리로 본다. 브라우저의 저장 창은 열지 않는다.
  if (event.code === "KeyS" && event.ctrlKey && !event.altKey && !event.shiftKey) {
    event.preventDefault();
    if (!event.isComposing) {
      button.click();
    }
  }
}

onPress(saveMemo, saveWrittenMemo);
memoBox.addEventListener("keydown", (event) => saveOnKey(event, saveMemo));
memoBox.addEventListener("input", () => {
  if (!saving) {
    noteMemo();
  }
  allowEdit();
});
tagBox.addEventListener("input", allowEdit);

onPress(addTag, addNewTag);
tagBox.addEventListener("keydown", (event) => {
  // 글자를 만드는 중의 Enter는 그 글자를 마치는 데 쓰인다.
  if (event.key === "Enter" && !event.isComposing) {
    if (addTag.getAttribute("aria-disabled") !== "true") {
      addNewTag();
    }
  }
});

// 앱 안의 정리용 폴더. 왼쪽은 폴더 트리, 가운데는 지금 폴더에 든 것, 오른쪽은 고른 것이다.

const TOP = "내 정리";
const tree = byId("tree");
const back = byId("back");
const forward = byId("forward");
const up = byId("up");
const pathList = byId("path");
const newButton = byId("new");
const cutButton = byId("cut");
const copyButton = byId("copy");
const pasteButton = byId("paste");
const renameButton = byId("rename");
const deleteButton = byId("delete");
const sortButton = byId("sort");
const listing = byId("listing");
const results = byId("results");
const itemRows = byId("item-rows");
const empty = byId("empty");
const changed = byId("changed");
const dropFailed = byId("drop-failed");

/** 앞서 한 일의 결과를 지운다. */
function clearTold() {
  setText(changed, "");
  setText(dropFailed, "");
}

/** 번호로 찾는 폴더. 이름 순서로 들어 있다. */
let tidy = new Map();
/**
 * 지나온 폴더와 지금 있는 자리. 정리용 폴더는 번호이고 null은 [내 정리]다. 등록한 컴퓨터 폴더는
 * `{ root, inside, depth, names }`다. `inside`는 그 하위 폴더에 든 파일의 번호이고 `depth`는 몇 단계
 * 안쪽인지다. `names`는 등록한 폴더부터의 이름이다.
 */
let trail = [null];
let at = 0;
/** 트리에서 펼친 폴더. */
const expanded = new Set();
/** 파일이나 노트를 보지 않을 때 오른쪽에 보이는 폴더. */
let asideFolder = null;
/** 컴퓨터 폴더를 보는 동안 고른 하위 폴더. */
let asidePlace = null;
/** 지금 폴더에 든 노트와 파일. 아직 읽지 못했으면 null이다. */
let held = null;
/** `held`와 가운데 목록이 어느 폴더의 것인지. */
let heldFor = null;
let shownFor = null;
let contentsTurn = 0;

/** 지금 있는 정리용 폴더. 컴퓨터 폴더를 보는 동안에는 null이므로 `isElsewhere`도 본다. */
function here() {
  return place() ? null : trail[at];
}

/** 지금 보는 컴퓨터 폴더. 아니면 null이다. */
function place() {
  return typeof trail[at] === "object" ? trail[at] : null;
}

/** 정리용 폴더가 아닌 것을 보고 있어 여기에 넣거나 만들 수 없는지. */
function isElsewhere() {
  return isSearching() || place() !== null;
}

/** 같은 컴퓨터 폴더인지 견준다. 안의 파일은 달라질 수 있다. */
function placeKey({ root, names }) {
  return JSON.stringify([root, names]);
}

/** 그 폴더의 상위 폴더 가운데 `depth`단계 안쪽인 것. */
function placeAt({ root, inside, names }, depth) {
  return { root, inside: depth === 0 ? null : inside, depth, names: names.slice(0, depth + 1) };
}

function foldersIn(parent) {
  return [...tidy.values()].filter((folder) => folder.parentId === parent);
}

/** [내 정리]부터 그 폴더까지의 번호. */
function pathTo(id) {
  const path = [];
  for (let now = id; now !== null; now = tidy.get(now)?.parentId ?? null) {
    path.unshift(now);
  }
  return [null, ...path];
}

function nameOf(id) {
  return id === null ? TOP : (tidy.get(id)?.name ?? "");
}

/** 고르거나 끌 폴더. `within`은 상위 폴더다. */
function folderItem(id) {
  return { kind: "folder", id, epoch, name: nameOf(id), within: tidy.get(id)?.parentId ?? null };
}

/** 그림의 이름과 [유형]에 보일 말. 여기에 없는 확장자는 'ABC 파일'이다. */
const TYPES = new Map(
  [
    ["doc", "Word 문서", "doc docx docm rtf"],
    ["hangul", "한글 문서", "hwp hwpx"],
    ["sheet", "Excel 워크시트", "xls xlsx xlsm"],
    ["sheet", "CSV 파일", "csv"],
    ["slides", "PowerPoint 프레젠테이션", "ppt pptx pptm"],
    ["pdf", "PDF 문서", "pdf"],
    ["text", "텍스트 문서", "txt"],
    ["archive", "압축 파일", "zip 7z rar tar gz egg alz"],
    ["app", "응용 프로그램", "exe msi"],
    ["app", "바로 가기", "lnk"],
    ["image", "", "png jpg jpeg gif bmp webp heic tif tiff svg ico"],
    ["video", "", "mp4 mov avi mkv wmv webm m4v"],
    ["audio", "", "mp3 wav flac m4a aac ogg wma"],
    ["text", "", "md log json xml html htm css js ts py rs java c cpp h ini yaml yml"],
  ].flatMap(([picture, type, ends]) => ends.split(" ").map((end) => [end, { picture, type }])),
);

/** 파일 이름의 확장자. 없으면 비어 있다. */
function endOf(name) {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1) : "";
}

/**
 * 화면에 보일 이름. 파일에 붙인 이름이 있으면 그것이다. 아는 확장자는 [유형]에 나오므로 뺀다. 모르는 것은 확장자가 아니라 이름의
 * 일부일 수 있어 그대로 둔다. 열거나 이을 파일을 묻는 창에는 이름 전체를 보인다.
 */
function shownName(item) {
  return item.label ?? withoutEnd(item);
}

function withoutEnd(item) {
  const end = item.kind === undefined ? endOf(item.name) : "";
  return TYPES.has(end.toLowerCase()) ? item.name.slice(0, -end.length - 1) : item.name;
}

/** 항목의 그림과 유형. */
function lookOf(item) {
  if (item.kind === "folder" || item.kind === "place") {
    return { picture: "folder", type: "폴더" };
  }
  if (item.kind === "note") {
    return { picture: "note", type: "노트" };
  }
  const end = endOf(item.name);
  const known = TYPES.get(end.toLowerCase());
  const type = known?.type || (end === "" ? "파일" : `${end.toUpperCase()} 파일`);
  return { picture: known?.picture ?? "file", type };
}

/** index.html에 그려 둔 그림. 뜻은 글자로 따로 알리므로 낭독기는 읽지 않는다. */
function drawing(name) {
  const picture = byId("drawing").content.firstElementChild.cloneNode(true);
  picture.firstElementChild.setAttribute("href", `#${name}`);
  return picture;
}

function icon(name) {
  const picture = drawing(`icon-${name}`);
  picture.classList.add("icon");
  return picture;
}

// 폴더 트리. 탭 키로는 한 곳에만 멈추고, 화살표로 옮긴다.

/** 탭 키로 멈추는 폴더. */
let treeStop = null;

function treeItem(id, children, level) {
  const inside = children.get(id) ?? [];
  const isOpen = id === null || expanded.has(id);
  const item = document.createElement("li");
  item.setAttribute("role", "treeitem");
  item.setAttribute("aria-level", level);
  item.setAttribute("aria-label", nameOf(id));
  item.setAttribute("aria-selected", String(!place() && id === here()));
  item.dataset.id = id ?? "";
  item.tabIndex = -1;
  const row = document.createElement("div");
  row.className = "row";
  const toggle = element("span", "");
  toggle.className = "toggle";
  row.append(toggle, icon("folder"), pathElement(nameOf(id)));
  item.append(row);
  if (id !== null && inside.length > 0) {
    item.setAttribute("aria-expanded", String(isOpen));
  }
  if (isOpen && inside.length > 0) {
    const group = document.createElement("ul");
    group.setAttribute("role", "group");
    group.append(...inside.map((folder) => treeItem(folder.id, children, level + 1)));
    item.append(group);
  }
  return item;
}

function treeId(item) {
  return item.dataset.id === "" ? null : Number(item.dataset.id);
}

function treeItems() {
  return [...tree.querySelectorAll('[role="treeitem"]')];
}

function stopAt(item) {
  for (const other of treeItems()) {
    other.tabIndex = other === item ? 0 : -1;
  }
  treeStop = treeId(item);
}

function showTree() {
  const key = JSON.stringify([[...tidy.values()], [...expanded], here(), place() !== null]);
  if (shown.get(tree) === key) {
    return;
  }
  shown.set(tree, key);
  const focused = tree.contains(document.activeElement);
  const children = new Map();
  for (const folder of tidy.values()) {
    children.set(folder.parentId, [...(children.get(folder.parentId) ?? []), folder]);
  }
  tree.replaceChildren(treeItem(null, children, 1));
  const find = (id) => treeItems().find((item) => treeId(item) === id);
  const stop = (focused && find(treeStop)) || find(here()) || find(null);
  stopAt(stop);
  if (focused) {
    stop.focus();
  }
}

function toggleTree(id) {
  if (!expanded.delete(id)) {
    expanded.add(id);
  }
  showTree();
}

tree.addEventListener("click", (event) => {
  const item = event.target.closest('[role="treeitem"]');
  if (!item) {
    return;
  }
  stopAt(item);
  item.focus();
  if (event.target.closest(".toggle") && item.hasAttribute("aria-expanded")) {
    toggleTree(treeId(item));
  } else {
    goTo(treeId(item));
  }
});

tree.addEventListener("keydown", (event) => {
  const item = document.activeElement;
  if (!tree.contains(item) || event.ctrlKey || event.altKey || event.metaKey) {
    return;
  }
  const items = treeItems();
  const index = items.indexOf(item);
  const isOpen = item.getAttribute("aria-expanded");
  let next = null;
  if (event.key === "ArrowDown") {
    next = items[index + 1];
  } else if (event.key === "ArrowUp") {
    next = items[index - 1];
  } else if (event.key === "Home") {
    next = items[0];
  } else if (event.key === "End") {
    next = items.at(-1);
  } else if (event.key === "ArrowRight" && isOpen === "false") {
    toggleTree(treeId(item));
  } else if (event.key === "ArrowRight") {
    next = item.querySelector('[role="treeitem"]');
  } else if (event.key === "ArrowLeft" && isOpen === "true") {
    toggleTree(treeId(item));
  } else if (event.key === "ArrowLeft") {
    next = item.parentElement.closest('[role="treeitem"]');
  } else if (event.key === "Enter" || event.key === " ") {
    goTo(treeId(item));
  } else {
    return;
  }
  event.preventDefault();
  if (next) {
    clearSelected();
    stopAt(next);
    next.focus();
  }
});

// 위쪽의 이동 단추와 현재 위치.

function showPlace() {
  allow(back, isSearching() || at > 0);
  allow(forward, !isSearching() && at < trail.length - 1);
  const away = place();
  allow(up, away ? away.depth > 0 : here() !== null);
  markRoot();
  const path = away
    ? away.names.map((name, depth) => ({ name, go: () => goPlace(placeAt(away, depth)) }))
    : pathTo(here()).map((id) => ({ id, name: nameOf(id), go: () => goTo(id) }));
  const key = JSON.stringify([away?.root, away?.inside, path]);
  if (shown.get(pathList) === key) {
    return;
  }
  shown.set(pathList, key);
  const focused = pathList.contains(document.activeElement);
  pathList.replaceChildren(
    ...path.map(({ name, go }) => {
      const step = document.createElement("li");
      const button = document.createElement("button");
      button.type = "button";
      button.append(pathElement(name));
      onPress(button, go);
      step.append(button);
      return step;
    }),
  );
  const last = pathList.lastElementChild.querySelector("button");
  last.setAttribute("aria-current", "page");
  if (focused) {
    last.focus();
  }
}

/** 그 폴더가 트리에 보이게 상위 폴더를 모두 펼친다. */
function expandTo(folder) {
  for (const id of pathTo(folder).slice(1, -1)) {
    expanded.add(id);
  }
}

/** 옮긴 자리의 폴더를 보인다. 쓰던 글이 없을 때만 부른다. */
function arrive() {
  asideFolder = here();
  asidePlace = null;
  many = [];
  anchor = null;
  closeDetails();
  clearTold();
  showNotOpened("", "");
  expandTo(here());
  showTree();
  showPlace();
  showAside();
  allowEdit();
  loadContents();
}

function goTo(id) {
  leaveThen(() => {
    endSearch();
    const to = tidy.has(id) ? id : null;
    if (to !== trail[at]) {
      trail = [...trail.slice(0, at + 1), to];
      at = trail.length - 1;
    }
    arrive();
  });
}

/** 등록한 컴퓨터 폴더나 그 하위 폴더를 연다. */
function goPlace(to) {
  leaveThen(() => {
    endSearch();
    if (!place() || placeKey(to) !== placeKey(place())) {
      trail = [...trail.slice(0, at + 1), to];
      at = trail.length - 1;
    }
    arrive();
  });
}

function step(by) {
  leaveThen(() => {
    at = Math.min(Math.max(at + by, 0), trail.length - 1);
    arrive();
  });
}

onPress(back, () => {
  // 검색 결과에서는 검색하기 전의 폴더로 돌아간다.
  if (isSearching()) {
    endSearch();
  } else {
    step(-1);
  }
});
onPress(forward, () => step(1));
onPress(up, () => {
  const away = place();
  if (away) {
    goPlace(placeAt(away, away.depth - 1));
  } else {
    goTo(tidy.get(here())?.parentId ?? null);
  }
});

// 지금 폴더에 든 것. 폴더, 노트, 파일 순서다.

/** 이 목록과 검색 결과의 줄이 저마다 나타내는 항목. */
const rowItems = new WeakMap();
let currentItem = null;
/** 함께 고른 항목들. 하나만 골랐으면 비어 있고 `opened`나 `asideFolder`가 고른 것이다. 여럿을
 * 고르는 동안에는 `opened`가 없다. */
let many = [];
/** Shift로 고를 때 기준이 되는 줄의 항목. */
let anchor = null;

/** 두 목록의 줄. 원본의 위치는 검색 결과에만 보인다. */
function itemRow(item, isFound = false) {
  const row = document.createElement("tr");
  row.setAttribute("role", "row");
  row.tabIndex = -1;
  rowItems.set(row, item);
  const { picture, type } = lookOf(item);
  const isFile = item.kind === undefined;
  const label = pathElement(shownName(item));
  // 길면 끝이 잘려 보이고, 확장자는 보이지 않는다.
  label.title = item.name;
  const name = cell("th", "rowheader", "name", icon(picture), label);
  name.scope = "row";
  addMark(name, item.missing);
  row.append(name);
  if (isFound) {
    const folder = pathElement(item.folder);
    folder.title = item.folder;
    row.append(cell("td", "gridcell", "folder", folder));
  }
  row.append(
    cell("td", "gridcell", "day", isFile ? modifiedDay(item.modifiedMs) : ""),
    cell("td", "gridcell", "type", type),
    cell("td", "gridcell", "size", isFile ? item.size : ""),
  );
  return row;
}

/** 폴더에 든 것을 늘어놓는 순서. 검색 결과는 일부만 받을 수 있어 프로그램이 준 순서대로 둔다. */
let sort = { by: "name", down: false };
const SORTS = [
  ["name", "이름"],
  ["day", "수정한 날짜"],
  ["type", "유형"],
  ["size", "크기"],
];

/** 폴더, 노트, 파일의 순서는 그대로 두고 그 안에서만 바꾼다. */
function sorted(items) {
  if (sort.by === "name") {
    // 이름 순서로 받는다.
    return sort.down ? items.toReversed() : items;
  }
  const turn = sort.down ? -1 : 1;
  const compare = {
    day: (a, b) => a.modifiedMs - b.modifiedMs,
    type: (a, b) => lookOf(a).type.localeCompare(lookOf(b).type, "ko"),
    size: (a, b) => a.bytes - b.bytes,
  }[sort.by];
  // 노트에는 날짜와 크기가 없다.
  return items.every((item) => item.kind) ? items : items.toSorted((a, b) => turn * compare(a, b));
}

function sortBy(next) {
  sort = next;
  showSort();
  showItems();
}

/** 제목을 다시 누르면 거꾸로 늘어놓는다. */
function showSort() {
  for (const head of byId("items").querySelectorAll("thead th")) {
    const isBy = head.dataset.sort === sort.by;
    if (isBy) {
      head.setAttribute("aria-sort", sort.down ? "descending" : "ascending");
    } else {
      head.removeAttribute("aria-sort");
    }
  }
}

for (const head of byId("items").querySelectorAll("thead th")) {
  const by = head.dataset.sort;
  onPress(head.querySelector("button"), () => sortBy({ by, down: sort.by === by && !sort.down }));
}
showSort();

function setCurrentItem(row) {
  if (currentItem) {
    currentItem.tabIndex = -1;
  }
  currentItem = row;
  if (row) {
    row.tabIndex = 0;
  }
}

function focusItems() {
  focusOrSearch(currentItem ?? empty);
}

/** 지금 보이는 목록으로 초점을 옮긴다. */
function focusList() {
  if (listing.hidden) {
    focusOrSearch(currentRow);
  } else {
    focusItems();
  }
}

/** 파일이나 노트를 열지 않았을 때 고른 폴더. */
function asideItem() {
  return asidePlace ?? { kind: "folder", id: asideFolder, epoch };
}

/** 오른쪽에 보이는 것이나 고른 여럿을 가운데 목록에도 표시한다. */
function markChosen() {
  const one = opened ?? asideItem();
  const chosen = new Set((many.length > 0 ? many : [one]).map(itemKey));
  for (const row of [...itemRows.children, ...fileRows.children]) {
    const item = rowItems.get(row);
    row.setAttribute("aria-selected", String(chosen.has(itemKey(item))));
    const isCut = clip?.cut && clip.items[0].within === item.within;
    row.classList.toggle("cut", Boolean(isCut) && clip.items.some((one) => itemKey(one) === itemKey(item)));
  }
  showCount();
  showCommands();
}

/** 아래쪽의 상태 표시줄. 찾은 수는 목록 위에 따로 나온다. */
function showCount() {
  setText(byId("item-count"), isSearching() ? "" : `${itemRows.children.length}개 항목`);
  const chosen = currentRows().filter((row) => row.getAttribute("aria-selected") === "true");
  const size = chosen.length === 1 ? rowItems.get(chosen[0]).size : undefined;
  const parts = chosen.length === 0 ? [] : [`${chosen.length}개 선택함`, size];
  setText(byId("pick-count"), parts.filter(Boolean).join(" · "));
}

function showItems() {
  const folder = here();
  const spot = trail[at];
  const away = place();
  const items = away ? placeItems(away) : [
    ...sorted(foldersIn(folder).map(({ id }) => folderItem(id))),
    ...sorted(
      (held?.notes ?? []).map(({ id, title }) => ({
        kind: "note",
        id,
        epoch,
        name: title,
        within: folder,
      })),
    ),
    ...sorted((held?.files ?? []).map((file) => ({ ...file, within: folder }))),
  ];
  // 아직 읽지 못했을 때의 말은 훑는 중인지에 따라 다르다.
  const isScanning = away !== null && latest.scanning;
  const key = JSON.stringify([folder, away, held === null, isScanning, items]);
  if (shown.get(itemRows) === key) {
    return;
  }
  shown.set(itemRows, key);
  const focused = listing.contains(document.activeElement);
  const before = [...itemRows.children].indexOf(currentItem);
  const old = currentItem && itemKey(rowItems.get(currentItem));
  itemRows.replaceChildren(...items.map((item) => itemRow(item)));
  byId("items").hidden = items.length === 0;
  let text = "";
  if (items.length === 0 && held === null) {
    text = "읽는 중입니다…";
  } else if (items.length === 0 && isScanning) {
    text = "파일 목록을 업데이트하는 중입니다. 끝나면 여기에 나옵니다.";
  } else if (items.length === 0 && away) {
    text = "이 폴더에는 파일이 없습니다. 방금 넣은 파일이 있으면 왼쪽의 [파일 목록 업데이트]를 눌러 주세요.";
  } else if (items.length === 0 && folder === null) {
    text = "아직 폴더가 없습니다. 위의 [새로 만들기]를 눌러 첫 폴더를 만드세요. 원본 파일은 옮기거나 고치지 않습니다.";
  } else if (items.length === 0) {
    text = "이 폴더는 비어 있습니다. 파일을 여기에 끌어다 놓거나, 위의 [새로 만들기]를 눌러 폴더나 노트를 만드세요. 파일을 놓아도 원본은 옮기지 않습니다.";
  }
  setText(empty, text);
  const rows = [...itemRows.children];
  const same = rows.find((row) => itemKey(rowItems.get(row)) === old);
  // 고른 줄이 없어졌으면 그 자리의 줄로, 다른 폴더로 옮겼으면 첫 줄로 간다.
  const near = shownFor === spot ? Math.max(before, 0) : 0;
  shownFor = spot;
  setCurrentItem(same ?? rows[Math.min(near, rows.length - 1)] ?? null);
  if (!listing.hidden) {
    trimMany();
  }
  markChosen();
  if (focused) {
    focusItems();
  }
}

/** 컴퓨터 폴더에 든 것. 빼낼 정리용 폴더가 없어 검색 결과처럼 `within`이 없다. */
function placeItems({ root, depth, names }) {
  const folders = (held?.folders ?? []).map(({ name, file }) => ({
    kind: "place",
    id: file,
    epoch,
    name,
    to: { root, inside: file, depth: depth + 1, names: [...names, name] },
  }));
  return [...sorted(folders), ...sorted(held?.files ?? [])];
}

/** 폴더는 이미 알고 있으므로 먼저 보이고, 노트와 파일은 읽은 다음에 더한다. */
async function loadContents() {
  contentsTurn += 1;
  const turn = contentsTurn;
  const id = here();
  const away = place();
  if (heldFor !== trail[at]) {
    heldFor = trail[at];
    held = null;
  }
  setText(byId("listing-failed"), "");
  setText(byId("listing-capped"), (away && held?.capped) || "");
  if (id === null && !away) {
    held = { notes: [], files: [] };
    showItems();
    return;
  }
  showItems();
  let answer = null;
  let failure = "";
  try {
    if (away) {
      const { root, inside, depth } = away;
      answer = await invoke("computer_contents", { root, inside, depth, epoch });
    } else {
      answer = await invoke("tidy_contents", { id, epoch });
    }
  } catch (text) {
    failure = text;
  }
  if (turn !== contentsTurn) {
    return;
  }
  held = answer ?? held;
  setText(byId("listing-failed"), failure);
  setText(byId("listing-capped"), held?.capped ?? "");
  if (failure) {
    held ??= { notes: [], files: [] };
    // DB의 문제로 막혔을 수 있다.
    refresh();
  }
  showItems();
  showAbout();
}

/** 지금 보이는 목록의 줄. 검색하면 찾은 파일이다. */
function currentRows() {
  return [...(listing.hidden ? fileRows : itemRows).children];
}

function keyOfRow(row) {
  return itemKey(rowItems.get(row));
}

/** 목록에서 하나를 골랐거나 여럿을 골랐거나, 지금 고른 항목 모두. */
function chosenItems() {
  if (many.length > 0) {
    return many;
  }
  const key = itemKey(reading ?? opened ?? asideItem());
  const row = currentRows().find((other) => keyOfRow(other) === key);
  return row ? [rowItems.get(row)] : [];
}

/** 하나면 오른쪽에 열고, 여럿이면 수를 보인다. 쓰던 글이 있으면 버려도 되는지 먼저 묻는다. */
function chooseItems(items) {
  if (items.length === 1) {
    choose(items[0]);
    return;
  }
  clearTold();
  leaveThen(() => {
    many = items;
    asideFolder = here();
    asidePlace = null;
    closeDetails();
    // 답하는 사이에 목록이 바뀌었을 수 있다.
    trimMany();
    showAside();
    allowEdit();
  });
}

function chooseAll() {
  const rows = currentRows();
  if (rows.length === 0) {
    return;
  }
  clearSelected();
  if (!rows.some((row) => row.contains(document.activeElement))) {
    focusList();
  }
  chooseItems(rows.map((row) => rowItems.get(row)));
}

/**
 * 줄을 고른다. Ctrl을 누르고 있었으면 고른 것에 더하거나 빼고, Shift면 기준 줄부터 여기까지
 * 고른다. 기준 줄은 Shift 없이 마지막으로 고른 줄이고, 없으면 `from`이다.
 */
function pickRow(row, { ctrlKey = false, shiftKey = false }, from = row) {
  const item = rowItems.get(row);
  if (shiftKey) {
    const rows = currentRows();
    const first = rows.find((other) => keyOfRow(other) === anchor) ?? from;
    anchor = keyOfRow(first);
    const [start, end] = [rows.indexOf(first), rows.indexOf(row)].sort((a, b) => a - b);
    chooseItems(rows.slice(start, end + 1).map((other) => rowItems.get(other)));
    return;
  }
  anchor = itemKey(item);
  if (!ctrlKey) {
    choose(item);
    return;
  }
  const chosen = chosenItems();
  const others = chosen.filter((other) => itemKey(other) !== anchor);
  chooseItems(others.length < chosen.length ? others : [...chosen, item]);
}

/** 다시 그린 목록에 없는 것을 고른 여럿에서 뺀다. 하나만 남으면 모두 푼다. */
function trimMany() {
  if (many.length === 0) {
    return;
  }
  const keys = new Set(many.map(itemKey));
  const left = currentRows().map((row) => rowItems.get(row));
  many = left.filter((item) => keys.has(itemKey(item)));
  if (many.length < 2) {
    many = [];
  }
  showAside();
  allowEdit();
}

/** 한 번 눌렀을 때. 오른쪽에 보인다. */
function choose(item) {
  clearTold();
  if (many.length > 0) {
    // 여럿을 골랐을 때는 열린 것이 없어 쓰던 글도 없다.
    many = [];
    showAside();
  }
  if (item.kind !== "folder" && item.kind !== "place") {
    openDetails(item);
    return;
  }
  leaveThen(() => {
    asideFolder = item.kind === "folder" ? item.id : here();
    asidePlace = item.kind === "place" ? item : null;
    closeDetails();
    showAside();
  });
}

/** 두 번 눌렀거나 Enter를 눌렀을 때. */
function enter(item) {
  if (item.kind === "folder") {
    goTo(item.id);
  } else if (item.kind === "place") {
    goPlace(item.to);
  } else if (item.kind === "note") {
    openDetails(item, () => noteBody.focus());
  } else {
    openFile(item);
  }
}

/**
 * 다른 줄을 고르면 앞서 선택한 글자를 푼다. 줄은 글자가 선택되지 않아 눌러도 저절로 풀리지 않고,
 * 남아 있으면 Ctrl+C가 고른 항목 대신 그 글자를 복사한다.
 */
function clearSelected() {
  window.getSelection().removeAllRanges();
}

for (const list of [tree, itemRows, fileRows]) {
  list.addEventListener("mousedown", clearSelected);
}

/** 누른 줄. 두 줄에 걸쳐 끌면 누른 곳이 줄이 아니라 표가 된다. */
function pressedRow({ target }) {
  return target.closest("tr");
}

for (const list of [itemRows, fileRows]) {
  list.addEventListener("click", (event) => {
    const row = pressedRow(event);
    if (row) {
      if (list === itemRows) {
        setCurrentItem(row);
      }
      row.focus();
      pickRow(row, event);
    }
  });
  list.addEventListener("dblclick", (event) => {
    const row = pressedRow(event);
    // 여럿을 고르려고 잇달아 누른 것이면 열지 않는다.
    if (row && !event.ctrlKey && !event.shiftKey) {
      enter(rowItems.get(row));
    }
  });
}
for (const list of [itemRows, fileRows]) {
  list.addEventListener("keydown", (event) => {
    if (event.altKey) {
      return;
    }
    const row = event.target.closest("tr");
    const rows = list.children;
    const next = {
      ArrowDown: row.nextElementSibling,
      ArrowUp: row.previousElementSibling,
      Home: rows[0],
      End: rows[rows.length - 1],
    }[event.key];
    if (event.key === "Enter") {
      event.preventDefault();
      enter(rowItems.get(row));
    } else if (event.key === " ") {
      event.preventDefault();
      clearSelected();
      pickRow(row, event);
    } else if (next !== undefined) {
      event.preventDefault();
      // 아래쪽에 붙은 안내가 초점이 간 줄을 가리지 않게 한다.
      showNotOpened("", "");
      if (next && next !== row) {
        clearSelected();
        if (list === itemRows) {
          setCurrentItem(next);
        }
        next.focus();
        pickRow(next, { shiftKey: event.shiftKey }, row);
      } else if (list === fileRows && event.key === "ArrowUp" && !event.shiftKey) {
        searchBox.focus();
      }
    }
  });
}

// 오른쪽. 파일이나 노트를 열지 않았으면 고른 폴더를 보인다.

/** 원본이 없다는 표시는 폴더 목록을 읽을 때만 확인하므로 목록의 것을 쓴다. */
function showAbout() {
  if (opened === null || opened.kind === "note") {
    return;
  }
  const listed = opened.within === undefined ? null : held?.files.find(({ id }) => id === opened.id);
  const about = [opened.size, modifiedDay(opened.modifiedMs), listed?.missing ?? opened.missing];
  setText(byId("details-about"), about.filter(Boolean).join(" · "));
}

/** 오른쪽의 파일이 어느 폴더에서 빼는 것인지 정해져 있는지. 검색하는 동안에는 보이지 않는다. */
function isPlaced() {
  return !isSearching() && opened?.within !== undefined;
}

/** [삭제]를 누르면 어느 폴더에서 빠지는지. 옮긴 파일은 보고 있는 폴더의 것이 아닐 수 있다. */
function showUnlink() {
  const help = byId("unlink-help");
  help.hidden = opened?.kind === "note" || !isPlaced();
  setText(byId("unlink-folder"), help.hidden ? "" : nameOf(opened.within));
}

function showAside() {
  const isMany = many.length > 0;
  const isNote = opened?.kind === "note";
  const folder = opened || isMany || isSearching() ? undefined : tidy.get(asideFolder);
  byId("many-part").hidden = !isMany;
  byId("file-part").hidden = !opened || isNote;
  byId("note-part").hidden = !isNote;
  byId("folder-part").hidden = !folder;
  showUnlink();
  const cutHelp = byId("cut-help");
  cutHelp.hidden = isPlaced();
  setText(cutHelp, noCut());
  let nothing = "";
  if (isMany) {
    detailsName.replaceChildren(`${many.length}개를 골랐습니다`);
  } else if (isNote) {
    detailsName.replaceChildren("노트");
  } else if (opened || folder) {
    detailsName.replaceChildren(pathElement(opened ? shownName(opened) : folder.name));
  } else if (isSearching()) {
    detailsName.replaceChildren("찾은 파일");
    nothing = "파일을 고르면 태그와 메모가 여기에 나옵니다.";
  } else if (place()) {
    detailsName.replaceChildren(pathElement(asidePlace?.name ?? place().names.at(-1)));
    nothing = "컴퓨터에 있는 폴더입니다. 마지막으로 업데이트한 목록을 보여 주며, 원본은 옮기거나 지우지 않습니다. 파일을 왼쪽의 [내 정리] 폴더로 끌어다 넣을 수 있습니다.";
  } else {
    detailsName.replaceChildren(TOP);
    nothing = "폴더나 노트, 파일을 고르면 여기에 나옵니다.";
  }
  setText(byId("nothing"), nothing);
  showAbout();
  const item = opened ?? (folder ? folderItem(folder.id) : isSearching() ? null : place() && { kind: "place" });
  const picture = isMany || !item ? "" : lookOf(item).picture;
  const box = byId("details-icon");
  if (box.dataset.name !== picture) {
    box.dataset.name = picture;
    box.replaceChildren(...(picture ? [icon(picture)] : []));
  }
  if (folder) {
    byId("folder-place").replaceChildren("위치: ", pathElement(nameOf(folder.parentId)));
  }
  markChosen();
}

// 폴더와 노트 만들기, 이름 바꾸기, 지우기.

/** 마지막으로 시작한 읽기. 늦게 온 옛 답은 버리고 이것을 기다린다. */
let foldersRead = null;

/** 폴더를 모두 다시 읽고, 없어진 폴더를 기록과 고른 것에서 뺀다. 번호는 다시 쓰일 수 있다. */
function loadFolders() {
  const read = (async () => {
    // 아래에서 `foldersRead`를 볼 때는 이미 정해져 있어야 한다.
    await null;
    let answer = null;
    let failure = "";
    try {
      answer = await invoke("tidy_folders");
    } catch (text) {
      failure = text;
    }
    if (foldersRead !== read) {
      await foldersRead;
      return;
    }
    setText(byId("tree-failed"), failure);
    // 그사이 백업을 되살렸으면 새 상태를 받은 다음에 다시 읽는다.
    if (!answer || answer.epoch !== epoch) {
      refresh();
      return;
    }
    const before = tidy;
    const pathBefore = String(pathTo(here()));
    tidy = new Map(answer.folders.map((folder) => [folder.id, folder]));
    // 등록을 해제한 컴퓨터 폴더는 기록에서도 뺀다.
    const roots = new Set(latest.folders.map(({ id }) => id));
    const isLeft = (spot) =>
      spot === null || (typeof spot === "object" ? roots.has(spot.root) : tidy.has(spot));
    const isSame = (one, other) =>
      one === other || (one && other && one.root && placeKey(one) === placeKey(other));
    let now = here();
    while (now !== null && !tidy.has(now)) {
      now = before.get(now)?.parentId ?? null;
    }
    if (!isLeft(trail[at])) {
      trail[at] = now;
      asidePlace = null;
    }
    const kept = [];
    let place = 0;
    trail.forEach((id, index) => {
      if (isLeft(id) && (kept.length === 0 || !isSame(kept.at(-1), id))) {
        kept.push(id);
      }
      if (index === at) {
        place = kept.length - 1;
      }
    });
    trail = kept;
    at = place;
    for (const id of [...expanded].filter((id) => !tidy.has(id))) {
      expanded.delete(id);
    }
    if (String(pathTo(now)) !== pathBefore) {
      // 보고 있던 폴더나 그 상위 폴더를 옮겼으면 트리에서 가려질 수 있다.
      expandTo(now);
    }
    if (!tidy.has(asideFolder)) {
      asideFolder = now;
    }
    showTree();
    showPlace();
    showAside();
    allowEdit();
    loadContents();
  })();
  foldersRead = read;
  return read;
}

/** 백업을 되살리면 모든 번호가 다른 것에 붙을 수 있어 처음부터 다시 시작한다. */
function forgetFolders() {
  tidy = new Map();
  trail = [null];
  at = 0;
  expanded.clear();
  asideFolder = null;
  asidePlace = null;
  many = [];
  anchor = null;
  if (press !== null) {
    stopCarrying();
  }
  contentsTurn += 1;
  held = null;
  heldFor = null;
  // 목록의 번호가 그대로여도 준비되면 다시 읽게 한다.
  listVersion = null;
  setClip(null);
  setText(changed, "");
  movedTurn += 1;
  showMoved(null);
  showTree();
  showPlace();
  showItems();
  showAside();
}

/** 폴더나 노트, 폴더에 든 파일을 바꾼 횟수. 지우기 전에 센 수가 그사이 옛것이 되었는지 본다. */
let changes = 0;

/**
 * 폴더나 노트를 바꾸고 목록을 다시 읽는다. 다 읽을 때까지 다른 것을 바꾸지 못하게 해, 지운
 * 번호가 새 폴더에 붙어도 옛 기록과 섞이지 않는다. 하지 못했으면 null을 준다.
 */
async function change(request, tell) {
  saving = true;
  changes += 1;
  clearTold();
  allowEdit();
  let answer = null;
  let failure = "";
  try {
    answer = await request;
    await loadFolders();
  } catch (text) {
    failure = text;
  }
  // 지운 번호가 새 노트에 붙기 전에, 복사하거나 잘라낸 것이 아직 있는지 본다.
  await checkClip();
  saving = false;
  allowEdit();
  tell(failure);
  // 바꾼 뒤에 백업했거나, DB의 문제로 막혔을 수 있다.
  refresh();
  if (answer !== null) {
    // 폴더에서 뺀 파일은 찾은 결과와 태그에서도 빠질 수 있다.
    loadTags();
    searchNow();
  }
  return answer;
}

const nameDialog = byId("name-dialog");
const nameBox = byId("name-box");
const nameFailed = byId("name-failed");
const nameConfirm = byId("name-confirm");
/** 이름을 받아 할 일. 창을 닫으면 없다. */
let naming = null;

/** `run`은 이름으로 할 요청을, `then`은 그 답으로 할 일을 한다. */
function askName(asked) {
  naming = asked;
  setText(byId("name-heading"), asked.heading);
  byId("name-place").replaceChildren(...asked.about);
  setText(byId("name-label"), asked.label);
  setText(nameConfirm, asked.confirm);
  setText(nameFailed, "");
  nameBox.value = asked.value;
  nameDialog.showModal();
  nameBox.select();
}

async function giveName() {
  if (saving || naming === null) {
    return;
  }
  const asked = naming;
  const name = nameBox.value;
  setText(nameFailed, "");
  const answer = await change(asked.run(name), (failure) => {
    if (naming === asked) {
      setText(nameFailed, failure);
    } else {
      showNotOpened(name, failure);
    }
  });
  if (answer !== null) {
    if (naming === asked) {
      nameDialog.close();
    }
    asked.then(answer, name.trim());
  } else if (naming === asked) {
    nameBox.focus();
  }
}

nameDialog.addEventListener("close", () => {
  naming = null;
});
onPress(byId("name-cancel"), () => nameDialog.close());
onPress(nameConfirm, giveName);
nameBox.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && !event.isComposing) {
    event.preventDefault();
    giveName();
  }
});

function createFolder() {
  const parent = here();
  const from = epoch;
  askName({
    heading: "새 폴더",
    about: [pathElement(nameOf(parent)), " 안에 만듭니다."],
    label: "폴더 이름",
    confirm: "만들기",
    value: "",
    run: (name) => invoke("create_tidy_folder", { parent, epoch, name }),
    then: (id) => {
      setText(changed, "폴더를 만들었습니다.");
      // 쓰던 글이 있으면 그대로 두고 목록에만 더한다.
      if (from === epoch && tidy.has(id) && !hasUnsaved()) {
        many = [];
        asideFolder = id;
        closeDetails();
        showAside();
      }
    },
  });
}

function createNote() {
  leaveThen(() => {
    const folder = here();
    const from = epoch;
    askName({
      heading: "새 노트",
      about: [pathElement(nameOf(folder)), " 안에 만듭니다."],
      label: "노트 제목",
      confirm: "만들기",
      value: "",
      run: (title) => invoke("create_note", { folder, epoch, title }),
      then: (id, name) => {
        setText(changed, "노트를 만들었습니다.");
        openDetails({ kind: "note", id, epoch: from, name, within: folder }, () => noteBody.focus());
      },
    });
  });
}

/** 파일은 앱에서만 보이는 이름을 붙인다. */
function renameFile(item) {
  const { id, epoch } = item;
  const original = withoutEnd(item);
  askName({
    heading: "앱에서 보이는 이름 바꾸기",
    about: [
      "이 앱에서만 바뀌고, 원본 파일의 이름은 바뀌지 않습니다. 비워 두면 원래 이름으로 돌아갑니다. 원래 이름: ",
      pathElement(item.name),
    ],
    label: "보이는 이름",
    confirm: "바꾸기",
    value: shownName(item),
    run: (typed) => {
      // 원래 이름 그대로면 붙이지 않아, 원본의 이름이 바뀌면 따라 바뀐다.
      const name = typed.trim() === original ? "" : typed;
      return invoke("label_file", { id, epoch, name });
    },
    then: (told, name) => {
      setText(changed, told);
      const label = name === "" || name === original ? null : name;
      const relabel = (other) => (itemKey(other) === itemKey(item) ? { ...other, label } : other);
      if (clip !== null) {
        setClip({ ...clip, items: clip.items.map(relabel) });
      }
      // 저장하는 사이에 다른 항목을 골랐으면 그것이 열리게 둔다.
      if (isOpened(item) && (reading === null || isOpened(reading))) {
        openDetails(opened);
      }
    },
  });
}

/** 노트의 이름은 제목이므로 제목 칸에서 바꾼다. */
function rename(item) {
  if (item.kind === "note") {
    openDetails(item, () => {
      noteTitle.focus();
      noteTitle.select();
    });
    return;
  }
  if (item.kind === undefined) {
    renameFile(item);
    return;
  }
  const { id, epoch } = item;
  askName({
    heading: "이름 바꾸기",
    about: [],
    label: "폴더 이름",
    confirm: "바꾸기",
    value: nameOf(id),
    run: (name) => invoke("rename_tidy_folder", { id, epoch, name }),
    then: (told) => setText(changed, told),
  });
}

/**
 * 지우거나 뺀 다음에 `then`을 하고 결과를 알린다. `then`이 준 말이 있으면 덧붙이고, `place`가
 * 있으면 그 폴더의 이름을 앞에 보인다.
 */
async function remove(item, request, then, place = "") {
  const told = await change(request, (failure) => showNotOpened(item.name, failure));
  if (told !== null) {
    const more = then();
    const text = more ? `${told} ${more}` : told;
    changed.replaceChildren(...(place ? [pathElement(place), `: ${text}`] : [text]));
  }
}

/** 확인 창이 묻고 있는 폴더나 노트. 번호를 받은 때가 바뀌면 창은 닫힌다. */
let deleting = null;
const deleteFolderDialog = byId("delete-folder-dialog");
const deleteNoteDialog = byId("delete-note-dialog");

/** 고른 것. 답을 기다리는 사이에 다른 것을 골랐는지 본다. */
function chosenKey() {
  return JSON.stringify([targets().map(itemKey), asideFolder]);
}

async function askDeleteFolder(id) {
  const from = epoch;
  const name = nameOf(id);
  const chosen = chosenKey();
  const counted = changes;
  let lines;
  try {
    lines = await invoke("tidy_folder_size", { id, epoch });
  } catch (text) {
    showNotOpened(name, text);
    // DB의 문제로 막혔을 수 있다.
    refresh();
    return;
  }
  // 기다리는 사이에 다른 것을 골랐거나 다른 창을 열었으면 묻지 않는다.
  if (dialogIsOpen() || from !== epoch || !tidy.has(id) || chosen !== chosenKey()) {
    return;
  }
  // 세는 사이에 무엇이든 옮겼으면 옛 수라, 알리지 않은 것까지 지울 수 있다.
  if (saving || counted !== changes) {
    return;
  }
  deleting = { id, epoch, name };
  byId("delete-folder-name").textContent = name;
  byId("delete-folder-detail").replaceChildren(...lines.map((line) => element("p", line)));
  deleteFolderDialog.showModal();
}
onPress(byId("delete-folder-cancel"), () => deleteFolderDialog.close());
onPress(byId("delete-folder-confirm"), () => {
  const { id, epoch } = deleting;
  deleteFolderDialog.close();
  // 지운 폴더가 보이고 있었으면 목록을 다시 읽을 때 상위 폴더로 옮긴다.
  remove(deleting, invoke("delete_tidy_folder", { id, epoch }), () => {
    // 초점이 사라진 단추에 있었을 때만 목록으로 옮긴다. 기다리는 동안 다른 칸으로 갔을 수 있다.
    const focused = document.activeElement;
    if (focused === document.body || focused.closest("[hidden]")) {
      focusItems();
    }
  });
});

async function askDeleteNote(item) {
  const { id, within: folder, epoch, name } = item;
  const counted = changes;
  let lines;
  try {
    lines = await invoke("note_places", { id, folder, epoch });
  } catch (text) {
    showNotOpened(name, text);
    // DB의 문제로 막혔을 수 있다.
    refresh();
    return;
  }
  // 기다리는 사이에 닫았거나 옮겼거나 다른 창을 열었으면 묻지 않는다.
  const now = reading ?? opened;
  const same = now !== null && itemKey(now) === itemKey(item) && now.within === folder;
  if (dialogIsOpen() || !same || strandedReason()) {
    return;
  }
  // 세는 사이에 복사했으면 다른 폴더에 남는 수가 옛것이다.
  if (saving || counted !== changes) {
    return;
  }
  deleting = item;
  byId("delete-note-name").textContent = now.name;
  byId("delete-note-folder").replaceChildren(pathElement(nameOf(folder)), " 폴더에서 지웁니다.");
  byId("delete-note-detail").replaceChildren(...lines.map((line) => element("p", line)));
  deleteNoteDialog.showModal();
}
onPress(byId("delete-note-cancel"), () => deleteNoteDialog.close());
onPress(byId("delete-note-confirm"), () => {
  const { id, within: folder, epoch } = deleting;
  const item = deleting;
  deleteNoteDialog.close();
  erasing = item;
  const erased = remove(item, invoke("delete_note", { id, folder, epoch }), () => {
    if (isOpened(item)) {
      // 저장하지 않은 글도 사라진다고 확인 창에서 알렸다.
      discard();
      closeDetails();
    }
  });
  erased.then(() => {
    erasing = null;
    allowEdit();
  });
});

/** 파일을 폴더에서 뺀 다음에 한다. 그동안 쓴 글이 있으면 닫지 않고 알릴 말을 준다. */
function afterUnlink(item) {
  if (!isOpened(item)) {
    return "";
  }
  opened = { ...opened, within: undefined, loose: true };
  showAside();
  if (reading !== null && !isOpened(reading)) {
    // 그사이 고른 다른 것의 답이 오면 그것을 보인다. 쓴 글이 있으면 그때 묻는다.
    return "";
  }
  if (!hasUnsaved()) {
    closeDetails();
    return "";
  }
  // 아직 볼 수 있는 파일인지 확인한다. 볼 수 없어도 태그와 메모는 저장된다.
  openDetails(opened);
  return "쓰던 글은 그대로 두었습니다. 저장하면 이 파일의 태그와 메모로 남습니다.";
}

function unlinkFile(item) {
  leaveThen(() => {
    const { within: folder, id, epoch } = item;
    if (reading !== null && itemKey(reading) === itemKey(item)) {
      // 곧 빠질 파일을 여는 답은 버린다.
      detailsTurn += 1;
      reading = null;
    }
    const place = nameOf(folder);
    remove(item, invoke("unlink_file", { folder, id, epoch }), () => afterUnlink(item), place);
  });
}

/** 폴더와 노트는 무엇이 지워지는지 먼저 묻는다. 파일은 그 폴더에서 빠질 뿐이라 묻지 않는다. */
function deleteItem(item) {
  if (item.kind === "folder") {
    askDeleteFolder(item.id);
  } else if (item.kind === "note") {
    askDeleteNote(item);
  } else {
    unlinkFile(item);
  }
}

// 창 밖에서 끌어온 파일. 프로그램은 자리만 알려 준다. 놓으면 그 자리의 폴더를 찾아 번호로
// 알리고, 경로는 화면이 알지 못한다.

const middle = byId("middle");
const dropHint = byId("drop-hint");
/** 놓으면 들어갈 곳으로 강조한 요소. */
let dropMark = null;

/** 지금은 어디에도 놓을 수 없는 이유. */
function dropBlocked() {
  if (phase !== "ready") {
    return "지금은 넣을 수 없습니다. 화면의 안내를 먼저 확인해 주세요.";
  }
  if (latest.editBlocked) {
    return latest.editBlocked;
  }
  if (dialogIsOpen()) {
    return "열려 있는 창을 닫은 뒤에 다시 끌어다 놓아 주세요.";
  }
  return saving ? "저장하는 중입니다. 잠시 뒤에 다시 끌어다 놓아 주세요." : "";
}

/** 그 자리에 놓으면 들어갈 폴더와 강조할 요소, 또는 놓을 수 없는 이유. `isInner`면 창 안에서 끄는
 * 항목이고, 폴더일 수 있어 [내 정리]도 준다. */
function dropTarget({ x, y }, isInner = false) {
  const blocked = dropBlocked();
  if (blocked) {
    return { reason: blocked };
  }
  // 자리는 창에서의 비율로 온다.
  const spot = document.elementFromPoint(x * window.innerWidth, y * window.innerHeight);
  const branch = spot?.closest("#tree .row");
  const row = spot?.closest("#item-rows tr");
  let id = here();
  let mark = middle;
  if (branch) {
    id = treeId(branch.parentElement);
    mark = branch;
  } else if (isInner && !middle.contains(spot)) {
    return { reason: "여기에는 넣을 수 없습니다. 가운데나 왼쪽의 폴더 위에 놓아 주세요." };
  } else if (!middle.contains(spot)) {
    return { reason: "여기에는 넣을 수 없습니다. 가운데의 목록이나 왼쪽의 폴더에 놓아 주세요." };
  } else if (isSearching()) {
    return { reason: "검색 결과에는 넣을 수 없습니다. 왼쪽의 폴더에 놓거나 검색을 지워 주세요." };
  } else if (place()) {
    return { reason: `${NO_PLACE} 왼쪽의 [내 정리] 폴더에 놓아 주세요.` };
  } else if (row && rowItems.get(row).kind === "folder") {
    id = rowItems.get(row).id;
    mark = row;
  }
  if (id !== null || isInner) {
    return { id, name: nameOf(id), mark };
  }
  return {
    reason:
      tidy.size === 0
        ? "먼저 위의 [새로 만들기]로 폴더를 만든 뒤 그 폴더에 놓아 주세요."
        : "[내 정리]에는 폴더만 있습니다. 넣을 폴더 위에 놓아 주세요.",
  };
}

/** 들어갈 곳을 강조하고 글로도 알린다. 폴더 이름 뒤의 말은 `action`이 있으면 그것을 쓴다. 끄는
 * 동안 자주 불리므로 바뀐 것만 고친다. */
function showDrop(target) {
  const mark = target?.mark ?? null;
  if (mark !== dropMark) {
    dropMark?.classList.remove("drop-here");
    mark?.classList.add("drop-here");
    dropMark = mark;
  }
  const key = JSON.stringify([target?.reason, target?.name, target?.action]);
  if (shown.get(dropHint) === key) {
    return;
  }
  shown.set(dropHint, key);
  dropHint.hidden = target === null;
  dropHint.classList.toggle("refused", Boolean(target?.reason));
  if (target?.reason) {
    dropHint.replaceChildren(target.reason);
  } else if (target) {
    dropHint.replaceChildren(pathElement(target.name), ` ${target.action ?? "폴더에 넣기"}`);
  }
}

/** 놓은 파일을 폴더에 넣는다. 오른쪽에서 쓰던 글은 건드리지 않는다. */
async function putFiles({ reason, id: folder, name }, ticket) {
  if (reason) {
    clearTold();
    setText(dropFailed, `아무것도 넣지 않았습니다. ${reason}`);
    // 알리지 못해도 다음에 놓을 때 버린다.
    invoke("forget_drop", { ticket }).catch(() => {});
    return;
  }
  const told = await change(invoke("link_dropped", { ticket, folder, epoch }), (failure) => {
    if (failure) {
      dropFailed.replaceChildren(pathElement(name), `: ${failure}`);
    }
  });
  if (told !== null) {
    changed.replaceChildren(pathElement(name), `: ${told}`);
  }
}

function onDragged({ kind, at: spot, ticket }) {
  const target = kind === "leave" ? null : dropTarget(spot);
  showDrop(kind === "over" ? target : null);
  if (kind === "over") {
    // 다시 끌기 시작하면 앞서 넣지 못한 이유는 지난 일이다.
    setText(dropFailed, "");
  }
  if (kind === "drop") {
    putFiles(target, ticket);
  }
}

async function watchDrops() {
  try {
    const channel = new Channel(onDragged);
    await invoke("watch_drops", { channel });
  } catch {
    // 프로그램에서 답이 없으면 아래 refresh에서 알린다.
  }
}

watchDrops();

// 폴더, 노트, 파일을 옮기고, 노트와 파일을 다른 폴더에도 복사하기. 노트와 파일은 하나이고 자리만
// 늘거나 바뀐다. 붙여넣거나 놓을 때까지는 아무것도 바뀌지 않는다. 함께 고른 항목은 모두 한
// 목록의 것이라 `within`이 같다. null이면 [내 정리]이고, 검색 결과의 파일에는 없다.

const clipText = byId("clip");
/** 복사하거나(`cut`이 아니면) 잘라낸 항목들 `items`. */
let clip = null;

/** 프로그램에 보내는 모양. */
const sent = (item) => ({ kind: item.kind ?? "file", id: item.id });

function hasFolder(list) {
  return list.some((item) => item.kind === "folder" || item.kind === "place");
}

/** '이름 외 2개'처럼 여러 항목을 짧게 나타낸다. */
function labelOf(list) {
  return [pathElement(shownName(list[0])), list.length > 1 ? ` 외 ${list.length - 1}개` : ""];
}

function purposeOf(list) {
  const kinds = new Set(list.map((item) => item.kind));
  if (kinds.size > 1) {
    return "항목으로";
  }
  return { folder: "폴더로", note: "노트로" }[list[0].kind] ?? "파일로";
}

/** 고른 것과 다음에 할 일을 알린다. */
function setClip(next) {
  clip = next;
  const key = JSON.stringify(
    clip && [shownName(clip.items[0]), clip.items.length, purposeOf(clip.items), clip.cut],
  );
  if (shown.get(clipText) !== key) {
    shown.set(clipText, key);
    clipText.replaceChildren();
    if (clip) {
      const what = `${clip.cut ? "옮길" : "복사할"} ${purposeOf(clip.items)} 골랐습니다.`;
      const todo = "넣을 폴더를 열고 [붙여넣기]나 Ctrl+V를 누르세요.";
      clipText.append(...labelOf(clip.items), `: ${what} ${todo}`);
    }
  }
  markChosen();
  allowEdit();
}

/** 고른 것 가운데 지워졌거나 잘라낸 자리에서 없어진 것을 잊는다. 폴더의 새 이름도 쓴다. */
async function checkClip() {
  if (clip === null) {
    return;
  }
  const asked = clip;
  const { cut } = asked;
  const { within: from, epoch } = asked.items[0];
  const items = asked.items.map(sent);
  let left = [];
  try {
    left = await invoke("items_left", { items, from, cut, epoch });
  } catch {
    // 옛 번호이거나 확인하지 못했다.
  }
  if (clip !== asked) {
    return;
  }
  const kept = asked.items
    .filter((item, index) => left[index])
    .map((item) => (item.kind === "folder" ? { ...item, name: nameOf(item.id) } : item));
  if (kept.length === 0) {
    setClip(null);
  } else if (JSON.stringify(kept) !== JSON.stringify(asked.items)) {
    setClip({ items: kept, cut });
  }
}

const NO_FOLDER_COPY = "폴더는 복사할 수 없고 옮기기만 할 수 있습니다.";
const NO_CUT =
  "어느 폴더에서 뺄지 정할 수 없어 잘라낼 수 없습니다. [복사]를 눌러 다른 폴더에 넣을 수 있습니다.";

const NO_PLACE = "컴퓨터에 있는 폴더에는 넣을 수 없습니다.";

/** 폴더가 섞여 있어 복사할 수 없는 이유. */
function noFolder(list) {
  return list.some((item) => item.kind === "place")
    ? "컴퓨터의 폴더는 통째로 넣을 수 없습니다. 폴더를 열어 안의 파일을 골라 주세요."
    : NO_FOLDER_COPY;
}

function noCut() {
  return place() && !isSearching()
    ? "컴퓨터의 원본은 옮기지 않으므로 잘라낼 수 없습니다. [복사]를 눌러 [내 정리]의 폴더에 넣을 수 있습니다."
    : NO_CUT;
}

/** 이 항목들을 복사하거나 잘라낼 수 없는 이유. */
function pickBlocked(list, cut) {
  if (saving) {
    return "저장하는 중입니다. 잠시 뒤에 다시 해 주세요.";
  }
  if (cut) {
    return list[0].within === undefined ? noCut() : "";
  }
  return hasFolder(list) ? noFolder(list) : "";
}

function pickItems(list, cut) {
  clearTold();
  const reason = pickBlocked(list, cut);
  if (reason) {
    // 앞서 고른 것이 남아 있으면 다음 붙여넣기에 그것이 들어간다.
    setClip(null);
    setText(dropFailed, `${cut ? "잘라내지" : "복사하지"} 않았습니다. ${reason}`);
    return;
  }
  setClip({ items: list, cut });
  // 목록을 다시 읽기 전이면 이미 지운 것일 수 있다.
  checkClip();
}

onPress(copyButton, () => pickItems(targets(), false));
onPress(cutButton, () => pickItems(targets(), true));
onPress(renameButton, () => rename(targets()[0]));
onPress(deleteButton, () => deleteItem(targets()[0]));

/** 항목들을 그 폴더에 둘 수 없는 이유. 폴더가 null이면 [내 정리]다. */
function misplaced(list, folder, copy) {
  if (copy && hasFolder(list)) {
    return noFolder(list);
  }
  if (folder === null && list.some((item) => item.kind !== "folder")) {
    return "[내 정리]에는 폴더만 있습니다. 노트와 파일은 다른 폴더에 넣어 주세요.";
  }
  const above = new Set(pathTo(folder));
  return list.some((item) => item.kind === "folder" && above.has(item.id))
    ? "폴더를 자기 자신이나 그 안의 폴더로 옮길 수 없습니다."
    : "";
}

/** 지금 폴더에 붙여넣을 수 없는 이유. */
function pasteBlocked() {
  if (phase !== "ready") {
    return "화면의 안내를 먼저 확인해 주세요.";
  }
  if (latest.editBlocked) {
    return latest.editBlocked;
  }
  if (clip === null) {
    return "먼저 목록에서 고른 뒤 [복사]나 [잘라내기]를 눌러 주세요.";
  }
  if (isSearching()) {
    return "검색 결과에는 넣을 수 없습니다. 검색을 지우고 폴더를 열어 주세요.";
  }
  if (place()) {
    return `${NO_PLACE} 왼쪽의 [내 정리]에서 폴더를 열어 주세요.`;
  }
  const reason = misplaced(clip.items, here(), !clip.cut);
  if (reason) {
    return reason;
  }
  return saving ? "저장하는 중입니다. 잠시 뒤에 다시 해 주세요." : "";
}

/** 항목들을 폴더에 복사하거나 옮긴다. 하지 못했으면 null을 준다. */
async function putItems(list, { id: folder, name }, copy) {
  const { within: from, epoch } = list[0];
  const items = list.map(sent);
  const request = copy
    ? invoke("copy_items", { items, folder, epoch })
    : invoke("move_items", { items, from, folder, epoch });
  const told = await change(request, (failure) => {
    if (failure) {
      dropFailed.replaceChildren(...labelOf(list), `: ${failure}`);
    }
  });
  if (told !== null) {
    const more = copy ? "" : afterMove(list, folder);
    changed.replaceChildren(pathElement(name), `: ${told}${more}`);
  }
  return told;
}

/**
 * 항목들을 옮긴 다음에 한다. 번호가 그대로라 저장할 수 있으므로, 그동안 쓴 글이 있으면 닫지 않고
 * 알릴 말을 준다.
 */
function afterMove(list, folder) {
  const { within: from } = list[0];
  if (folder === from) {
    return "";
  }
  const keys = new Set(list.map(itemKey));
  const isMoved = (other) => other !== null && keys.has(itemKey(other)) && other.within === from;
  if (many.some(isMoved)) {
    many = [];
    showAside();
  }
  if (asideFolder !== null && asideFolder !== here() && keys.has(itemKey(folderItem(asideFolder)))) {
    // 고른 폴더가 다른 곳으로 갔다. 그 폴더를 열어 보고 있었으면 그대로 둔다.
    asideFolder = here();
    showAside();
  }
  const asked = reading;
  if (isMoved(asked)) {
    // 원래 폴더의 것을 여는 답은 버린다.
    detailsTurn += 1;
    reading = null;
  }
  if (!isMoved(opened)) {
    return "";
  }
  opened = { ...opened, within: folder };
  showUnlink();
  if (reading !== null) {
    // 그사이 고른 다른 것의 답이 오면 그것을 보인다. 쓴 글이 있으면 그때 묻는다.
    return "";
  }
  if (hasUnsaved()) {
    const kept = opened.kind === "note" ? "이 노트에" : "이 파일의 태그와 메모로";
    return ` 쓰던 글은 그대로 두었습니다. 저장하면 ${kept} 남습니다.`;
  }
  closeDetails();
  return "";
}

/** 할 수 없으면 이유를 알린다. */
async function pasteItems() {
  const reason = pasteBlocked();
  if (reason) {
    clearTold();
    setText(dropFailed, `붙여넣지 않았습니다. ${reason}`);
    return;
  }
  const from = clip;
  const folder = here();
  const told = await putItems(from.items, { id: folder, name: nameOf(folder) }, !from.cut);
  if (told !== null && from.cut && clip === from) {
    setClip(null);
  }
}

// 못 쓰는 동안에 눌러도 이유를 알리므로 onPress를 쓰지 않는다.
pasteButton.addEventListener("click", pasteItems);

/** 아래 키를 받을 곳인지. 글을 쓰는 칸에서는 받지 않는다. 트리에서는 지금 폴더에서만 받는다. */
function takesItemKeys(target) {
  return (
    target === document.body ||
    listing.contains(target) ||
    results.contains(target) ||
    target.matches('#tree [aria-selected="true"]')
  );
}

/** 키를 누른 곳에서 고른 것. 트리에서는 그 폴더다. 고른 것이 없으면 초점이 있는 줄이다. */
function pointedItems(target) {
  if (tree.contains(target)) {
    const id = treeId(target);
    return id === null ? [] : [folderItem(id)];
  }
  const chosen = targets();
  const item = rowItems.get(target.closest("tr"));
  return chosen.length > 0 || !item ? chosen : [item];
}

function onItemKey(event) {
  if (phase !== "ready" || dialogIsOpen()) {
    return;
  }
  const inPlace = takesItemKeys(event.target) || byId("making").contains(event.target);
  if (event.key === "Escape" && many.length > 0 && inPlace) {
    event.preventDefault();
    anchor = null;
    chooseItems([]);
    return;
  }
  const isBare = !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey;
  if (isBare && (event.key === "F2" || event.key === "Delete") && takesItemKeys(event.target)) {
    event.preventDefault();
    const list = pointedItems(event.target);
    if (event.key === "F2" && canRename(list)) {
      rename(list[0]);
    } else if (event.key === "Delete" && canDelete(list)) {
      deleteItem(list[0]);
    }
    return;
  }
  const isPlain = event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey;
  if (!isPlain || !takesItemKeys(event.target)) {
    return;
  }
  // 한글 자판에서는 key가 달라 자리로 본다.
  if (event.code === "KeyV") {
    event.preventDefault();
    if (!event.repeat) {
      pasteItems();
    }
    return;
  }
  if (event.code === "KeyA") {
    event.preventDefault();
    chooseAll();
    return;
  }
  const cut = event.code === "KeyX";
  const list = cut || event.code === "KeyC" ? pointedItems(event.target) : [];
  // 글자를 선택해 두었으면 그 글자를 복사하려는 것이다.
  if (list.length > 0 && window.getSelection().isCollapsed) {
    event.preventDefault();
    pickItems(list, cut);
  }
}

document.addEventListener("keydown", onItemKey);

// 세 칸의 폭. 경계선을 끌거나 화살표 키로 바꾼다.

const PANE_MIN = 120;
/** 가운데 칸에 남기는 폭. */
const MIDDLE_MIN = 240;
const PANES_KEY = "panes";
/** CSP가 style 속성을 막아 스타일시트로 정한다. */
const paneWidths = new CSSStyleSheet();
/** 사용자가 정한 폭. 창이 작아 줄여 보여도 이 값은 남아, 창을 키우면 돌아온다. */
const panes = { side: 220, details: 290 };
/** 지금 보이는 폭. */
const fitted = { ...panes };

try {
  const saved = JSON.parse(localStorage.getItem(PANES_KEY));
  for (const name of Object.keys(panes)) {
    if (Number.isFinite(saved?.[name])) {
      panes[name] = Math.max(PANE_MIN, saved[name]);
    }
  }
} catch {
  // 읽지 못하면 처음 폭을 쓴다.
}

/** 양쪽 칸이 함께 쓸 수 있는 폭. */
function paneRoom() {
  return Math.max(PANE_MIN * 2, document.documentElement.clientWidth - MIDDLE_MIN - 2);
}

/** 가운데 칸이 남게 양쪽을 같은 비율로 줄인다. */
function fitPanes() {
  const room = paneRoom();
  const scale = Math.min(1, room / (panes.side + panes.details));
  const least = Math.max(PANE_MIN, Math.round(panes.side * scale));
  const side = Math.min(least, room - PANE_MIN);
  const details = Math.max(PANE_MIN, Math.min(panes.details, room - side));
  Object.assign(fitted, { side, details });
  paneWidths.replaceSync(`.ready main { --side: ${side}px; --details: ${details}px; }`);
  for (const name of Object.keys(panes)) {
    const edge = byId(`${name}-edge`);
    edge.setAttribute("aria-valuemin", String(PANE_MIN));
    edge.setAttribute("aria-valuemax", String(room - PANE_MIN));
    edge.setAttribute("aria-valuenow", String(fitted[name]));
  }
}

/** 한쪽 칸의 폭을 정한다. 다른 쪽은 보이는 그대로 둔다. */
function setPane(name, width) {
  const other = name === "side" ? "details" : "side";
  const most = paneRoom() - fitted[other];
  panes[other] = fitted[other];
  panes[name] = Math.round(Math.max(PANE_MIN, Math.min(width, most)));
  fitPanes();
}

function keepPanes() {
  try {
    localStorage.setItem(PANES_KEY, JSON.stringify(panes));
  } catch {
    // 기억하지 못해도 지금 폭은 그대로 쓴다.
  }
}

/** `toward`는 오른쪽으로 움직일 때 넓어지면 1, 좁아지면 -1이다. */
function watchEdge(name, toward) {
  const edge = byId(`${name}-edge`);
  let held = null;
  edge.addEventListener("pointerdown", (event) => {
    if (event.button === 0) {
      held = { x: event.clientX, width: fitted[name] };
      edge.setPointerCapture(event.pointerId);
      edge.classList.add("held");
    }
  });
  edge.addEventListener("pointermove", (event) => {
    if (held) {
      setPane(name, held.width + (event.clientX - held.x) * toward);
    }
  });
  // 놓거나 도중에 끊기면 온다.
  edge.addEventListener("lostpointercapture", () => {
    held = null;
    edge.classList.remove("held");
    keepPanes();
  });
  edge.addEventListener("keydown", (event) => {
    const step = { ArrowLeft: -16, ArrowRight: 16 }[event.key];
    if (step && !event.altKey && !event.ctrlKey && !event.shiftKey) {
      event.preventDefault();
      setPane(name, fitted[name] + step * toward);
      keepPanes();
    }
  });
}

watchEdge("side", 1);
watchEdge("details", -1);
window.addEventListener("resize", fitPanes);
fitPanes();

// 두 목록의 제목 칸의 폭. 탐색기처럼 경계선을 끌면 왼쪽 칸이 바뀌고 나머지는 밀린다.

const COLUMN_MIN = 60;
/** 처음 폭. style.css와 같다. 0은 남는 자리를 쓰는 칸이다. */
const COLUMNS = {
  items: [0, 150, 130, 84],
  files: [0, 0, 150, 130, 84],
};
const COLUMNS_KEY = "columns";
const columnWidths = new CSSStyleSheet();
/** 사용자가 정한 폭. 없는 목록은 창에 맞춰 보인다. */
const columns = {};

try {
  const saved = JSON.parse(localStorage.getItem(COLUMNS_KEY));
  for (const [table, first] of Object.entries(COLUMNS)) {
    const widths = saved?.[table];
    if (
      Array.isArray(widths) &&
      widths.length === first.length &&
      widths.every((width) => Number.isFinite(width) && width >= COLUMN_MIN)
    ) {
      columns[table] = widths;
    }
  }
} catch {
  // 읽지 못하면 처음 폭을 쓴다.
}

/** 폭을 정한 목록은 좁아도 칸을 숨기지 않고 옆으로 스크롤한다. */
function showColumns() {
  const rules = Object.entries(columns).flatMap(([table, widths]) => {
    const total = widths.reduce((sum, width) => sum + width);
    return [
      `#${table} { width: ${total}px; }`,
      `#${table} :is(th, td):nth-child(n) { display: table-cell; }`,
      ...widths.map((width, i) => `#${table} th:nth-child(${i + 1}) { width: ${width}px; }`),
    ];
  });
  columnWidths.replaceSync(rules.join("\n"));
}

function keepColumns() {
  try {
    localStorage.setItem(COLUMNS_KEY, JSON.stringify(columns));
  } catch {
    // 기억하지 못해도 지금 폭은 그대로 쓴다.
  }
}

/** 지금 보이는 폭. 숨은 칸은 처음 폭으로 나온다. */
function seenWidths(table) {
  return [...byId(table).querySelectorAll("thead th")].map((head, i) =>
    Math.max(COLUMN_MIN, Math.round(head.getBoundingClientRect().width) || COLUMNS[table][i]),
  );
}

/** 마우스로만 쓴다. 잘린 내용은 고르면 오른쪽에 모두 나온다. */
function watchColumn(table, head, i) {
  const edge = document.createElement("span");
  edge.className = "column-edge";
  edge.setAttribute("aria-hidden", "true");
  let held = null;
  edge.addEventListener("pointerdown", (event) => {
    if (event.button === 0) {
      held = { x: event.clientX, widths: seenWidths(table) };
      edge.setPointerCapture(event.pointerId);
      edge.classList.add("held");
    }
  });
  edge.addEventListener("pointermove", (event) => {
    // 누르기만 한 것은 바꾸지 않는다.
    if (held && (columns[table] || event.clientX !== held.x)) {
      const width = Math.round(held.widths[i] + event.clientX - held.x);
      columns[table] = held.widths.with(i, Math.max(COLUMN_MIN, width));
      showColumns();
    }
  });
  // 놓거나 도중에 끊기면 온다.
  edge.addEventListener("lostpointercapture", () => {
    held = null;
    edge.classList.remove("held");
    keepColumns();
  });
  edge.addEventListener("dblclick", () => {
    delete columns[table];
    showColumns();
    keepColumns();
  });
  head.append(edge);
}

for (const table of Object.keys(COLUMNS)) {
  byId(table)
    .querySelectorAll("thead th")
    .forEach((head, i) => watchColumn(table, head, i));
}
showColumns();

// 메뉴. [새로 만들기]와 [정렬], 마우스 오른쪽 단추가 함께 쓴다.

const menu = byId("menu");
/** 메뉴의 자리. CSP가 style 속성을 막아 스타일시트로 정한다. */
const menuPlace = new CSSStyleSheet();
document.adoptedStyleSheets = [paneWidths, columnWidths, menuPlace];
/** 메뉴를 연 단추. 오른쪽 단추로 열었으면 null이다. */
let menuFrom = null;

function closeMenu() {
  if (menu.matches(":popover-open")) {
    // 메뉴를 열기 전의 자리로 초점이 돌아간다.
    menu.hidePopover();
  }
}

/** `can`은 누를 때 다시 본다. 메뉴가 열려 있는 동안 달라질 수 있다. */
function menuItem({ text, keys = "", glyph, checked, can, run }) {
  const item = document.createElement("button");
  item.type = "button";
  item.tabIndex = -1;
  item.setAttribute("role", checked === undefined ? "menuitem" : "menuitemradio");
  if (checked !== undefined) {
    item.setAttribute("aria-checked", String(checked));
  }
  const hint = element("span", keys);
  hint.className = "keys";
  const picture = drawing(checked ? "glyph-check" : `glyph-${glyph ?? "none"}`);
  picture.classList.add("glyph");
  item.append(picture, element("span", text), hint);
  allow(item, can());
  onPress(item, () => {
    closeMenu();
    if (can()) {
      run();
    }
  });
  return item;
}

/** `entries`의 null은 구분선이다. */
function openMenu(label, entries, { x, y }, from = null) {
  closeMenu();
  menu.setAttribute("aria-label", label);
  menu.replaceChildren(
    ...entries.map((entry) => {
      if (entry !== null) {
        return menuItem(entry);
      }
      const line = document.createElement("div");
      line.setAttribute("role", "separator");
      return line;
    }),
  );
  menuFrom = from;
  from?.setAttribute("aria-expanded", "true");
  menu.showPopover();
  // 창 밖으로 나가지 않게 한다.
  const left = Math.max(4, Math.min(x, window.innerWidth - menu.offsetWidth - 4));
  const top = Math.max(4, Math.min(y, window.innerHeight - menu.offsetHeight - 4));
  menuPlace.replaceSync(`#menu { left: ${left}px; top: ${top}px; }`);
  menu.querySelector("button").focus();
}

menu.addEventListener("beforetoggle", (event) => {
  if (event.newState === "closed") {
    menuFrom?.setAttribute("aria-expanded", "false");
    menuFrom = null;
  }
});

menu.addEventListener("keydown", (event) => {
  const items = [...menu.querySelectorAll("button")];
  const index = items.indexOf(document.activeElement);
  const next = {
    ArrowDown: items[(index + 1) % items.length],
    ArrowUp: items.at(index - 1),
    Home: items[0],
    End: items.at(-1),
  }[event.key];
  if (next) {
    event.preventDefault();
    next.focus();
  } else if (event.key === "Tab") {
    event.preventDefault();
    closeMenu();
  }
});

/** 단추 아래에 메뉴를 연다. 열려 있을 때 누르면 닫기만 한다. */
function menuButton(button, label, entries) {
  let wasOpen = false;
  button.addEventListener("pointerdown", () => {
    // 메뉴 밖을 누르면 click이 오기 전에 저절로 닫힌다.
    wasOpen = menuFrom === button;
  });
  onPress(button, () => {
    if (!wasOpen) {
      const { left, bottom } = button.getBoundingClientRect();
      openMenu(label, entries(), { x: left, y: bottom + 4 }, button);
    }
    wasOpen = false;
  });
}

function canCreate() {
  return canChange() && !isElsewhere();
}

const newEntries = () => [
  { text: "폴더", glyph: "folder", keys: "Ctrl+Shift+N", can: canCreate, run: createFolder },
  {
    text: here() === null ? "노트 (폴더 안에서 만들 수 있습니다)" : "노트",
    glyph: "note",
    can: () => canCreate() && here() !== null,
    run: createNote,
  },
];

const sortEntries = () => [
  ...SORTS.map(([by, text]) => ({
    text,
    checked: sort.by === by,
    can: () => true,
    run: () => sortBy({ ...sort, by }),
  })),
  null,
  ...[["오름차순", false], ["내림차순", true]].map(([text, down]) => ({
    text,
    checked: sort.down === down,
    can: () => true,
    run: () => sortBy({ ...sort, down }),
  })),
];

menuButton(newButton, "새로 만들기", newEntries);
menuButton(sortButton, "정렬", sortEntries);

/** 고른 항목들의 메뉴. */
function itemEntries(list) {
  const [item] = list;
  const isOne = list.length === 1;
  const isFile = item.kind === undefined;
  const show = () => showInFolder(item);
  return [
    ...(isOne ? [{ text: "열기", glyph: "open", keys: "Enter", can: () => true, run: () => enter(item) }] : []),
    ...(isOne && isFile ? [{ text: "파일 위치 열기", glyph: "folder", can: () => true, run: show }] : []),
    ...(isOne ? [null] : []),
    { text: "잘라내기", glyph: "cut", keys: "Ctrl+X", can: () => canCut(list), run: () => pickItems(list, true) },
    { text: "복사", glyph: "copy", keys: "Ctrl+C", can: () => canCopy(list), run: () => pickItems(list, false) },
    null,
    { text: "이름 바꾸기", glyph: "rename", keys: "F2", can: () => canRename(list), run: () => rename(item) },
    { text: "삭제", glyph: "delete", keys: "Delete", can: () => canDelete(list), run: () => deleteItem(item) },
  ];
}

document.addEventListener("contextmenu", (event) => {
  const { target } = event;
  if (phase !== "ready" || dialogIsOpen() || press?.state === "carried" || menu.contains(target)) {
    return;
  }
  // 메뉴 키로 열면 초점이 있는 줄이나 폴더의 자리가 온다.
  const spot = { x: event.clientX, y: event.clientY };
  const branch = target.closest("#tree [role=treeitem]");
  const row = target.closest("#item-rows tr, #rows tr");
  if (branch) {
    event.preventDefault();
    const id = treeId(branch);
    stopAt(branch);
    branch.focus();
    if (id !== null) {
      openMenu(nameOf(id), itemEntries([folderItem(id)]), spot);
    }
  } else if (row) {
    event.preventDefault();
    row.focus();
    let list = chosenItems();
    if (!list.some((item) => itemKey(item) === keyOfRow(row))) {
      clearSelected();
      if (listing.contains(row)) {
        setCurrentItem(row);
      }
      pickRow(row, {});
      list = [rowItems.get(row)];
    }
    // 쓰던 글을 버릴지 묻고 있으면 답한 뒤에 다시 누르게 한다.
    if (!dialogIsOpen()) {
      openMenu(list.length === 1 ? shownName(list[0]) : `${list.length}개 항목`, itemEntries(list), spot);
    }
  } else if (middle.contains(target) && !isSearching() && !target.closest("button")) {
    event.preventDefault();
    if (place()) {
      openMenu("정렬", sortEntries(), spot);
      return;
    }
    const canPaste = () => pasteBlocked() === "";
    const paste = { text: "붙여넣기", glyph: "paste", keys: "Ctrl+V", can: canPaste, run: pasteItems };
    const [folder, note] = newEntries();
    const make = [
      { ...folder, text: "새 폴더" },
      { ...note, text: `새 ${note.text}` },
    ];
    openMenu("폴더", [...make, null, paste, null, ...sortEntries()], spot);
  }
});

// 탐색기와 같은 키. 단추를 누른 것과 같아 못 쓰는 동안에는 아무 일도 없다.
document.addEventListener("keydown", (event) => {
  if (phase !== "ready" || dialogIsOpen()) {
    return;
  }
  const { ctrlKey, altKey, shiftKey, metaKey } = event;
  const way = { ArrowLeft: back, ArrowRight: forward, ArrowUp: up }[event.key];
  if (way && altKey && !ctrlKey && !shiftKey && !metaKey) {
    event.preventDefault();
    way.click();
  } else if (event.code === "KeyN" && ctrlKey && shiftKey && !altKey && !metaKey) {
    event.preventDefault();
    if (canCreate()) {
      createFolder();
    }
  }
});

onPress(byId("reload"), () => {
  clearTold();
  loadFolders();
  loadTags();
  searchNow();
  refresh();
});

// 줄 끌기. 창 밖의 파일을 받으려고 브라우저의 끌어다 놓기를 꺼 두어 포인터로 한다.

/** 이만큼 움직여야 누른 것이 아니라 끄는 것으로 본다. */
const CARRY_FROM = 5;
/** 누르고 있는 항목. 누르기만 했으면 `held`, 끌고 있으면 `carried`, 그만두었으면 `dropped`다.
 * 끌기 시작하면 `list`에 함께 가는 항목이 모두 있다. */
let press = null;
/** 끌기를 마치면 바로 뒤에 오는 click으로 줄을 고르지 않는다. */
let skipClick = false;
/** 끌기를 마친 뒤 아직 다시 누르지 않았는지. */
let justCarried = false;
/** 끌기 바로 뒤에 한 번 누른 것이 두 번 누른 것으로 세어져 파일을 열지 않게 한다. */
let skipDouble = false;

/** 누른 곳의 항목과 그 줄이 든 목록. 끌 것이 없는 곳이면 null이다. */
function grabbed(target) {
  if (target.closest("button, .toggle")) {
    return null;
  }
  const branch = target.closest("#tree .row");
  if (branch) {
    const id = treeId(branch.parentElement);
    return id === null ? null : { item: folderItem(id), box: tree };
  }
  const row = target.closest("#item-rows tr, #rows tr");
  return row && { item: rowItems.get(row), box: row.parentElement };
}

/** 고른 줄 가운데 하나를 끌면 고른 것이 모두 간다. 고르지 않은 줄이면 그것만 간다. */
function carriedWith({ item, box }) {
  const chosen = box === tree ? [] : chosenItems();
  return chosen.some((other) => itemKey(other) === itemKey(item)) ? chosen : [item];
}

/** 옮기지 않고 복사하는지. 검색 결과는 어느 폴더에서 뺄지 정해지지 않아 늘 넣기만 한다. */
function carriesCopy(list, ctrlKey) {
  return list[0].within === undefined || ctrlKey;
}

/** 놓으면 들어갈 폴더, 또는 놓을 수 없는 이유. 놓아도 그대로인 곳이면 `same`이다. */
function carryTarget({ list, x, y }, copy) {
  const target = dropTarget({ x: x / window.innerWidth, y: y / window.innerHeight }, true);
  if (target.reason) {
    return target;
  }
  if (list.some((item) => item.kind === "folder" && item.id === target.id)) {
    return { same: true, reason: "끌고 있는 폴더입니다. 다른 폴더 위에 놓아 주세요." };
  }
  if (target.id === list[0].within) {
    return { same: true, reason: "이미 이 폴더에 있습니다. 다른 폴더 위에 놓아 주세요." };
  }
  const reason = misplaced(list, target.id, copy);
  return reason ? { reason } : target;
}

function carryAction(list, ctrlKey) {
  const count = `${list.length}개`;
  if (list[0].within === undefined) {
    return `폴더에 ${count} 넣기`;
  }
  if (ctrlKey) {
    return `폴더에 ${count} 복사하기`;
  }
  return `폴더로 ${count} 옮기기${hasFolder(list) ? "" : " (Ctrl을 누르면 복사)"}`;
}

function showCarried(ctrlKey) {
  const { list } = press;
  const target = carryTarget(press, carriesCopy(list, ctrlKey));
  showDrop({ ...target, action: carryAction(list, ctrlKey) });
}

function stopCarrying() {
  press.state = "dropped";
  showDrop(null);
}

function dropItems(list, { same, reason, ...target }, copy) {
  // 제자리에 놓은 것은 그만둔 것이다.
  if (same) {
    return;
  }
  if (reason) {
    const undone = list[0].within === undefined ? "넣지" : copy ? "복사하지" : "옮기지";
    clearTold();
    setText(dropFailed, `${undone} 않았습니다. ${reason}`);
    return;
  }
  putItems(list, target, copy);
}

document.addEventListener("pointerdown", (event) => {
  skipDouble = justCarried;
  justCarried = false;
  const grab = event.button === 0 && event.pointerType === "mouse" && grabbed(event.target);
  if (grab) {
    const { pointerId: pointer, clientX: x, clientY: y } = event;
    press = { ...grab, pointer, x, y, state: "held" };
  }
});

document.addEventListener("pointermove", (event) => {
  if (press?.pointer !== event.pointerId) {
    return;
  }
  if ((event.buttons & 1) === 0) {
    // 창 밖에서 놓은 것을 모르고 지나갔다.
    stopCarrying();
    press = null;
    return;
  }
  const { clientX: x, clientY: y } = event;
  if (press.state === "held" && Math.hypot(x - press.x, y - press.y) >= CARRY_FROM) {
    press.state = "carried";
    press.list = carriedWith(press);
    // 창 밖으로 나가도 놓을 때까지 알 수 있게 한다.
    press.box.setPointerCapture(press.pointer);
    clearTold();
  }
  if (press.state === "carried") {
    Object.assign(press, { x, y });
    showCarried(event.ctrlKey);
  }
});

document.addEventListener("pointerup", (event) => {
  if (press?.pointer !== event.pointerId) {
    return;
  }
  const { list, state } = press;
  press = null;
  if (state === "held") {
    return;
  }
  justCarried = true;
  skipClick = true;
  setTimeout(() => {
    skipClick = false;
  });
  showDrop(null);
  if (state === "carried") {
    const copy = carriesCopy(list, event.ctrlKey);
    dropItems(list, carryTarget({ list, x: event.clientX, y: event.clientY }, copy), copy);
  }
});

document.addEventListener("pointercancel", (event) => {
  if (press?.pointer === event.pointerId) {
    stopCarrying();
    press = null;
  }
});
// 놓기 전에 포인터를 잃으면 그만둔다. 놓은 뒤에도 오지만 그때는 `press`가 없다.
document.addEventListener("lostpointercapture", (event) => {
  if (press?.pointer === event.pointerId) {
    stopCarrying();
  }
});

/** 끄는 동안 Escape로 그만두고, Ctrl을 누르거나 놓으면 알리는 말을 바꾼다. 다른 키는 받지 않는다. */
function onCarryKey(event) {
  if (press?.state !== "carried") {
    return;
  }
  event.preventDefault();
  event.stopPropagation();
  if (event.key === "Control") {
    showCarried(event.type === "keydown");
  } else if (event.key === "Escape") {
    stopCarrying();
  }
}

document.addEventListener("keydown", onCarryKey, true);
document.addEventListener("keyup", onCarryKey, true);

function stopClick(event) {
  if (skipClick || (event.type === "dblclick" && skipDouble)) {
    event.preventDefault();
    event.stopPropagation();
  }
}

for (const name of ["click", "dblclick"]) {
  document.addEventListener(name, stopClick, true);
}

// 검색. 한 번에 하나만 묻고, 기다리는 사이에 바뀐 검색어는 마지막 것만 다시 묻는다.

/** 검색어나 고른 태그가 있는지. 없으면 폴더에 든 것을 보인다. */
function isSearching() {
  return searchBox.value.trim() !== "" || picked.size > 0;
}

function showView() {
  if (listing.hidden !== isSearching()) {
    // 여럿을 골라 둔 목록이 가려진다.
    many = [];
    anchor = null;
  }
  listing.hidden = isSearching();
  results.hidden = !isSearching();
  showPlace();
  showAside();
  allowEdit();
}

function endSearch() {
  if (!isSearching()) {
    return;
  }
  searchBox.value = "";
  clearPicked();
  searchPicked();
}

let limit = PAGE;
let searchTimer = 0;
let searching = false;
let searchAgain = false;
/** 한글처럼 여러 번 눌러 한 글자를 만드는 중인지. */
let composing = false;
/** 보이는 목록을 찾은 때의 버전. */
let listVersion = null;
let emptyTimer = 0;

function showFound(found, failure, waited = false) {
  clearTimeout(emptyTimer);
  // 글자를 만드는 중에는 잠시 맞는 파일이 없을 수 있다. 입력을 멈추면 그대로 알린다.
  if (composing && !waited && found?.files.length === 0) {
    emptyTimer = setTimeout(() => showFound(found, failure, true), 800);
    return;
  }
  setText(byId("search-failed"), failure);
  setText(byId("found"), found?.summary ?? "");
  setText(byId("query-hint"), found?.hint ?? "");
  setText(byId("capped"), found?.capped ?? "");
  const more = found?.more ?? "";
  const files = found?.files ?? [];
  byId("files").hidden = files.length === 0;
  // 더 보일 것이 없으면 단추가 사라지므로 그 단추에 있던 초점을 옮긴다.
  showFiles(files, more === "" && document.activeElement === moreFiles);
  moreFiles.textContent = more;
  moreFiles.hidden = more === "";
  if (failure) {
    // DB의 문제로 막혔을 수 있다.
    refresh();
  }
}

async function searchNow() {
  clearTimeout(searchTimer);
  showView();
  if (searching) {
    searchAgain = true;
    return;
  }
  searching = true;
  do {
    searchAgain = false;
    if (!isSearching()) {
      showFound(null, "");
      continue;
    }
    const query = searchBox.value;
    const tags = [...picked];
    const asked = limit;
    let found = null;
    let failure = "";
    try {
      found = await invoke("search", { query, tags, limit });
    } catch (text) {
      failure = text;
    }
    // 기다리는 사이에 검색어나 목록이 바뀌었으면 늦게 온 옛 결과다.
    if (!searchAgain && query === searchBox.value && asked === limit) {
      showFound(found, failure);
    }
  } while (searchAgain);
  searching = false;
}

function searchSoon() {
  clearTimeout(emptyTimer);
  clearTimeout(searchTimer);
  searchTimer = setTimeout(searchNow, 200);
}

searchBox.addEventListener("input", () => {
  limit = PAGE;
  showNotOpened("", "");
  searchSoon();
});
searchBox.addEventListener("compositionstart", () => {
  composing = true;
});
searchBox.addEventListener("compositionend", () => {
  composing = false;
  searchSoon();
});
searchBox.addEventListener("keydown", (event) => {
  // 글자를 만드는 중의 첫 키는 그 글자를 마치는 데 쓰인다.
  if (event.isComposing) {
    return;
  }
  if (event.key === "Enter") {
    searchNow();
  } else if (event.key === "ArrowDown" && fileRows.firstElementChild) {
    event.preventDefault();
    const first = fileRows.firstElementChild;
    first.focus();
    pickRow(first, {});
  }
});

onPress(moreFiles, () => {
  limit += PAGE;
  searchNow();
});

// 태그로 좁히기.

const filterTags = byId("filter-tags");
const pickedBox = byId("picked");
/** 고른 태그의 이름. */
const picked = new Set();
/** 태그 목록을 물을 때마다 늘어난다. 늦게 온 옛 답을 버린다. */
let tagsTurn = 0;

function showPicked() {
  if (picked.size === 0 && pickedBox.contains(document.activeElement)) {
    searchBox.focus();
  }
  pickedBox.hidden = picked.size === 0;
  const names = [...picked].flatMap((name) => [", ", pathElement(name)]);
  byId("picked-tags").replaceChildren(...names.slice(1));
}

function searchPicked() {
  showPicked();
  limit = PAGE;
  showNotOpened("", "");
  searchNow();
}

function filterRow({ name, files }) {
  const row = document.createElement("label");
  const box = document.createElement("input");
  box.type = "checkbox";
  box.value = name;
  box.checked = picked.has(name);
  box.addEventListener("change", () => {
    if (box.checked) {
      picked.add(name);
    } else {
      picked.delete(name);
    }
    searchPicked();
  });
  row.append(box, pathElement(name), ` (${files})`);
  return row;
}

async function loadTags() {
  tagsTurn += 1;
  const turn = tagsTurn;
  let tags = null;
  let failure = "";
  try {
    tags = await invoke("all_tags");
  } catch (text) {
    failure = text;
  }
  if (turn !== tagsTurn) {
    return;
  }
  const none = byId("filter-none");
  if (!tags) {
    setText(none, failure);
    // DB의 문제로 막혔을 수 있다.
    refresh();
    return;
  }
  const noTags = "아직 단 태그가 없습니다. 파일을 고르면 오른쪽에서 추가할 수 있습니다.";
  setText(none, tags.length === 0 ? noTags : "");
  const key = JSON.stringify(tags);
  if (shown.get(filterTags) !== key) {
    shown.set(filterTags, key);
    const focused = filterTags.contains(document.activeElement) ? document.activeElement.value : null;
    filterTags.replaceChildren(...tags.map(filterRow));
    if (focused !== null) {
      const same = [...filterTags.querySelectorAll("input")].find((box) => box.value === focused);
      focusOrSearch(same);
    }
  }
  // 없어진 태그로 좁혀 두면 풀 곳이 목록에 없다.
  const names = new Set(tags.map((tag) => tag.name));
  const gone = [...picked].filter((name) => !names.has(name));
  if (gone.length > 0) {
    gone.forEach((name) => picked.delete(name));
    searchPicked();
  }
}

function clearPicked() {
  picked.clear();
  for (const box of filterTags.querySelectorAll("input")) {
    box.checked = false;
  }
}

onPress(byId("clear-tags"), () => {
  clearPicked();
  searchPicked();
});

document.addEventListener("keydown", (event) => {
  // 한글 자판에서는 key가 "ㄹ"이라 자리로 본다.
  const isFind = event.code === "KeyF" && (event.ctrlKey || event.metaKey);
  if (isFind && !event.altKey && !event.shiftKey && phase === "ready") {
    event.preventDefault();
    if (!dialogIsOpen()) {
      searchBox.focus();
      searchBox.select();
    }
  }
});

function showTold(told) {
  const done = byId("done");
  const failed = byId("failed");
  const ok = told && !told.failed;
  setText(done, ok ? told.text : "");
  if (told?.failed && JSON.stringify(told) === cleared) {
    told = null;
  }
  const key = JSON.stringify([told, refused]);
  if (shown.get(failed) !== key) {
    shown.set(failed, key);
    failed.replaceChildren();
    if (refused) {
      failed.append(refused);
    } else if (told?.failed) {
      failed.append(told.text);
      if (told.path) {
        failed.append(" ", pathElement(told.path));
      }
    }
  }
}

// 옮겼거나 이름을 바꾼 것 같은 파일. 고른 것만 새 위치로 잇는다.

const movedDialog = byId("moved-dialog");
const movedTitle = byId("moved-title");
const movedAll = byId("moved-all");
const MERGE_HELP =
  "이 파일에도 태그나 메모, 앱에서 붙인 이름, 폴더 자리가 있어 모두 합칩니다. 두 파일에 모두 이름을 붙였으면 이 파일의 이름은 메모에 적어 둡니다. 합친 뒤에는 자동으로 나눌 수 없습니다.";
/** 마지막으로 받은 것. */
let moved = null;
let movedTurn = 0;

/** 파일의 이름과 위치. */
function movedFile(file, label) {
  const about = [modifiedDay(file.modifiedMs), file.size].filter(Boolean).join(" · ");
  const place = element("p", `${label}: `);
  place.append(pathElement(file.folder));
  const name = document.createElement("p");
  const strong = document.createElement("strong");
  strong.append(pathElement(file.name));
  name.append(strong, ` ${about}`);
  return [name, place];
}

function candidateRow(old, { file, why, merges }) {
  const row = document.createElement("li");
  const button = element("button", merges ? "같은 파일이니 합치기" : "같은 파일입니다");
  button.type = "button";
  const help = element("p", why);
  if (merges) {
    help.append(` ${MERGE_HELP}`);
  }
  help.id = `moved-why-${old.id}-${file.id}`;
  button.setAttribute("aria-describedby", help.id);
  onPress(button, () => linkMoved([[old.id, file.id]], merges));
  row.append(...movedFile(file, "새 위치"), help, button);
  return row;
}

function movedRow({ file, candidates }) {
  const old = file.id;
  const row = document.createElement("li");
  const list = document.createElement("ul");
  list.append(...candidates.map((candidate) => candidateRow(file, candidate)));
  const none = element("button", candidates.length > 1 ? "모두 다른 파일입니다" : "다른 파일입니다");
  none.type = "button";
  onPress(none, () => {
    const ids = candidates.map((candidate) => candidate.file.id);
    answerMoved(invoke("refuse_files", { old, new: ids, epoch }));
  });
  row.append(...movedFile(file, "전에 있던 자리"), list, none);
  return row;
}

function linkMoved(pairs, merge) {
  const ids = new Set(pairs.flat());
  const open = reading ?? opened;
  if (open && open.kind === undefined && ids.has(open.id) && hasUnsaved()) {
    setText(byId("moved-told"), "");
    setText(
      byId("moved-failed"),
      "열어 둔 파일에 저장하지 않은 글이 있어 잇지 않았습니다. 이 창을 닫고 글을 저장한 뒤 다시 해 주세요.",
    );
    return;
  }
  const link = async () => {
    const told = await invoke("link_files", { pairs, merge, epoch });
    followLinked(new Map(pairs.map(([old, now]) => [now, old])));
    return told;
  };
  answerMoved(link());
}

/**
 * 이은 뒤에는 새 위치의 파일이 옛 번호를 쓰고, 새 번호는 옛 자리의 것이 된다. 열어 두었거나 골라
 * 둔 것을 옛 번호로 바꿔, 다음에 쓰는 태그와 메모나 붙여넣기가 옛 자리로 가지 않게 한다.
 */
function followLinked(numbers) {
  const follow = (item) =>
    item && item.kind === undefined && numbers.has(item.id)
      ? { ...item, id: numbers.get(item.id) }
      : item;
  many = many.map(follow);
  if (clip !== null) {
    setClip({ ...clip, items: clip.items.map(follow) });
  }
  opened = follow(opened);
  if (reading !== null && follow(reading) !== reading) {
    openDetails(follow(reading));
  }
}

/** 답을 저장하고 남은 것을 다시 보인다. */
async function answerMoved(request) {
  setText(byId("moved-told"), "");
  setText(byId("moved-failed"), "");
  const told = await change(request, (failure) => setText(byId("moved-failed"), failure));
  await loadMoved();
  if (told === null || !movedDialog.open) {
    return;
  }
  if (moved === null) {
    movedDialog.close();
    setText(changed, told);
    focusList();
  } else {
    setText(byId("moved-told"), told);
    // 누른 단추가 사라졌다.
    movedTitle.focus();
  }
}

async function loadMoved() {
  movedTurn += 1;
  const turn = movedTurn;
  let answer = null;
  try {
    answer = await invoke("moved_files", { epoch });
  } catch {
    // 급한 일이 아니라서 다음에 목록을 읽을 때 다시 묻는다. DB의 문제는 다른 읽기가 알린다.
  }
  if (turn === movedTurn) {
    showMoved(answer?.summary ? answer : null);
  }
}

function showMoved(next) {
  moved = next;
  const summary = moved?.summary ?? "";
  if (moved === null && byId("moved").contains(document.activeElement)) {
    focusList();
  }
  byId("moved").hidden = moved === null;
  setText(byId("moved-text"), summary);
  setText(byId("moved-summary"), summary);
  const sure = moved?.sure.length ?? 0;
  // 하나뿐이면 그 줄의 단추와 같다.
  movedAll.hidden = sure < 2;
  movedAll.textContent = `이름, 크기, 날짜가 모두 같은 ${sure}개를 한꺼번에 잇기`;
  // 같은 것을 다시 그리면 단추에 있던 초점을 잃는다.
  const list = byId("moved-list");
  const key = JSON.stringify(moved);
  if (shown.get(list) !== key) {
    shown.set(list, key);
    list.replaceChildren(...(moved?.files ?? []).map(movedRow));
  }
  allowMoved();
}

/** 다른 것을 고칠 수 없는 동안에는 답할 수도 없다. */
function allowMoved() {
  for (const button of [movedAll, ...byId("moved-list").querySelectorAll("button")]) {
    allow(button, canChange());
  }
  if (moved !== null && latest.editBlocked) {
    setText(byId("moved-failed"), latest.editBlocked);
  }
}

onPress(movedAll, () => linkMoved(moved.sure, false));
onPress(byId("moved-open"), () => {
  setText(byId("moved-told"), "");
  setText(byId("moved-failed"), "");
  allowMoved();
  movedDialog.showModal();
});
onPress(byId("moved-close"), () => movedDialog.close());

/** 화면이 가진 폴더와 파일의 번호를 받은 때. */
let epoch = null;
/** 마지막으로 받은 상태. */
let latest = null;

/** 다른 작업을 하는 동안에는 작업을 시작하는 단추를 못 쓰게 한다. */
function allowWork() {
  const idle = phase === "ready" && !latest.busy && !working && !deciding;
  allow(decide, idle);
  allow(retry, idle);
  allow(addFolder, idle);
  allow(saveFile, idle);
  allow(loadFile, idle);
  allow(startScan, idle && latest.folders.length > 0);
  for (const button of folderList.querySelectorAll(".unregister")) {
    allow(button, idle);
  }
}

function showWork(status) {
  latest = status;
  const ready = phase === "ready";
  for (const part of [byId("bar"), byId("side"), byId("middle")]) {
    part.hidden = !ready;
  }
  document.body.classList.toggle("ready", ready);
  if (!ready || status.epoch !== epoch) {
    // 열린 창과 물을 것은 이제 다른 것을 가리킬 수 있는 옛 번호를 갖고 있다.
    epoch = status.epoch;
    questions = [];
    // 저장할 수 없게 된 글은 복사할 수 있게 남는다. 기다리던 답은 버린다.
    closeDetails();
    forgetFolders();
    stopDeciding();
    closeMenu();
    for (const dialog of document.querySelectorAll("dialog[open]")) {
      dialog.close();
    }
  }
  // 막힌 뒤에도 저장하지 못한 글은 복사할 수 있게 남긴다.
  details.hidden = !ready && opened === null;
  setText(byId("remove-detail"), status.removeDetail);
  showFolders(ready ? status.folders : []);
  allowWork();
  allowEdit();

  const count = byId("count");
  count.hidden = status.count === null;
  count.textContent = status.count ?? "";
  if (!status.scanning && document.activeElement === cancelScan) {
    focusOrSearch(startScan);
  }
  cancelScan.hidden = !status.scanning;
  allow(cancelScan, status.canCancel);

  showTold(ready ? status.told : null);
  showReport(ready ? status.report : { version: null, unseen: null, unsure: null });
}

function show(status) {
  phase = status.phase;
  // 하는 일이 없을 때의 말은 원본 폴더를 훑는 것에 대한 설명이다.
  setText(byId("progress"), status.busy ? status.progress : "");
  setText(byId("scan-about"), status.busy ? "" : status.progress);
  showNotice(status);
  showWork(status);
  const problem = byId("problem");
  if (fill(problem, status.problem) && status.problem) {
    focusTo(problem.querySelector("h2"));
  }
  // 등록을 해제한 폴더는 목록의 버전보다 조금 늦게 상태에서 빠질 수 있다.
  const isGone = place() !== null && !status.folders.some(({ id }) => id === place().root);
  if (phase === "ready" && (status.listVersion !== listVersion || isGone)) {
    listVersion = status.listVersion;
    // 결과는 기다리지 않는다. 준비 신호는 검색과 상관없다.
    searchNow();
    loadTags();
    loadFolders();
    loadMoved();
    const item = reading ?? opened;
    if (item && item.epoch === epoch) {
      openDetails(item);
    }
  }
}

let timer = 0;
let asked = 0;

async function refresh() {
  clearTimeout(timer);
  asked += 1;
  const turn = asked;
  let status;
  try {
    status = await invoke("status");
  } catch {
    byId("progress").textContent = "";
    byId("disconnected").hidden = false;
    return;
  }
  // 그사이 다시 물었으면 이 답은 옛것이다.
  if (turn !== asked) {
    return;
  }
  show(status);
  if (phase === "ready" && !painted) {
    if (document.activeElement === document.body) {
      searchBox.focus();
    }
    // 두 번째 콜백이 불리면 이 화면은 이미 그려졌다.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        painted = true;
        reportReady();
      }),
    );
  }
  // 끝나면 더 묻지 않는다. 여는 동안은 금방 끝나므로 자주 묻는다. 방금 시킨 작업은
  // 프로그램이 아직 시작하지 않았을 수 있어 끝날 때까지 묻는다.
  if (status.busy || working) {
    timer = setTimeout(refresh, phase === "opening" ? 50 : 500);
  }
}

refresh();
