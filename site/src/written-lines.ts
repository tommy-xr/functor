// The lines an agent wrote, marked in the editor (`.written`).

import { StateEffect, StateField } from "@codemirror/state";
import type { ChangeSpec } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";

export interface Span {
  from: number;
  to: number;
}

/** Marks the lines these spans touch, and no others. */
export const setWritten = StateEffect.define<Span[]>();

export const written = StateField.define({
  create: () => Decoration.none,
  update(marks, transaction) {
    const { startState, changes } = transaction;
    let kept = marks;
    // A marked line that undo changes, or that goes with its file, isn't what the agent wrote.
    const undone = transaction.isUserEvent("undo") || transaction.isUserEvent("redo");
    changes.iterChangedRanges((from, to) => {
      if (undone || (from === 0 && to === startState.doc.length))
        kept = kept.update({ filter: (at) => startState.doc.lineAt(at).to < from || at > to });
    });
    let next = kept.map(changes);
    for (const effect of transaction.effects) {
      if (!effect.is(setWritten)) continue;
      const { doc } = transaction.state;
      const lines = new Set<number>();
      for (const { from, to } of effect.value) {
        const last = doc.lineAt(to).number;
        for (let n = doc.lineAt(from).number; n <= last; n++) lines.add(doc.line(n).from);
      }
      next = Decoration.set([...lines].map((at) => Decoration.line({ class: "written" }).range(at)), true);
    }
    return next;
  },
  provide: (field) => EditorView.decorations.from(field),
});

/** The most pairs of lines to compare: more would hold the page up. */
const MOST = 4e6;

/**
 * The line edits that turn `old` into `text`, and where what they write ends up.
 * A cut has a span too: the line now in its place.
 */
export const lineEdits = (old: string, text: string): { changes: ChangeSpec[]; spans: Span[] } => {
  const split = (whole: string): string[] => whole.match(/[^\n]*\n|[^\n]+$/g) ?? [];
  let [a, b] = [split(old), split(text)];
  let same = 0;
  while (same < a.length && a[same] === b[same]) same++;
  const start = a.slice(0, same).join("").length;
  [a, b] = [a.slice(same), b.slice(same)];
  let end = 0;
  while (end < Math.min(a.length, b.length) && a.at(-1 - end) === b.at(-1 - end)) end++;
  [a, b] = [a.slice(0, a.length - end), b.slice(0, b.length - end)];
  if (a.length * b.length > MOST) [a, b] = [[a.join("")], [b.join("")]];
  // common[i][j]: how many lines a[i..] and b[j..] can share.
  const common = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      common[i]![j] = a[i] === b[j] ? common[i + 1]![j + 1]! + 1 : Math.max(common[i + 1]![j]!, common[i]![j + 1]!);
  const changes: ChangeSpec[] = [];
  const spans: Span[] = [];
  let [i, j, was, is] = [0, 0, start, start];
  while (i < a.length || j < b.length) {
    if (i < a.length && a[i] === b[j]) {
      was += a[i++]!.length;
      is += b[j++]!.length;
      continue;
    }
    const from = was;
    let insert = "";
    while ((i < a.length || j < b.length) && a[i] !== b[j]) {
      if (j === b.length || (i < a.length && common[i + 1]![j]! >= common[i]![j + 1]!)) was += a[i++]!.length;
      else insert += b[j++]!;
    }
    // Leave the characters that stay, and so a cursor among them.
    const gone = old.slice(from, was);
    const least = Math.min(gone.length, insert.length);
    let [head, tail] = [0, 0];
    while (head < least && gone[head] === insert[head]) head++;
    while (tail < least - head && gone.at(-1 - tail) === insert.at(-1 - tail)) tail++;
    changes.push({ from: from + head, to: was - tail, insert: insert.slice(head, insert.length - tail) });
    spans.push({ from: is, to: Math.max(is, is + insert.length - 1) });
    is += insert.length;
  }
  return { changes, spans };
};
