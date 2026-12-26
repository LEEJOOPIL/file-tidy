"use strict";

// CSP가 실제로 동작하는지 확인한다. 이 인라인 스크립트는 막혀야 정상이다.
// 막히지 않으면 붙이는 즉시 실행되어 제목이 file-tidy-csp-off가 된다.
const CSP_OFF = "file-tidy-csp-off";

function reportReady() {
  if (document.title !== CSP_OFF) {
    document.title = "file-tidy-ready";
  }
}

document.addEventListener("securitypolicyviolation", (event) => {
  if (event.blockedURI !== "inline") {
    return;
  }
  // 두 번째 콜백이 불리면 첫 화면은 이미 그려졌다.
  requestAnimationFrame(() => requestAnimationFrame(reportReady));
});

const probe = document.createElement("script");
probe.textContent = `document.title = "${CSP_OFF}";`;
document.head.append(probe);
