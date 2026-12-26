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
/** 프로그램이 작업을 거부한 이유. */
let refused = "";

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
  await invoke("cancel_scan");
  refresh();
});

// 폴더 목록과 빼기 확인 창.

const folderList = byId("folders");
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
    const report = await invoke("scan_report");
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
      (box.hidden ? startScan : toggle).focus();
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
  byId("folder-pane").hidden = !ready;
  document.body.classList.toggle("with-folders", ready);
  if (!ready && removeDialog.open) {
    removeDialog.close();
  }
  setText(byId("remove-detail"), status.removeDetail);
  showFolders(ready ? status.folders : []);
  allow(addFolder, idle);
  allow(startScan, idle && status.folders.length > 0);
  for (const button of folderList.querySelectorAll("button")) {
    allow(button, idle);
  }

  const count = byId("count");
  count.hidden = status.count === null;
  count.textContent = status.count ?? "";
  if (!status.scanning && document.activeElement === cancelScan) {
    startScan.focus();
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
