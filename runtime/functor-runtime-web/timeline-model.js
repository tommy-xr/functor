// Pure state and geometry for the web time-travel timeline. The DOM component
// dispatches semantic actions and renders the derived view; it never owns the
// timeline policy itself. Keeping this file browser-free makes the pause/seek /
// extrapolation invariants cheap to test under Node. The desktop app's
// transport bar draws the same timeline from this module too.

export const TIMELINE_FPS = 60;

// The bar's palette, shared by every surface that draws it: the played track
// and playhead (accent), extrapolation (future), and the three mark kinds.
export const TIMELINE_COLORS = Object.freeze({
  bg: "rgba(30, 24, 51, 0.92)",
  line: "#2b2542",
  text: "#e9e6f2",
  dim: "#9b94b3",
  accent: "#41d8e6",
  future: "#e858b8",
  input: "#ffd166",
  reload: "#b994ff",
  reloadError: "#ff6b7d",
});

// The transport buttons: glyph, tooltip, accessible name. The pause button
// names what a click does, so it reads ▶ "Play" while paused.
export function pauseButton(paused) {
  return paused
    ? { glyph: "▶", tip: "Play", label: "Play" }
    : { glyph: "⏸", tip: "Pause", label: "Pause" };
}

export const STEP_BUTTON = Object.freeze({
  glyph: "⏭",
  tip: "Step one frame",
  label: "Step one frame forward",
});
// The tip is just the name: 🔮 shows the past AND the future.
export const EXTRAPOLATE_BUTTON = Object.freeze({
  glyph: "🔮",
  tip: "Extrapolate",
  label: "Extrapolate — see past and future states",
});

// The peek: an accepted edit landing on a paused timeline with extrapolation
// off shows the extrapolation by itself for this long, then hands it back.
// Playing already shows the consequence, and enabled is already showing it.
export const PEEK_HOLD_MS = 1500;
export const reloadPeeks = (kind, paused, previewEnabled) =>
  kind === "reload-ok" && paused && !previewEnabled;

export const PREVIEW_SECONDS_MIN = 0.5;
export const PREVIEW_SECONDS_MAX = 5;
export const PREVIEW_RATE_MIN = 1;
export const PREVIEW_RATE_MAX = 30;

const clamp = (value, lo, hi) => Math.min(hi, Math.max(lo, value));
const finiteOr = (value, fallback) =>
  typeof value === "number" && Number.isFinite(value) ? value : fallback;

export function normalizePreviewConfig(next = {}, previous = { seconds: 2, rate: 5 }) {
  return {
    enabled: next.enabled ?? previous.enabled ?? false,
    seconds: clamp(
      finiteOr(next.seconds, previous.seconds),
      PREVIEW_SECONDS_MIN,
      PREVIEW_SECONDS_MAX
    ),
    rate: Math.round(
      clamp(finiteOr(next.rate, previous.rate), PREVIEW_RATE_MIN, PREVIEW_RATE_MAX)
    ),
  };
}

export function createTimelineState(preview = {}) {
  return {
    runtime: null,
    recordingAvailable: false,
    viewport: null,
    continuity: null,
    selectedFrame: null,
    requestedFrame: null,
    requestedSeekId: null,
    preview: normalizePreviewConfig(preview),
    events: [],
    hoveredEventId: null,
    selectedEventId: null,
  };
}

const validSnapshot = (snapshot) =>
  snapshot &&
  Number.isFinite(snapshot.frame) &&
  Number.isFinite(snapshot.lo) &&
  Number.isFinite(snapshot.hi) &&
  snapshot.hi >= snapshot.lo;

