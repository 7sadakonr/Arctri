// The transport of an end-to-end test page (see bridge.rs). Calls leave in one queue, so they arrive in the order made;
// their answers come back on the same stream as events and output.
(() => {
  const token = new URLSearchParams(location.search).get('token');
  const headers = { 'x-arctri-token': token };
  const waiting = new Map();
  let queue = [];
  let sending = false;
  let nextId = 1;

  async function pump() {
    if (sending) return;
    sending = true;
    while (queue.length) {
      const batch = queue;
      queue = [];
      await fetch('/__ipc', { method: 'POST', headers, body: JSON.stringify(batch) });
    }
    sending = false;
  }

  function call(channel, payload) {
    const id = nextId++;
    const answer = new Promise((resolve, reject) => waiting.set(id, { resolve, reject }));
    queue.push({ id, channel, payload: payload ?? null });
    void pump();
    return answer;
  }

  function deliver(frame, onFrame) {
    if (frame.r !== undefined) {
      const w = waiting.get(frame.r);
      waiting.delete(frame.r);
      if ('err' in frame) w?.reject(frame.err);
      else w?.resolve(frame.ok);
    } else if (frame.d !== undefined) {
      onFrame(Uint8Array.from(atob(frame.d), (c) => c.charCodeAt(0)).buffer);
    } else onFrame(frame);
  }

  async function poll(onFrame) {
    for (;;) {
      const response = await fetch('/__events', { headers });
      if (!response.ok) return;
      for (const frame of await response.json()) deliver(frame, onFrame);
    }
  }

  window.__ARCTRI_TRANSPORT__ = {
    call,
    connect(onFrame) {
      void poll(onFrame);
    }
  };
})();
