// Live language intelligence for the sandbox's editor: loads the small
// functor-lang analysis wasm (built by `npm run build:lang-wasm`, copied to
// dist/pkg/ by build.mjs) and turns its type diagnostics into CodeMirror lint
// underlines, plus hover types, inlay hints, and signature codelenses.
// The sandbox registers a context provider (setLangContext) so every pass runs
// over the whole file set with sibling modules resolved; without one (the hero
// and demo editors) a pass analyzes the single buffer.
// Optional by design — if the pkg is absent or fails to init, the setup
// resolves to [] and the editor works exactly as before (no analysis, no
// console spam beyond one info line).
//
// The parsed analyze result is memoized per doc string (analyzeCached) so the
// SAME pass backs the linter, the inlays, and the lenses — one analyze per doc
// version, never a second. The lint source runs the analyze (debounced); the
// decoration StateField only PEEKS the cache and refreshes when the lint pass
// has filled it, so inlays/lenses lag the doc by the lint debounce (acceptable
// and cheaper than a second scheduler) instead of re-analyzing on every key.

import { forceLinting, linter } from "@codemirror/lint";
import type { Diagnostic } from "@codemirror/lint";
import {
  Decoration,
  EditorView,
  GutterMarker,
  ViewPlugin,
  WidgetType,
  gutter,
  hoverTooltip,
  showTooltip,
} from "@codemirror/view";
import type { DecorationSet, Tooltip, ViewUpdate } from "@codemirror/view";
import { RangeSet, StateEffect, StateField } from "@codemirror/state";
import type { EditorState, Extension, Range, Text, Transaction } from "@codemirror/state";
import type { CompletionContext } from "@codemirror/autocomplete";
import { functorLangLanguage } from "./functor-lang.js";
import { fileName as pathFileName } from "./protocol.js";
import type { ProjectFile } from "./protocol.js";
import type { StatusBar } from "./status-bar-store.js";
import { fromValueJson } from "./wire-value.js";
import type { WireValue } from "./wire-value.js";

// --- The analysis wasm's boundary ----------------------------------------------
// The glue module is fetched at runtime (not bundled), so nothing here is
// checked against the generated .d.ts; these signatures mirror
// tools/functor-lang-wasm/src/lib.rs. Every entry point returns a JSON STRING
// (hover returns "" — not JSON — when there is nothing to show) and never
// throws for ordinary failures.

type AnalyzeFn = (src: string) => string;
type AnalyzeProjectFn = (filesJson: string, active: string) => string;
type HoverFn = (src: string, offset: number) => string;
type HoverProjectFn = (filesJson: string, active: string, offset: number) => string;
type CompleteFn = (src: string, offset: number) => string;
type CompleteProjectFn = (filesJson: string, active: string, offset: number) => string;
type ExpectsProjectFn = (filesJson: string, active: string, budget: number) => string;
type ResetFn = () => void;

/**
 * The wasm-bindgen glue's exports, as this module uses them. Everything but
 * `default` (the init) is OPTIONAL: an older or partial bundle can be missing
 * an export, which the setup below detects — a missing `default` is not
 * separately checked, its call simply throws into the same catch.
 */
interface LangWasm {
  default: () => Promise<unknown>;
  functor_lang_analyze?: AnalyzeFn;
  functor_lang_analyze_project?: AnalyzeProjectFn;
  functor_lang_hover?: HoverFn;
  functor_lang_hover_project?: HoverProjectFn;
  functor_lang_complete?: CompleteFn;
  functor_lang_complete_project?: CompleteProjectFn;
  functor_lang_expects_project?: ExpectsProjectFn;
  functor_lang_reset?: ResetFn;
}

/** One `analyze` diagnostic. The wasm only ever emits `"error"`. */
interface AnalyzeDiagnostic {
  from: number;
  to: number;
  message: string;
  severity: "error";
}

/**
 * The parsed `analyze` / `analyze_project` payload; all three keys are
 * present. `inlays`/`lenses` are NULL (together) when the check pass didn't
 * run — a parse/link failure mid-typing — meaning "keep the previous set";
 * an empty array is authoritative (clears them). Diagnostics are always
 * fresh. An inlay is a parameter's type, or a `!` after a call that reads host
 * state, with the class and the path to the read as its `tooltip`.
 */
interface AnalyzeResult {
  diagnostics: AnalyzeDiagnostic[];
  inlays: { pos: number; label: string; tooltip: string | null }[] | null;
  lenses: { from: number; text: string }[] | null;
}

/** The parsed `hover` payload (the empty string means "nothing to show"). */
interface HoverInfo {
  from: number;
  to: number;
  text: string;
}

/** The wasm's completion kinds (`kind_str` in the wasm crate). */
type CompletionKind = "function" | "value" | "module" | "keyword" | "constructor" | "field";

/** One `complete` candidate; `detail` is emitted as `null`, not omitted. */
interface CompletionItem {
  label: string;
  detail: string | null;
  kind: CompletionKind;
}

/** The parsed `complete` payload. */
interface CompletionResponse {
  items: CompletionItem[];
}

/** The states `expects_project` reports; `running` is this module's own. */
type ExpectState = "pass" | "fail" | "error" | "unrunnable";
type MarkerState = ExpectState | "running";

/** One `expects_project` row; `detail` is emitted as `null`, not omitted. */
interface ExpectRow {
  from: number;
  state: ExpectState;
  detail: string | null;
}

// The runtime import specifier resolves to the glue esbuild leaves external
// (see build.mjs `external`), copied to /pkg/ at build time — NOT bundled.
const PKG_URL = "/pkg/functor_lang_wasm.js";

// The six required entry points are installed as a UNIT by setupLangIntel (a
// bundle missing any one of them degrades wholesale), so a null check on the
// single-file half proves the `*_project` half — hence the `!` at those three
// call sites. The two optional exports are each checked on their own.
let analyzeFn: AnalyzeFn | null = null; // set once the wasm is ready
let hoverFn: HoverFn | null = null;
let completeFn: CompleteFn | null = null;
let analyzeProjectFn: AnalyzeProjectFn | null = null;
let hoverProjectFn: HoverProjectFn | null = null;
let completeProjectFn: CompleteProjectFn | null = null;
let resetFn: ResetFn | null = null; // clears the wasm completion cache — optional export
let expectsProjectFn: ExpectsProjectFn | null = null; // optional export
let lastKey: string | null = null;
let lastResult: AnalyzeResult | null = null;
let lastExpectKey: string | null = null;
let lastExpectRows: ExpectRow[] | null = null;

// The browser's per-lint-pass step budget for inline `expect` tests: bounds
// main-thread work (see run_expects_budgeted — total interpreter work is
// O(budget)). Modest by design: this runs synchronously in the lint pass.
const EXPECT_BUDGET = 200_000;

// The multi-file seam: the host registers a provider returning the
// whole file set (`[{ path, source }]`, entry first) plus the active path;
// every analysis then runs project-wide — sibling modules resolve — with the
// active file's source swapped for the live editor doc. Null (the
// default) keeps the single-file calls.
let contextFn: LangContextProvider | null = null;

/** The whole file set plus the active path, as the host reports them. */
interface LangContext {
  active: string;
  files: ProjectFile[];
}

// Read defensively (hence `Partial`): a provider mid-teardown can answer with
// neither field, which falls back to single-file mode.
type LangContextProvider = () => Partial<LangContext> | null | undefined;

export const setLangContext = (fn: LangContextProvider) => {
  contextFn = fn;
};

/** The `*_project` call arguments for one analysis pass. */
interface ProjectArgs {
  filesJson: string;
  active: string;
}

// The `*_project` call args for the live `docString`, or null in single-file
// mode (no provider, or a provider mid-teardown returning junk).
const projectArgs = (docString: string): ProjectArgs | null => {
  if (!contextFn) return null;
  // The `{}` fallback is typed so its (absent) fields still destructure.
  const { active, files } = contextFn() ?? ({} as Partial<LangContext>);
  if (!active || !Array.isArray(files)) return null;
  const withLive = files.map((f) => ({
    path: f.path,
    source: f.path === active ? docString : f.source,
  }));
  return { filesJson: JSON.stringify(withLive), active };
};