export function reduceTimeline(state, action) {
  switch (action.type) {
    case "runtime-published": {
      const snapshot = action.snapshot;
      if (!validSnapshot(snapshot)) return state;

      const runtime = {
        ...snapshot,
        generation: finiteOr(snapshot.generation, state.runtime?.generation ?? 0),
      };
      const recorded = { lo: runtime.lo, hi: runtime.hi };
      let viewport = state.viewport;
      let continuity = state.continuity;
      const generationChanged =
        state.runtime !== null && runtime.generation !== state.runtime.generation;

      if (!viewport) viewport = recorded;
      if (generationChanged) {
        // Keep the visual scale continuous while a new seekable generation
        // replaces the old one. As new frames arrive, the old-width window
        // advances normally and its unavailable striped prefix rolls away.
        continuity = {
          span: Math.max(viewport.hi - viewport.lo, recorded.hi - recorded.lo),
          anchorHi: viewport.hi,
        };
      }

      if (runtime.paused) {
        // Pause captures the viewport once: history, config and selection
        // updates cannot resize it. Only stepping past its end extends it, so
        // the new frames can be seen and dragged back to.
        if (runtime.frame > viewport.hi) viewport = { lo: viewport.lo, hi: runtime.frame };
      } else if (continuity) {
        const span = Math.max(continuity.span, recorded.hi - recorded.lo);
        const hi = Math.max(continuity.anchorHi, recorded.hi);
        viewport = { lo: hi - span, hi };
        // A middle branch may leave unavailable history on BOTH sides. Keep
        // the old visual span until the new recording covers the whole window;
        // clearing as soon as the prefix is covered collapses 0–200 to 0–76.
        if (recorded.lo <= viewport.lo && recorded.hi >= viewport.hi) {
          continuity = null;
          viewport = recorded;
        }
      } else {
        viewport = recorded;
      }

      const acknowledged =
        state.requestedFrame !== null && snapshot.frame === state.requestedFrame;
      const requestedFrame = acknowledged ? null : state.requestedFrame;
      const requestedSeekId = acknowledged ? null : state.requestedSeekId;
      const selectedFrame = requestedFrame ?? snapshot.frame;

      return {
        ...state,
        runtime,
        recordingAvailable: true,
        viewport,
        continuity,
        requestedFrame,
        requestedSeekId,
        selectedFrame,
      };
    }

    case "seek-requested": {
      if (
        !state.recordingAvailable ||
        !state.viewport ||
        !state.runtime ||
        !Number.isFinite(action.frame)
      ) {
        return state;
      }
      const lo = Math.max(state.viewport.lo, state.runtime.lo);
      const hi = Math.min(state.viewport.hi, state.runtime.hi);
      if (hi < lo) return state;
      const frame = Math.round(clamp(action.frame, lo, hi));
      return {
        ...state,
        selectedFrame: frame,
        requestedFrame: frame,
        requestedSeekId: action.id ?? null,
      };
    }

    case "seek-resolved":
      if (
        state.requestedSeekId === null ||
        action.id !== state.requestedSeekId
      ) {
        return state;
      }
      return {
        ...state,
        selectedFrame: finiteOr(action.frame, state.runtime?.frame ?? state.selectedFrame),
        requestedFrame: null,
        requestedSeekId: null,
      };

    case "recording-cleared":
      return state.runtime ? { ...state, recordingAvailable: false } : state;

    case "preview-changed":
      return {
        ...state,
        preview: normalizePreviewConfig(action.preview, state.preview),
      };

    case "events-published":
      return {
        ...state,
        events: Array.isArray(action.events) ? action.events : state.events,
      };

    case "event-hovered":
      return { ...state, hoveredEventId: action.id ?? null };

    case "event-selected":
      return { ...state, selectedEventId: action.id ?? null };

    case "preview-end-requested": {
      if (state.selectedFrame === null || !Number.isFinite(action.frame)) return state;
      const seconds = (action.frame - state.selectedFrame) / TIMELINE_FPS;
      return {
        ...state,
        preview: normalizePreviewConfig({ seconds }, state.preview),
      };
    }

    case "preview-delta-requested": {
      if (!Number.isFinite(action.frames)) return state;
      const seconds = state.preview.seconds + action.frames / TIMELINE_FPS;
      return {
        ...state,
        preview: normalizePreviewConfig({ seconds }, state.preview),
      };
    }

    default:
      return state;
  }
}

export function frameToUnit(frame, viewport) {
  if (!viewport || viewport.hi <= viewport.lo) return 0;
  return clamp((frame - viewport.lo) / (viewport.hi - viewport.lo), 0, 1);
}

