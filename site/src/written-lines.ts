// The lines an agent wrote, marked in the editor (`.written`).

import { invertedEffects } from "@codemirror/commands";
import { StateEffect, StateField } from "@codemirror/state";
import type { ChangeSpec, EditorState } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";

export interface Span {
  from: number;
  to: number;
}

/** Marks the lines these spans touch, and no others. */
export const setWritten = StateEffect.define<Span[]>({
  map: (spans, changes) => spans.map(({ from, to }) => ({ from: changes.mapPos(from, 1), to: changes.mapPos(to, 1) })),
});

const marks = StateField.define({
  create: () => Decoration.none,
  update(marks, { changes, docChanged, effects, startState, state: { doc } }) {
    const set = effects.filter((effect) => effect.is(setWritten)).at(-1);
    if (!docChanged && !set) return marks;
    const lines = new Set<number>();
    if (set) {
      for (const { from, to } of set.value) {
        const last = doc.lineAt(to).number;
        for (let n = doc.lineAt(from).number; n <= last; n++) lines.add(doc.line(n).from);
      }
    } else {
      // A mark stays with its line when one is put in above, and goes when the line does.
      marks.between(0, startState.doc.length, (at) => {
        const end = startState.doc.lineAt(at).to;
        let gone = false;
        changes.iterChangedRanges((from, to) => (gone ||= from < to && from <= at && to >= end));
        if (!gone) lines.add(doc.lineAt(changes.mapPos(at, 1)).from);
      });
    }
    return Decoration.set([...lines].map((at) => Decoration.line({ class: "written" }).range(at)), true);
  },
  provide: (field) => EditorView.decorations.from(field),
});

/** What is marked, for `setWritten` to put back. */
export const writtenIn = (state: EditorState): Span[] => {
  const spans: Span[] = [];
  state.field(marks, false)?.between(0, state.doc.length, (at) => void spans.push({ from: at, to: at }));
  return spans;
};

export const written = [
  marks,
  // Undoing an edit that set or lost marks puts them back. Marks alone are not an undo step.
  invertedEffects.of(({ docChanged, effects, startState, state }) =>
    docChanged && (effects.some((effect) => effect.is(setWritten)) || state.field(marks).size < startState.field(marks).size)
      ? [setWritten.of(writtenIn(startState))]
      : []
  ),
];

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
  if (!a.length || !b.length || a.length * b.length > MOST) [a, b] = [[a.join("")], [b.join("")]];
  // At i * wide + j: how many lines a[i..] and b[j..] can share.
  const wide = b.length + 1;
  const common = new Uint32Array((a.length + 1) * wide);
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      common[i * wide + j] =
        a[i] === b[j]
          ? common[(i + 1) * wide + j + 1]! + 1
          : Math.max(common[(i + 1) * wide + j]!, common[i * wide + j + 1]!);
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
      if (j === b.length || (i < a.length && common[(i + 1) * wide + j]! >= common[i * wide + j + 1]!)) was += a[i++]!.length;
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
