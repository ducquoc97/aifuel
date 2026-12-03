import { test } from "node:test";
import assert from "node:assert/strict";
import { matchesModel } from "./modelSearch.ts";

test("separators in the query match separators in the id", () => {
  assert.ok(matchesModel("claude 5.2", "claude/claude-fable-5.2"));
  assert.ok(matchesModel("fable_5-2", "claude/claude-fable-5.2"));
  assert.ok(matchesModel("CLAUDE", "claude/x", "Fable"));
});

test("a dotted version stays together", () => {
  assert.ok(matchesModel("claude 5.2", "claude/claude-fable-5-2"));
  assert.ok(!matchesModel("claude 5.2", "claude/claude-opus-4-1"));
});

test("every token must appear", () => {
  assert.ok(!matchesModel("claude gpt", "claude/claude-fable-5.2"));
  assert.ok(matchesModel("fable", "claude/x", "Claude Fable"));
});
