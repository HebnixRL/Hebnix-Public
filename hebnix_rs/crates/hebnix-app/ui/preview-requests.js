// Visible previews are host-owned. Remembering a request is not proof that
// the host accepted it: another cached page can replace the visible ID list.
(() => {
  let currentScope = "";
  let pending = null;
  function cancel() {
    if (pending) clearTimeout(pending.timer);
    pending = null;
  }
  function scope(key) {
    if (key === currentScope) return false;
    cancel();
    currentScope = key;
    return true;
  }
  function request(key, ids, acknowledged, send) {
    const signature = JSON.stringify([currentScope, key, ids]);
    const accepted = Array.isArray(acknowledged) && ids.length === acknowledged.length &&
      ids.every(id => acknowledged.includes(id));
    if (accepted) { cancel(); return; }
    if (pending?.signature === signature) {
      pending.send = send;
      return;
    }
    cancel();
    const job = { signature, send, timer: null };
    pending = job;
    const deliver = () => {
      if (pending !== job) return;
      job.send();
      // Retry only unacknowledged metadata requests, never image downloads.
      job.timer = setTimeout(deliver, 1000);
    };
    deliver();
  }
  window.hebnixPreviews = { scope, request };
  window.addEventListener("hebnix-content-hidden", cancel);
  window.addEventListener("hebnix-content-activated", () => { cancel(); currentScope = ""; });
})();
