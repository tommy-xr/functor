// A change waiting for review, over the game: its before and after pictures
// in the game's place, and Keep / Revert.
import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import type { Task, Transport } from "./generated/protocol";
import { ReviewActions } from "./DiffView";
import { alt, type Shown } from "./PathEvidence";
import { momentPhrase } from "./paths-model";
import { evidenceUrl, type Notice, type Send } from "./socket";
import { untitled } from "./tasks-model";

type Side = "game" | "before" | "both" | "after";

const SIDES: { side: Side; label: string; says: string }[] = [
  { side: "game", label: "Game", says: "" },
  { side: "before", label: "Before", says: "Before the change." },
  { side: "both", label: "Both", says: "Faint: before the change. Bright: after." },
  { side: "after", label: "After", says: "After the change." },
];

/**
 * Keyed by the change, so a new one starts at the game. The pictures are of
 * one moment: looking at them pauses the game, and moving the game (Play, a
 * seek) goes back to it, as does Escape.
 */
export function ReviewBar({
  task,
  pictures,
  transport,
  send,
  online,
  notice,
}: {
  task: Task;
  pictures: Shown;
  transport: Transport | null;
  send: Send;
  online: boolean;
  notice: Notice | null;
}) {
  const [side, setSide] = useState<Side>("game");
  const looking = side !== "game";
  const paused = !!transport?.paused;
  const frame = transport?.frame;
  // The frame the game stopped on; null until it has.
  const held = useRef<number | null>(null);
  useEffect(() => {
    if (!looking) held.current = null;
    else if (held.current === null) held.current = paused && frame !== undefined ? frame : null;
    else if (!paused || frame !== held.current) setSide("game");
  }, [looking, paused, frame]);
  const look = (to: Side) => {
    if (to !== "game" && !looking && !paused) send({ type: "transport", call: { type: "pause" } });
    setSide(to);
  };
  const from = momentPhrase(task);
  return (
    // The view under this starts play on a press.
    <div className="compare" data-testid="review-bar" onMouseDown={(e: MouseEvent) => e.stopPropagation()}>
      {looking && (
        <div className="compare-pictures" data-testid="compare-pictures">
          {side !== "before" && <img src={evidenceUrl(pictures.after)} alt={alt("after", from)} />}
          {side !== "after" && (
            <img className={side === "both" ? "paths-faint" : undefined} src={evidenceUrl(pictures.before)} alt={alt("before", from)} />
          )}
        </div>
      )}
      <div
        className="compare-bar"
        role="group"
        aria-label={`Review “${untitled(task)}”`}
        onKeyDown={(e: KeyboardEvent) => e.key === "Escape" && setSide("game")}
      >
        <div className="segmented" role="group" aria-label="Compare">
          {SIDES.map((s) => (
            <button key={s.side} type="button" aria-pressed={side === s.side} disabled={!online} onClick={() => look(s.side)}>
              {s.label}
            </button>
          ))}
        </div>
        <ReviewActions task={task} send={send} online={online} notice={notice} />
      </div>
      {looking && (
        <p className="compare-says" role="status">
          {SIDES.find((s) => s.side === side)!.says}
          {task.moment?.kind === "taken" && ` From frame ${task.moment.frame}.`}
        </p>
      )}
    </div>
  );
}
