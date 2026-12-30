// "Connect your agent": gives the visitor a line for the coding agent on their
// computer, and says how the connection stands (agent-link.ts).

import { useState, useSyncExternalStore } from "react";
import type { AgentLink, LinkState } from "../agent-link.js";

const WORDS: Record<Exclude<LinkState["is"], "off" | "agent">, string> = {
  waiting:
    "Waiting for your agent to start the connection. Your browser may then ask to let this site access apps on this device. Choose Allow.",
  asking: "Your browser is asking to access apps on this device. Choose Allow.",
  refused:
    "Your browser blocked the connection. Open the site settings beside the address, allow access to apps on this device, then connect again.",
  unsupported:
    "This browser doesn't let a website reach your computer. Open this page in Chrome, Edge or Firefox.",
  taken: "Another sandbox tab is using this connection. Close it, or get a new line here.",
  wrong: "That connection was started for another line. Get a new line and give it to your agent.",
  open: "Connected to your computer. Waiting for your agent to do something.",
  lost: "Your agent stopped, or the connection dropped. Your game is still here, and connects again if the agent comes back.",
};
/** The control's light: `runtime-target`'s names for its colours. */
const LIGHT: Record<LinkState["is"], string> = {
  off: "off",
  waiting: "busy",
  asking: "busy",
  open: "busy",
  lost: "busy",
  agent: "live",
  refused: "error",
  unsupported: "error",
  taken: "error",
  wrong: "error",
};
// Safari lets no website reach the computer, and doesn't say so.
const SAFARI = navigator.vendor.startsWith("Apple");

export const AgentPanel = ({ link }: { link: AgentLink }) => {
  const state = useSyncExternalStore(link.state.subscribe, link.state.getSnapshot);
  const [copied, setCopied] = useState("");
  const line = `Read https://functor.games/connect.md and connect to my game with code ${link.pair()}`;
  const copy = () =>
    navigator.clipboard.writeText(line).then(
      () => setCopied(line),
      () => {}, // the line is there to select
    );
  return (
    // One `name`, so that opening one of the toolbar's panels closes the other.
    <details name="toolbar" className="runtime-target agent-panel" data-state={LIGHT[state.is]}>
      <summary data-state={LIGHT[state.is]}>
        <span className="runtime-target-dot" aria-hidden="true"></span>
        <span>{state.is === "agent" ? "Agent connected" : "Connect your agent"}</span>
      </summary>
      <div className="runtime-target-panel">
        <p>
          Claude Code, Codex or another coding agent on this computer can change this game while it
          runs.
        </p>
        {SAFARI ? (
          <p>{WORDS.unsupported}</p>
        ) : state.is === "off" ? (
          <button type="button" onClick={link.connect}>
            Get a line for your agent
          </button>
        ) : (
          <>
            <p>Paste this to your agent:</p>
            <code className="agent-line">{line}</code>
            <div className="agent-buttons">
              <button type="button" onClick={() => void copy()}>
                {copied === line ? "Copied" : "Copy"}
              </button>
              <button type="button" onClick={link.connect}>
                New line
              </button>
              <button type="button" onClick={link.disconnect}>
                Disconnect
              </button>
            </div>
            <p className="agent-status" role="status" data-is={state.is}>
              {state.is === "agent"
                ? `Your agent is connected. Last: ${state.did}.`
                : WORDS[state.is]}
            </p>
          </>
        )}
      </div>
    </details>
  );
};
