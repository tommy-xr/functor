import { useEffect, useRef, useState } from "react";
import type { Harness, Scope } from "./generated/protocol";
import { Icon } from "./Icon";
import { useMenu } from "./menu";
import { CODEX_NOTE, FUNCTOR_REPO_HELP, KEPT_NOTE, LIMITS_NOTE, PROJECT_NOTE, SCOPE_WORDS, SCOPES, scopesFor } from "./scope-model";

/**
 * Beside the agent picker: how much of the user's own setup a task reads
 * (D39), picked as it starts, and the project's default for new tasks; and,
 * app-wide, the Functor checkout runs may also change (`functor_repo`),
 * saved when its field loses focus.
 */
export function ScopeSettings({
  scope,
  pickable,
  projectDefault,
  harness,
  online,
  disabled,
  onPick,
  onDefault,
  functorRepo,
  functorRepoError,
  onFunctorRepo,
}: {
  /** What the task reads. */
  scope: Scope;
  /** A new task: its level can still be picked. */
  pickable: boolean;
  projectDefault: Scope;
  harness: Harness;
  online: boolean;
  disabled: boolean;
  onPick: (scope: Scope) => void;
  onDefault: (scope: Scope) => void;
  functorRepo: string | null;
  functorRepoError: string | null;
  onFunctorRepo: (path: string | null) => void;
}) {
  const { open, setOpen, ref, onKeyDown } = useMenu();
  const allowed = scopesFor(harness);
  const [repo, setRepo] = useState(functorRepo ?? "");
  const typed = useRef(repo);
  typed.current = repo;
  // Sent when changed, or to clear a refused one (a saved checkout gone bad).
  const saveRepo = () => {
    const path = typed.current.trim();
    if (path !== (functorRepo ?? "") || functorRepoError) onFunctorRepo(path || null);
  };
  // Closing the panel removes the field without a blur: what was typed is saved.
  const wasOpen = useRef(open);
  useEffect(() => {
    if (wasOpen.current && !open) saveRepo();
    wasOpen.current = open;
  }, [open]);
  // A refused checkout's reason is under Advanced: shown when it comes, or the panel opens.
  const more = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    if (open && functorRepoError) more.current!.open = true;
  }, [open, functorRepoError]);
  // The field follows the saved checkout each time the panel opens, or it is saved.
  useEffect(() => setRepo(functorRepo ?? ""), [open, functorRepo]);
  return (
    <div className="review-menu scope-menu" ref={ref} onKeyDown={onKeyDown}>
      <button
        type="button"
        className="review-toggle"
        aria-haspopup="dialog"
        aria-expanded={open}
        disabled={disabled}
        title={`What the agent reads: ${SCOPE_WORDS[scope].name}`}
        onClick={() => setOpen((o) => !o)}
      >
        {SCOPE_WORDS[scope].short}
      </button>
      {open && (
        <div className="review-panel scope-panel" role="dialog" aria-label="Setup">
          <fieldset className="scope-levels">
            <legend>What the agent reads</legend>
            {SCOPES.map((s) => (
              <label key={s} className={`scope-level${allowed.includes(s) ? "" : " scope-off"}`}>
                <input
                  type="radio"
                  name="scope"
                  value={s}
                  checked={scope === s}
                  disabled={!online || !pickable || !allowed.includes(s)}
                  onChange={() => onPick(s)}
                />
                <span>
                  <span className="scope-name">{SCOPE_WORDS[s].name}</span>
                  <span className="review-help">{SCOPE_WORDS[s].help}</span>
                </span>
              </label>
            ))}
          </fieldset>
          {!pickable && <p className="review-help scope-note">{KEPT_NOTE}</p>}
          {pickable && harness === "codex" && <p className="review-help scope-note">{CODEX_NOTE}</p>}
          <details className="review-more" ref={more}>
            <summary>Advanced</summary>
            <p className="review-help">{PROJECT_NOTE}</p>
            <label className="review-field">
              <span>New tasks in this project</span>
              <span className="switcher model-picker">
                <select
                  aria-label="Project default"
                  value={projectDefault}
                  disabled={!online}
                  onChange={(e) => onDefault(e.target.value as Scope)}
                >
                  {SCOPES.map((s) => (
                    <option key={s} value={s}>
                      {SCOPE_WORDS[s].name}
                    </option>
                  ))}
                </select>
                <Icon name="chevron" />
              </span>
            </label>
            <p className="review-help">{LIMITS_NOTE}</p>
            <label className="review-field">
              <span>
                Functor repo <code>functor_repo</code>
              </span>
              <input
                className="text-input mono"
                value={repo}
                placeholder="A Functor checkout, e.g. ~/code/functor"
                disabled={!online}
                spellCheck={false}
                onChange={(e) => setRepo(e.target.value)}
                onBlur={saveRepo}
                onKeyDown={(e) => e.key === "Enter" && saveRepo()}
              />
            </label>
            {functorRepoError && <p className="reason">{functorRepoError}</p>}
            <p className="review-help">{FUNCTOR_REPO_HELP}</p>
          </details>
        </div>
      )}
    </div>
  );
}
