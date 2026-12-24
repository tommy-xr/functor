import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import type { AppState, Compare, Device, Mirror, Pointer, SceneOpening } from "./generated/protocol";
import { useBoxSize, useCapture } from "./game-capture";
import {
  coverRect,
  fitRect,
  gameSize,
  headsetNote,
  MIRROR_CAMERAS,
  mirrorCamera,
  mirrorProblem,
  mirrorRate,
  pinX,
  streamSize,
  streamUrl,
  type HeadsetNote,
  type MirrorCamera,
  type MirrorStats,
  type Rect,
  type Size,
} from "./game-view";
import { Icon } from "./Icon";
import { placementOf } from "./layout-model";
import { toReview } from "./paths-model";
import { useEscape } from "./menu";
import { pick, usePointingAt, type Pointing } from "./pointing";
import { ReviewBar } from "./ReviewBar";
import { sceneUrl, type Notice, type Send } from "./socket";
import { TransportBar, useTransport } from "./TransportBar";
import { VersionsBar } from "./Versions";


const RESIZE_DEBOUNCE_MS = 200;
/** How long the last frame stands in for a new stream's first. */
const HOLD_MS = 5000;

const RELEASE_KEYS = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘Esc" : "Meta+Esc";

/** The Game tab: the session's state in one line, or its live frames. */
export function GameView({ state, online, send, notice }: { state: AppState | null; online: boolean; send: Send; notice: Notice | null }) {
  const status = state?.session?.status ?? { kind: "stopped" };
  // The scene this session was started from: its picture shows until the game's own.
  const from = useRef<SceneOpening | null>(null);
  const opening = state?.scenes.opening ?? null;
  if (opening) from.current = opening;
  // Not there after all: its picture would say it is.
  else if (state?.scenes.error) from.current = null;
  const scene = from.current && from.current.session === state?.session?.id ? sceneUrl(from.current.id) : null;
  const layout = state?.active ? state.layouts[state.active] : null;
  if (placementOf(layout) === "headset") {
    const device = state!.devices.list.find((d) => d.id === layout!.game.headset) ?? null;
    return <HeadsetGame state={state!} device={device} online={online} send={send} />;
  }
  // Replaying to it: input now would change where it lands.
  if (opening && scene && (status.kind === "starting" || status.kind === "running")) {
    return (
      <div className="game" data-testid="game-view">
        <img className="game-scene" src={scene} alt="" decoding="sync" />
        <span className="game-banner" role="status">
          Getting to the scene…
        </span>
      </div>
    );
  }
  // Shown only in a pane or Mini, so a running session is a hidden one.
  if (status.kind === "running") {
    const compact = placementOf(layout) === "mini";
    return (
      <LiveGame
        debugUrl={status.debug_url}
        surface={status.surface}
        pointer={status.pointer}
        noGpu={state!.no_gpu}
        online={online}
        send={send}
        compact={compact}
        // Mini has no room for it.
        review={compact ? null : toReview(state!)}
        versions={state!.compare}
        notice={notice}
        scene={scene}
      />
    );
  }
  if (status.kind === "starting") return <GameMessage text="Starting…" />;
  // Start game sits beside the placement control (D22, D37).
  const reason = status.kind === "failed" || status.kind === "exited" ? status.reason : null;
  return <GameMessage text={reason ?? "The game is stopped"} error={reason !== null} />;
}

/**
 * The game on a headset (D5, D21): it owns the state, so this view says
 * where it runs and how its clock stands (read through the tunnel), with
 * the link's one fix while it is down, the transport bar's controls that
 * work there, and the way back to this computer.
 */
