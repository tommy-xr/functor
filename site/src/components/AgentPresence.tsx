// Over the game once a connected agent has done something: a frame, and Lop with
// what it did last. Outside the game's own canvas, so not in its pictures.

import { useSyncExternalStore } from "react";
import type { AgentLink } from "../agent-link.js";

export const AgentPresence = ({ link }: { link: AgentLink }) => {
  const state = useSyncExternalStore(link.state.subscribe, link.state.getSnapshot);
  if (state.is !== "agent") return null;
  return (
    <div className="agent-here">
      <div className="agent-tag">
        <img src="media/landing/lop-tag.jpg" alt="" />
        <p>
          <b>Your agent</b>
          <span>{state.did}</span>
        </p>
      </div>
    </div>
  );
};
