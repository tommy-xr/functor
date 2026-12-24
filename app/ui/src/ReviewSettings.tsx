import { useEffect, useRef, useState } from "react";
import type { AppState, ReviewSetting } from "./generated/protocol";
import { useMenu } from "./menu";
import { modelHint, reviewSetting } from "./review-model";

/**
 * Beside the agent picker: how the active project's changes are reviewed
 * (D31) — on or off, and the review's model and instructions. Each change
 * is saved as it is made (text fields when they lose focus).
 */
export function ReviewSettings({
  state,
  online,
  onChange,
}: {
  state: AppState | null;
  online: boolean;
  onChange: (setting: ReviewSetting) => void;
}) {
  const { open, setOpen, ref, onKeyDown } = useMenu();
  const setting = reviewSetting(state);
  const [model, setModel] = useState(setting.model ?? "");
  const [instructions, setInstructions] = useState(setting.instructions ?? "");
  // Fields sent that the core has not answered yet: a save is of the whole
  // setting, so the next one carries them.
  const sent = useRef<Partial<ReviewSetting>>({});
  useEffect(() => void (sent.current = {}), [state?.active]);
  useEffect(() => {
    const waiting = Object.entries(sent.current).filter(([field, value]) => setting[field as keyof ReviewSetting] !== value);
    sent.current = Object.fromEntries(waiting);
  }, [setting.on, setting.model, setting.instructions]);
  const save = (change: Partial<ReviewSetting>) => {
    const latest = { ...setting, ...sent.current };
    const next = { ...latest, ...change };
    if (JSON.stringify(next) === JSON.stringify(latest)) return;
    sent.current = { ...sent.current, ...change };
    // Reviews run on Claude: no agent is saved, so a stored one never blocks a save.
    onChange({ ...next, harness: null });
  };
  // Closing the panel removes a field without a blur: what was typed is saved.
  const wasOpen = useRef(open);
  useEffect(() => {
    if (wasOpen.current && !open) save({ model: text(model), instructions: text(instructions) });
    wasOpen.current = open;
  }, [open]);
  // The fields follow the saved setting each time the panel opens.
  useEffect(() => {
    setModel(setting.model ?? "");
    setInstructions(setting.instructions ?? "");
  }, [open, setting.model, setting.instructions]);
  const text = (value: string) => value.trim() || null;
  const editable = online && setting.on;
  return (
    <div className="review-menu" ref={ref} onKeyDown={onKeyDown}>
      <button
        type="button"
        className="review-toggle"
        aria-haspopup="dialog"
        aria-expanded={open}
        disabled={!state?.active}
        title="How each change is reviewed before you decide"
        onClick={() => setOpen((o) => !o)}
      >
        Review {setting.on ? "on" : "off"}
      </button>
      {open && (
        <div className="review-panel" role="dialog" aria-label="Review settings">
          <label className="review-on">
            <input type="checkbox" checked={setting.on} disabled={!online} onChange={(e) => save({ on: e.target.checked })} />
            Review each change separately
          </label>
          <p className="review-help">Claude checks each change in the background and cannot edit it. You can decide without waiting.</p>
          <details className="review-more">
            <summary>Advanced</summary>
            <p className="review-help">
              It writes the change's summary, evidence and things to note; off, the working agent's own report is shown. It is Claude for every
              task (Codex reviews cannot be held read-only yet) and always runs isolated: it reads none of your setup or the project's.
            </p>
            <label className="review-field">
              <span>Model</span>
              <input
                className="text-input"
                value={model}
                placeholder={modelHint()}
                disabled={!editable}
                spellCheck={false}
                onChange={(e) => setModel(e.target.value)}
                onBlur={() => save({ model: text(model) })}
              />
            </label>
            <label className="review-field">
              <span>Instructions</span>
              <textarea
                className="text-input"
                rows={3}
                value={instructions}
                placeholder="Optional: added to the review's instructions, e.g. a skill to follow"
                disabled={!editable}
                onChange={(e) => setInstructions(e.target.value)}
                onBlur={() => save({ instructions: text(instructions) })}
              />
            </label>
          </details>
        </div>
      )}
    </div>
  );
}