// The memo key covers everything an analysis depends on: in project mode the
// serialized file set + active path (so a file switch or sibling edit is a
// fresh analysis), in single-file mode just the doc.
const cacheKey = (docString: string, args: ProjectArgs | null) =>
  args ? `${args.active}\x00${args.filesJson}` : docString;

// Clear the wasm completion last-good cache — called by the sandbox when the
// editor document is wholly replaced (example switch, inline load, reset) so
// stale candidates from the previous program can't leak into the new one. A
// no-op when analysis is degraded/unavailable.
export const resetIntel = () => {
  if (resetFn) resetFn();
};

// Run analyze at most once per distinct (doc, context) key. Returns the parsed
// `{ diagnostics, inlays, lenses }`, or null when the wasm isn't loaded.
export const analyzeCached = (docString: string): AnalyzeResult | null => {
  if (!analyzeFn) return null;
  const args = projectArgs(docString);
  const key = cacheKey(docString, args);
  if (key === lastKey) return lastResult;
  let result: AnalyzeResult;
  try {
    result = JSON.parse(
      args ? analyzeProjectFn!(args.filesJson, args.active) : analyzeFn(docString)
    );
  } catch {
    // A genuine wasm trap / malformed JSON — the analyzer itself is broken,
    // not the buffer. The empty (authoritative) result, NOT the null keep-
    // stale one: null here would pin the last decorations forever.
    result = { diagnostics: [], inlays: [], lenses: [] };
  }
  lastKey = key;
  lastResult = result;
  return result;
};

/** The errors in every file of a project, as `game.fun:3: …`; none while the analyzer is loading. */
export const projectErrors = (files: ProjectFile[]): string[] =>
  files.flatMap(({ path, source }) => {
    if (!analyzeProjectFn) return [];
    let found: AnalyzeResult;
    try {
      found = JSON.parse(analyzeProjectFn(JSON.stringify(files), path));
    } catch {
      return []; // as in `analyzeCached`: the analyzer broke, not the code
    }
    // A file that doesn't parse is reported in every other one too, by name.
    const elsewhere = (message: string) =>
      files.some((file) => file.path !== path && message.startsWith(`${pathFileName(file.path)}: `));
    return found.diagnostics
      .filter(({ severity, message }) => severity === "error" && !elsewhere(message))
      .map(({ from, message }) => `${pathFileName(path)}:${source.slice(0, from).split("\n").length}: ${message}`);
  });

// Raw completion at a UTF-16 offset — the test/introspection seam
// (window.__lang.complete). Returns the parsed `{ items }`, or null when the
// wasm isn't loaded.
export const completeAt = (src: string, offset: number): CompletionResponse | null => {
  if (!completeFn) return null;
  try {
    return JSON.parse(completeFn(src, offset));
  } catch {
    return null;
  }
};

// Read the memoized result WITHOUT running analyze: returns it only when it is
// already current for `docString`, else null. The decoration field uses this so
// it never triggers an analyze of its own (the lint source is the sole caller
// that fills the cache).
const peekCached = (docString: string): AnalyzeResult | null =>
  analyzeFn && cacheKey(docString, projectArgs(docString)) === lastKey ? lastResult : null;

// The host page can observe each lint pass's diagnostics (the status bar's
// Problems panel) — called with the same clamped list the linter gets.
type DiagnosticsListener = (diagnostics: Diagnostic[]) => void;

let diagnosticsListener: DiagnosticsListener | null = null;
export const onDiagnostics = (fn: DiagnosticsListener) => {
  diagnosticsListener = fn;
};

// analyze offsets are whole-document UTF-16 — CodeMirror's native unit — so
// they map straight across; clamp defensively to the current doc length.
const toDiagnostics = (view: EditorView): Diagnostic[] => {
  const doc = view.state.doc;
  const result = analyzeCached(doc.toString());
  // The lint pass just refreshed the cache for this doc; nudge the decoration
  // field to re-read it (the initial doc lands here too, so inlays/lenses show
  // on load — not only after the first edit).
  scheduleRefresh(view);
  const len = doc.length;
  const diagnostics: Diagnostic[] =
    !result || !Array.isArray(result.diagnostics)
      ? []
      : result.diagnostics.map((d) => {
          const from = Math.max(0, Math.min(d.from | 0, len));
          const to = Math.max(from, Math.min(d.to | 0, len));
          return { from, to, severity: d.severity || "error", message: d.message || "" };
        });
  // Inline expect tests ride the same heartbeat: refresh the gutter, and
  // surface failing/erroring expects as diagnostics too (squiggle + the
  // Problems panel carry the decomposed actual-vs-expected detail).
  const rows = expectRowsCached(doc.toString(), diagnostics.length === 0);
  if (rows !== null) {
    const marks = expectSetFor(rows, doc);
    queueMicrotask(() => {
      // Dispatch outside the lint pass; skip if another edit landed first
      // (its demote-to-running already superseded this set).
      if (view.state.doc === doc) view.dispatch({ effects: setExpects.of(marks) });
    });
    for (const row of rows) {
      if (row.state !== "fail" && row.state !== "error") continue;
      const from = Math.max(0, Math.min(row.from | 0, len));
      const to = Math.min(from + "expect".length, len);
      diagnostics.push({
        from,
        to,
        severity: "error",
        message: `expect ${row.state === "fail" ? "failed" : "errored"}${row.detail ? `: ${row.detail}` : ""}`,
      });
    }
    diagnostics.sort((a, z) => a.from - z.from);
  }
  if (diagnosticsListener) diagnosticsListener(diagnostics);
  return diagnostics;
};

// --- Hover types --------------------------------------------------------------
// Ask the wasm for the type under the cursor (UTF-16 offset == CodeMirror pos)
// and render it monospace in a small calm-theme tooltip. One source serves two
// triggers: the pointer (hoverTooltip below) and Vim's `gh` at the caret
// (showHoverAtCursor).
const hoverSourceAt = (view: EditorView, pos: number, atCaret = false): Tooltip | null => {
  if (!hoverFn) return null;
  // The live value first (the paused inspector's inline-vs-hover policy:
  // previews render inline, the FULL value lives here). ALL recorded sites
  // answer — including reads the inline dedup suppressed. Half-open bounds —
  // the character AT nameEnd is the operator/space after the name.
  const hit = liveSites.find((s) => pos >= s.nameStart && pos < s.nameEnd);
  const live = hit
    ? {
        name: hit.b.name,
        value: hit.b.value,
        count: hit.b.count || 1,
        range:
          (hit.b.count || 1) > 1 &&
          typeof hit.b.min === "number" &&
          typeof hit.b.max === "number" &&
          hit.b.min < hit.b.max
            ? `${shortNumbers(String(hit.b.min))}…${shortNumbers(String(hit.b.max))}`
            : null,
        nameStart: hit.nameStart,
        nameEnd: hit.nameEnd,
      }
    : null;
  const doc = view.state.doc.toString();
  const mark = readMarkAt(view.state, pos, atCaret);
  let info: HoverInfo | null;
  try {
    // Over a `!`, hover the name before it.
    const at = mark?.pos === pos ? pos - 1 : pos;
    const args = projectArgs(doc);
    info = JSON.parse(
      (args ? hoverProjectFn!(args.filesJson, args.active, at) : hoverFn(doc, at)) || ""
    );
  } catch {
    info = null;
  }
  if (!info?.text) info = null;
  if (!live && !info && !mark) return null;
  // Clamp to the current doc, exactly like toDiagnostics/buildDecorations: the
  // wasm offsets can lag the live buffer by a keystroke.
  const len = view.state.doc.length;
  // A mark can have no type to show: in an `expect`, or while the code is broken.
  const range = info ?? { from: pos, to: mark?.pos ?? pos };
  const from = live ? live.nameStart : Math.max(0, Math.min(range.from | 0, len));
  const to = live ? live.nameEnd : Math.max(from, Math.min(range.to | 0, len));
  return {
    pos: from,
    end: to,
    create: () => {
      const dom = document.createElement("div");
      dom.className = "cm-hover-type";
      if (live) {
        const line = document.createElement("div");
        line.className = "cm-hover-live";
        line.textContent =
          live.count > 1
            ? `${live.name} = ${live.value} (×${live.count}${live.range ? `, range ${live.range}` : ""})`
            : `${live.name} = ${live.value}`;
        dom.appendChild(line);
      }
      if (info) {
        const line = document.createElement("div");
        line.textContent = info.text;
        dom.appendChild(line);
      }
      if (mark) {
        const line = document.createElement("div");
        line.className = "cm-hover-reads";
        line.textContent = mark.tooltip;
        dom.appendChild(line);
      }
      return { dom };
    },
  };
};

