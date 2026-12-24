// A change waiting for review, over the game: its before and after pictures
// in the game's place, and Keep / Revert.
import { useEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import type { Task, Transport } from "./generated/protocol";
import { ReviewActions } from "./DiffView";
import { alt } from "./PathEvidence";
import { LEGEND, momentPhrase, type Shown } from "./paths-model";
import { useHold } from "./pointing";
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
  session,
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
  /** Names the game it holds still. */
  session: string;
  transport: Transport | null;
  send: Send;
  online: boolean;
  notice: Notice | null;
  /** The live game's own line, under the bar. */
  banner: ReactNode;
}) {
  const [side, setSide] = useState<Side>("game");
  const looking = side !== "game";
  const close = () => setSide("game");
  const hold = useHold(session, transport, looking, send, close);
  // Stepped or scrubbed, it is the game that is looked at again.
  const seen = useRef<number | null>(null);
  useEffect(() => {
    if (!looking) seen.current = null;
    if (!looking || !transport?.clock) return;
    if (!transport.paused) seen.current = null;
    else if (seen.current === null) seen.current = transport.frame;
    else if (transport.frame !== seen.current) close();
  }, [looking, transport]);
  const look = (to: Side) => {
    if (to !== "game" && !looking) hold();
    setSide(to);
  };
  // On the window: WebKit doesn't focus a clicked button. An open dialog takes its own.
  useEffect(() => {
    if (!looking) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !document.querySelector("dialog[open]") && close();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [looking]);
  // Where the layout has no room for the bar, there would be no way back.
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => entry!.contentRect.width === 0 && close());
    observer.observe(bar.current!);
    return () => observer.disconnect();
  }, []);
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
        ref={bar}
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