function HeadsetGame({ state, device, online, send }: { state: AppState; device: Device | null; online: boolean; send: Send }) {
  const { transport, marks } = useTransport();
  const visible = usePageVisible();
  const note = headsetNote(device, state.session, transport);
  const running = state.session?.status.kind === "running" && device?.state.state === "connected";
  const mirror = running ? (state.session?.mirror ?? null) : null;
  const bar = running && transport?.clock && visible && (
    <TransportBar transport={transport} marks={marks} online={online} send={send} compact={false} extrapolates={false} hideExtrapolate />
  );
  if (mirror) {
    return (
      <div className="game-stack">
        <MirrorGame mirror={mirror} note={note} visible={visible} online={online} send={send} />
        {bar}
      </div>
    );
  }
  return (
    <div className="game-stack">
      <div className="game game-headset" data-testid="game-view">
        <div className="game-message">
          <p className="headset-title">{note.title}</p>
          {note.detail && <p className={note.fix ? undefined : "headset-detail"}>{note.detail}</p>}
          {note.fix && <p className="reason">{note.fix}</p>}
          <button
            type="button"
            className="button button-compact"
            disabled={!online}
            onClick={() => send({ type: "layout", op: { type: "place", placement: "pane" } })}
          >
            Run it on this computer
          </button>
        </div>
        <span className="game-banner" role="status">
          On the headset
        </span>
      </div>
      {bar}
    </div>
  );
}

/** Between reads of the mirror's `/state.mirror`. */
const MIRROR_POLL_MS = 1000;

/**
 * The headset's game drawn here from its frames (D5): the mirror session's
 * `/stream`, with where it runs, the camera it is seen from (D18: the head,
 * or one parked near it), the rate it arrives at, and why it does not when
 * it does not. View-only: the game's input stays in the headset.
 */
function MirrorGame({
  mirror,
  note,
  visible,
  online,
  send,
}: {
  mirror: Mirror;
  note: HeadsetNote;
  visible: boolean;
  online: boolean;
  send: Send;
}) {
  const debugUrl = mirror.kind === "running" ? mirror.debug_url : null;
  const area = useRef<HTMLDivElement>(null);
  const img = useRef<HTMLImageElement>(null);
  const box = useBoxSize(area);
  const request = useDebounced(box, RESIZE_DEBOUNCE_MS);
  const [frame, setFrame] = useState<Size | null>(null);
  const [stats, setStats] = useState<MirrorStats | null>(null);
  const [camera, setCamera] = useState<MirrorCamera>("head");
  const dpr = window.devicePixelRatio || 1;
  const url = debugUrl && visible && request ? streamUrl(debugUrl, { w: request.w * dpr, h: request.h * dpr }) : null;

  useEffect(() => {
    const el = img.current!;
    if (!url) return;
    el.src = url;
    return () => el.removeAttribute("src");
  }, [url]);

  // The rate and the view to park cameras from, read while the view shows.
  useEffect(() => {
    if (!debugUrl || !visible) return;
    let stop = false;
    const read = async () => {
      try {
        const res = await fetch(new URL("/state?model=0", debugUrl));
        const next = ((await res.json()) as { mirror?: MirrorStats }).mirror ?? null;
        if (!stop) setStats(next);
      } catch {
        if (!stop) setStats({ frames: 0, fps: 0, latency_ms: null, view: null, error: "the mirror does not answer" });
      }
    };
    void read();
    const timer = setInterval(read, MIRROR_POLL_MS);
    return () => {
      stop = true;
      clearInterval(timer);
    };
  }, [debugUrl, visible]);

  // The mirror keeps its camera across pages; each starts on the head.
  useEffect(() => {
    if (!debugUrl) return;
    setCamera("head");
    void fetch(new URL("/camera", debugUrl), { method: "POST", body: JSON.stringify({ type: "attach" }) }).catch(() => {});
  }, [debugUrl]);

  const choose = (next: MirrorCamera) => {
    const body = debugUrl && mirrorCamera(next, stats?.view ?? null);
    if (!body) return;
    setCamera(next);
    void fetch(new URL("/camera", debugUrl), { method: "POST", body: JSON.stringify(body) }).catch(() => {});
  };

  const rect = box && frame ? fitRect(box, frame, { w: frame.w / dpr, h: frame.h / dpr }) : null;
  const problem = mirrorProblem(mirror, stats);
  const rate = mirrorRate(stats);
  return (
    <div className="mirror" data-testid="game-view">
      <div className="mirror-bar">
        <div className="mirror-where">
          <p className="headset-title">{note.title}</p>
          {note.detail && <p className="headset-detail" title={note.detail}>{note.detail}</p>}
        </div>
        <button
          type="button"
          className="button button-compact"
          disabled={!online}
          onClick={() => send({ type: "layout", op: { type: "place", placement: "pane" } })}
        >
          Run it on this computer
        </button>
        <div className="mirror-view">
          {rate && (
            <span className="mirror-rate" title="Frames from the headset per second, and one's round trip over the link">
              {rate}
            </span>
          )}
          <div className="segmented" role="group" aria-label="Camera">
            {MIRROR_CAMERAS.map((c) => (
              <button
                key={c.id}
                type="button"
                aria-pressed={camera === c.id}
                disabled={!debugUrl || (c.id !== "head" && !stats?.view)}
                onClick={() => choose(c.id)}
              >
                {c.label}
              </button>
            ))}
          </div>
        </div>
      </div>
      <div ref={area} className="game game-mirror" aria-label="Game, mirrored from the headset">
        <img
          ref={img}
          alt=""
          draggable={false}
          hidden={!url || !rect}
          className={problem ? "mirror-stale" : undefined}
          style={rect ? { left: rect.x, top: rect.y, width: rect.w, height: rect.h } : undefined}
          onLoad={(e) => {
            const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
            setFrame((f) => (f?.w === w && f.h === h ? f : { w, h }));
          }}
        />
        {problem && (
          <div className="game-message">
            <p className="reason">{problem}</p>
          </div>
        )}
        <span className="game-banner" role="status">
          Mirrored from headset
        </span>
      </div>
    </div>
  );
}

