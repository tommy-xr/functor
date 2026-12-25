import { createContext, useContext, useEffect, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import type { Mark, Transport, TransportCall } from "./generated/protocol";
import { Icon } from "./Icon";
import type { Send } from "./socket";
import {
  PEEK_HOLD_MS,
  STEP_BUTTON,
  TIMELINE_COLORS,
  agoLabel,
  createTimelineState,
  deriveTimelineView,
  editPeeks,
  follow,
  pausedLabel,
  followMarks,
  keyAction,
  markerDetail,
  markerGap,
  markerLabel,
  pauseButton,
  reduceTimeline,
  unitToFrame,
  type TimelineState,
  type TimelineView,
} from "./transport-model";

/** The active session's clock and marks (`ServerMsg::Transport`, `Marks`). */
export const TransportContext = createContext<{ transport: Transport | null; marks: Mark[] }>({
  transport: null,
  marks: [],
});

export const useTransport = () => useContext(TransportContext);

// The web scrubber's meanings of colour, as CSS variables for styles.css (`.transport`).
const COLORS = {
  "--tl-accent": TIMELINE_COLORS.accent,
  "--tl-future": TIMELINE_COLORS.future,
  "--tl-input": TIMELINE_COLORS.input,
  "--tl-reload": TIMELINE_COLORS.reload,
  "--tl-reload-error": TIMELINE_COLORS.reloadError,
} as CSSProperties;

/**
 * The game view's transport (D13): pause, step, the timeline and Look ahead
 * (the web scrubber's Extrapolate, D38), on the web scrubber's own timeline
 * model against the native session. `compact` is the mini view's density: no frame count.
 * While it shows, the core polls the session often and reads its marks.
 * `extrapolates`: the session draws frames, so it can draw the path.
 */
export function TransportBar({
  transport,
  marks,
  online,
  send,
  compact,
  extrapolates,
  hideExtrapolate = false,
}: {
  transport: Transport;
  marks: Mark[];
  online: boolean;
  send: Send;
  compact: boolean;
  extrapolates: boolean;
  /** The session can never draw it (a headset): no switch at all. */
  hideExtrapolate?: boolean;
}) {
  const [timeline, dispatch] = useTimeline();
  const rail = useRef<HTMLDivElement>(null);
  // Seek ids echo back from the core to every page: start each page's apart.
  const nextSeek = useRef(Date.now() * 1000);
  const [hovered, setHovered] = useState<number | null>(null);

  useEffect(() => {
    if (!online) return;
    send({ type: "watch_transport", on: true });
    return () => void send({ type: "watch_transport", on: false });
  }, [online, send]);
  useEffect(() => void dispatch((s) => follow(s, transport)), [transport]);
  useEffect(() => void dispatch((s) => followMarks(s, marks)), [marks]);
  useEffect(() => void dispatch((s) => reduceTimeline(s, { type: "event-hovered", id: hovered })), [hovered]);

  const view = deriveTimelineView(timeline.current);
  const call = (call: TransportCall) => online && send({ type: "transport", call });
  const peek = usePeek(transport, extrapolates && online ? call : null);
  // Shown at once by the model; the core is asked for the frame it settled on.
  const seek = (frame: number) => {
    if (!online) return;
    const id = nextSeek.current++;
    const next = dispatch((s) => reduceTimeline(s, { type: "seek-requested", id, frame }));
    if (next.requestedSeekId === id) call({ type: "seek", frame: next.requestedFrame!, id });
  };
  const frameAt = (e: PointerEvent) => {
    const box = rail.current!.getBoundingClientRect();
    return unitToFrame(box.width > 0 ? (e.clientX - box.left) / box.width : 0, view!.viewport);
  };
  const drag = {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button !== 0 || !view || !online) return;
      e.preventDefault();
      e.currentTarget.setPointerCapture(e.pointerId);
      seek(frameAt(e));
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      if (view && e.currentTarget.hasPointerCapture(e.pointerId)) seek(frameAt(e));
    },
  };
  const pause = pauseButton(transport.paused);
  const paused = pausedLabel(transport);
  const pct = (unit: number) => `${unit * 100}%`;
  /** A stretch of the rail. */
  const span = (from: number, to: number) => ({ left: pct(from), width: pct(Math.max(to - from, 0)) });
  const active = view?.activeEvent ?? null;
  const ago = view?.recordingAvailable ? agoLabel(view.recorded.hi - view.selectedFrame) : "";
  return (
    <div className={`transport${compact ? " transport-compact" : ""}`} role="group" aria-label="Transport" style={COLORS}>
      <button
        type="button"
        className="transport-button"
        data-tip={pause.tip}
        aria-label={pause.label}
        disabled={!online}
        onClick={() => call({ type: transport.paused ? "resume" : "pause" })}
      >
        <Icon name={transport.paused ? "play" : "pause"} />
      </button>
      <button
        type="button"
        className="transport-button"
        data-tip={STEP_BUTTON.tip}
        aria-label={STEP_BUTTON.label}
        disabled={!online}
        onClick={() => call({ type: "step" })}
      >
        <Icon name="step" />
      </button>
      {paused && !compact && (
        <span className="transport-paused" role="status" title={paused} data-testid="transport-paused">
          {paused}
        </span>
      )}
      {!compact && (
        <span className="transport-clock" data-testid="transport-clock">
          {ago}
        </span>
      )}
      <div ref={rail} className="transport-rail" title={view ? "Drag to seek" : undefined} {...drag}>
        <span className="transport-track" />
        {view && (
          <>
            {view.hasUnavailableHistory && (
              <>
                <span className="transport-unavailable" style={span(0, view.unavailableEndUnit)} />
                <span className="transport-unavailable" style={span(view.unavailableAfterStartUnit, 1)} />
              </>
            )}
            <span className="transport-recorded" style={span(view.recordedStartUnit, view.recordedEndUnit)} />
            {view.previewFrames > 0 && (
              <>
                <span className="transport-past" style={span(view.backwardStartUnit, view.playheadUnit)} />
                <span className="transport-future" style={span(view.playheadUnit, view.previewEndUnit)} />
              </>
            )}
            {view.recordingAvailable && <span className="transport-newest" style={{ left: pct(view.recordedEndUnit) }} />}
            <div role="group" aria-label="Recorded events">
              {view.eventMarkers.map((m, i, all) => (
                <button
                  key={m.id}
                  type="button"
                  className={`transport-mark ${m.category}${m.kind === "reload-error" ? " reload-error" : ""}${m.id === active?.id ? " active" : ""}`}
                  aria-label={markerLabel(m)}
                  // No wider than the gap to its neighbours, so a click lands on its own dot.
                  style={{ left: pct(m.unit), maxWidth: pct(markerGap(all, i)) }}
                  onMouseEnter={() => setHovered(m.id)}
                  onMouseLeave={() => setHovered(null)}
                  onFocus={() => setHovered(m.id)}
                  onBlur={() => setHovered(null)}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={() => seek(m.frame)}
                />
              ))}
            </div>
          </>
        )}
        {view && (
          <button
            type="button"
            className={`transport-playhead${view.playheadClippedBefore || view.playheadClippedAfter ? " outside" : ""}`}
            role="slider"
            aria-label="Selected frame"
            aria-orientation="horizontal"
            aria-valuemin={view.recorded.lo}
            aria-valuemax={Math.max(view.recorded.hi, view.selectedFrame)}
            aria-valuenow={view.selectedFrame}
            aria-valuetext={[ago, `frame ${view.selectedFrame}`].filter(Boolean).join(", ")}
            disabled={!online}
            style={{ left: pct(view.playheadUnit) }}
            onKeyDown={(e) => {
              const action = keyAction(view, e.key, e.shiftKey);
              if (!action) return;
              e.preventDefault();
              if ("step" in action) call({ type: "step" });
              else if ("past" in action) call({ type: "seek", frame: action.past, id: nextSeek.current++ });
              else seek(action.seek);
            }}
            {...drag}
          />
        )}
        {active && (
          <span className="transport-detail" role="status" style={{ left: pct(Math.min(0.95, Math.max(0.05, active.unit))) }}>
            {markerDetail(active)}
          </span>
        )}
        {!compact && (
          <span className="transport-frame" data-testid="transport-frame">
            {view ? frameLabel(view) : transport.frame}
          </span>
        )}
      </div>
      {!hideExtrapolate && <button
        type="button"
        className={`transport-button transport-extrapolate${transport.extrapolate ? " on" : ""}${peek.peeking ? " peeking" : ""}`}
        data-tip="Draw where things were and where they are going"
        aria-label="Look ahead"
        aria-pressed={transport.extrapolate}
        disabled={!online || !extrapolates}
        onClick={() => {
          // Pressed during a peek, it stays: the switch turns on.
          peek.cancel();
          call({ type: "extrapolate", on: !transport.extrapolate });
        }}
      >
        <Icon name="look-ahead" />
        {!compact && <span className="transport-label">Look ahead</span>}
      </button>}
    </div>
  );
}

