import { test } from "node:test";
import assert from "node:assert/strict";
import type { AppState, Evidence, Moment, Task } from "./generated/protocol.ts";
import { momentPhrase, pathsNote, toReview } from "./paths-model.ts";

const task = (moment: Moment | null, state: Evidence["state"] | null) =>
  ({ moment, evidence: state && { tree: "t", state } }) as Task;
const taken: Moment = { kind: "taken", frame: 212, steps: 340 };

test("the moment names its frame and the inputs both paths replay", () => {
  assert.equal(momentPhrase(task(taken, null)), "frame 212, replaying the same 340 recorded input steps");
  assert.equal(momentPhrase(task({ kind: "taken", frame: 0, steps: 0 }, null)), "frame 0, with no recorded input");
  assert.equal(momentPhrase(task({ kind: "taken", frame: 1, steps: 1 }, null)), "frame 1, replaying the same 1 recorded input step");
  assert.equal(momentPhrase(task({ kind: "missing", reason: "x" }, null)), null);
  assert.equal(momentPhrase(task(null, null)), null);
});

test("the page says why there is no pair, and nothing when there is one or no code changed", () => {
  assert.equal(pathsNote(task(taken, null)), null);
  assert.equal(pathsNote(task(taken, { kind: "shown", before: "a", after: "b" })), null);
  assert.equal(pathsNote(task(taken, { kind: "taking" })), "Predicting the path before and after the change…");
  assert.equal(
    pathsNote(task(taken, { kind: "same" })),
    "The change moves nothing on the predicted path from frame 212, replaying the same 340 recorded input steps.",
  );
  assert.equal(
    pathsNote(task(taken, { kind: "withheld", reason: "the old code did not load" })),
    "No predicted path: the old code did not load.",
  );
});

test("the game reviews a waiting change: the chat's own, else one with pictures", () => {
  const shown: Evidence["state"] = { kind: "shown", before: "a", after: "b" };
  const waiting = (id: number, project = "a", state = shown, kind = "ready_for_review") =>
    ({ ...task(taken, state), id, project, status: { kind } }) as Task;
  const compared = (current: number | null, ...tasks: Task[]) =>
    toReview({ active: "a", current_task: { a: current }, tasks } as unknown as AppState)?.task.id ?? null;
  assert.equal(compared(null, waiting(1), waiting(2)), 1);
  assert.equal(compared(2, waiting(1), waiting(2)), 2);
  assert.equal(compared(3, waiting(1)), 1);
  const same: Evidence["state"] = { kind: "same" };
  assert.equal(compared(1, waiting(1, "b"), waiting(2, "a", same), waiting(3, "a", shown, "kept")), 2);
  assert.equal(compared(null, waiting(1, "a", same), waiting(2)), 2);
  assert.equal(compared(1, waiting(1, "a", same), waiting(2)), 1);
  assert.equal(compared(1, waiting(1, "b"), waiting(3, "a", shown, "kept")), null);
});
