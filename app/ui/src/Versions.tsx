// A change played against the code before it (`AppState::compare`): two games
// given the same input on the same steps, one picture with a line between them.
import { useCallback, useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import type { Compare, CompareCall, CompareState } from "./generated/protocol";
import { RELEASE_KEYS, RESIZE_DEBOUNCE_MS, useBoxSize, useCapture, useDebounced, useStream } from "./game-capture";
import { fitRect, streamSize, streamUrl, type Size } from "./game-view";
import { Icon } from "./Icon";
import type { Send } from "./socket";
import { VISIBLE_LINE, moveLine } from "./versions-model";

const SIDES = ["before", "after"] as const;

/** Both pictures over the game's, and the line; a click plays both. */
export function Versions({ versions, online, send }: { versions: Compare; online: boolean; send: Send }) {
  const { state } = versions;
  const running = state.kind === "running" ? state : null;
  const area = useRef<HTMLDivElement>(null);
  const box = useBoxSize(area);
  const [frame, setFrame] = useState<Size | null>(null);
  // Which streams have drawn: neither shows before both can.
  const [drawn, setDrawn] = useState<string[]>([]);
  const [line, setLine] = useState(50);
  const rect = box && frame ? fitRect(box, frame, box) : null;
  const both = useCallback<Send>((msg) => send(msg.type === "input" ? { type: "compare", call: msg } : msg), [send]);
  const surface = running?.surface ?? null;
  const { captured, locked, release, handlers } = useCapture(both, area, rect, surface, running?.pointer ?? "visible", !running?.playing);
  // Paused from another window, or cut off.
  const playing = online && !!running?.playing;
  useEffect(() => {
    if (!playing) release();
  }, [playing, release]);
  const settled = useDebounced(box, RESIZE_DEBOUNCE_MS);
  const size = settled && streamSize(settled, window.devicePixelRatio || 1);
  const urls = running && size ? SIDES.map((side) => streamUrl(running[side], size)!) : [];
  const shown = urls.length > 0 && urls.every((url) => drawn.includes(url));

  const drag = {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button === 0) e.currentTarget.setPointerCapture(e.pointerId);
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
      const { left, width } = e.currentTarget.parentElement!.parentElement!.getBoundingClientRect();
      setLine(moveLine(((e.clientX - left) / width) * 100));
    },
    onKeyDown: (e: KeyboardEvent) => {
      const by = { ArrowLeft: -2, ArrowRight: 2, Home: -100, End: 100 }[e.key];
      if (by === undefined) return;
      e.preventDefault();
      e.stopPropagation();
      setLine((at) => moveLine(at + by));
    },
  };
  return (
    <div
      ref={area}
      className={`versions${shown ? " shown" : ""}${captured ? " game-captured" : ""}${locked ? " game-locked" : ""}`}
      data-testid="versions"
      tabIndex={0}
      aria-label="Both versions of the game"
      {...(online && handlers)}
    >
      <div
        className="versions-picture"
        hidden={!running}
        style={rect ? { left: rect.x, top: rect.y, width: rect.w, height: rect.h } : { inset: 0 }}
      >
        {urls.map((url, i) => (
          <Stream
            key={SIDES[i]}
            url={url}
            style={i === 1 ? { clipPath: `inset(0 0 0 ${line}%)` } : undefined}
            onLoad={({ naturalWidth: w, naturalHeight: h }) => {
              setFrame((f) => (f?.w === w && f.h === h ? f : { w, h }));
              setDrawn((d) => (d.includes(url) ? d : [...d.slice(-1), url]));
            }}
          />
        ))}
        {shown && (
          <div className="versions-line" style={{ left: `${line}%` }}>
            {line > VISIBLE_LINE && <b className="before">Before</b>}
            {line < 100 - VISIBLE_LINE && <b className="after">After</b>}
            <button
              type="button"
              role="slider"
              aria-label="Line between before and after"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={Math.round(line)}
              onMouseDown={(e) => e.stopPropagation()}
              {...drag}
            >
              <Icon name="wipe" />
            </button>
          </div>
        )}
      </div>
      {captured && (
        <span className="game-banner" role="status">
          {RELEASE_KEYS} to release
        </span>
      )}
    </div>
  );
}

function Stream({ url, style, onLoad }: { url: string; style: CSSProperties | undefined; onLoad: (img: HTMLImageElement) => void }) {
  const img = useRef<HTMLImageElement>(null);
  useStream(img, url);
  return <img ref={img} alt="" draggable={false} style={style} onLoad={(e) => onLoad(e.currentTarget)} />;
}

/** What the two games are doing, in words. */
export function versionsSay(state: CompareState, from: number | null): string {
  switch (state.kind) {
    case "starting":
      return `Starting both versions${from === null ? "" : ` from frame ${from}`}…`;
    case "running":
      return state.playing ? "Both versions get the same input. Click to play." : "Both paused.";
    case "failed":
      return `Can't play both: ${state.reason}.`;
  }
}

/** The two games' controls, where the game's own transport bar was. */
export function VersionsBar({ versions, online, send }: { versions: Compare; online: boolean; send: Send }) {
  const { state } = versions;
  const running = state.kind === "running";
  const playing = running && state.playing;
  const call = (call: CompareCall) => send({ type: "compare", call });
  return (
    <div className="transport versions-bar" role="group" aria-label="Both versions">
      <button
        type="button"
        className="transport-button"
        data-tip={playing ? "Pause both" : "Resume both"}
        aria-label={playing ? "Pause both" : "Resume both"}
        disabled={!online || !running}
        onClick={() => call({ type: playing ? "pause" : "play" })}
      >
        <Icon name={playing ? "pause" : "play"} />
      </button>
      <button type="button" className="transport-button" disabled={!online || !running} onClick={() => call({ type: "restart" })}>
        <Icon name="restart" />
        <span className="transport-label">From the start</span>
      </button>
    </div>
  );
}
