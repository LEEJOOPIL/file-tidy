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

function show(status) {
  phase = status.phase;
  const progress = byId("progress");
  if (progress.textContent !== status.progress) {
    progress.textContent = status.progress;
  }
  fill(byId("notice"), status.notice);
  const problem = byId("problem");
  if (fill(problem, status.problem) && status.problem) {
    const title = problem.querySelector("h2");
    title.tabIndex = -1;
    title.focus();
  }
}

async function refresh() {
  let status;
  try {
    status = await invoke("status");
  } catch {
    byId("progress").textContent = "";
    byId("disconnected").hidden = false;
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
  // 끝나면 더 묻지 않는다. 여는 동안은 금방 끝나므로 자주 묻는다.
  if (status.busy) {
    setTimeout(refresh, phase === "opening" ? 50 : 500);
  }
}

refresh();
