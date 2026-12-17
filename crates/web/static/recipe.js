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
