// The words around a task's predicted paths (D38): which moment and which
// inputs both paths share, and what to say when there are none.
import type { AppState, EvidenceState, Task } from "./generated/protocol";
import { chosenTask } from "./tasks-model.ts";

export type Shown = Extract<EvidenceState, { kind: "shown" }>;

export const LEGEND = "Faint: before the change. Bright: after.";

/** "frame 212, replaying the same 340 recorded input steps": what both paths share. */
export function momentPhrase(task: Task): string | null {
  const m = task.moment;
  if (m?.kind !== "taken") return null;
  const inputs =
    m.steps === 0 ? "with no recorded input" : `replaying the same ${m.steps} recorded input ${m.steps === 1 ? "step" : "steps"}`;
  return `frame ${m.frame}, ${inputs}`;
}

/**
 * The change to compare over the game: one waiting for review whose pictures
 * are ready, the chat's own task's first.
 */
export function toCompare(state: AppState): { task: Task; pictures: Shown; elsewhere: boolean } | null {
  const current = chosenTask(state);
  let found: ReturnType<typeof toCompare> = null;
  for (const task of state.tasks) {
    const pictures = task.evidence?.state;
    if (task.project !== state.active || task.status.kind !== "ready_for_review" || pictures?.kind !== "shown") continue;
    if (task.id === current) return { task, pictures, elsewhere: false };
    found ??= { task, pictures, elsewhere: true };
  }
  return found;
}

/**
 * The task page's line when no pair is shown; `null` when the pair shows
 * or there is nothing to say (no code change, no moment).
 */
export function pathsNote(task: Task): string | null {
  const state = task.evidence?.state;
  const from = momentPhrase(task);
  switch (state?.kind) {
    case undefined:
    case "shown":
      return null;
    case "taking":
      return "Predicting the path before and after the change…";
    case "same":
      return `The change moves nothing on the predicted path${from ? ` from ${from}` : ""}.`;
    case "withheld":
      return `No predicted path: ${state.reason}.`;
  }
}