function GameMessage({ text, error = false }: { text: string; error?: boolean }) {
  return (
    <div className="game" data-testid="game-view">
      <div className="game-message">
        <p className={error ? "reason" : undefined}>{text}</p>
      </div>
    </div>
  );
}

/**
 * A running hidden session: its `/stream` in an `<img>` while the page is
 * shown, and keyboard and mouse forwarded once clicked (the rules are in
 * `game-input.ts`). Paused, input is not forwarded, as the game's own window
 * ignores it then. The transport bar sits under it (`compact` in the mini
 * view).
 */
function LiveGame({
  debugUrl,
  surface,
  pointer,
  noGpu,
  online,
  send,
  compact,
  review,
  versions,
  notice,
  scene,
}: {
  debugUrl: string;
  surface: [number, number] | null;
  pointer: Pointer;
  noGpu: boolean;
  online: boolean;
  send: Send;
  compact: boolean;
  review: ReturnType<typeof toReview>;
  /** The change being played both ways, in the game's place. */
  versions: Compare | null;
  notice: Notice | null;
  /** The picture to show until the first frame. */
  scene: string | null;
}) {
  const { transport, marks } = useTransport();
  const paused = !!transport?.clock && transport.paused;
  const area = useRef<HTMLDivElement>(null);
  const img = useRef<HTMLImageElement>(null);
  const box = useBoxSize(area);
  const request = useDebounced(box, RESIZE_DEBOUNCE_MS);
  const visible = usePageVisible();
  const [frame, setFrame] = useState<Size | null>(null);
  /** The stream the last frame came from. */
  const [drawn, setDrawn] = useState<string | null>(null);
  const dpr = window.devicePixelRatio || 1;
  const settled = useGameSize(debugUrl, request, noGpu || compact, surface);
  const url = !noGpu && visible && settled ? streamUrl(debugUrl, streamSize(settled.box, dpr)) : null;

  const held = useRef<HTMLCanvasElement>(null);
  // As with the held frame: the scene's picture must not pass for a game that never draws.
  const [late, setLate] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), HOLD_MS);
    return () => clearTimeout(timer);
  }, []);

  // `src` is set here rather than rendered, so the old stream's request is
  // aborted (by removing `src`) before a new one opens, and on unmount. The
  // last frame is held in its place until the new stream's first.
  useEffect(() => {
    const el = img.current!;
    if (!url) return;
    el.src = url;
    // One that never draws must not pass for the live game.
    const late = setTimeout(() => (held.current!.hidden = true), HOLD_MS);
    return () => {
      clearTimeout(late);
      const { naturalWidth: w, naturalHeight: h } = el;
      if (w && held.current) {
        Object.assign(held.current, { width: w, height: h, hidden: false });
        held.current.getContext("2d")!.drawImage(el, 0, 0);
      }
      el.removeAttribute("src");
    };
  }, [url]);

  // Until the game has taken the view's new shape and drawn it, its old
  // picture covers the view: cropped, not a small one jumping about on black.
  const reshaping = settled !== null && ((!compact && settled.box !== box) || drawn !== url);
  const rect = box && frame ? (reshaping ? coverRect(box, frame) : fitRect(box, frame, box)) : null;
  const place = rect ? { left: rect.x, top: rect.y, width: rect.w, height: rect.h } : undefined;
  const capture = useCapture(send, area, rect ?? (box && { x: 0, y: 0, ...box }), settled?.size ?? surface, pointer, paused);
  const { release } = capture;
  // Offline or paused, input would be dropped or ignored, so the view lets go of it.
  useEffect(() => {
    if (!visible || !online || paused) release();
  }, [visible, online, paused, release]);

  const pointing = usePointingAt();
  const banner = (
    // Not known yet whether it is paused: a banner now would change at once.
    <span className="game-banner" role="status" hidden={pointing?.picking || (!transport && !late && !capture.captured)}>
      {paused ? "Paused" : capture.captured ? `${RELEASE_KEYS} to release` : "Click to play"}
    </span>
  );

  return (
    <div className="game-stack">
    <div
      ref={area}
      className={`game game-live${capture.captured ? " game-captured" : ""}${capture.locked ? " game-locked" : ""}`}
      data-testid="game-view"
      tabIndex={0}
      aria-label="Game"
      {...(online && capture.handlers)}
    >
      {noGpu && (
        <div className="game-message">
          <p>Frames need a GPU session</p>
        </div>
      )}
      {scene && !frame && !late && <img className="game-scene" src={scene} alt="" decoding="sync" />}
      <canvas ref={held} className="game-held" hidden aria-hidden="true" style={place} />
      <img
        ref={img}
        alt=""
        draggable={false}
        hidden={!url || !rect}
        style={place}
        onLoad={(e) => {
          const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
          setFrame((f) => (f?.w === w && f.h === h ? f : { w, h }));
          setDrawn(e.currentTarget.getAttribute("src"));
          held.current!.hidden = true;
        }}
        onError={() => {
          held.current!.hidden = true;
          setLate(true);
        }}
      />
      {pointing?.start && rect && url && transport?.clock && (
        <PointLayer pointing={pointing} debugUrl={debugUrl} rect={rect} frame={paused ? transport.frame : null} online={online} />
      )}
      {!(review && pointing) && banner}
      {review && pointing && (
        <ReviewBar
          key={review.task.id}
          {...review}
          versions={versions}
          pointing={pointing}
          transport={transport}
          send={send}
          online={online}
          notice={notice}
          banner={banner}
        />
      )}
    </div>
    {transport?.clock && visible && (
      <TransportBar
        transport={transport}
        marks={marks}
        online={online}
        send={send}
        compact={compact}
        extrapolates={!noGpu}
      />
    )}
    {versions && pointing?.comparing && <VersionsBar versions={versions} online={online} send={send} />}
    </div>
  );
}

