// A change waiting for review, over the game: its before and after pictures
// in the game's place, and Keep / Revert.
import { useEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import type { Task, Transport } from "./generated/protocol";
import { ReviewActions } from "./DiffView";
import { alt } from "./PathEvidence";
import { LEGEND, momentPhrase, type Shown } from "./paths-model";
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
 * Keyed by the change, so a new one starts at the game. The pictures are of
 * one moment: looking at them holds a playing game, which Game or Escape lets
 * go on; moving the game (Play, a seek) goes back to it too.
 */
export function ReviewBar({
  task,
  pictures,
  elsewhere,
  transport,
  send,
  online,
  notice,
  banner,
}: {
  task: Task;
  pictures: Shown;
  /** Not the chat's task, so the bar names it. */
  elsewhere: boolean;
  transport: Transport | null;
  send: Send;
  online: boolean;
  notice: Notice | null;
  /** The live game's own line, under the bar. */
  banner: ReactNode;
}) {
  const [side, setSide] = useState<Side>("game");
  const looking = side !== "game";
  // Null while the game can't be read, which moves nothing.
  const clock = transport?.clock ? transport : null;
  const paused = !!clock?.paused;
  const frame = clock?.frame;
  // The frame the game stopped on; null until it has.
  const held = useRef<number | null>(null);
  // This paused it, so this lets it go on.
  const resumes = useRef(false);
  const letGo = () => {
    if (resumes.current) send({ type: "transport", call: { type: "resume" } });
    resumes.current = false;
  };
  useEffect(() => letGo, []);
  useEffect(() => {
    if (!looking) held.current = null;
    else if (frame === undefined) return;
    else if (held.current === null) held.current = paused ? frame : null;
    else if (!paused || frame !== held.current) {
      resumes.current = false;
      setSide("game");
    }
  }, [looking, paused, frame]);
  const look = (to: Side) => {
    if (to === "game") letGo();
    else if (!looking && !paused) {
      resumes.current = true;
      send({ type: "transport", call: { type: "pause" } });
    }
    setSide(to);
  };
  // On the window: WebKit doesn't focus a clicked button.
  useEffect(() => {
    if (!looking) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !e.defaultPrevented && look("game");
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [looking]);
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
      >
        {elsewhere && <span className="compare-title">{untitled(task)}</span>}
        <div className="segmented" role="group" aria-label="Compare">
          {SIDES.map((s) => (
            <button key={s.side} type="button" aria-pressed={side === s.side} disabled={!online} onClick={() => look(s.side)}>
              {s.label}
            </button>
          ))}
        </div>
        <ReviewActions task={task} send={send} online={online} notice={notice} />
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
