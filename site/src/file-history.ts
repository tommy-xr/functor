// Undo per file. The editors show every file in ONE CodeMirror view, so with a
// shared history an undo just after switching to b.fun would bring back a.fun's
// text. Each file keeps its own undo steps, and the marks on what an agent wrote,
// and gets them back when reopened.

import { basicSetup } from "codemirror";
import { history, historyField } from "@codemirror/commands";
import { Compartment, Transaction } from "@codemirror/state";
import type { Extension, Text } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { setWritten, writtenIn } from "./written-lines.js";
import type { Span } from "./written-lines.js";

export interface FileHistory {
  /** `basicSetup`, with its undo history made swappable. */
  setup: Extension;
  /**
   * Replace the buffer with `path`'s text, and the undo steps with its own:
   * the ones it was closed with, or none if it is a `fresh` project's.
   */
  show(view: EditorView, path: string, source: string, fresh?: boolean): void;
  /** Drop the steps kept for a closed file, or for all of them. */
  forget(path?: string): void;
}

export const createFileHistory = (): FileHistory => {
  const steps = new Compartment();
  const left = new Map<string, { text: Text; steps: unknown; marks: Span[] }>();
  let open: string | null = null;

  return {
    // basicSetup brings a history of its own, which would outlive the swap.
    setup: [
      (basicSetup as Extension[]).filter(
        (part) => !(Array.isArray(part) && part.includes(historyField))
      ),
      steps.of(history()),
    ],
    show(view, path, source, fresh = false) {
      if (open !== null) {
        left.set(open, { text: view.state.doc, steps: view.state.field(historyField), marks: writtenIn(view.state) });
      }
      open = path;
      // Undo steps only fit the exact text they were recorded on.
      const text = view.state.toText(source);
      const kept = fresh ? null : left.get(path);
      const fits = kept?.text.eq(text) ? kept : null;
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
        effects: steps.reconfigure([]),
      });
      view.dispatch({
        effects: [
          steps.reconfigure(fits ? [historyField.init(() => fits.steps), history()] : history()),
          setWritten.of(fits?.marks ?? []),
        ],
        annotations: Transaction.addToHistory.of(false),
      });
    },
    forget(path) {
      if (path) left.delete(path);
      else left.clear();
    },
  };
};
