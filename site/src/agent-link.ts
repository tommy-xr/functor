// The sandbox's end of `functor connect`: dials the command on this computer,
// proves it is the tab the code was made for, and passes the agent's requests
// to `answer`.

import { createStore } from "./store.js";
import type { Store } from "./store.js";

export type LinkState =
  | { is: "off" }
  | { is: "waiting" } // nothing answers on the port yet
  | { is: "asking" } // the browser is asking the visitor
  | { is: "refused" } // the visitor, or a policy, said no
  | { is: "unsupported" } // this browser never lets a page out (Safari)
  | { is: "taken" } // another tab holds the command
  | { is: "wrong" } // the command was started for another code
  | { is: "open" } // the command is there; no agent has spoken yet
  | { is: "agent"; did: string } // the agent has spoken
  | { is: "lost" }; // was open, now is not; dialling again

export interface AgentRequest {
  method: string;
  path: string;
  body: string;
}
export interface AgentReply {
  status: number;
  body?: string;
  base64?: string;
  type?: string;
}
/**
 * Does what an agent asks. `did` says in a few words what it did, for the
 * visitor. Once `over` (the agent was given up on, or let go) nothing more may
 * change.
 */
export type Answer = (
  request: AgentRequest,
  did: (what: string) => void,
  over: AbortSignal,
) => Promise<AgentReply>;

export interface AgentLink {
  state: Store<LinkState>;
  /** The port and code for this connection; "" while off. */
  pair(): string;
  /** Start afresh, with a new code. */
  connect(): void;
  disconnect(): void;
}

const ASK_MS = 1200;
const RETRY_MS = 1000;
const STUCK_MS = 8000;
const ANSWER_MS = 20000; // the command waits 25 s

const LATE: AgentReply = {
  status: 504,
  body: "The game did not finish this in time. Look at its state and its code before you go on.",
};

const permission = async (): Promise<string> => {
  try {
    return (await navigator.permissions.query({ name: "loopback-network" as PermissionName })).state;
  } catch {
    return "unknown"; // a browser that doesn't ask
  }
};

/**
 * Which port to use, and a code. The page sends its first half and expects the
 * second: the command was started from this line, and isn't some other program
 * that has the port.
 */
const newPair = () => {
  const letters = Array.from(crypto.getRandomValues(new Uint8Array(20)), (byte) => (byte % 32).toString(32));
  return `${47000 + (crypto.getRandomValues(new Uint16Array(1))[0]! % 1000)}-${letters.join("")}`;
};

/** `newAnswer` makes what answers one connection: the next agent knows nothing of the last. */
export const createAgentLink = (newAnswer: () => Answer): AgentLink => {
  const state = createStore<LinkState>({ is: "off" });
  let pair = "";
  let socket: WebSocket | null = null;
  let connection = new AbortController();

  /** One connection, from dialling to its end. Resolves to how it ended, or null to dial again. */
  const dial = (mine: string) =>
    new Promise<LinkState | null>((over) => {
      const [port, code] = mine.split("-") as [string, string];
      const half = code.length / 2;
      const answer = newAnswer();
      const here = (connection = new AbortController());
      let last: Promise<unknown> = Promise.resolve();
      const say = (next: LinkState) => mine === pair && state.set(next);
      const ws = (socket = new WebSocket(`ws://127.0.0.1:${port}/tab`));
      let paired = false;
      const asking = setTimeout(async () => {
        if ((await permission()) === "prompt" && ws.readyState === WebSocket.CONNECTING) say({ is: "asking" });
      }, ASK_MS);
      const stuck = setTimeout(async () => {
        // Safari neither opens nor closes the socket, and has no permission to ask about.
        if ((await permission()) === "unknown" && ws.readyState === WebSocket.CONNECTING) {
          over({ is: "unsupported" });
          ws.close();
        }
      }, STUCK_MS);
      ws.onopen = () => ws.send(JSON.stringify({ code: code.slice(0, half) }));
      ws.onmessage = async ({ data }) => {
        const message = JSON.parse(data) as { paired?: string } & AgentRequest & { id: number };
        if (!paired) {
          if (message.paired !== code.slice(half)) return ws.close();
          paired = true;
          return say({ is: "open" });
        }
        // One at a time, so that each sees what the one before it did.
        const over = AbortSignal.any([here.signal, AbortSignal.timeout(ANSWER_MS)]);
        const did = (did: string) => !over.aborted && say({ is: "agent", did });
        const late = new Promise<AgentReply>((done) => over.addEventListener("abort", () => done(LATE)));
        const turn = last.then(() =>
          over.aborted
            ? LATE
            : answer(message, did, over).catch((error): AgentReply => ({ status: 500, body: String(error) })),
        );
        const reply = await (last = Promise.race([turn, late]) as Promise<AgentReply>);
        if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ id: message.id, ...reply }));
      };
      ws.onclose = async ({ code: reason }) => {
        here.abort();
        clearTimeout(asking);
        clearTimeout(stuck);
        if (paired) return over({ is: "lost" });
        if (reason === 4001) return over({ is: "wrong" });
        if (reason === 4009) return over({ is: "taken" });
        over((await permission()) === "denied" ? { is: "refused" } : null);
      };
    });

  const run = async (mine: string) => {
    let lost = false;
    while (mine === pair) {
      const ended = await dial(mine);
      if (mine !== pair) return;
      lost ||= ended?.is === "lost";
      state.set(ended ?? { is: lost ? "lost" : "waiting" });
      if (ended?.is === "wrong" || ended?.is === "unsupported") return;
      await new Promise((done) => setTimeout(done, RETRY_MS));
    }
  };

  const disconnect = () => {
    pair = "";
    connection.abort(); // now: the socket can take a while to close
    socket?.close();
    state.set({ is: "off" });
  };
  return {
    state,
    pair: () => pair,
    connect() {
      disconnect();
      pair = newPair();
      state.set({ is: "waiting" });
      void run(pair);
    },
    disconnect,
  };
};