/**
 * The web scrubber's peek: an edit landing while paused with the switch off
 * shows the extrapolation by itself for `PEEK_HOLD_MS`, then the runtime goes
 * back to the switch. Another edit extends it; resuming or leaving ends it.
 * The switch and the rail stay as they are. `call`: `null` when the session
 * cannot draw the path.
 */
function usePeek(transport: Transport, call: ((call: TransportCall) => unknown) | null) {
  const [peeking, setPeeking] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const seen = useRef(transport.revision);
  const post = useRef(call);
  post.current = call;
  const end = (restore: boolean) => {
    if (timer.current === null) return;
    clearTimeout(timer.current);
    timer.current = null;
    setPeeking(false);
    if (restore) post.current?.({ type: "peek", on: false });
  };
  useEffect(() => {
    const since = seen.current;
    seen.current = transport.revision;
    if (post.current && editPeeks(since, transport)) {
      if (timer.current !== null) clearTimeout(timer.current);
      post.current({ type: "peek", on: true });
      timer.current = setTimeout(() => end(true), PEEK_HOLD_MS);
      setPeeking(true);
    } else if (!transport.paused) {
      end(true);
    }
  }, [transport]);
  useEffect(() => () => end(true), []);
  return { peeking, cancel: () => end(false) };
}

/** "120 / 300", as the web bar labels its rail; "outside" past a frozen window. */
function frameLabel(view: TimelineView) {
  const outside = view.playheadClippedBefore || view.playheadClippedAfter ? " outside" : "";
  return `${view.selectedFrame}${outside} / ${Math.round(view.viewport.hi)}`;
}

/**
 * The timeline model's state, stepped synchronously so a caller can read the
 * state its action produced (a seek posts the frame the model settled on).
 */
function useTimeline() {
  const state = useRef<TimelineState>(createTimelineState());
  const [, render] = useState(0);
  const [dispatch] = useState(() => (step: (s: TimelineState) => TimelineState) => {
    const next = step(state.current);
    if (next !== state.current) {
      state.current = next;
      render((n) => n + 1);
    }
    return next;
  });
  return [state, dispatch] as const;
}
