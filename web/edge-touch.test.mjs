import test from 'node:test';
import assert from 'node:assert/strict';
import { activeEdgeBus, createEdgeTouch } from './edge-touch.mjs';

test('Live state requires a usable bus after confirmation', () => {
  const ready = { enabled: true, ready: true, testing: false, signal: true, bus: 'USB HID', error: '' };
  assert.equal(activeEdgeBus(ready), 'USB HID');
  for (const change of [{ enabled: false }, { ready: false }, { shielded: true }, { testing: true },
    { signal: false }, { bus: '' }, { bus: 1 }, { error: 'Input Monitoring required' }]) {
    assert.equal(activeEdgeBus({ ...ready, ...change }), undefined);
  }
  assert.equal(activeEdgeBus(), undefined);
});

function control(action, gesture = false) {
  return {
    dataset: { edgeAction: action },
    closest(selector) {
      if (selector === '[data-edge-action]') return this;
      return this.disabled ? this : null;
    },
    hasAttribute: name => name === 'data-edge-gesture' && gesture,
    click: () => assert.fail('Unexpected synthetic click')
  };
}

function fixture(pinnedVisible) {
  const button = control('tyres'), map = control('map', true);
  const view = Object.assign(new EventTarget(), {
    document: new EventTarget(), innerWidth: 1280, innerHeight: 360, devicePixelRatio: 2
  });
  const hit = (x, y) => x < 0 || y < 0 || x >= 1280 || y >= 360 ? null :
    x < 640 ? { closest: selector => button.closest(selector) } : map;
  view.document.elementFromPoint = hit;
  const actions = [], gestures = [], previews = [];
  const touch = createEdgeTouch({
    view, pinnedVisible, onAction: e => actions.push(e), onGesture: e => gestures.push(e),
    onPreview: e => previews.push(e)
  });
  const status = changes => touch.handle('edge', {
    enabled: true, ready: true, testing: false, signal: true, bus: '2-4', error: '', ...changes
  });
  const send = (type, x = 0.25, id = 65537, y = 0.5, name = 'native_touch') =>
    touch.handle(name, { type, id, x, y });
  return { button, map, view, actions, gestures, previews, touch, status, send };
}

test('a visible native pin accepts input through focus changes, pagehide still cancels', () => {
  let pinned = true;
  const { view, actions, status, send } = fixture(() => pinned);
  status();
  send('down');
  view.document.hidden = true;
  view.document.dispatchEvent(new Event('visibilitychange'));
  send('up');
  assert.equal(actions.length, 1);
  send('down');
  view.dispatchEvent(new Event('pagehide'));
  send('up');
  pinned = false;
  send('down');
  send('up');
  assert.equal(actions.length, 1);
});

test('buttons fire once on release, in viewport CSS pixels, through a child element', () => {
  const { status, send, actions, button } = fixture();
  status();
  send('down');
  assert.equal(actions.length, 0);
  send('up');
  send('up');
  assert.deepEqual(actions, [{ action: 'tyres', target: button, type: 'up',
    id: 65537, x: 0.25, y: 0.5, clientX: 320, clientY: 180 }]);
});

test('changing the control, leaving it or disabling it invalidates the original press', () => {
  const { status, send, actions, gestures, button, view } = fixture();
  status();
  send('down');
  send('move', 0.75);
  send('up');
  send('down');
  button.dataset.edgeAction = 'fuel';
  send('up');
  send('down');
  button.disabled = true;
  send('up');
  button.disabled = false;
  send('down');
  view.document.elementFromPoint = () => control('fuel');
  send('up');
  assert.deepEqual([actions, gestures], [[], []]);
});

test('two independent map contacts include the last pixel and cancel on crossing to a button', () => {
  const { status, send, gestures, actions, map } = fixture();
  status();
  send('down', 1, 65537, 1);
  send('down', 0.7, 65538);
  send('move', 0.9);
  send('up', 0.75, 65538);
  send('up', 0.2);
  assert.deepEqual(gestures.map(e => [e.type, e.id]), [
    ['down', 65537], ['down', 65538], ['move', 65537], ['up', 65538], ['cancel', 65537]
  ]);
  assert.ok(gestures.every(e => e.target === map && e.action === 'map'));
  assert.ok(gestures[0].clientX < 1280 && gestures[0].clientY < 360);
  assert.equal(actions.length, 0);
});

test('preview-only and paired preview/native streams never activate controls', () => {
  const { status, send, touch, actions, gestures, previews } = fixture();
  send('down');
  send('up');
  status({ testing: true });
  send('down');
  send('up');
  status();
  for (const type of ['down', 'up']) {
    send(type, 0.25, 65537, 0.5, 'edge_preview');
    send(type);
  }
  touch.setContext({ preview: true });
  send('down', 0.8);
  send('up', 0.8);
  assert.deepEqual(previews.map(e => e.type), ['down', 'up']);
  assert.deepEqual([actions, gestures], [[], []]);
});

test('layout and session changes cancel active touches, unchanged state preserves them', () => {
  const { touch, status, send, actions, gestures } = fixture();
  status();
  touch.setContext({ session: 1, layout: 'race' });
  send('down');
  touch.setContext({ session: 1, layout: 'race' });
  status({ touches: 1 });
  send('up');
  send('down');
  touch.setContext({ session: 1, layout: 'tune' });
  send('up');
  send('down', 0.6);
  touch.setContext({ session: 2, layout: 'tune' });
  send('up', 0.6);
  assert.equal(actions.length, 1);
  assert.deepEqual(gestures.map(e => e.type), ['down', 'cancel']);
});

test('lost signal, changed bus, error and disabled states discard held controls', () => {
  const { status, send, actions } = fixture();
  for (const state of [{ ready: false }, { signal: false }, { shielded: true }, { bus: '3-4' },
    { error: 'failed' }, { enabled: false }, { testing: true }]) {
    status();
    send('down');
    status(state);
    status();
    send('up');
  }
  assert.deepEqual(actions, []);
});

test('bad samples, explicit cancel, repeated down and resize cannot complete a tap', () => {
  const { status, send, view, actions } = fixture();
  status();
  for (const x of [NaN, Infinity, -0.1, 1.2, null]) {
    send('down');
    send('move', x);
    send('up');
  }
  for (const type of ['cancel', 'down', 'invalid']) {
    send('down');
    send(type);
    send('up');
  }
  send('down');
  view.dispatchEvent(new Event('resize'));
  send('up');
  assert.deepEqual(actions, []);
});

test('dispose and hidden pages cancel gestures and suppress input', () => {
  const { status, send, view, touch, gestures, actions } = fixture();
  status();
  send('down', 0.8);
  view.document.hidden = true;
  view.document.dispatchEvent(new Event('visibilitychange'));
  send('down');
  send('up');
  view.document.hidden = false;
  send('down', 0.8);
  touch.dispose();
  send('down');
  send('up');
  assert.deepEqual(gestures.map(e => e.type), ['down', 'cancel', 'down', 'cancel']);
  assert.deepEqual(actions, []);
});
