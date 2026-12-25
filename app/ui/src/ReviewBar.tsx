// A change waiting for review, over the game: its before and after pictures
// (when there are some) in the game's place, Keep / Revert and its code.
import { useEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import type { Task, Transport } from "./generated/protocol";
import { ReviewActions } from "./DiffView";
import { alt } from "./PathEvidence";
import { useEscape } from "./menu";
import { LEGEND, momentPhrase, type Shown } from "./paths-model";
import type { Pointing } from "./pointing";
import { evidenceUrl, type Notice, type Send } from "./socket";
import { untitled } from "./tasks-model";

type Side = "game" | "before" | "both" | "after";

const SIDES: { side: Side; label: string; says: string }[] = [
  { side: "game", label: "Game", says: "" },
  { side: "before", label: "Before", says: "Before the change." },
  { side: "both", label: "Both", says: LEGEND },
  { side: "after", label: "After", says: "After the change." },
];

/**
 * Keyed by the task; other pictures start at the game again. The pictures are of
 * one moment: looking at them holds a playing game, which Game or Escape lets
 * go on; moving the game (Play, a seek) goes back to it too.
 */
export function ReviewBar({
  task,
  pictures,
  elsewhere,
  pointing,
  transport,
  send,
  online,
  notice,
  banner,
}: {
  task: Task;
  pictures: Shown | null;
  /** Not the chat's task, so the bar names it. */
  elsewhere: boolean;
  pointing: Pointing;
  transport: Transport | null;
  send: Send;
  online: boolean;
  notice: Notice | null;
  /** The live game's own line, under the bar. */
  banner: ReactNode;
}) {
  const { comparing: looking, compare } = pointing;
  const [chosen, setChosen] = useState<Side>("game");
  const side = looking ? chosen : "game";
  // A picture that failed counts: its description shows in its place.
  const pair = pictures?.after ?? null;
  const [settled, setSettled] = useState({ pair, count: 0 });
  const settle = () => setSettled((s) => ({ pair, count: s.pair === pair ? s.count + 1 : 1 }));
  const ready = settled.pair === pair && settled.count >= 2;
  const close = () => compare(false);
  useEffect(() => close, [pair]);
  // Stepped or scrubbed, it is the game that is looked at again.
  const seen = useRef<{ frame: number | null; seek: number } | null>(null);
  useEffect(() => {
    if (!looking) seen.current = null;
    if (!looking || !transport?.clock) return;
    seen.current ??= { frame: null, seek: transport.seek };
    if (!transport.paused) seen.current.frame = null;
    else seen.current.frame ??= transport.frame;
    if (transport.seek !== seen.current.seek || (transport.paused && transport.frame !== seen.current.frame)) close();
  }, [looking, transport]);
  const look = (to: Side) => {
    setChosen(to);
    if (looking !== (to !== "game")) compare(!looking);
  };
  useEscape(looking, close);
  // Where the layout has no room for the bar, there would be no way back.
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => entry!.contentRect.width === 0 && close());
    observer.observe(bar.current!);
    return () => observer.disconnect();
  }, []);
  const showCode = () => send({ type: "layout", op: { type: "open", view: { kind: "changes", task: task.id }, target: { kind: "side" } } });
  const from = momentPhrase(task);
  return (
    // The view under this starts play on a press.
    <div className="compare" data-testid="review-bar" onMouseDown={(e: MouseEvent) => e.stopPropagation()}>
      {/* Loaded before they can be asked for, so a side shows at once, never black. */}
      {pictures && (
        <div key={pair} className="compare-pictures" data-testid="compare-pictures" hidden={!looking}>
          <img src={evidenceUrl(pictures.after)} alt={alt("after", from)} decoding="sync" hidden={side === "before"} onLoad={settle} onError={settle} />
          <img
            className={side === "both" ? "paths-faint" : undefined}
            src={evidenceUrl(pictures.before)}
            alt={alt("before", from)}
            decoding="sync"
            hidden={side === "after"}
            onLoad={settle}
            onError={settle}
          />
        </div>
      )}
      <div
        ref={bar}
        className="compare-bar"
        role="group"
        aria-label={`Review “${untitled(task)}”`}
      >
        {elsewhere && <span className="compare-title">{untitled(task)}</span>}
        {pictures && (
          <div className="segmented" role="group" aria-label="Compare">
            {SIDES.map((s) => (
              <button key={s.side} type="button" aria-pressed={side === s.side} disabled={!online || (s.side !== "game" && !ready)} onClick={() => look(s.side)}>
                {s.label}
              </button>
            ))}
          </div>
        )}
        <ReviewActions task={task} send={send} online={online} notice={notice} onViewDiff={showCode} />
      </div>
      {!looking && banner}
      {looking && (
        <p className="compare-says" role="status">
          {SIDES.find((s) => s.side === side)!.says}
          {task.moment?.kind === "taken" && ` From frame ${task.moment.frame}.`}
        </p>
      )}
    </div>
  );
}
