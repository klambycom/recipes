// Keep the screen on while cooking, with the Screen Wake Lock API. The
// switch is hidden in the HTML and shown only where the API exists (it
// needs a secure context, so it stays hidden over plain HTTP).
(() => {
  const label = document.querySelector(".wake-lock");
  if (!label || !("wakeLock" in navigator)) return;
  label.hidden = false;
  const box = label.querySelector("input");
  let lock = null;
  const acquire = async () => {
    try {
      lock = await navigator.wakeLock.request("screen");
      lock.addEventListener("release", () => {
        lock = null;
      });
    } catch {
      box.checked = false;
    }
  };
  box.addEventListener("change", () => (box.checked ? acquire() : lock?.release()));
  // The lock is released when the tab is hidden; take it again on return.
  document.addEventListener("visibilitychange", () => {
    if (box.checked && !lock && document.visibilityState === "visible") acquire();
  });
})();