// An edit, or the analysis that follows it, can change what a tooltip says: it
// closes.
const outdatesHover = (tr: Transaction) =>
  tr.docChanged || tr.effects.some((e) => e.is(refreshDecorations) || e.is(clearDecorations));

const hoverTypes = hoverTooltip((view, pos) => hoverSourceAt(view, pos), {
  hideOn: outdatesHover,
});

// --- Keyboard hover (Vim `gh`) -------------------------------------------------
// The same tooltip, summoned at the caret instead of the pointer. It clears on
// any edit or cursor motion, so ordinary Vim navigation dismisses it.
const setCursorHover = StateEffect.define<Tooltip | null>();

const cursorHover = StateField.define<Tooltip | null>({
  create: () => null,
  update(value, tr) {
    if (value && (outdatesHover(tr) || tr.selection)) value = null;
    for (const effect of tr.effects) if (effect.is(setCursorHover)) value = effect.value;
    return value;
  },
  provide: (field) => showTooltip.from(field),
});

/** Show the type/live-value tooltip at the main cursor (Vim's `gh`). */
export const showHoverAtCursor = (view: EditorView): boolean => {
  const tooltip = hoverSourceAt(view, view.state.selection.main.head, true);
  view.dispatch({
    effects: setCursorHover.of(tooltip ? { ...tooltip, above: true } : null),
  });
  return tooltip !== null;
};

// --- Autocomplete -------------------------------------------------------------
// A CodeMirror completion source backed by the wasm's scope-aware `complete`.
// Registered via the language's `data` facet (below), so basicSetup's
// `autocompletion()` picks it up through `languageDataAt("autocomplete")` — no
// second popup, and in degraded mode (no wasm) it is simply never registered.

// Map the wasm's completion kind to a CodeMirror `type`, so the built-in icons
// render (function/variable/namespace/keyword/enum/property all have glyphs).
const KIND_TO_TYPE: Partial<Record<CompletionKind, string>> = {
  function: "function",
  value: "variable",
  module: "namespace",
  keyword: "keyword",
  constructor: "enum",
  field: "property",
};

// Fires on explicit trigger (Ctrl-Space), after a `.`, or while typing a word.
// Returns `validFor` so CodeMirror filters the list client-side as more word
// chars are typed — one wasm call per token, not per keystroke.
//
// The result is left structurally typed rather than annotated `CompletionResult`:
// `type`/`detail` are written as an explicit `undefined` (which CodeMirror reads
// as absent), and `exactOptionalPropertyTypes` rejects that against the optional
// fields of `Completion` — annotating would mean changing the emitted object.
const functorCompletions = (context: CompletionContext) => {
  if (!completeFn) return null;
  const word = context.matchBefore(/[A-Za-z_]\w*/);
  const afterDot = context.pos > 0 && context.state.sliceDoc(context.pos - 1, context.pos) === ".";
  if (!context.explicit && !afterDot && !word) return null;
  let items: CompletionItem[];
  try {
    const doc = context.state.doc.toString();
    const args = projectArgs(doc);
    items = JSON.parse(
      args
        ? completeProjectFn!(args.filesJson, args.active, context.pos)
        : completeFn(doc, context.pos)
    ).items;
  } catch {
    return null;
  }
  if (!Array.isArray(items) || items.length === 0) return null;
  return {
    from: word ? word.from : context.pos,
    options: items.map((it) => ({
      label: it.label,
      type: KIND_TO_TYPE[it.kind],
      detail: it.detail || undefined,
    })),
    validFor: /^\w*$/,
  };
};

// --- Inlay hints + codelenses (one StateField) --------------------------------
// Block decorations (the codelenses) MUST come from a StateField, not a
// ViewPlugin — CodeMirror rejects block decorations from plugins. Inlays ride
// along in the same field so both share the one cache-driven refresh.

class InlayWidget extends WidgetType {
  declare readonly label: string;
  declare readonly tooltip: string | null;

  constructor(label: string, tooltip: string | null) {
    super();
    this.label = label;
    this.tooltip = tooltip;
  }
  eq(other: InlayWidget) {
    return other.label === this.label;
  }
  toDOM() {
    const span = document.createElement("span");
    span.className = "cm-inlay";
    span.textContent = this.label;
    return span;
  }
  ignoreEvent() {
    return true;
  }
}

class LensWidget extends WidgetType {
  declare readonly text: string;
  declare readonly indent: number;

  constructor(text: string, indent: number) {
    super();
    this.text = text;
    this.indent = indent;
  }
  eq(other: LensWidget) {
    return other.text === this.text && other.indent === this.indent;
  }
  toDOM() {
    const div = document.createElement("div");
    div.className = "cm-lens";
    div.textContent = this.text;
    if (this.indent) div.style.paddingLeft = `${this.indent}ch`;
    return div;
  }
  ignoreEvent() {
    return true;
  }
}

// Build the combined decoration set from the CACHED analysis for this doc, or
// null when the cache is stale/empty (the field then keeps what it has).
const buildDecorations = (state: EditorState): DecorationSet | null => {
  const result = peekCached(state.doc.toString());
  if (!result) return null;
  // Null inlays/lenses = the pass didn't run (a transient parse error while
  // typing): keep the previous set, mapped through the edits. Dropping the
  // block-widget lenses here would reflow the whole buffer on every broken
  // keystroke. Diagnostics still refresh — only the decorations hold.
  if (result.inlays == null || result.lenses == null) return null;
  const doc = state.doc;
  const len = doc.length;
  const ranges: Range<Decoration>[] = [];
  for (const it of result.inlays) {
    const pos = Math.max(0, Math.min(it.pos | 0, len));
    ranges.push(
      Decoration.widget({
        widget: new InlayWidget(String(it.label ?? ""), it.tooltip),
        side: 1,
      }).range(pos)
    );
  }
  for (const it of result.lenses) {
    const from = Math.max(0, Math.min(it.from | 0, len));
    const line = doc.lineAt(from);
    ranges.push(
      Decoration.widget({
        widget: new LensWidget(String(it.text ?? ""), from - line.from),
        block: true,
        side: -1,
      }).range(line.from)
    );
  }
  return Decoration.set(ranges, true);
};

// A signal to re-derive decorations from the (freshly filled) cache.
const refreshDecorations = StateEffect.define<null>();

// A signal to drop all decorations NOW (file switch / topology change): the
// current set belongs to the outgoing context, and the keep-on-stale rule
// below would otherwise show it against the incoming doc until the debounced
// lint pass lands.
const clearDecorations = StateEffect.define<null>();

// The editor now shows a different document or file-set shape (a file
// switch, file create/delete): drop the outgoing decorations immediately and
// force a fresh lint pass — a topology change alone doesn't change the doc,
// so the linter would otherwise never rerun. The effect trips the linter's
// `needsRefresh` (forceLinting alone only flushes an already-pending query);
// safe before setup resolves (the effect is simply unhandled without it).
export const refreshIntel = (view: EditorView) => {
  view.dispatch({ effects: clearDecorations.of(null) });
  forceLinting(view);
};

