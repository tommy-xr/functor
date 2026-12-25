import { useState } from "react";
import { useEscape } from "./menu";
import { clock } from "./devices-model";
import type { AppState, Scene } from "./generated/protocol";
import { Icon } from "./Icon";
import { sceneUrl, type Send } from "./socket";
import { relativeTime } from "./tasks-model";
import { RenameInput, useNow } from "./TasksPane";

/** The project's saved moments. A click starts the game from one, on the code as it is now. */
export function ScenesPane({ state, online, send }: { state: AppState | null; online: boolean; send: Send }) {
  const now = useNow();
  if (!state) return null;
  const { list, saving, opening, error } = state.scenes;
  const running = state.session?.status.kind === "running";
  return (
    <aside className="pane" aria-label="Scenes">
      <h2 className="pane-title">Scenes</h2>
      <p className="hint">Moments to start the game from, on your latest code.</p>
      <button
        type="button"
        className="button button-compact scene-save"
        disabled={!online || !running || saving || opening !== null}
        title={running ? undefined : "Start the game to save a moment of it"}
        onClick={() => send({ type: "save_scene" })}
      >
        {saving ? "Saving…" : "Save this moment"}
      </button>
      {error && (
        <p className="reason" role="alert">
          {error[0].toUpperCase() + error.slice(1)}.
        </p>
      )}
      {state.active && list.length === 0 && (
        <p className="hint" data-testid="scenes-empty">
          No scenes yet. Play to a moment you want to come back to, then save it.
        </p>
      )}
      <ul className="scenes" aria-label="Scenes">
        {list.map((scene) => (
          <SceneCard key={scene.id} scene={scene} opening={opening?.id === scene.id} now={now} online={online} busy={saving} send={send} />
        ))}
      </ul>
    </aside>
  );
}

type CardProps = { scene: Scene; opening: boolean; now: number; online: boolean; busy: boolean; send: Send };

function SceneCard({ scene, opening, now, online, busy, send }: CardProps) {
  const [renaming, setRenaming] = useState(false);
  const [confirming, setConfirming] = useState(false);
  useEscape(confirming, () => setConfirming(false));
  const { id, name } = scene;
  return (
    <li className="scene" aria-busy={opening}>
      <div className="scene-card">
        <button type="button" className="scene-open" disabled={!online || busy || opening} aria-label={`Start from ${name}`} title={`Start from ${name}`} onClick={() => send({ type: "open_scene", id })}>
          <img src={sceneUrl(id)} alt="" loading="lazy" />
          <span className="scene-name">{name}</span>
          <span className="scene-when">{opening ? "Getting there…" : `${clock(Math.floor(scene.frame / 60))} in, saved ${relativeTime(scene.saved_ms, now)}`}</span>
        </button>
        <span className="scene-actions">
          <button type="button" className="icon-button" aria-label={`Rename ${name}`} title="Rename" disabled={!online} onClick={() => setRenaming(true)}>
            <Icon name="compose" />
          </button>
          <button type="button" className="icon-button" aria-label={`Delete ${name}`} title="Delete" disabled={!online} onClick={() => setConfirming(true)}>
            <Icon name="trash" />
          </button>
        </span>
      </div>
      {renaming && (
        <RenameInput
          label="Scene name"
          value={name}
          maxLength={60}
          onRename={(next) => send({ type: "rename_scene", id, name: next })}
          onDone={() => setRenaming(false)}
        />
      )}
      {confirming && (
        <div className="task-confirm" role="group" aria-label={`Delete ${name}`}>
          <p>Delete this scene? Your game and its code stay as they are.</p>
          <div className="review-buttons">
            <button type="button" className="button button-small button-danger" disabled={!online} onClick={() => send({ type: "delete_scene", id })}>
              Delete
            </button>
            <button type="button" className="button button-small" autoFocus onClick={() => setConfirming(false)}>
              Cancel
            </button>
          </div>
        </div>
      )}
    </li>
  );
}
