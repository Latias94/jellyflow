const copyButton = document.querySelector("#copy-code");
const copyStatus = document.querySelector("#copy-status");
const codeTabs = document.querySelector(".code-tabs");
let copyTimer;

function panelFor(tab) {
  return document.getElementById(tab.getAttribute("aria-controls"));
}

function resetCopyFeedback() {
  clearTimeout(copyTimer);
  copyButton.textContent = "Copy";
  copyStatus.textContent = "";
}

function setupTabs(list) {
  const tabs = [...list.querySelectorAll('[role="tab"]')];
  let active = list.querySelector('[aria-selected="true"]');

  function select(tab) {
    if (tab === active) return;
    panelFor(active).hidden = true;
    active.setAttribute("aria-selected", "false");
    active.tabIndex = -1;
    panelFor(tab).hidden = false;
    tab.setAttribute("aria-selected", "true");
    tab.tabIndex = 0;
    active = tab;
    if (list === codeTabs) resetCopyFeedback();
  }

  for (const tab of tabs) {
    tab.addEventListener("click", () => select(tab));
  }

  list.addEventListener("keydown", (event) => {
    const index = tabs.indexOf(active);
    let next;
    switch (event.key) {
      case "ArrowLeft": next = (index - 1 + tabs.length) % tabs.length; break;
      case "ArrowRight": next = (index + 1) % tabs.length; break;
      case "Home": next = 0; break;
      case "End": next = tabs.length - 1; break;
      default: return;
    }
    event.preventDefault();
    select(tabs[next]);
    active.focus();
  });
}

document.querySelectorAll('[role="tablist"]').forEach(setupTabs);

copyButton.addEventListener("click", async () => {
  const tab = codeTabs.querySelector('[aria-selected="true"]');
  const code = panelFor(tab).querySelector("pre code");
  let copied;
  try {
    await navigator.clipboard.writeText(code.textContent);
    copied = true;
  } catch {
    if (panelFor(tab).hidden) return;
    const selection = window.getSelection();
    const range = document.createRange();
    range.selectNodeContents(code);
    selection.removeAllRanges();
    selection.addRange(range);
    copied = document.execCommand("copy");
    if (copied) selection.removeAllRanges();
  }
  if (panelFor(tab).hidden) return;

  resetCopyFeedback();
  copyButton.textContent = copied ? "Copied" : "Copy manually";
  copyStatus.textContent = copied ? "Code copied." : "Code selected. Use your system’s Copy command.";
  copyTimer = setTimeout(resetCopyFeedback, 2000);
});