/**
 * Pointing, over the picture: the button that starts it, the layer that takes
 * the click, and the pins. A pin shows only on the frame it was placed in
 * (`frame`, null while the game plays), where it is still on its spot.
 */
function PointLayer({
  pointing,
  debugUrl,
  rect,
  frame,
  online,
}: {
  pointing: Pointing;
  debugUrl: string;
  rect: Rect;
  frame: number | null;
  online: boolean;
}) {
  const { pins, picking, start, cancel, add } = pointing;
  const [problem, setProblem] = useState<string | null>(null);
  // Out of view, nothing here could end it.
  useEffect(() => cancel, [cancel]);
  useEffect(() => setProblem(null), [picking]);
  useEscape(picking, cancel);
  // The one pick being answered; cancelling drops it.
  const asked = useRef<object | null>(null);
  useEffect(() => () => void (asked.current = null), [picking]);
  const onClick = async (e: ReactMouseEvent<HTMLDivElement>) => {
    if (asked.current) return;
    const ask = (asked.current = {});
    const box = e.currentTarget.getBoundingClientRect();
    const got = await pick(debugUrl, (e.clientX - box.left) / box.width, (e.clientY - box.top) / box.height);
    if (asked.current !== ask) return;
    asked.current = null;
    if (typeof got === "string") setProblem(got);
    else add({ ...got, aspect: box.width / box.height });
  };
  // The view under these starts play on a press.
  const own = (e: ReactMouseEvent) => e.stopPropagation();
  return (
    <>
      <div className="point-pins" style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h }}>
        {pins.map(
          (pin, i) =>
            pin.at.frame === frame && (
              <span key={i} className="point-pin" data-testid="point-pin" style={{ left: `${pinX(pin.x, pin.aspect, rect.w / rect.h) * 100}%`, top: `${pin.y * 100}%` }}>
                {i + 1}
              </span>
            ),
        )}
      </div>
      {/* Only once the game holds still, so a pin marks the frame clicked. */}
      {picking && frame !== null && (
        <div
          className="point-layer"
          data-testid="point-layer"
          style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h }}
          onMouseDown={own}
          onClick={(e) => void onClick(e)}
        />
      )}
      {picking && (
        <span className="game-banner point-banner" role="status">
          {problem ?? "Click what you mean. Esc to cancel"}
        </span>
      )}
      <button
        type="button"
        className="button button-compact point-button"
        aria-pressed={picking}
        disabled={!online}
        title="Point at something in the game for your next message"
        onMouseDown={own}
        onClick={picking ? cancel : start!}
      >
        <Icon name="point" />
        Point
      </button>
    </>
  );
}

