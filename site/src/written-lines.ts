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
    let next = marks.map(transaction.changes);
    // What undo leaves, or another file, isn't what the agent wrote.
    if (transaction.isUserEvent("undo") || transaction.isUserEvent("redo")) next = Decoration.none;
    transaction.changes.iterChangedRanges((from, to) => {
      if (from === 0 && to === transaction.startState.doc.length) next = Decoration.none;
    });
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

/**
 * The line edits that turn `old` into `text`, and where what they write ends up.
 * A cut has a span too: the line now in its place.
 */
export const lineEdits = (old: string, text: string): { changes: ChangeSpec[]; spans: Span[] } => {
  const split = (whole: string) => whole.match(/[^\n]*\n|[^\n]+$/g) ?? [];
  const [a, b] = [split(old), split(text)];
  // common[i][j]: how many lines a[i..] and b[j..] can share.
  const common = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      common[i]![j] = a[i] === b[j] ? common[i + 1]![j + 1]! + 1 : Math.max(common[i + 1]![j]!, common[i]![j + 1]!);
  const changes: ChangeSpec[] = [];
  const spans: Span[] = [];
  let [i, j, was, is] = [0, 0, 0, 0];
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
    changes.push({ from, to: was, insert });
    spans.push({ from: is, to: Math.max(is, is + insert.length - 1) });
    is += insert.length;
  }
  return { changes, spans };
};
