// Keep the screen on while cooking, with the Screen Wake Lock API. The
// switch is hidden in the HTML and shown only where the API exists (it
// needs a secure context, so it stays hidden over plain HTTP).
(() => {
  const label = document.querySelector(".wake-lock");
  if (!label || !("wakeLock" in navigator)) return;
  label.hidden = false;
  const box = label.querySelector("input");
  let lock = null;
  // Only one request at a time, and the switch is checked again when it
  // resolves, so quick toggling can't leave a lock held with the switch off.
  let pending = false;
  const acquire = async () => {
    if (lock || pending) return;
    pending = true;
    try {
      const sentinel = await navigator.wakeLock.request("screen");
      if (!box.checked) {
        sentinel.release();
        return;
      }
      lock = sentinel;
      // A late release event from an older lock mustn't drop a newer one.
      sentinel.addEventListener("release", () => {
        if (lock === sentinel) lock = null;
      });
    } catch {
      box.checked = false;
    } finally {
      pending = false;
    }
  };
  const release = () => {
    const held = lock;
    lock = null;
    held?.release();
  };
  box.addEventListener("change", () => (box.checked ? acquire() : release()));
  // The lock is released when the tab is hidden; take it again on return.
  document.addEventListener("visibilitychange", () => {
    if (box.checked && !lock && document.visibilityState === "visible") acquire();
  });
})();

// The matching page: fit the panel to the window on desktop, follow the line
// loaded into it, and open it as a sheet on phones. htmx restores
// Back and Forward by swapping the whole body without running this again, so
// the listeners are on document and window, and the panel is looked up on
// each call.
(() => {
  if (!document.querySelector(".match-layout")) return;
  const desktop = matchMedia("(min-width: 1024px)");
  const panel = () => document.getElementById("match-panel");

  // On desktop the panel ends 1rem above the bottom of the window. Measured
  // from where it is, or where it sticks, so a panel pushed up at the end of
  // the page doesn't grow. At least 20rem, so the foot can't cover the list.
  const fit = () => {
    const element = panel();
    if (!element) return;
    if (!desktop.matches) {
      element.style.height = "";
      return;
    }
    const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
    const top = Math.max(
      element.getBoundingClientRect().top,
      parseFloat(getComputedStyle(element).top) || 0,
    );
    element.style.height = `${Math.max(innerHeight - top - rem, 20 * rem)}px`;
  };
  let queued = false;
  const queueFit = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      fit();
    });
  };
  addEventListener("resize", queueFit);
  addEventListener("scroll", queueFit, { passive: true });
  fit();

  document.addEventListener("htmx:after:swap", (event) => {
    fit();
    const element = panel();
    // Only a swap of the whole panel, not the results, amount or preview
    // inside it.
    if (!element || event.detail?.ctx?.target !== element) return;
    const body = element.querySelector(":scope > [data-line]");
    const saved = body?.hasAttribute("data-saved") ?? false;
    // The sheet closes after a save, so the updated list shows. Only a line
    // opens it: an error page has no close button.
    if (saved) element.classList.remove("open");
    else if (body) element.classList.add("open");
    // A 409 or an error page has no line: the list and focus stay.
    if (!body) return;
    const lines = document.querySelectorAll(".match-line-list [aria-current]");
    for (const line of lines) line.removeAttribute("aria-current");
    document
      .querySelector(`#match-line-${body.dataset.line} > a`)
      ?.setAttribute("aria-current", "true");
    // Only when a line was loaded, and not on phones, where the keyboard
    // would cover the sheet.
    const failed = body.querySelector("[aria-invalid], [role=alert], .form-errors");
    if (desktop.matches && !saved && !failed) {
      body.querySelector('input[type="search"]')?.focus({ preventScroll: true });
    }
  });
})();

// The foods page: when a food's panel is loaded, open it as a sheet on
// phones, mark the food's row, and keep the food in the search form, so
// live search and a plain search keep it picked. Delegated on document and
// looked up on each call, like the matching page, for Back and Forward.
(() => {
  if (!document.getElementById("food-panel")) return;

  document.addEventListener("htmx:after:swap", (event) => {
    const element = document.getElementById("food-panel");
    // Only a swap of the whole panel, not of the list or "Show more".
    if (!element || event.detail?.ctx?.target !== element) return;
    // An error page has no food: the sheet, the list and the form stay.
    const body = element.querySelector(":scope > [data-food]");
    if (!body) return;
    // `open` only shows on phones; on desktop the panel is always there.
    element.classList.add("open");
    // The panel scrolls on its own, and keeps its scroll position when its
    // content is swapped: start a new food at its name. After `open`: a
    // closed sheet is hidden and ignores the scroll position.
    element.scrollTop = 0;
    const food = body.dataset.food;
    const input = document.querySelector('.foods-search input[name="food"]');
    if (input) input.value = food;
    for (const row of document.querySelectorAll("#food-list [aria-current]")) {
      row.removeAttribute("aria-current");
    }
    document
      .querySelector(`#food-list a[hx-get="/foods/${food}/panel"]`)
      ?.setAttribute("aria-current", "true");
  });
})();

// Phone sheets: the close button or the backdrop closes any open sheet.
// Each page's script opens its own. Delegated on document, so it still works
// after htmx swaps the body on Back and Forward.
document.addEventListener("click", (event) => {
  const target = event.target;
  if (target instanceof Element && target.closest(".sheet-close, .sheet-backdrop")) {
    for (const sheet of document.querySelectorAll(".sheet.open")) sheet.classList.remove("open");
  }
});
