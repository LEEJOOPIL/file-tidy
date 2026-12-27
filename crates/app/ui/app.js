"use strict";

// 없으면 아래 refresh에서 답이 없다고 알린다.
const { invoke } = window.__TAURI__?.core ?? {};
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

/** 접어 둔 폴더 칸에 있어 초점을 받지 못하면 검색칸으로 옮긴다. */
function focusOrSearch(target) {
  target?.focus();
  if (!target || document.activeElement !== target) {
    searchBox.focus();
    // 좁은 창에서 파일 정보를 보는 동안에는 검색칸이 없다.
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

onPress(addFolder, () => work(() => invoke("add_folder")));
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

// 폴더 목록과 빼기 확인 창.

const folderPane = byId("folder-pane");
const folderList = byId("folders");
/** 폴더 칸을 검색 옆에 둘 만큼 넓은지. style.css의 폭과 같아야 한다. */
const wide = window.matchMedia("(min-width: 801px)");

/** 좁으면 폴더 칸을 접는다. 등록한 폴더가 없으면 추가할 수 있게 펼쳐 둔다. */
function fitFolders() {
  folderPane.open = wide.matches || folderList.children.length === 0;
}

wide.addEventListener("change", fitFolders);

const removeDialog = byId("remove-dialog");
let removingId = null;

/** 백업을 되살리면 같은 번호가 다른 폴더에 붙을 수 있어 경로도 함께 본다. */
function folderKey({ id, path }) {
  return `${id} ${path}`;
}

function folderRow({ id, path }) {
  const row = document.createElement("li");
  row.dataset.key = folderKey({ id, path });
  const button = element("button", "빼기");
  button.type = "button";
  button.setAttribute("aria-label", `${path} 빼기`);
  button.setAttribute("aria-describedby", "progress");
  onPress(button, () => {
    removingId = id;
    byId("remove-path").textContent = path;
    // 창을 닫으면 이 단추로 초점이 돌아온다.
    button.focus();
    removeDialog.showModal();
  });
  row.append(pathElement(path), button);
  return row;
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
    (next?.querySelector("button") ?? addFolder).focus();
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
  byId("report").hidden = report.unseen === null && report.unsure === null;
}

// 찾은 파일. 이름과 경로는 글자로만 넣는다.

const searchBox = byId("query");
const fileRows = byId("rows");
const moreFiles = byId("more-files");
const notOpened = byId("not-opened");
const openDialog = byId("open-dialog");
const dateText = new Intl.DateTimeFormat("ko-KR", { dateStyle: "medium" });

function modifiedDay(ms) {
  const date = new Date(ms);
  // 화면이 다룰 수 없는 먼 날짜면 여기서 오류가 나 목록을 그리지 못한다.
  return Number.isNaN(date.getTime()) ? "알 수 없음" : dateText.format(date);
}

/** Windows에 맡기고 답을 기다리는 것. 같은 단추를 거듭 눌러 여러 번 열지 않게 한다. */
const handing = new Set();

function showNotOpened(name, text) {
  byId("not-opened-name").textContent = name;
  byId("not-opened-text").textContent = text;
  notOpened.hidden = text === "";
}

async function handOver(key, name, call) {
  const allowButtons = () => {
    for (const button of fileRows.querySelectorAll(`[data-key="${key}"]`)) {
      allow(button, !handing.has(key));
    }
  };
  handing.add(key);
  allowButtons();
  showNotOpened("", "");
  try {
    return await call();
  } catch (text) {
    showNotOpened(name, text);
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

function fileButton(text, file, key, action) {
  const button = element("button", text);
  button.type = "button";
  button.tabIndex = -1;
  button.dataset.key = fileKey(key, file);
  button.setAttribute("aria-label", `${file.name} ${text}`);
  allow(button, !handing.has(button.dataset.key));
  onPress(button, () => {
    // 확인 창을 닫으면 이 단추로 초점이 돌아온다.
    button.focus();
    action(file);
  });
  return button;
}

function cell(tag, role, name, ...content) {
  const made = document.createElement(tag);
  made.setAttribute("role", role);
  made.className = name;
  made.append(...content);
  return made;
}

function fileRow(file) {
  const row = document.createElement("tr");
  row.setAttribute("role", "row");
  const name = cell("th", "rowheader", "name", pathElement(file.name));
  name.scope = "row";
  if (file.missing) {
    const mark = element("span", file.missing);
    mark.className = "mark";
    name.append(" ", mark);
  }
  row.append(
    name,
    cell("td", "cell", "folder", pathElement(file.folder)),
    cell("td", "cell", "size", file.size),
    cell("td", "cell", "day", modifiedDay(file.modifiedMs)),
    cell(
      "td",
      "cell",
      "actions",
      fileButton("열기", file, "open", openFile),
      fileButton("폴더에서 보기", file, "show", showInFolder),
      fileButton("태그와 메모", file, "details", openDetails),
    ),
  );
  return row;
}

// 탭 키로는 한 줄의 단추에만 멈춘다. 줄은 위아래 화살표로 옮긴다.
let currentRow = null;

function setCurrentRow(row) {
  for (const [of, index] of [[currentRow, -1], [row, 0]]) {
    for (const button of of?.querySelectorAll("button") ?? []) {
      button.tabIndex = index;
    }
  }
  currentRow = row;
}

/** `column`은 그 줄에서 초점을 줄 단추의 순서다. */
function focusRow(row, column = 0) {
  focusOrSearch(row?.querySelectorAll("button")[column]);
}

function focusedColumn(row) {
  return [...row.querySelectorAll("button")].indexOf(document.activeElement);
}

fileRows.addEventListener("focusin", (event) => setCurrentRow(event.target.closest("tr")));
fileRows.addEventListener("keydown", (event) => {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") {
    return;
  }
  event.preventDefault();
  // 아래쪽에 붙은 안내가 초점이 간 줄을 가리지 않게 한다.
  showNotOpened("", "");
  if (event.key === "ArrowUp" && currentRow === fileRows.firstElementChild) {
    searchBox.focus();
    return;
  }
  const next =
    event.key === "ArrowDown" ? currentRow.nextElementSibling : currentRow.previousElementSibling;
  if (next) {
    focusRow(next, focusedColumn(currentRow));
  }
});

onPress(byId("not-opened-close"), () => {
  showNotOpened("", "");
  focusRow(currentRow);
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
  const column = focused < 0 ? 0 : focusedColumn(before[focused]);
  const button = document.activeElement.dataset.key;
  fileRows.replaceChildren(...files.map(fileRow));
  const rows = fileRows.children;
  setCurrentRow(rows[0] ?? null);
  if (focused >= 0) {
    const same = [...rows].find((row) => row.querySelector(`[data-key="${button}"]`));
    focusRow(same ?? rows[Math.min(focused, rows.length - 1)], column);
  } else if (toNew) {
    focusRow(rows[before.length]);
  }
}

// 파일 하나의 정보와 태그, 메모. 고칠 수 있는지는 프로그램이 정한다.

const details = byId("details");
const detailsName = byId("details-name");
detailsName.tabIndex = -1;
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
/** 보이는 파일. */
let opened = null;
/** 정보를 묻고 답을 기다리는 파일. 보이는 파일과 다를 수 있다. */
let reading = null;
/** 파일 정보를 물을 때마다 늘어난다. 늦게 온 옛 답을 버린다. */
let detailsTurn = 0;
/** 파일 정보를 새로 열 때마다 늘어난다. 닫았다 다시 연 같은 파일을 구별한다. */
let visit = 0;
/** 태그나 메모를 저장하고 답을 기다리는지. 한 번에 하나만 저장한다. */
let saving = false;

function isOpened(file) {
  return opened !== null && fileKey("details", opened) === fileKey("details", file);
}

function memoChanged() {
  return memoBox.value !== memoClean;
}

function noteMemo() {
  setText(memoSaved, memoChanged() ? "아직 저장하지 않았습니다." : "");
}

function hasUnsaved() {
  return opened !== null && (memoChanged() || tagBox.value.trim() !== "");
}

/** 보이는 파일에 이제는 저장할 수 없는 이유. 저장할 수 있거나 잠시 못 할 뿐이면 비어 있다. */
function strandedReason() {
  if (phase !== "ready") {
    return "저장하지 못한 글입니다. 필요하면 복사해 두세요.";
  }
  return opened && opened.epoch !== epoch
    ? "목록이 백업의 것으로 바뀌어 여기에는 저장할 수 없습니다. 쓴 글을 복사해 둔 뒤 다시 검색해 주세요."
    : "";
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
  tagBox.readOnly = stranded !== "";
  memoBox.readOnly = stranded !== "";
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
  byId("leave-name").textContent = opened.name;
  leaveDialog.showModal();
}

onPress(byId("leave-stay"), () => leaveDialog.close());
onPress(byId("leave-discard"), () => {
  leaveDialog.close();
  // 저장하던 글의 답이 늦게 와도 버린 칸을 고치지 않게 한다.
  visit += 1;
  tagBox.value = "";
  memoBox.value = memoClean;
  noteMemo();
  allowEdit();
  leave();
});

function tagRow(name) {
  const row = document.createElement("li");
  const button = element("button", "빼기");
  button.type = "button";
  button.setAttribute("aria-label", `${name} 태그 빼기`);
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

function showDetails({ file, tags, memo }) {
  const isNew = !isOpened(file);
  opened = file;
  if (isNew) {
    visit += 1;
    tagBox.value = "";
    for (const box of [tagSaved, tagFailed, memoSaved, memoFailed]) {
      setText(box, "");
    }
  }
  // 쓰던 글과 저장하는 중인 글은 덮지 않는다.
  if (isNew || (memo !== memoOld && !memoChanged() && !saving)) {
    memoBox.value = memo;
    memoOld = memo;
    memoClean = memoBox.value;
  }
  detailsName.replaceChildren(pathElement(file.name));
  byId("details-folder").replaceChildren(pathElement(file.folder));
  const about = [file.size, modifiedDay(file.modifiedMs), file.missing];
  setText(byId("details-about"), about.filter(Boolean).join(" · "));
  showTags(tags);
  allowEdit();
  details.hidden = false;
  document.body.classList.toggle("with-details", true);
  if (isNew) {
    details.scrollTop = 0;
    detailsName.focus();
  }
}

/** `focused`면 파일 정보를 연 단추로 초점을 옮긴다. */
function closeDetails(focused = details.contains(document.activeElement)) {
  // 기다리던 답이 와도 다시 열지 않는다.
  detailsTurn += 1;
  reading = null;
  if (opened === null) {
    return;
  }
  const key = fileKey("details", opened);
  opened = null;
  details.hidden = true;
  tellUnsaved();
  document.body.classList.toggle("with-details", false);
  if (focused) {
    focusOrSearch(fileRows.querySelector(`[data-key="${key}"]`));
  }
}

onPress(byId("details-close"), () => leaveThen(() => closeDetails(true)));

/**
 * 파일 정보를 열거나, 이미 열려 있으면 새로 읽는다. 다른 파일이면 답을 받은 다음에 쓰던 글을
 * 버려도 되는지 물어, 답을 기다리는 사이에 쓴 글도 지킨다.
 */
async function openDetails(file) {
  detailsTurn += 1;
  const turn = detailsTurn;
  reading = file;
  const { id, epoch, name } = file;
  const answer = await handOver(fileKey("details", file), name, () =>
    invoke("file_details", { id, epoch }),
  );
  if (turn !== detailsTurn) {
    return;
  }
  reading = null;
  if (answer) {
    if (isOpened(file) || !hasUnsaved()) {
      showDetails(answer);
    } else {
      leaveThen(() => openDetails(file));
    }
  } else if (isOpened(file)) {
    if (hasUnsaved()) {
      setText(
        memoFailed,
        "파일 정보를 새로 읽지 못했습니다. 폴더를 목록에서 뺐을 수 있습니다. 쓴 글은 그대로 있고 저장할 수 있습니다.",
      );
    } else {
      closeDetails();
    }
  }
}

/** 저장이 끝나면 다시 읽는다. 결과는 `saved`나 `failed`에 알리고, 저장했으면 true를 준다. */
async function save(file, request, saved, failed) {
  saving = true;
  setText(saved, "저장하는 중입니다…");
  setText(failed, "");
  allowEdit();
  let done = "";
  let failure = "";
  try {
    done = await request;
  } catch (text) {
    failure = text;
  }
  saving = false;
  const same = isOpened(file);
  setText(saved, same ? done : "");
  if (same) {
    setText(failed, failure);
  } else if (failure) {
    // 그사이 닫았거나 다른 파일을 열었으면 파일 이름과 함께 알린다.
    if (opened) {
      failed.replaceChildren(pathElement(file.name), ` ${failure}`);
    } else {
      showNotOpened(file.name, failure);
    }
  }
  allowEdit();
  // 저장한 뒤에 백업했거나, DB의 문제로 막혔을 수 있다.
  refresh();
  if (done) {
    if (same) {
      openDetails(reading ?? file);
    }
    // 태그나 메모로 찾은 결과가 달라질 수 있다.
    loadTags();
    searchNow();
  }
  return done !== "";
}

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

onPress(saveMemo, saveWrittenMemo);
memoBox.addEventListener("keydown", (event) => {
  // 한글 자판에서는 key가 "ㄴ"이라 자리로 본다. 브라우저의 저장 창은 열지 않는다.
  if (event.code === "KeyS" && event.ctrlKey && !event.altKey && !event.shiftKey) {
    event.preventDefault();
    if (!event.isComposing) {
      saveMemo.click();
    }
  }
});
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

// 검색. 한 번에 하나만 묻고, 기다리는 사이에 바뀐 검색어는 마지막 것만 다시 묻는다.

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
  if (searching) {
    searchAgain = true;
    return;
  }
  searching = true;
  do {
    searchAgain = false;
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
    focusRow(fileRows.firstElementChild);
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
  const empty = "아직 단 태그가 없습니다. 파일의 [태그와 메모]에서 추가하세요.";
  setText(none, tags.length === 0 ? empty : "");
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

onPress(byId("clear-tags"), () => {
  picked.clear();
  for (const box of filterTags.querySelectorAll("input")) {
    box.checked = false;
  }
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
  allow(startScan, idle && latest.folders.length > 0);
  for (const button of folderList.querySelectorAll("button")) {
    allow(button, idle);
  }
}

function showWork(status) {
  latest = status;
  const ready = phase === "ready";
  const appeared = ready && folderPane.hidden;
  for (const part of [folderPane, byId("search"), byId("results")]) {
    part.hidden = !ready;
  }
  document.body.classList.toggle("with-folders", ready);
  if (!ready || status.epoch !== epoch) {
    // 열린 창과 물을 것은 이제 다른 것을 가리킬 수 있는 옛 번호를 갖고 있다.
    epoch = status.epoch;
    questions = [];
    if (hasUnsaved()) {
      // 저장할 수 없게 된 글은 복사할 수 있게 남긴다. 기다리던 답은 버린다.
      detailsTurn += 1;
      reading = null;
    } else {
      closeDetails();
    }
    stopDeciding();
    for (const dialog of document.querySelectorAll("dialog[open]")) {
      dialog.close();
    }
  }
  setText(byId("remove-detail"), status.removeDetail);
  showFolders(ready ? status.folders : []);
  if (appeared) {
    fitFolders();
  }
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
  setText(byId("progress"), status.progress);
  showNotice(status);
  showWork(status);
  const problem = byId("problem");
  if (fill(problem, status.problem) && status.problem) {
    focusTo(problem.querySelector("h2"));
  }
  if (phase === "ready" && status.listVersion !== listVersion) {
    listVersion = status.listVersion;
    // 결과는 기다리지 않는다. 준비 신호는 검색과 상관없다.
    searchNow();
    loadTags();
    const file = reading ?? opened;
    if (file && file.epoch === epoch) {
      openDetails(file);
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