export function unitToFrame(unit, viewport) {
  if (!viewport) return 0;
  return Math.round(viewport.lo + clamp(unit, 0, 1) * (viewport.hi - viewport.lo));
}

export function deriveTimelineView(state) {
  if (!state.runtime || !state.viewport || state.selectedFrame === null) return null;

  // The logical frame may lie outside a frozen paused viewport. Keep that
  // truth in labels/ARIA and clamp only its coordinate.
  const selectedFrame = Math.round(state.selectedFrame);
  const visibleSelectedFrame = clamp(selectedFrame, state.viewport.lo, state.viewport.hi);
  const previewFrames = state.preview.enabled
    ? Math.round(state.preview.seconds * TIMELINE_FPS)
    : 0;
  const previewEndFrame = selectedFrame + previewFrames;
  const visiblePreviewEndFrame = clamp(
    previewEndFrame,
    state.viewport.lo,
    state.viewport.hi
  );
  // The BACKWARD half of the same symmetric window (docs/time-travel.md T6e).
  // Its floor is where recorded history actually STARTS — the later of the
  // viewport's edge and the recorded range's `lo`, so the window stops at the
  // striped post-reload region instead of pretending to cover it. With no
  // recording available at all there is no past to show, so the floor collapses
  // onto the playhead and the whole window reads as clipped.
  const historyFloor = state.recordingAvailable
    ? clamp(Math.max(state.viewport.lo, state.runtime.lo), state.viewport.lo, state.viewport.hi)
    : selectedFrame;
  const backwardStartFrame = selectedFrame - previewFrames;
  const visibleBackwardStartFrame = clamp(backwardStartFrame, historyFloor, selectedFrame);
  const backwardClippedFrames = previewFrames
    ? Math.max(historyFloor - backwardStartFrame, 0)
    : 0;
  const eventMarkers = clusterTimelineEvents(state.events, state.viewport);
  const recordedStartFrame = state.recordingAvailable
    ? clamp(state.runtime.lo, state.viewport.lo, state.viewport.hi)
    : state.viewport.lo;
  const recordedEndFrame = state.recordingAvailable
    ? clamp(state.runtime.hi, state.viewport.lo, state.viewport.hi)
    : state.viewport.lo;
  const unavailableEndFrame = state.recordingAvailable
    ? clamp(state.runtime.lo, state.viewport.lo, state.viewport.hi)
    : state.viewport.hi;
  const unavailableAfterStartFrame =
    state.recordingAvailable && state.continuity
      ? clamp(state.runtime.hi, state.viewport.lo, state.viewport.hi)
      : state.viewport.hi;
  const activeEventId = state.hoveredEventId ?? state.selectedEventId;
  const activeEvent = eventMarkers.find((marker) => marker.id === activeEventId) ?? null;

  return {
    viewport: state.viewport,
    recorded: { lo: state.runtime.lo, hi: state.runtime.hi },
    recordingAvailable: state.recordingAvailable,
    recordedStartUnit: frameToUnit(recordedStartFrame, state.viewport),
    recordedEndUnit: frameToUnit(recordedEndFrame, state.viewport),
    unavailableEndUnit: frameToUnit(unavailableEndFrame, state.viewport),
    unavailableAfterStartUnit: frameToUnit(unavailableAfterStartFrame, state.viewport),
    hasUnavailableHistory:
      !state.recordingAvailable ||
      state.runtime.lo > state.viewport.lo ||
      (state.continuity !== null && state.runtime.hi < state.viewport.hi),
    paused: state.runtime.paused,
    selectedFrame,
    visibleSelectedFrame,
    requestedFrame: state.requestedFrame,
    playheadUnit: frameToUnit(selectedFrame, state.viewport),
    playheadClippedBefore: selectedFrame < state.viewport.lo,
    playheadClippedAfter: selectedFrame > state.viewport.hi,
    previewFrames,
    previewEndFrame,
    visiblePreviewEndFrame,
    previewEndUnit: frameToUnit(visiblePreviewEndFrame, state.viewport),
    previewClippedFrames: Math.max(previewEndFrame - state.viewport.hi, 0),
    // The backward side of the SAME window — one `seconds` drives both, so
    // `backwardFrames === previewFrames` by construction.
    backwardFrames: previewFrames,
    backwardStartFrame,
    visibleBackwardStartFrame,
    backwardStartUnit: frameToUnit(visibleBackwardStartFrame, state.viewport),
    backwardClippedFrames,
    eventMarkers,
    activeEvent,
    selectedEventId: state.selectedEventId,
    hoveredEventId: state.hoveredEventId,
  };
}

