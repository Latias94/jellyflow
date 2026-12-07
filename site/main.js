const tabList = document.querySelector(".code-tabs");
const tabs = [...tabList.querySelectorAll('[role="tab"]')];
const copyButton = document.querySelector("#copy-code");
const copyStatus = document.querySelector("#copy-status");
let activeTab = tabs[0];
let copyTimer;

function panelFor(tab) {
  return document.getElementById(tab.getAttribute("aria-controls"));
}

function resetCopyFeedback() {
  clearTimeout(copyTimer);
  copyButton.textContent = "Copy";
  copyStatus.textContent = "";
}

function selectTab(tab) {
  if (tab === activeTab) return;

  panelFor(activeTab).hidden = true;
  activeTab.setAttribute("aria-selected", "false");
  activeTab.tabIndex = -1;

  panelFor(tab).hidden = false;
  tab.setAttribute("aria-selected", "true");
  tab.tabIndex = 0;
  activeTab = tab;
  resetCopyFeedback();
}

for (const tab of tabs) {
  tab.addEventListener("click", () => selectTab(tab));
}

tabList.addEventListener("keydown", (event) => {
  const index = tabs.indexOf(activeTab);
  let nextIndex;
  switch (event.key) {
    case "ArrowLeft": nextIndex = (index - 1 + tabs.length) % tabs.length; break;
    case "ArrowRight": nextIndex = (index + 1) % tabs.length; break;
    case "Home": nextIndex = 0; break;
    case "End": nextIndex = tabs.length - 1; break;
    default: return;
  }
  event.preventDefault();
  selectTab(tabs[nextIndex]);
  activeTab.focus();
});

copyButton.addEventListener("click", async () => {
  const tab = activeTab;
  const code = panelFor(tab).querySelector("pre code");
  let copied;
  try {
    await navigator.clipboard.writeText(code.textContent);
    copied = true;
  } catch {
    if (tab !== activeTab) return;
    const selection = window.getSelection();
    const range = document.createRange();
    range.selectNodeContents(code);
    selection.removeAllRanges();
    selection.addRange(range);
    copied = document.execCommand("copy");
    if (copied) selection.removeAllRanges();
  }
  if (tab !== activeTab) return;

  resetCopyFeedback();
  copyButton.textContent = copied ? "Copied" : "Copy manually";
  copyStatus.textContent = copied ? "Code copied." : "Code selected. Use your system’s Copy command.";
  copyTimer = setTimeout(resetCopyFeedback, 2000);
});
