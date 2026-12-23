import { test } from "node:test";
import assert from "node:assert/strict";
import { agoLabel, createTimelineState, deriveTimelineView, editPeeks, follow, followMarks, keyAction, markerGap, pausedLabel, reduceTimeline } from "./transport-model.ts";
import type { Transport } from "./generated/protocol";

const at = (frame: number, over: Partial<Transport> = {}): Transport => ({
  clock: true,
  paused: false,
  paused_by: null,
  frame,
  recorded: [1, frame],
  generation: 0,
  seek: 0,
  extrapolate: false,
  revision: 0,
  ...over,
});

test("the core's clock drives the web timeline's playhead and window", () => {
  let state = follow(createTimelineState(), at(30));
  state = follow(state, at(31));
  const view = deriveTimelineView(state)!;
  assert.equal(view.selectedFrame, 31);
  assert.deepEqual(view.viewport, { lo: 1, hi: 31 });
  assert.equal(view.paused, false);
  // Paused, the window freezes while a step moves the playhead past it.
  state = follow(state, at(31, { paused: true }));
  state = follow(state, at(32, { paused: true }));
  assert.deepEqual(deriveTimelineView(state)!.viewport, { lo: 1, hi: 31 });
  assert.equal(deriveTimelineView(state)!.selectedFrame, 32);
});

test("a pause seen a few frames late freezes the window where the runtime stopped", () => {
  let state = follow(createTimelineState(), at(90));
  state = follow(state, at(91, { paused: true }));
  const view = deriveTimelineView(state)!;
  assert.deepEqual(view.viewport, { lo: 1, hi: 91 });
  assert.equal(view.playheadClippedAfter, false);
});

test("a seek shows at once and resolves when the core echoes its id", () => {
  let state = follow(createTimelineState(), at(100, { paused: true }));
  state = reduceTimeline(state, { type: "seek-requested", id: 4, frame: 40 });
  // An older clock does not move the playhead back.
  state = follow(state, at(100, { paused: true }));
  assert.equal(deriveTimelineView(state)!.selectedFrame, 40);
  // The core clamped it to 41 and says so with the page's id.
  state = follow(state, at(100, { paused: true, frame: 41, recorded: [41, 100], seek: 4 }));
  assert.equal(state.requestedSeekId, null);
  assert.equal(deriveTimelineView(state)!.selectedFrame, 41);
});

test("nothing recorded leaves no seekable rail", () => {
  let state = follow(createTimelineState(), at(0, { recorded: null }));
  assert.equal(deriveTimelineView(state), null);
  state = follow(state, at(5));
  state = follow(state, at(5, { recorded: null, paused: true }));
  assert.equal(state.recordingAvailable, false);
});

test("marks are the timeline's events, clustered in its window", () => {
  let state = follow(createTimelineState(), at(100));
  state = followMarks(state, [
    { id: 1, frame: 10, kind: "key-down", label: "W down" },
    { id: 2, frame: 10, kind: "key-up", label: "W up" },
    { id: 3, frame: 60, kind: "reload-ok", label: "hot reload" },
  ]);
  const markers = deriveTimelineView(state)!.eventMarkers;
  assert.deepEqual(
    markers.map((m) => [m.frame, m.category, m.count]),
    [
      [10, "input", 2],
      [60, "reload", 1],
    ],
  );
});

test("playhead keys seek as the web's do, and forward from the newest frame steps", () => {
  const view = deriveTimelineView(follow(createTimelineState(), at(50, { paused: true })))!;
  assert.deepEqual(keyAction(view, "ArrowLeft", false), { seek: 49 });
  assert.deepEqual(keyAction(view, "Home", false), { seek: 1 });
  assert.deepEqual(keyAction(view, "ArrowRight", false), { step: true });
  assert.equal(keyAction(view, "x", false), null);
  // A pause froze the window at 50 and steps recorded 51–52: forward walks
  // them without branching, then steps on from the newest.
  let stepped = follow(createTimelineState(), at(50));
  stepped = follow(stepped, at(50, { paused: true }));
  stepped = follow(stepped, at(50, { paused: true, recorded: [1, 52] }));
  assert.deepEqual(keyAction(deriveTimelineView(stepped), "ArrowRight", false), { past: 51 });
  stepped = follow(stepped, at(52, { paused: true, recorded: [1, 52] }));
  assert.deepEqual(keyAction(deriveTimelineView(stepped), "ArrowRight", false), { step: true });
  const earlier = deriveTimelineView(reduceTimeline(follow(createTimelineState(), at(50, { paused: true })), { type: "seek-requested", id: 1, frame: 20 }))!;
  assert.deepEqual(keyAction(earlier, "ArrowRight", true), { seek: 30 });
});

test("the switch is the model's preview, so the rail shows its window", () => {
  let state = follow(createTimelineState(), at(50, { paused: true }));
  assert.equal(deriveTimelineView(state)!.previewFrames, 0);
  state = follow(state, at(50, { paused: true, extrapolate: true }));
  assert.equal(deriveTimelineView(state)!.previewFrames, 120);
  state = follow(state, at(50, { paused: true }));
  assert.equal(deriveTimelineView(state)!.previewFrames, 0);
});

test("a paused bar says who paused it", () => {
  assert.equal(pausedLabel(at(5)), null);
  assert.equal(pausedLabel(at(5, { paused: true, paused_by: "agent" })), "Paused by the agent");
  assert.equal(pausedLabel(at(5, { paused: true, paused_by: "start" })), "Paused at start");
  assert.equal(
    pausedLabel(at(5, { paused: true, paused_by: "invariant" })),
    "Paused: invariant failed",
  );
  assert.equal(pausedLabel(at(5, { paused: true, paused_by: "user" })), "Paused");
  // A runtime that names nobody.
  assert.equal(pausedLabel(at(5, { paused: true })), "Paused");
});

test("an edit landing while paused with the switch off is peeked at", () => {
  const paused = at(50, { paused: true, revision: 2 });
  assert.equal(editPeeks(1, paused), true);
  assert.equal(editPeeks(2, paused), false, "no new edit");
  assert.equal(editPeeks(1, { ...paused, paused: false }), false, "playing shows it");
  assert.equal(editPeeks(1, { ...paused, extrapolate: true }), false, "already shown");
  assert.equal(editPeeks(5, at(0, { paused: true })), false, "a new session restarts the count");
});

test("how long ago the shown frame was", () => {
  assert.deepEqual([0, 1, 90, 600].map(agoLabel), ["Now", "0.1 s ago", "1.5 s ago", "10.0 s ago"]);
});

test("a mark's click area stops at its nearest neighbour", () => {
  const marks = [{ unit: 0.2 }, { unit: 0.25 }, { unit: 0.25 }, { unit: 0.9 }];
  assert.deepEqual(marks.map((_, i) => Number(markerGap(marks, i).toFixed(2))), [0.05, 0.05, 0.05, 0.65]);
  assert.equal(markerGap([{ unit: 0.5 }], 0), 1);
});
