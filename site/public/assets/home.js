// Only the selected preview runs its demo clock. Replacing the frame also
// keeps changes of view out of the visitor's back-button history.
const views = document.querySelectorAll(".rail button");
const monitorPanel = document.querySelector(".monitor");
const statusTiles = document.querySelector(".tiles");
const slides = document.querySelector("#slides");
const reconnect = slides.querySelector("button");

reconnect.addEventListener("click", () => {
  slides.classList.remove("fault");
  slides.querySelector("strong").textContent = "Connected";
  const message = document.createElement("span");
  message.textContent = "Slides online";
  reconnect.replaceWith(message);
});

for (const view of views) {
  view.addEventListener("click", () => {
    if (view.getAttribute("aria-pressed") === "true") return;
    for (const button of views)
      button.setAttribute("aria-pressed", button === view);
    const screen = view.dataset.view;
    if (screen === "status") {
      slides.classList.add("fault");
      slides.querySelector("strong").textContent = "Offline";
      slides.querySelector("span")?.replaceWith(reconnect);
      monitorPanel.replaceChildren(statusTiles);
      return;
    }

    const frame = document.createElement("iframe");
    frame.className = "tv";
    frame.title = "Relay demo — " + view.textContent.trim();
    frame.src = "assets/rundown/" + screen + ".html";
    monitorPanel.replaceChildren(frame);
  });
}

// The switches illustrate a setup and never change a real installation.
const switches = document.querySelectorAll(".switches button");
const count = document.querySelector(".count");
for (const toggle of switches) {
  toggle.addEventListener("click", () => {
    toggle.setAttribute(
      "aria-checked",
      toggle.getAttribute("aria-checked") !== "true",
    );
    const enabled = document.querySelectorAll(
      '.switches [aria-checked="true"]',
    );
    count.textContent =
      enabled.length + " of " + switches.length + " modules on";
  });
}

if (
  "IntersectionObserver" in window &&
  !matchMedia("(prefers-reduced-motion: reduce)").matches
) {
  const observer = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      entry.target.classList.add("shown");
      observer.unobserve(entry.target);
    }
  });
  for (const block of document.querySelectorAll("section, footer")) {
    block.classList.add("reveal");
    observer.observe(block);
  }
}