// True when a transaction carries the clear signal — the linter must re-query
// even though the doc is unchanged (the analysis context changed under it).
const contextChanged = (update: ViewUpdate) =>
  update.transactions.some((tr) => tr.effects.some((e) => e.is(clearDecorations)));

// Fired from the lint source after it fills the cache; a rAF avoids dispatching
// mid-update. Only refreshes when the cache is current, so a keystroke landing
// in the same frame doesn't clear the decorations.
const scheduleRefresh = (view: EditorView) =>
  requestAnimationFrame(() => view.dispatch({ effects: refreshDecorations.of(null) }));

// Decorate the INITIAL doc once, without waiting for an edit: the linter's
// first pass isn't guaranteed to fire on load, so this one-shot analyzes the
// starting buffer and refreshes. Ongoing edits are covered by the lint pass
// (scheduleRefresh), so this fires exactly once.
const initialRefresh = ViewPlugin.fromClass(
  class {
    constructor(view: EditorView) {
      requestAnimationFrame(() => {
        analyzeCached(view.state.doc.toString());
        view.dispatch({ effects: refreshDecorations.of(null) });
      });
    }
  }
);

const decorationField = StateField.define<DecorationSet>({
  create: (state) => buildDecorations(state) || Decoration.none,
  update(value, tr) {
    let decos = value;
    // Keep decorations glued to their text between refreshes (no jitter under a
    // keystroke storm) — they only re-derive when the lint pass refreshes.
    // A `!` goes when its name is edited: it was about the old one. After a `)`
    // (`(height)!()`), when the line before it is.
    if (tr.docChanged) {
      const name = (at: number) => {
        const line = tr.startState.doc.lineAt(at);
        return line.from + (line.text.slice(0, at - line.from).match(/[\w.]+$/)?.index ?? 0);
      };
      decos = decos
        .update({
          filter: (at, _to, deco) =>
            !deco.spec.widget?.tooltip || !tr.changes.touchesRange(name(at), at),
        })
        .map(tr.changes);
    }
    for (const effect of tr.effects) {
      if (effect.is(refreshDecorations)) {
        const built = buildDecorations(tr.state);
        if (built) decos = built; // null == stale cache: keep the mapped set
      }
      if (effect.is(clearDecorations)) decos = Decoration.none;
    }
    return decos;
  },
  provide: (f) => EditorView.decorations.from(f),
});

// The `!` on the name at `pos`. A pointer over the `!` itself is at the name's
// end; a caret there is on the next character. Read from the drawn decorations,
// so a mark kept through broken code still explains itself.
const readMarkAt = (state: EditorState, pos: number, atCaret: boolean) => {
  const line = state.doc.lineAt(pos);
  const end = pos + state.sliceDoc(pos, line.to).match(/^\w*/)![0].length;
  if (end === pos && atCaret) return null;
  let mark: { pos: number; tooltip: string } | null = null;
  state.field(decorationField).between(end, end, (at, _to, deco) => {
    const tooltip: string | null | undefined = deco.spec.widget?.tooltip;
    if (at === end && tooltip) mark = { pos: at, tooltip };
  });
  return mark as { pos: number; tooltip: string } | null;
};

// --- Live values (paused-inspector overlay) ------------------------------------
// The player relays the paused trace (`functor-inspector-trace` postMessage,
// see site/player.html); the host page hands it to `setLiveTrace`. While the
// game is paused and the buffer matches the trace's source hash, every
// recorded site renders an inline `= preview` next to its name — binders and
// variable reads — and hovering a name shows the FULL value. Any edit clears
// the overlay instantly (the hash no longer matches; the page's push loop
// delivers a fresh trace after the hot reload).

// --- The paused trace's wire shape ---------------------------------------------
// Built by `serde_json::json!` in runtime/functor-runtime-common/src/inspector.rs
// and relayed VERBATIM by site/player.html, so these mirror that producer: the
// frame-scoped keys exist only in the paused document, and a binding's
// `min`/`max` are omitted (never null) and always travel together. Offsets are
// file-local UTF-8 BYTE offsets — unlike the wasm's UTF-16 ones.
//
// Nothing validates the payload beyond its `type` and source window, so the
// module keeps reading it defensively even where the producer is unconditional.

interface TraceSource {
  file: string;
  hash: string;
}

interface TraceBinding {
  name: string;
  file: string;
  start: number;
  end: number;
  value: string;
  preview: string;
  kind: "primitive" | "composite";
  site: "binder" | "ref";
  count: number;
  // Omitted unless BOTH are recorded; a non-finite observation (NaN/±∞) has no
  // JSON number, so serde writes it as null — hence the `typeof … === "number"`
  // guards at both read sites.
  min?: number | null;
  max?: number | null;
}

interface TraceInvocation {
  entry: string;
  index: number;
  count: number;
  provenance: string;
  ghost: boolean;
  result: string;
  result_preview: string;
  /** The result as STRUCTURE — the runtime's `value_to_json` grammar, which
   * `fromValueJson` converts into the tree's `WireValue` (see wire-value.ts).
   * Optional: an older runtime (or a relay from one) has only the text. */
  result_json?: unknown;
  /** The producer's whole-document JSON budget refused this result — the
   * `result_json` above is the `{"$truncated": …}` marker, and the `result`
   * text beside it is still complete. */
  result_json_truncated?: boolean;
  truncated: boolean;
  bindings: TraceBinding[];
}

interface CoverageSite {
  start: number;
  /** Signed frame offsets from the paused frame (negative = earlier). */
  frames: number[];
}

interface InspectorTraceDoc {
  paused: boolean;
  sources: TraceSource[];
  invocations: TraceInvocation[];
  /** Paused-only keys — absent entirely from the unpaused document. */
  frame?: number;
  tts?: number;
  coverage?: Record<string, CoverageSite[]>;
  runnable?: Record<string, number[]>;
}

/** A recorded site, with its span converted to UTF-16 and its name located. */
interface LiveSite {
  b: TraceBinding;
  offset: number;
  nameStart: number;
  nameEnd: number;
}

/** One inline overlay hint (also the `window.__lang.liveHints` e2e seam). */
interface LiveHint {
  offset: number;
  label: string;
  name: string;
  value: string;
  count: number;
  range: string | null;
  nameStart: number;
  nameEnd: number;
}

class LiveValueWidget extends WidgetType {
  declare readonly label: string;

  constructor(label: string) {
    super();
    this.label = label;
  }
  eq(other: LiveValueWidget) {
    return other.label === this.label;
  }
  toDOM() {
    const span = document.createElement("span");
    span.className = "cm-live-value";
    span.textContent = this.label;
    return span;
  }
  ignoreEvent() {
    return true;
  }
}

const setLiveOverlay = StateEffect.define<LiveHint[]>();

// The current overlay's hint data, kept in lockstep with the decoration
// field below — plus ALL recorded sites for the buffer (hover searches every
// site, not just the per-line dedup winners: the second `x` in `x + x` still
// hovers to its value).
let liveHints: LiveHint[] = [];
let liveSites: LiveSite[] = [];

const liveField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    // Any edit invalidates the overlay wholesale — the trace's source hash no
    // longer matches, and honest absence beats drifted values. A fresh trace
    // re-populates after the reload round-trips.
    if (tr.docChanged) {
      liveHints = [];
      liveSites = [];
      return Decoration.none;
    }
    for (const effect of tr.effects) {
      if (effect.is(setLiveOverlay)) {
        liveHints = effect.value;
        return Decoration.set(
          effect.value.map((h) =>
            Decoration.widget({ widget: new LiveValueWidget(h.label), side: 1 }).range(h.offset)
          ),
          true
        );
      }
      if (effect.is(clearDecorations)) {
        liveHints = [];
        liveSites = [];
        return Decoration.none;
      }
    }
    return value;
  },
  provide: (f) => EditorView.decorations.from(f),
});

