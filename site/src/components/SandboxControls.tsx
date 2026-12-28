// The sandbox's header controls: the game picker, reset, the external-runtime
// panel, and the live status pill. The page keeps owning the load logic — this
// island renders the two small stores it publishes and calls back on intent.

import { useRef, useSyncExternalStore } from "react";
import type { AgentLink } from "../agent-link.js";
import { AgentPanel } from "./AgentPanel.js";
import { GamePicker } from "./GamePicker.js";
import type { PickerState } from "./GamePicker.js";
import { RuntimeTargetPanel } from "./RuntimeTargetPanel.js";
import { ShareButton } from "./ShareButton.js";
import type { ShareState } from "./ShareButton.js";
import { StatusPill } from "./StatusPill.js";
import type { PillState } from "./StatusPill.js";
import type { RuntimeTargetCore } from "../runtime-target-core.js";
import type { Store } from "../store.js";

/** The multiplayer prototype's CLIENTS control (mp-panes.ts). */
export interface ClientsState {
  count: number;
  /** Shown only for multiplayer-capable samples, or while panes are forced. */
  visible: boolean;
}

export interface SandboxControlsProps {
  picker: Store<PickerState>;
  pill: Store<PillState>;
  clients: Store<ClientsState>;
  share: Store<ShareState>;
  runtimeTarget: RuntimeTargetCore;
  agent: AgentLink;
  onSelect: (value: string) => boolean;
  onReset: () => void;
  onDownload: () => void;
  onClients: (count: number) => void;
  onShare: () => void;
  /** A game was picked, or clients with the pointer: hand the keyboard to the game. */
  onPicked: () => void;
}

export const SandboxControls = ({
  picker,
  pill,
  clients,
  share,
  runtimeTarget,
  agent,
  onSelect,
  onReset,
  onDownload,
  onClients,
  onShare,
  onPicked,
}: SandboxControlsProps) => {
  const clientsState = useSyncExternalStore(clients.subscribe, clients.getSnapshot);

  // A <select> keeps focus after a pick, so the arrows meant for the game would
  // change its value. Someone picking BY keyboard is still using it: leave them.
  const byPointer = useRef(false);

  return (
    <>
      <GamePicker picker={picker} onSelect={onSelect} onPicked={onPicked} />
      {clientsState.visible && (
        <>
          <label className="picker-label" htmlFor="client-count">
            clients
          </label>
          <select
            id="client-count"
            aria-label="Clients"
            title="Run N clients of this program side by side (multiplayer prototype)"
            value={String(clientsState.count)}
            onPointerDown={() => (byPointer.current = true)}
            onKeyDown={() => (byPointer.current = false)}
            onChange={(event) => {
              onClients(Number(event.target.value));
              if (byPointer.current) onPicked();
            }}
          >
            <option value="1">1</option>
            <option value="2">2</option>
            <option value="3">3</option>
          </select>
        </>
      )}
      <button id="reset" aria-label="Reset" type="button" title="Reload the example (resets the model)" onClick={onReset}>
        ↺ <span>reset</span>
      </button>
      <ShareButton store={share} onShare={onShare} />
      <button
        id="download"
        aria-label="Download"
        type="button"
        title="Download the files as a .zip, to run with the Functor CLI"
        onClick={onDownload}
      >
        ↓ <span>download</span>
      </button>
      <div id="agent" className="runtime-target-host">
        <AgentPanel link={agent} />
      </div>
      <div id="runtime-target" className="runtime-target-host">
        <RuntimeTargetPanel core={runtimeTarget} />
      </div>
      <StatusPill store={pill} />
    </>
  );
};