/**
 * Gives the game the shape of `box`, so its picture fills the view, unless
 * `keep` (the mini view takes its shape from the game). Returns the last box
 * the game answered for, to open its stream at: the browser reports a
 * stream's size from its first frame alone, so that one must have the new
 * shape. With it, the size the game took until the app's own poll reports it
 * (`surface`), so a click in between lands where it points; null after, as
 * another page may resize the game, and from a runtime that can't resize.
 */
function useGameSize(
  debugUrl: string,
  box: Size | null,
  keep: boolean,
  surface: [number, number] | null,
): { box: Size; size: [number, number] | null } | null {
  const [settled, setSettled] = useState<{ debugUrl: string; box: Size; size: [number, number] | null } | null>(null);
  useEffect(() => {
    if (!box || box.w < 1 || box.h < 1) return;
    if (keep) {
      setSettled((s) => ({ debugUrl, box, size: s?.debugUrl === debugUrl ? s.size : null }));
      return;
    }
    const gone = new AbortController();
    const { w: width, h: height } = gameSize(box);
    void fetch(new URL("/surface", debugUrl), { method: "POST", body: JSON.stringify({ width, height }), signal: gone.signal })
      .then(async (res) => (res.ok ? /^(\d+)x(\d+)$/.exec(await res.text()) : null))
      .catch(() => null)
      .then((took) => {
        if (!gone.signal.aborted) setSettled({ debugUrl, box, size: took && [Number(took[1]), Number(took[2])] });
      });
    return () => gone.abort();
  }, [debugUrl, box, keep]);
  const polled = settled?.size != null && settled.size[0] === surface?.[0] && settled.size[1] === surface[1];
  useEffect(() => {
    if (polled) setSettled((s) => s && { ...s, size: null });
  }, [polled]);
  return settled?.debugUrl === debugUrl ? settled : null;
}

/** `value`, first at once and then only after it has held still for `ms`. */
function useDebounced<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    if (settled === null) {
      setSettled(value);
      return;
    }
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
    // Only a new value restarts the wait.
  }, [value, ms]);
  return settled;
}

function usePageVisible(): boolean {
  const [visible, setVisible] = useState(document.visibilityState === "visible");
  useEffect(() => {
    const update = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", update);
    return () => document.removeEventListener("visibilitychange", update);
  }, []);
  return visible;
}