// The trace + selection state, module-level like the analysis caches.
let liveTrace: InspectorTraceDoc | null = null; // the last paused trace doc (null while playing)
let selectedExec = new Map<string, number>(); // entry name → selected execution index
let liveRefreshToken = 0; // supersedes in-flight async hash checks

// The 0-based line of `offset` in `source`.
const lineOf = (source: string, offset: number) => {
  let line = 0;
  for (let i = 0; i < offset && i < source.length; i++) {
    if (source.charCodeAt(i) === 10) line += 1;
  }
  return line;
};

// Trace spans are UTF-8 BYTE offsets into the file text; JS strings and
// CodeMirror positions count UTF-16 code units. Returns a byte→UTF-16 lookup
// array, or null for pure-ASCII sources (identity — the common case).
const byteToUtf16 = (source: string): number[] | null => {
  let ascii = true;
  for (let i = 0; i < source.length; i++) {
    if (source.charCodeAt(i) > 127) {
      ascii = false;
      break;
    }
  }
  if (ascii) return null;
  const map: number[] = [];
  let bytes = 0;
  let units = 0;
  for (const ch of source) {
    // `for…of` over a string yields whole code points, so this is never empty.
    const cp = ch.codePointAt(0)!;
    const width = cp <= 0x7f ? 1 : cp <= 0x7ff ? 2 : cp <= 0xffff ? 3 : 4;
    for (let k = 0; k < width; k++) map[bytes + k] = units;
    bytes += width;
    units += ch.length;
  }
  map[bytes] = units;
  return map;
};

// Locate the binder name inside its recorded span (the LSP's rule): spans are
// name-precise except `let [mut] name =` regions, where we scan FORWARD past
// the keywords (a type annotation or comment inside the region can contain
// the name too). Returns the offset just after the name, or span end.
const hintOffset = (source: string, b: { name: string; start: number; end: number }) => {
  const region = source.slice(b.start, b.end);
  const atName = (i: number) => {
    if (!region.startsWith(b.name, i)) return false;
    const next = region[i + b.name.length];
    return !(next && /[A-Za-z0-9_]/.test(next));
  };
  if (atName(0)) return b.start + b.name.length;
  let i = 0;
  for (const keyword of ["let", "mut"]) {
    if (region.startsWith(keyword, i)) {
      i += keyword.length;
      while (i < region.length && /\s/.test(region[i])) i += 1;
      if (atName(i)) return b.start + i + b.name.length;
    }
  }
  const found = region.lastIndexOf(b.name);
  return found >= 0 ? b.start + found + b.name.length : b.end;
};

// The wire's file name for the buffer being edited — the name the TRACE uses,
// which is what every recorded site is keyed by. In project mode it is the
// active path resolved against the trace's own naming: "My game" has flat
// modules, which come back identical, while a sample has site paths
// (`examples/netpong/server.fun`) that the runtime reports by their file name
// (`server.fun`, the module stem). Matching exactly first keeps flat names
// unambiguous, and a name match is trusted only when exactly one source
// carries it — two pushed paths sharing a stem hide the overlay rather than
// bind it to the wrong file. Without a context provider there is one user file
// and it is it.
const liveFileName = (docString: string): string | null => {
  const sources = liveTrace?.sources || [];
  const args = projectArgs(docString);
  if (args) {
    const exact = sources.find((source) => source.file === args.active);
    if (exact) return exact.file;
    const named = sources.filter(
      (source) => pathFileName(source.file) === pathFileName(args.active)
    );
    return named.length === 1 ? named[0].file : null;
  }
  return sources.length === 1 ? sources[0].file : null;
};

// The selected executions' recorded sites for `fileName`, with spans
// CONVERTED to UTF-16 (`byteToUtf16`) and name-located (`hintOffset`) —
// `[{ b, offset, nameStart, nameEnd }]` for every site (hover searches all
// of them; the inline dedup happens in liveHintsFor).
// `liveTrace` is non-null here and in coverageSetFor: both are reached only
// through refreshLive's paused guard, and a trace arriving during its await
// supersedes the token before either runs.
const liveSitesFor = (fileName: string, source: string): LiveSite[] => {
  const conv = byteToUtf16(source);
  const invs = (liveTrace!.invocations || []).filter((i) => !i.ghost);
  const sites: LiveSite[] = [];
  for (const entry of new Set(invs.map((i) => i.entry))) {
    const group = invs.filter((i) => i.entry === entry);
    const count = Math.max(1, ...group.map((i) => i.count || 1));
    const sel = (selectedExec.get(entry) || 0) % count;
    const inv = group.find((i) => i.index === sel) || group[0];
    for (const b of inv.bindings || []) {
      if (b.file !== fileName) continue;
      const start = conv ? conv[b.start] ?? source.length : b.start;
      const end = conv ? conv[b.end] ?? source.length : b.end;
      const offset = hintOffset(source, { ...b, start, end });
      sites.push({ b, offset, nameStart: offset - b.name.length, nameEnd: offset });
    }
  }
  return sites;
};

// Compute the overlay hints for the CURRENT buffer from the selected
// execution of each entry — the LSP's policy, ported: previews inline, one
// hint per (line, name), a binder site beats a reference, earliest read wins.
const liveHintsFor = (sites: LiveSite[], source: string): LiveHint[] => {
  const chosen = new Map<string, LiveSite>(); // `${line}\x00${name}` → { b, offset, … }
  for (const site of sites) {
    const key = `${lineOf(source, site.offset)}\x00${site.b.name}`;
    const cur = chosen.get(key);
    const wins =
      !cur ||
      (site.b.site === "binder" && cur.b.site === "ref") ||
      (!(site.b.site === "ref" && cur.b.site === "binder") && site.offset < cur.offset);
    if (wins) chosen.set(key, site);
  }
  return [...chosen.values()]
    .map(({ b, offset, nameStart, nameEnd }) => {
      // A multi-hit NUMERIC site reads as its swept range (`= 0.1…0.61
      // (×120)`) — far more informative than the last sample; hover keeps
      // the exact value. Degenerate ranges (a loop-constant) stay a value.
      const range =
        b.count > 1 && typeof b.min === "number" && typeof b.max === "number" && b.min < b.max
          ? `${shortNumbers(String(b.min))}…${shortNumbers(String(b.max))}`
          : null;
      const preview = range ?? shortNumbers(b.preview ?? b.value);
      return {
        offset,
        label: b.count > 1 ? `= ${preview} (×${b.count})` : `= ${preview}`,
        name: b.name,
        value: b.value,
        count: b.count || 1,
        range,
        nameStart,
        nameEnd,
      };
    })
    .sort((a, z) => a.offset - z.offset);
};

// Inline labels shorten long floats (0.15000000782310963 → 0.15) — full-
// precision noise makes dense lines unreadable; hover keeps the exact value.
// Quoted segments pass through untouched: a STRING value containing
// number-like text ("lat: 37.7749295") must never be rewritten.
const shortNumbers = (text: string | null | undefined) =>
  String(text ?? "")
    .split(/("(?:[^"\\]|\\.)*")/)
    .map((part, i) =>
      i % 2
        ? part
        : part.replace(/-?\d+\.\d{6,}(?:e-?\d+)?/g, (m) => String(Number(Number(m).toPrecision(5))))
    )
    .join("");

const sha256Hex = async (text: string): Promise<string> => {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
};

// --- Recency gutter -----------------------------------------------------------
// Colors each line by when it last EXECUTED, from the trace's coverage window
// (a ±120-frame journal ring the runtime replays coverage-only at pause):
//   now    (green) — ran on the paused frame
//   before (cyan)  — ran only on earlier frames in the window
//   after  (pink)  — ran on later frames (visible when scrubbed back)
//   dark           — runnable (an expression starts there) but never ran
// Lines with no runnable position (comments, blanks) stay unmarked. A line
// that ran both before and after (never now) takes the NEAREST frame's color,
// tie → before.

