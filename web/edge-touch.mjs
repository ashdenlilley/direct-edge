// The bus in use, or undefined while touch isn't live. Use it for the live dot
// too, so it always agrees with delivery. An app can send shielded: true while
// something covers its window. Touch then pauses, but the app keeps the Edge.
export function activeEdgeBus(data) {
  return data?.enabled && data.ready && data.signal && !data.shielded && !data.testing &&
    !data.error && typeof data.bus === 'string' && data.bus || undefined;
}

// Forward the Rust Input event name and payload to handle(). This module calls
// application functions only. It never synthesises DOM or operating system input.
// Set context before changing pages, layouts, sessions or the settings panel.
// pinnedVisible may return true while the app knows its window is still on the
// Edge. Touch then keeps working if the browser marks the page as hidden.
// Example markup: <button data-edge-action="tyres">Tyres</button>
//                 <canvas data-edge-action="map" data-edge-gesture></canvas>
export function createEdgeTouch({
  onAction, onGesture = () => {}, onPreview = () => {}, view = window,
  pinnedVisible = () => false
}) {
  const contacts = new Map();
  const previews = new Set();
  const doc = view.document;
  let session, layout, preview = false, bus, disposed = false;

  function cancel(id) {
    const last = contacts.get(id);
    contacts.delete(id);
    if (last?.gesture) onGesture({ ...last.point, type: 'cancel' });
  }

  function reset() {
    for (const id of [...contacts.keys()]) cancel(id);
    previews.clear();
  }

  function setContext(next) {
    const testing = Boolean(next.preview);
    if (session !== next.session || layout !== next.layout || preview !== testing) {
      session = next.session;
      layout = next.layout;
      preview = testing;
      reset();
    }
  }

  function handle(name, data) {
    if (disposed) return;
    if (name === 'edge') {
      // A connection alone is insufficient. Ignore test contacts and stale
      // releases after disconnects, errors or a change of controller.
      const next = activeEdgeBus(data);
      if (next !== bus) {
        bus = next;
        reset();
      }
      return;
    }
    if (name !== 'native_touch' && name !== 'edge_preview') return;
    const { type, id, x, y } = data ?? {};
    if (!Number.isSafeInteger(id) || id < 0) return;
    const width = view.innerWidth, height = view.innerHeight;
    if (!['down', 'move', 'up', 'cancel'].includes(type) ||
        !Number.isFinite(x) || x < 0 || x > 1 || !Number.isFinite(y) || y < 0 || y > 1 ||
        !(width > 0 && height > 0) || (doc.hidden && !pinnedVisible())) {
      cancel(id);
      return;
    }
    // elementFromPoint uses viewport CSS pixels, excluding the far edges.
    const point = { type, id, x, y, clientX: Math.min(x * width, width - 0.001),
      clientY: Math.min(y * height, height - 0.001) };
    if (name === 'edge_preview') {
      // An enabled Rust Input can also emit native_touch for this same contact
      // while its diagnostics panel is open. Never activate the page beneath.
      cancel(id);
      if (type === 'up' || type === 'cancel') previews.delete(id);
      else previews.add(id);
      onPreview(point);
      return;
    }
    if (!bus || preview || previews.has(id) || type === 'cancel') {
      cancel(id);
      return;
    }
    const hit = doc.elementFromPoint(point.clientX, point.clientY);
    const target = hit?.closest('[data-edge-action]');
    const action = target?.dataset.edgeAction;
    if (!action || target.closest(':disabled, [aria-disabled="true"], [inert], [hidden]')) {
      cancel(id);
      return;
    }
    const gesture = target.hasAttribute('data-edge-gesture');
    const start = contacts.get(id);
    if (type === 'down' ? start : !start || start.point.target !== target ||
        start.point.action !== action || start.gesture !== gesture) {
      cancel(id);
      return;
    }
    const event = { ...point, target, action };
    if (type === 'up') contacts.delete(id);
    else contacts.set(id, { point: event, gesture });
    if (gesture) onGesture(event);
    else if (type === 'up') onAction(event);
  }

  view.addEventListener('resize', reset);
  view.addEventListener('pagehide', reset);
  function visibilityChanged() {
    if (!pinnedVisible()) reset();
  }
  doc.addEventListener('visibilitychange', visibilityChanged);
  function dispose() {
    disposed = true;
    view.removeEventListener('resize', reset);
    view.removeEventListener('pagehide', reset);
    doc.removeEventListener('visibilitychange', visibilityChanged);
    reset();
  }
  return { handle, setContext, reset, dispose };
}
