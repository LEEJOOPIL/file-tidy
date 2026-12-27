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
    box.append(element("h2", message.title));
    box.append(...message.body.map((line) => element("p", line)));
    if (message.steps.length > 0) {
      const steps = document.createElement("ol");
      steps.append(...message.steps.map((step) => element("li", step)));
      box.append(steps);
    }
    if (message.openFolder) {
      box.append(...folderButton());
    }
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
  }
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
const NO_ANSWER = byId("disconnected").textContent;

async function work(call) {
  if (working) {
    return;
  }
  working = true;
  refused = "";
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

function folderRow({ id, path }) {
  const row = document.createElement("li");
  row.dataset.id = id;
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
  const id = removingId;
  removeDialog.close();
  work(() => invoke("remove_folder", { id }));
});

/** 바뀐 줄만 넣고 뺀다. 남는 줄은 건드리지 않아 초점이 그대로다. */
function showFolders(folders) {
  const ids = new Set(folders.map((folder) => String(folder.id)));
  const before = [...folderList.children];
  const focused = before.findIndex((row) => row.contains(document.activeElement));
  for (const row of before) {
    if (!ids.has(row.dataset.id)) {
      row.remove();
    }
  }
  folders.forEach((folder, index) => {
    const row = folderList.children[index];
    if (row?.dataset.id !== String(folder.id)) {
      folderList.insertBefore(folderRow(folder), row ?? null);
    }
  });
  if (focused >= 0 && !before[focused].isConnected) {
    const rows = folderList.children;
    const next = rows[Math.min(focused, rows.length - 1)];
    (next?.querySelector("button") ?? addFolder).focus();
  }
}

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

let asking = null;

async function openFile({ id, name }) {
  const question = await handOver(`open-${id}`, name, () =>
    invoke("open_file", { id, confirmed: false }),
  );
  if (question && phase === "ready" && !document.querySelector("dialog[open]")) {
    asking = { id, name };
    byId("open-name").textContent = name;
    byId("open-detail").textContent = question;
    openDialog.showModal();
  }
}

onPress(byId("open-cancel"), () => openDialog.close());
onPress(byId("open-confirm"), () => {
  const { id, name } = asking;
  openDialog.close();
  handOver(`open-${id}`, name, () => invoke("open_file", { id, confirmed: true }));
});

function showInFolder({ id, name }) {
  handOver(`show-${id}`, name, () => invoke("show_in_folder", { id }));
}

function fileButton(text, file, key, action) {
  const button = element("button", text);
  button.type = "button";
  button.tabIndex = -1;
  button.dataset.key = `${key}-${file.id}`;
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

// 검색. 한 번에 하나만 묻고, 기다리는 사이에 바뀐 검색어는 마지막 것만 다시 묻는다.

let limit = PAGE;
let searchTimer = 0;
let searching = false;
let searchAgain = false;
/** 한글처럼 여러 번 눌러 한 글자를 만드는 중인지. */
let composing = false;
/** 보이는 목록을 찾은 때의 버전. */
let listVersion = null;

function showFound(found, failure) {
  // 글자를 만드는 중에는 잠시 맞는 파일이 없을 수 있다. 다 만들면 다시 찾는다.
  if (composing && found?.files.length === 0) {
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
    const asked = limit;
    let found = null;
    let failure = "";
    try {
      found = await invoke("search", { query, limit });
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

document.addEventListener("keydown", (event) => {
  // 한글 자판에서는 key가 "ㄹ"이라 자리로 본다.
  const isFind = event.code === "KeyF" && (event.ctrlKey || event.metaKey);
  if (isFind && !event.altKey && !event.shiftKey && phase === "ready") {
    event.preventDefault();
    if (!document.querySelector("dialog[open]")) {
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

function showWork(status) {
  const ready = phase === "ready";
  const idle = ready && !status.busy && !working;
  const appeared = ready && folderPane.hidden;
  for (const part of [folderPane, byId("search"), byId("results")]) {
    part.hidden = !ready;
  }
  document.body.classList.toggle("with-folders", ready);
  for (const dialog of [removeDialog, openDialog]) {
    if (!ready && dialog.open) {
      dialog.close();
    }
  }
  setText(byId("remove-detail"), status.removeDetail);
  showFolders(ready ? status.folders : []);
  if (appeared) {
    fitFolders();
  }
  allow(addFolder, idle);
  allow(startScan, idle && status.folders.length > 0);
  for (const button of folderList.querySelectorAll("button")) {
    allow(button, idle);
  }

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
  fill(byId("notice"), status.notice);
  showWork(status);
  const problem = byId("problem");
  if (fill(problem, status.problem) && status.problem) {
    focusTo(problem.querySelector("h2"));
  }
  if (phase === "ready" && status.listVersion !== listVersion) {
    listVersion = status.listVersion;
    // 결과는 기다리지 않는다. 준비 신호는 검색과 상관없다.
    searchNow();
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