/** How recently a line last executed, relative to the paused frame. */
type CovState = "now" | "before" | "after" | "dark";

class CovMarker extends GutterMarker {
  declare readonly state: CovState;

  constructor(state: CovState) {
    super();
    this.state = state;
  }
  eq(other: CovMarker) {
    return other.state === this.state;
  }
  toDOM() {
    const el = document.createElement("div");
    el.className = `cm-cov cm-cov-${this.state}`;
    return el;
  }
}

const COV_MARKERS: Record<CovState, CovMarker> = {
  now: new CovMarker("now"),
  before: new CovMarker("before"),
  after: new CovMarker("after"),
  dark: new CovMarker("dark"),
};

const setCoverage = StateEffect.define<RangeSet<CovMarker>>();

const coverageField = StateField.define<RangeSet<CovMarker>>({
  create: () => RangeSet.empty,
  update(value, tr) {
    // Same honesty rule as the value overlay: any edit clears wholesale.
    if (tr.docChanged) return RangeSet.empty;
    for (const effect of tr.effects) {
      if (effect.is(setCoverage)) return effect.value;
      if (effect.is(clearDecorations)) return RangeSet.empty;
    }
    return value;
  },
});

const coverageGutter = gutter({
  class: "cm-cov-gutter",
  markers: (view) => view.state.field(coverageField, false) || RangeSet.empty,
});

// The per-line recency state for the current buffer, as a marker RangeSet.
// Coverage/runnable starts are UTF-8 byte offsets (the wire) — converted
// through the same byte→UTF-16 map as the value overlay before line lookup.
const coverageSetFor = (fileName: string, source: string, doc: Text): RangeSet<CovMarker> => {
  const conv = byteToUtf16(source);
  const at = (byte: number) => {
    const off = conv ? conv[byte] ?? source.length : byte;
    return Math.min(off, doc.length);
  };
  // line number → { now, before: minDistance, after: minDistance, runnable }
  const lines = new Map<
    number,
    { now: boolean; before: number; after: number; runnable: boolean }
  >();
  const lineState = (offset: number) => {
    const line = doc.lineAt(offset).number;
    let s = lines.get(line);
    if (!s) {
      s = { now: false, before: 0, after: 0, runnable: false };
      lines.set(line, s);
    }
    return s;
  };
  for (const start of (liveTrace!.runnable || {})[fileName] || []) {
    lineState(at(start)).runnable = true;
  }
  for (const site of (liveTrace!.coverage || {})[fileName] || []) {
    const s = lineState(at(site.start));
    for (const frame of site.frames || []) {
      if (frame === 0) s.now = true;
      else if (frame < 0) s.before = s.before ? Math.max(s.before, frame) : frame;
      else s.after = s.after ? Math.min(s.after, frame) : frame;
    }
  }
  const ranges: Range<CovMarker>[] = [];
  for (const [line, s] of lines) {
    const state: CovState | null = s.now
      ? "now"
      : s.before && s.after
        ? (-s.before <= s.after ? "before" : "after")
        : s.before
          ? "before"
          : s.after
            ? "after"
            : s.runnable
              ? "dark"
              : null;
    if (state) ranges.push(COV_MARKERS[state].range(doc.line(line).from));
  }
  ranges.sort((a, z) => a.from - z.from);
  return RangeSet.of(ranges);
};

// --- Inline expect-test gutter -------------------------------------------------
// Live red/green for `expect` tests, evaluated by the analysis wasm on each
// lint pass (budgeted — see EXPECT_BUDGET). States mirror the LSP/VSCode
// gutter: running (in-flight, shown between an edit and the next settled
// pass) / pass / fail / error / unrunnable (engine calls need the runtime).
// An edit DEMOTES existing markers to running in place (positions mapped
// through the change) — the "show when they are re-running" state.

const EXPECT_STATES: readonly MarkerState[] = ["running", "pass", "fail", "error", "unrunnable"];

class ExpectMarker extends GutterMarker {
  declare readonly state: MarkerState;
  declare readonly detail: string;

  constructor(state: MarkerState, detail: string | null) {
    super();
    this.state = state;
    this.detail = detail || "";
  }
  eq(other: ExpectMarker) {
    return other.state === this.state && other.detail === this.detail;
  }
  toDOM() {
    const el = document.createElement("div");
    el.className = `cm-expect cm-expect-${this.state}`;
    el.title =
      this.state === "running"
        ? "expect: re-running…"
        : `expect: ${this.state}${this.detail ? ` — ${this.detail}` : ""}`;
    return el;
  }
}

const setExpects = StateEffect.define<RangeSet<ExpectMarker>>();

const expectField = StateField.define<RangeSet<ExpectMarker>>({
  create: () => RangeSet.empty,
  update(value, tr) {
    for (const effect of tr.effects) {
      if (effect.is(setExpects)) return effect.value;
      if (effect.is(clearDecorations)) return RangeSet.empty;
    }
    if (tr.docChanged) {
      // Keep the gutter through the edit, demoted to `running`: map each
      // marker's position and swap in the in-flight marker.
      const ranges: Range<ExpectMarker>[] = [];
      const cursor = value.iter();
      while (cursor.value) {
        const from = tr.changes.mapPos(cursor.from, 1);
        ranges.push(new ExpectMarker("running", "").range(from));
        cursor.next();
      }
      // Dedup positions (two expects collapsing onto one line after a
      // deletion) — RangeSet.of requires sorted, and duplicates are noise.
      const seen = new Set<number>();
      const unique = ranges
        .sort((a, z) => a.from - z.from)
        .filter((r) => !seen.has(r.from) && seen.add(r.from));
      return RangeSet.of(unique);
    }
    return value;
  },
});

const expectGutter = gutter({
  class: "cm-expect-gutter",
  markers: (view) => view.state.field(expectField, false) || RangeSet.empty,
});

// The browser evaluates expects HOSTLESS (the analysis wasm has no engine
// prelude — `NoHost`), so a project whose module-level defs call an engine
// external (netpong's `let cyan = Color.rgb(…)`) can't load its defs at all
// and the wasm reports every expect as `error`. That is a limitation of where
// the tests are being run, not a failing test — `functor -d <dir> test` runs
// the same expects green under the real prelude. Report those rows as what
// they are: UNRUNNABLE (a gray gutter dot, keeping the detail on hover), which
// also keeps them out of the Problems panel.
//
// `clean` is the guard that keeps this from swallowing a real mistake: the
// typechecker links the engine prelude's `.funi` declarations, so a MISSPELLED
// external (`Color.rgbb`) is already a diagnostic on the same pass. Only a
// project that typechecks clean can be failing purely for want of a host.
const HOSTLESS_DEFS = /^defs failed to load: unknown external/;

const hostless = (rows: ExpectRow[] | null, clean: boolean): ExpectRow[] | null =>
  rows &&
  rows.map((row) =>
    clean && row.state === "error" && HOSTLESS_DEFS.test(row.detail ?? "")
      ? { ...row, state: "unrunnable" }
      : row
  );

// Evaluate the active file's expects, memoized per (doc, context) key like
// analyzeCached. Returns rows ([{from, state, detail}]), null when the
// project didn't load (keep the current gutter), or null when unavailable.
const expectRowsCached = (docString: string, clean: boolean): ExpectRow[] | null => {
  if (!expectsProjectFn) return null;
  const args = projectArgs(docString);
  const key = cacheKey(docString, args);
  if (key === lastExpectKey) return lastExpectRows;
  let rows: ExpectRow[] | null = null;
  try {
    const filesJson = args
      ? args.filesJson
      : JSON.stringify([{ path: "game.fun", source: docString }]);
    const active = args ? args.active : "game.fun";
    rows = hostless(JSON.parse(expectsProjectFn(filesJson, active, EXPECT_BUDGET)).rows, clean);
  } catch (e) {
    // A wasm trap (e.g. a pathologically deep value exhausting the engine
    // stack on teardown — the browser has no big-stack worker seam) can
    // leave the instance unsafe: disable the feature for this session.
    console.info(`[lang-intel] expect evaluation disabled after a trap: ${e}`);
    expectsProjectFn = null;
    rows = null;
  }
  lastExpectKey = key;
  lastExpectRows = rows;
  return rows;
};

