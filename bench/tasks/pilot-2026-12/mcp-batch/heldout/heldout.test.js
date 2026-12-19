'use strict';
// Held-out acceptance tests for batch support and id validation (never shown to the agents).
const test = require('node:test');
const assert = require('node:assert');
const { validateJsonRpcFrame, FrameValidationError } = require('../index');

const req = (extra = {}) => ({ jsonrpc: '2.0', id: 1, method: 'tools/call', ...extra });
const code = (fn) => {
  try { fn(); } catch (e) { assert.ok(e instanceof FrameValidationError, `not a FrameValidationError: ${e}`); return e; }
  assert.fail('did not throw');
};
const nest = (n) => { let v = {}; for (let i = 0; i < n; i++) v = { a: v }; return v; };

test('a batch is accepted only with allowBatch', () => {
  const raw = JSON.stringify([req(), req({ id: 2 })]);
  assert.strictEqual(code(() => validateJsonRpcFrame(raw)).code, -32600);
  assert.strictEqual(code(() => validateJsonRpcFrame(raw, { allowBatch: false })).code, -32600);
  const out = validateJsonRpcFrame(raw, { allowBatch: true });
  assert.ok(Array.isArray(out));
  assert.deepStrictEqual(out.map((r) => r.id), [1, 2]);
});

test('a Buffer and an already-parsed array are batches too', () => {
  const arr = [req(), req({ id: 'x' })];
  assert.strictEqual(validateJsonRpcFrame(Buffer.from(JSON.stringify(arr)), { allowBatch: true }).length, 2);
  assert.strictEqual(validateJsonRpcFrame(arr, { allowBatch: true }).length, 2);
});

test('an empty batch is invalid', () => {
  assert.strictEqual(code(() => validateJsonRpcFrame('[]', { allowBatch: true })).code, -32600);
});

test('each element is validated and named by its index', () => {
  const bad = JSON.stringify([req(), req(), { jsonrpc: '1.0', method: 'x' }]);
  const e = code(() => validateJsonRpcFrame(bad, { allowBatch: true }));
  assert.strictEqual(e.code, -32600);
  assert.match(e.message, /2/);
  assert.strictEqual(code(() => validateJsonRpcFrame(JSON.stringify([req(), 5]), { allowBatch: true })).code, -32600);
  assert.strictEqual(code(() => validateJsonRpcFrame(JSON.stringify([req({ method: 7 })]), { allowBatch: true })).code, -32600);
});

test('forbidden keys inside an element are rejected with -32602', () => {
  const bad = '[{"jsonrpc":"2.0","method":"m","params":{"__proto__":{"x":1}}}]';
  assert.strictEqual(code(() => validateJsonRpcFrame(bad, { allowBatch: true })).code, -32602);
});

test('depth is counted from each element', () => {
  // a single frame whose params nest to exactly the limit passes; the same frame as a batch element passes too
  const ok = req({ params: nest(2) });   // root(0) -> params(1) -> a(2) -> {}(3)
  validateJsonRpcFrame(JSON.stringify(ok), { maxDepth: 3 });
  validateJsonRpcFrame(JSON.stringify([ok]), { maxDepth: 3, allowBatch: true });
  const deep = req({ params: nest(3) });
  assert.strictEqual(code(() => validateJsonRpcFrame(JSON.stringify(deep), { maxDepth: 3 })).code, -32602);
  assert.strictEqual(code(() => validateJsonRpcFrame(JSON.stringify([deep]), { maxDepth: 3, allowBatch: true })).code, -32602);
});

test('the byte limit applies to the whole batch', () => {
  const raw = JSON.stringify([req(), req(), req()]);
  const one = Buffer.byteLength(JSON.stringify(req()));
  assert.strictEqual(code(() => validateJsonRpcFrame(raw, { allowBatch: true, maxFrameBytes: one * 2 })).code, -32600);
  assert.strictEqual(validateJsonRpcFrame(raw, { allowBatch: true, maxFrameBytes: raw.length }).length, 3);
});

test('id must be a string, a number or null when present', () => {
  for (const id of ['abc', 0, 7.5, null]) {
    assert.deepStrictEqual(validateJsonRpcFrame(JSON.stringify(req({ id }))).id, id);
  }
  const note = { jsonrpc: '2.0', method: 'notify' };
  assert.strictEqual(validateJsonRpcFrame(JSON.stringify(note)).method, 'notify');
  for (const id of [{}, [1], true, false]) {
    assert.strictEqual(code(() => validateJsonRpcFrame(JSON.stringify(req({ id })))).code, -32600, JSON.stringify(id));
    assert.strictEqual(code(() => validateJsonRpcFrame(JSON.stringify([req({ id })]), { allowBatch: true })).code, -32600);
  }
});

test('existing behaviour is unchanged', () => {
  assert.strictEqual(code(() => validateJsonRpcFrame('')).code, -32700);
  assert.strictEqual(code(() => validateJsonRpcFrame('{nope')).code, -32700);
  assert.strictEqual(code(() => validateJsonRpcFrame('{"jsonrpc":"1.0"}')).code, -32600);
  assert.strictEqual(code(() => validateJsonRpcFrame('"str"')).code, -32600);
  assert.strictEqual(validateJsonRpcFrame(JSON.stringify(req())).method, 'tools/call');
});
