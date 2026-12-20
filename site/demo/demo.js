const scenes = [...document.querySelectorAll(".studio-scenes a")];
const researchLinks = document.querySelectorAll('#shortcuts a[href^="#research/"]');
const researchPaths = new Set(Array.from(researchLinks, (link) => link.hash));
for (const link of researchLinks) {
  link.addEventListener("click", () => link.closest("[popover]").hidePopover());
}

function syncScene() {
  const path = window.location.hash.toLowerCase();
  const hash = researchPaths.has(path) ? "#research" : path;
  const active = scenes.find((link) => link.hash === hash) ?? scenes[0];
  for (const link of scenes) {
    if (link === active) {
      link.setAttribute("aria-current", "location");
    } else {
      link.removeAttribute("aria-current");
    }
  }
}

window.addEventListener("hashchange", syncScene);
syncScene();

async function startDemo() {
  const host = document.querySelector(".studio-host");
  const canvas = document.querySelector("#jellyflow_demo_canvas");
  let initialized = false;
  try {
    const { default: init, start_studio } = await import("./pkg/egui_studio.js");
    await init();
    initialized = true;
    const scale = window.devicePixelRatio || 1;
    canvas.width = Math.round(canvas.clientWidth * scale);
    canvas.height = Math.round(canvas.clientHeight * scale);
    await start_studio("jellyflow_demo_canvas");
    host.dataset.state = "ready";
  } catch (err) {
    console.error("Failed to start Jellyflow Studio:", err);
    host.dataset.state = "error";
    host.querySelector(".studio-error").hidden = false;
    document.querySelector("#studio-error-reason").textContent = initialized
      ? "Check that WebGL is enabled and your browser supports it. You can also try rebuilding the demo."
      : "The JavaScript or WebAssembly package could not load. Build the demo locally or reload the deployed page.";
  } finally {
    canvas.removeAttribute("aria-busy");
  }
}

startDemo();