// Rows → a marker set against the current doc (one marker per line; the
// first row wins a shared line).
const expectSetFor = (rows: ExpectRow[] | null, doc: Text): RangeSet<ExpectMarker> => {
  const ranges: Range<ExpectMarker>[] = [];
  const seen = new Set<number>();
  for (const row of rows || []) {
    if (!EXPECT_STATES.includes(row.state)) continue;
    const at = doc.lineAt(Math.min(Math.max(row.from | 0, 0), doc.length)).from;
    if (seen.has(at)) continue;
    seen.add(at);
    ranges.push(new ExpectMarker(row.state, row.detail).range(at));
  }
  ranges.sort((a, z) => a.from - z.from);
  return RangeSet.of(ranges);
};

// The introspection/e2e seam (window.__lang.expects): the current gutter as
// plain rows.
/** One `window.__lang.expects()` row: the gutter, as plain data. */
interface ExpectGutterRow {
  line: number;
  state: MarkerState;
  detail: string;
}

export const currentExpects = (view: EditorView): ExpectGutterRow[] => {
  const set = view.state.field(expectField, false);
  if (!set) return [];
  const rows: ExpectGutterRow[] = [];
  const cursor = set.iter();
  while (cursor.value) {
    rows.push({
      line: view.state.doc.lineAt(cursor.from).number,
      state: cursor.value.state,
      detail: cursor.value.detail,
    });
    cursor.next();
  }
  return rows;
};

// Rebuild the overlay for the current buffer: async (the hash check), token-
// guarded so a stale completion can't clobber a newer state.
const refreshLive = async (view: EditorView): Promise<void> => {
  const token = ++liveRefreshToken;
  const clear = () =>
    view.dispatch({ effects: [setLiveOverlay.of([]), setCoverage.of(RangeSet.empty)] });
  if (!liveTrace || !liveTrace.paused) {
    clear();
    return;
  }
  const source = view.state.doc.toString();
  const fileName = liveFileName(source);
  const traceHash = (liveTrace.sources || []).find((s) => s.file === fileName)?.hash;
  if (!fileName || !traceHash) {
    clear();
    return;
  }
  const hash = await sha256Hex(source);
  if (token !== liveRefreshToken) return; // superseded
  if (hash !== traceHash || source !== view.state.doc.toString()) {
    clear();
    return;
  }
  const sites = liveSitesFor(fileName, source);
  liveSites = sites;
  view.dispatch({
    effects: [
      setLiveOverlay.of(liveHintsFor(sites, source)),
      setCoverage.of(coverageSetFor(fileName, source, view.state.doc)),
    ],
  });
};

// Host seams -------------------------------------------------------------------

// A new trace arrived (or the game resumed: pass an unpaused doc/null).
// Resets the execution selection — the frame changed under it.
export const setLiveTrace = (
  view: EditorView,
  trace: InspectorTraceDoc | null | undefined
) => {
  liveTrace = trace && trace.paused ? trace : null;
  liveResults = shownInvocations().map((i) =>
    i.result_json === undefined ? null : fromValueJson(i.result_json)
  );
  selectedExec = new Map();
  refreshLive(view);
};

// The current overlay's hints — the e2e position-invariant seam (every
// hint's [nameStart, nameEnd) must slice to exactly its name in the doc,
// which fails loudly if byte offsets ever leak through unconverted).
export const currentLiveHints = (): LiveHint[] => liveHints;

// The rendered gutter states as `{ lineNumber: state }` — the e2e seam (DOM
// gutter elements only exist for the viewport; this reads the full set).
export const currentCoverage = (view: EditorView): Record<number, CovState> => {
  const set = view.state.field(coverageField, false);
  const out: Record<number, CovState> = {};
  if (!set) return out;
  const iter = set.iter();
  while (iter.value) {
    out[view.state.doc.lineAt(iter.from).number] = iter.value.state;
    iter.next();
  }
  return out;
};

// The frame's executions in order, for the host's picker UI:
// `[{ entry, index, count, provenance, selected }]`. Empty while playing.
/** One row of the host's execution picker. */
interface LiveExecution {
  entry: string;
  index: number;
  count: number;
  provenance: string;
  selected: boolean;
  /** What the call RETURNED, as data — the tree the row opens. Null when the
   * relay carried no structured result (an older runtime). */
  result: WireValue | null;
  /** The producer's budget refused the structured result: `result` is the
   * marker node, not the value, and `resultPreview` is what to show instead. */
  resultTruncated: boolean;
  /** The runtime's own one-line rendering of the result — the honest fallback
   * when the structured copy was refused (that text is never budgeted). */
  resultPreview: string;
}

// The converted results of the CURRENT trace, parallel to the non-ghost
// invocations below and rebuilt only in `setLiveTrace`.
//
// Identity is the point, not just the saved work: the host remounts a row's
// tree when its value changes, so converting afresh on every call would hand it
// a new value per click and collapse whatever the reader had opened.
let liveResults: (WireValue | null)[] = [];

const shownInvocations = (): TraceInvocation[] =>
  liveTrace ? (liveTrace.invocations || []).filter((i) => !i.ghost) : [];

export const liveExecutions = (): LiveExecution[] =>
  shownInvocations().map((i, n) => ({
    entry: i.entry,
    index: i.index || 0,
    count: i.count || 1,
    provenance: i.provenance || "",
    selected: ((selectedExec.get(i.entry) || 0) % (i.count || 1)) === (i.index || 0),
    result: liveResults[n] ?? null,
    resultTruncated: i.result_json_truncated === true,
    resultPreview: i.result_preview || i.result || "",
  }));

// Select which execution of `entry` overlays (the picker's click).
export const selectExecution = (view: EditorView, entry: string, index: number) => {
  selectedExec.set(entry, index);
  refreshLive(view);
};

// Re-verify the overlay after a context change the doc didn't see (a
// file switch replaces the buffer, whose doc change already clears; this is for
// hosts that need an explicit nudge, e.g. after a reload result).
export const refreshLiveValues = (view: EditorView) => refreshLive(view);

// The whole host-side wiring, in one call: listen for
// the player's `functor-inspector-trace` relay (guarded to OUR iframe),
// hand traces to the overlay, and keep the status bar's executions picker in
// sync (rows select which execution's values render).
export const wireLiveTrace = (
  view: EditorView,
  // Only the picker is used — the demo editor passes a stub with just this.
  statusBar: Pick<StatusBar, "setExecutions">,
  playerIframe: HTMLIFrameElement,
  ready?: Promise<unknown>
) => {
  const renderExecutions = () => {
    statusBar.setExecutions(
      liveExecutions().map((e) => ({
        // The row's IDENTITY is the execution it names, not its label: the
        // label carries the call's arguments (`tick dt=0.0166…`), which change
        // every frame, and the host keeps a row open across a scrub.
        key: `${e.entry}:${e.index}`,
        label: `${e.entry} ${e.index + 1}/${e.count} — ${e.provenance}`,
        selected: e.selected,
        result: e.result,
        resultTruncated: e.resultTruncated,
        resultPreview: e.resultPreview,
        onPick: () => {
          selectExecution(view, e.entry, e.index);
          renderExecutions();
        },
      }))
    );
  };
  window.addEventListener("message", (event) => {
    const data = event.data;
    if (!data || data.type !== "functor-inspector-trace") return;
    if (event.source !== playerIframe.contentWindow) return;
    setLiveTrace(view, data.trace);
    renderExecutions();
  });
  // A trace can beat the async extension install (the runtime pauses before
  // setupLangIntel resolves): the overlay effect would land on an
  // unconfigured field and the generation never re-fires for an unchanged
  // doc. Replay once the extensions are in.
  if (ready) ready.then(() => refreshLive(view));
};

