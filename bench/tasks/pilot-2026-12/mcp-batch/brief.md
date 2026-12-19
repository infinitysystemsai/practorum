Add JSON-RPC 2.0 batch support and `id` validation to `validateJsonRpcFrame` in mcp-schema-guard.

- New option `allowBatch` (boolean, default `false`). When it is true and the frame (string, Buffer, or already-parsed value) is a JSON array, the frame is a batch:
  - an empty array throws `FrameValidationError` with code -32600;
  - every element is validated exactly like a single (non-batch) frame: it must be an object with `jsonrpc` equal to "2.0", a string `method` when present, a valid `id` (below), no forbidden keys, and the nesting-depth limit counted from that element as if it were a frame of its own (an element is depth 0, as the root object of a single frame is);
  - the first invalid element makes the whole call throw `FrameValidationError` with that element's error code; the message names the element's index (for example "batch element 2: ...");
  - the byte-length limit (`maxFrameBytes`) applies to the whole batch frame, once;
  - on success the parsed array is returned.
- When `allowBatch` is false or missing, an array frame is still rejected with code -32600, as today.
- `id` validation for single frames and batch elements: when the `id` member is present it must be a string, a number, or `null`; anything else (object, array, boolean) throws `FrameValidationError` with code -32600. A missing `id` (a notification) stays valid.
- All existing behaviour stays the same (empty frame, size limit, malformed JSON, version tag, method type, forbidden keys, depth limit, error codes).
- Update `index.d.ts` (`allowBatch?: boolean` in `ValidationOptions`; the return type may also be an array), add tests to `test.js` (`npm test` runs `node test.js`), and document the option in the README.
