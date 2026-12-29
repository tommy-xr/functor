// Over the game while a coding agent is connected: a frame, and Lop with what
// the agent did last. Outside the game's own canvas, so not in its pictures.

import { useSyncExternalStore } from "react";
import type { AgentLink } from "../agent-link.js";

export const AgentPresence = ({ link }: { link: AgentLink }) => {
  const state = useSyncExternalStore(link.state.subscribe, link.state.getSnapshot);
  if (state.is !== "open" && state.is !== "agent") return null;
  return (
    <div className="agent-here">
      <div className="agent-tag">
        <img src="media/landing/lop-waits.jpg" alt="" />
        <p>
          <b>Your agent</b>
          <span>{state.is === "agent" ? state.did : "Connected"}</span>
        </p>
      </div>
    </div>
  );
};
