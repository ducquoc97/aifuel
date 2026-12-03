import { test } from "node:test";
import assert from "node:assert/strict";
import { autoNote } from "./autoNote.ts";

const base = { enabled: true, threshold_remaining: 5, pool: null, last: null };
const id = (s: string) => s;

test("the note always says something so the line never appears or vanishes", () => {
  assert.equal(autoNote({ ...base, enabled: false }, 3, id, false), "Auto-switch off");
});

test("the note counts the pool, or every account when unrestricted", () => {
  assert.equal(autoNote(base, 3, id, false), "Auto-switch at 5% · 3 accounts");
  assert.equal(autoNote({ ...base, pool: ["a"] }, 3, id, false), "Auto-switch at 5% · 1 account");
});

test("the note reports exhaustion and tells providers that need it to restart", () => {
  const at = Date.now() / 1000;
  assert.match(autoNote({ ...base, last: { at, exhausted: true } }, 2, id, false), /All accounts out of quota/);
  const later = autoNote({ ...base, last: { at, exhausted: true, next_reset: at + 5580 } }, 2, id, false);
  assert.match(later, /out of quota · next reset in 1h 33m$/);
  const moved = autoNote({ ...base, last: { at, from: "a", to: "b" } }, 2, id, true);
  assert.match(moved, /Switched from a to b/);
  assert.match(moved, /Restart/);
});