// The frame a key on the focused playhead seeks to, or null for a key it
// leaves alone: arrows ±1 (Shift ±10), PageUp/PageDown ±1 s, Home/End the
// recorded ends.
export function seekKeyTarget(view, key, shiftKey = false) {
  if (!view) return null;
  const steps = shiftKey ? 10 : 1;
  const targets = {
    ArrowLeft: view.selectedFrame - steps,
    ArrowDown: view.selectedFrame - steps,
    ArrowRight: view.selectedFrame + steps,
    ArrowUp: view.selectedFrame + steps,
    PageDown: view.selectedFrame - TIMELINE_FPS,
    PageUp: view.selectedFrame + TIMELINE_FPS,
    Home: view.recorded.lo,
    End: view.recorded.hi,
  };
  return key in targets ? targets[key] : null;
}

// A marker cluster's tooltip ("frame 12 · W down · 3 events") and accessible
// name ("frame 12, W down, 3 nearby events"): marks explain themselves, so
// the bar needs no legend.
export function markerDetail(marker) {
  const count = marker.count > 1 ? ` · ${marker.count} events` : "";
  return `frame ${marker.frame} · ${marker.labels[0]}${count}`;
}

export function markerLabel(marker) {
  const suffix = marker.count > 1 ? `, ${marker.count} nearby events` : "";
  return `frame ${marker.frame}, ${marker.labels[0]}${suffix}`;
}

// Rail ticks across `viewport`: one a second, heavier every fifth; past 50 s
// the step widens (5 s, then 30 s) so ticks stay apart. `x` is in the rail's
// 0–1000 viewBox.
export function timelineTicks(viewport) {
  const lo = viewport.lo;
  const span = Math.max(viewport.hi - lo, 1);
  const perSecond = TIMELINE_FPS;
  const step =
    span / perSecond <= 50 ? perSecond : span / perSecond <= 250 ? 5 * perSecond : 30 * perSecond;
  const ticks = [];
  for (let frame = Math.ceil(lo / step) * step; frame <= viewport.hi; frame += step) {
    ticks.push({ frame, major: frame % (5 * step) === 0, x: ((frame - lo) / span) * 1000 });
  }
  return ticks;
}

export function describeRecordedAvailability(view) {
  if (!view?.recordingAvailable) return "no recorded history is currently available";
  if (!view.hasUnavailableHistory) return "";
  return `recorded frames ${Math.round(view.recorded.lo)} to ${Math.round(view.recorded.hi)}; striped history outside that range is unavailable`;
}

export function clusterTimelineEvents(events, viewport, bucketCount = 250) {
  if (!viewport || viewport.hi < viewport.lo) return [];
  const buckets = new Map();
  for (const event of events) {
    if (!event || !Number.isFinite(event.frame)) continue;
    if (event.frame < viewport.lo || event.frame > viewport.hi) continue;
    const category = String(event.kind).startsWith("reload") ? "reload" : "input";
    const unit = frameToUnit(event.frame, viewport);
    const bucket = Math.round(unit * bucketCount);
    const key = `${category}:${bucket}`;
    const existing = buckets.get(key);
    if (existing) {
      existing.count += 1;
      existing.lastFrame = event.frame;
      existing.labels.push(event.label);
    } else {
      buckets.set(key, {
        id: event.id,
        frame: event.frame,
        lastFrame: event.frame,
        kind: event.kind,
        category,
        count: 1,
        labels: [event.label],
        unit,
      });
    }
  }
  return [...buckets.values()].sort((a, b) => a.frame - b.frame);
}