// --- Theme (editor chrome) ----------------------------------------------------
// Recolor lint's wavy underline to the calm theme's red (--red: #f2637f)
// instead of its default bright #f11. Mirrors @codemirror/lint's own helper.
const wavyUnderline = (color: string) =>
  `url('data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" width="6" height="3">` +
  encodeURIComponent(
    `<path d="m0 2.5 l2 -1.5 l1 0 l2 1.5 l1 0" stroke="${color}" fill="none" stroke-width=".7"/>`
  ) +
  `</svg>')`;

const mono = "'JetBrains Mono', 'Fira Code', ui-monospace, monospace";

const intelTheme = EditorView.theme({
  ".cm-lintRange-error": { backgroundImage: wavyUnderline("#f2637f") },
  // Hover: a small dark panel consistent with the editor chrome. Two shapes:
  // the pointer hover renders our div inside CodeMirror's hover HOST
  // (.cm-tooltip-hover), while the caret-summoned tooltip (Vim `gh`) goes
  // through showTooltip, which stamps the cm-tooltip classes directly onto
  // our .cm-hover-type div — no wrapper.
  ".cm-tooltip.cm-tooltip-hover, .cm-tooltip.cm-hover-type": {
    backgroundColor: "#1e1833",
    border: "1px solid #2b2542",
    borderRadius: "5px",
  },
  ".cm-hover-type": {
    fontFamily: mono,
    fontSize: "12.5px",
    color: "#e9e6f2",
    padding: "3px 8px",
    whiteSpace: "pre",
  },
  // Inlay hints: dimmed, slightly smaller, non-intrusive.
  ".cm-inlay": {
    color: "#6c6685",
    fontSize: "0.85em",
    padding: "0 1px",
  },
  // Live values (the paused inspector): cyan-tinted so runtime data reads
  // apart from the static type inlays.
  ".cm-live-value": {
    color: "#41d8e6",
    fontSize: "0.85em",
    padding: "0 2px",
    opacity: "0.85",
  },
  ".cm-hover-live": {
    color: "#41d8e6",
  },
  // What a call marked `!` reads.
  ".cm-hover-reads": {
    color: "#9d96b8",
    whiteSpace: "pre-wrap",
    maxWidth: "min(80vw, 60ch)",
  },
  // The recency gutter: a slim execution-state bar per line. Colors match
  // the calm theme (green live / cyan accent / pink future — the scrubber's
  // own recency language).
  ".cm-cov-gutter": {
    width: "4px",
  },
  ".cm-cov": {
    width: "4px",
    height: "100%",
    borderRadius: "1px",
  },
  ".cm-cov-now": { background: "#6fdc92" },
  ".cm-cov-before": { background: "rgba(65, 216, 230, 0.55)" },
  ".cm-cov-after": { background: "rgba(232, 88, 184, 0.55)" },
  ".cm-cov-dark": { background: "rgba(233, 230, 242, 0.14)" },
  // The expect-test gutter: a dot per test line — the VSCode gutter's states
  // in the calm theme (green pass / red fail / hollow red error / amber
  // running / gray unrunnable).
  ".cm-expect-gutter": {
    width: "10px",
  },
  ".cm-expect": {
    width: "8px",
    height: "8px",
    borderRadius: "50%",
    margin: "4px 1px 0 1px",
    boxSizing: "border-box",
  },
  ".cm-expect-pass": { background: "#6fdc92" },
  ".cm-expect-fail": { background: "#e05561" },
  ".cm-expect-error": { border: "1.5px solid #e05561" },
  ".cm-expect-running": { border: "1.5px dashed #d8a657" },
  ".cm-expect-unrunnable": { border: "1.5px solid rgba(233, 230, 242, 0.35)" },
  // Codelenses: a dimmed signature line above the def, set INTO the surface —
  // a darker cut of the editor's own violet with a crisp dark top lip, a soft
  // shadow falling from it, and a faint catch-light on the bottom edge, so the
  // strip reads as a recessed channel separate from the code. Box-shadow only:
  // the row keeps exactly its unstyled height (no reflow vs. a plain line).
  ".cm-lens": {
    fontFamily: mono,
    fontSize: "0.82em",
    color: "#6c6685",
    fontStyle: "italic",
    lineHeight: "1.5",
    background: "rgba(8, 5, 18, 0.45)",
    boxShadow:
      "inset 0 1px 0 rgba(0, 0, 0, 0.55), " +
      "inset 0 4px 5px -3px rgba(0, 0, 0, 0.5), " +
      "inset 0 -1px 0 rgba(233, 230, 242, 0.05)",
  },
  // Autocomplete popup: the same calm dark panel as the hover tooltip.
  ".cm-tooltip.cm-tooltip-autocomplete": {
    backgroundColor: "#1e1833",
    border: "1px solid #2b2542",
    borderRadius: "5px",
  },
  ".cm-tooltip-autocomplete > ul": {
    fontFamily: mono,
    fontSize: "12.5px",
    maxHeight: "16em",
  },
  ".cm-tooltip-autocomplete > ul > li": {
    color: "#e9e6f2",
    padding: "2px 6px",
  },
  ".cm-tooltip-autocomplete ul li[aria-selected]": {
    backgroundColor: "#0e3b46",
    color: "#c7f2f7",
  },
  // The detail (type signature) trailing each option, dimmed.
  ".cm-completionDetail": {
    color: "#6c6685",
    fontStyle: "italic",
  },
  // The kind icon, tinted to the cyan accent so glyphs read on the dark panel.
  ".cm-completionIcon": {
    color: "#9b94b3",
    opacity: "0.9",
    marginRight: "0.4em",
  },
});

// Async setup: resolve to the full intel extension set, or [] on any failure so
// the editor degrades to no-analysis silently.
export const setupLangIntel = async (): Promise<Extension[]> => {
  try {
    const mod: LangWasm = await import(PKG_URL);
    await mod.default(); // init the wasm
    // A partial/mismatched bundle (missing an expected export) degrades fully
    // rather than installing half the intel — the catch below is the one seam.
    if (
      typeof mod.functor_lang_analyze !== "function" ||
      typeof mod.functor_lang_hover !== "function" ||
      typeof mod.functor_lang_complete !== "function" ||
      typeof mod.functor_lang_analyze_project !== "function" ||
      typeof mod.functor_lang_hover_project !== "function" ||
      typeof mod.functor_lang_complete_project !== "function"
    ) {
      throw new Error("functor-lang-wasm is missing an expected export");
    }
    analyzeFn = mod.functor_lang_analyze;
    hoverFn = mod.functor_lang_hover;
    completeFn = mod.functor_lang_complete;
    analyzeProjectFn = mod.functor_lang_analyze_project;
    hoverProjectFn = mod.functor_lang_hover_project;
    completeProjectFn = mod.functor_lang_complete_project;
    // reset is optional — an older bundle without it just skips cache clearing.
    resetFn = typeof mod.functor_lang_reset === "function" ? mod.functor_lang_reset : null;
    // Expect evaluation is optional too — an older bundle degrades to no
    // test gutter, not to no intel.
    expectsProjectFn =
      typeof mod.functor_lang_expects_project === "function"
        ? mod.functor_lang_expects_project
        : null;
  } catch {
    console.info(
      "[lang-intel] language analysis unavailable (pkg not built) — editor runs without diagnostics"
    );
    return [];
  }
  return [
    linter(toDiagnostics, { delay: 300, needsRefresh: contextChanged }),
    hoverTypes,
    cursorHover,
    decorationField,
    liveField,
    coverageField,
    coverageGutter,
    expectField,
    expectGutter,
    initialRefresh,
    // Register the completion source on the language's data facet — basicSetup's
    // autocompletion() picks it up via languageDataAt (no second popup).
    functorLangLanguage.data.of({ autocomplete: functorCompletions }),
    intelTheme,
  ];
};
