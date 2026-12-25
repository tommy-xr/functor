import { useCallback, useEffect, useRef, useState, useSyncExternalStore, type MouseEvent } from "react";
import { useEscape } from "./menu";
import type { AppState, ClientMsg, PointedCode, View as TabView } from "./generated/protocol";
import { AssetsPane } from "./AssetsPane";
import { ScenesPane } from "./ScenesPane";
import { Canvas, type CanvasProps } from "./Canvas";
import { ChatDock, type Mention } from "./Chat";
import { DevicesPane, PairPrompt } from "./Devices";
import { autoOpen, mayOpen, WORDS } from "./devices-model";
import { basename, pickHarness } from "./chat-model";
import { NoProject, ProjectPicker, type FolderProps } from "./Folders";
import { NewProjectModal } from "./NewProject";
import { Icon } from "./Icon";
import { awayFromGame, focusedPane, homePane, isTyping, keysFor, panesOf, placementOf, tabbed, tabTitles, viewKey, wantedWindows, windowPanes } from "./layout-model";
import { runOnChoices, runOnMessages, sessionPill } from "./game-view";
import { showWindow, useWindows } from "./windows";
import { HAS_TOKEN, useAppSocket, type Conn, type Send } from "./socket";
import { PointingContext, usePointing } from "./pointing";
import { TasksPane } from "./TasksPane";
import { TransportContext } from "./TransportBar";
import { choiceKey, chosenTask, currentTask, needsYou } from "./tasks-model";


const VIEWS = ["explorer", "assets", "scenes", "tasks", "devices"] as const;
type View = (typeof VIEWS)[number];

const VIEW_LABELS: Record<View, string> = { explorer: "Files", assets: "Assets", scenes: "Scenes", tasks: "Tasks", devices: "Devices" };

export function App() {
  const {
    state,
    conn,
    send,
    transcripts,
    fetchTranscript,
    accepted,
    notice,
    diffs,
    fetchDiff,
    files,
    fetchFile,
    dirs,
    listDirs,
    plan,
    checkProject,
    transport,
    marks,
  } = useAppSocket();
  const [chosenView, setView] = useView();
  // Over the game a rail view opens and closes; beside a canvas one always shows.
  const wide = useWide();
  const overGame = wide && homePane(state?.active ? state.layouts[state.active] : null) !== null;
  const view = chosenView ?? (state && !overGame ? "explorer" : null);
  // Only a drawer that was closed slides in, not one a layout change shows again.
  const [opening, setOpening] = useState(false);
  const closeDrawer = () => {
    // The keyboard goes back to the button that opened it.
    if (document.activeElement?.closest(".panes > .pane")) document.querySelector<HTMLElement>(".rail [aria-pressed=true]")?.focus();
    setView(null);
  };
  useEscape(overGame && chosenView, closeDrawer);
  const online = conn === "open" && state !== null;
  // The chat's current task (`null`: a new one) is the core's, per project,
  // so the dock, the Tasks pane and every window agree. Until the core has
  // one (a restarted app forgets), this page's last, else the newest open
  // task, and the core is told so.
  const chosen = chosenTask(state);
  const seen = useRef(new Map<string, number | null>());
  if (state?.active && chosen !== undefined) seen.current.set(choiceKey(state), chosen);
  const selected = currentTask(state, seen.current);
  useEffect(() => {
    // Only where the core still has none: another window's or a new task's choice wins.
    if (online && state.active && chosen === undefined) send({ type: "select_task", task: selected, if_unset: true });
  }, [online, state?.active, chosen === undefined]);
  // When the user last chose a task: a spoken request does not switch away from it moments later.
  const choseAt = useRef(0);
  const setSelected = (task: number | null) => {
    choseAt.current = Date.now();
    send({ type: "select_task", task, if_unset: false });
  };
  const [target, setTarget] = useState<CanvasProps["target"]>(null);
  // The chat's actions open or focus a view beside what the user is looking at.
  const openBeside = (view: TabView) => send({ type: "layout", op: { type: "open", view, target: { kind: "side" } } });
  const viewDiff = (path: string | null) => {
    if (selected === null) return;
    // The user's own target replaces a step's pointer into these changes.
    const h = state?.highlight;
    if (h?.view.kind === "changes" && h.view.task === selected) send({ type: "clear_highlight", seq: h.seq });
    openBeside({ kind: "changes", task: selected });
    setTarget((t) => ({ task: selected, path, seq: (t?.seq ?? 0) + 1 }));
  };
  // A spot's code. In a narrow window the panes may be scrolled away: once it
  // shows, it is brought into view.
  const codeAsked = useRef<{ file: string; after: number } | null>(null);
  const latest = useRef(state);
  latest.current = state;
  const showCode = useCallback(
    (code: PointedCode) => {
      const project = latest.current?.active;
      if (!project || !send({ type: "show_code", project, code })) return;
      codeAsked.current = { file: code.file, after: latest.current?.highlight?.seq ?? 0 };
      // In a window of its own: that one comes forward.
      const own = windowPanes(latest.current?.layouts[project]).find((p) => p.tabs.some((t) => t.kind === "file" && t.path === code.file));
      if (own) showWindow(own.id);
    },
    [send],
  );
  const mark = state?.highlight;
  useEffect(() => {
    const asked = codeAsked.current;
    if (!asked || !mark || mark.seq <= asked.after) return;
    codeAsked.current = null;
    if (mark.view.kind !== "file" || mark.view.path !== asked.file) return;
    document.querySelector(`.code[aria-label=${CSS.escape(asked.file)}]`)?.scrollIntoView({ block: "nearest" });
  }, [mark?.seq]);
  const composer = (options?: FocusOptions) => document.querySelector<HTMLTextAreaElement>("textarea[aria-label='Message the agent']")?.focus(options);
  const status = state?.session?.status;
  const pointing = usePointing(status?.kind === "running" ? status.debug_url : null, transport, send, () =>
    // Stacked under the game, it must not scroll the pins away.
    composer({ preventScroll: true }),
  );
  // An asset's name goes into the message being written.
  const [mention, setMention] = useState<Mention | null>(null);
  const mentionInChat = (text: string) => {
    setMention((m) => ({ text, seq: (m?.seq ?? 0) + 1 }));
    composer({ preventScroll: true });
    // Stacked, it is below: focus alone would show the text without Send.
    document.querySelector(".composer-wrap")?.scrollIntoView({ block: "nearest" });
  };
  const newTask = () => {
    setSelected(null);
    composer();
  };
  // A task row: the chat's current task, and its page in the focused pane (or beside it).
  const openTask = (task: number, side: boolean) => {
    setSelected(task);
    send({ type: "layout", op: { type: "open", view: { kind: "task", task }, target: { kind: side ? "side" : "focused" } } });
  };
  const continueTask = (task: number) => {
    setSelected(task);
    composer();
  };
  const task = state?.tasks.find((t) => t.id === selected && t.project === state.active) ?? null;
  const folder: FolderProps = { state, online, send, dirs, listDirs };
  useWindowMenu(state, send);
  useWindows(wantedWindows(state?.active ?? null, state?.active ? state.layouts[state.active] : null), online, send);
  const pairing = usePairPrompt(state);
  const selectView = (v: View) => {
    setOpening(overGame && view === null);
    setView(overGame && v === view ? null : v);
  };
  const showDevices = () => {
    setView("devices");
    pairing.show();
  };
  return (
    <TransportContext.Provider value={{ transport, marks }}>
    <PointingContext.Provider value={pointing}>
    {/* Behind a modal, nothing takes focus or clicks. */}
    <div className={`app${overGame ? " game-first" : ""}${opening ? " drawer-opening" : ""}`} inert={!!state?.new_project || pairing.request !== null}>
      <TitleBar state={state} conn={conn} online={online} send={send} deferred={pairing.deferred} onHeadset={showDevices} />
      {state?.cli_problem && <CliBanner problem={state.cli_problem} checking={state.cli_checking} online={online} send={send} />}
      <div className="workspace">
        <Rail view={view} onSelect={selectView} waiting={needsYou(state?.tasks ?? [], state?.active ?? null)} />
        <div className="panes" onAnimationEnd={(e) => e.animationName === "open-drawer" && setOpening(false)}>
          {view === "explorer" && <ExplorerPane {...folder} />}
          {view === "assets" && <AssetsPane state={state} onMention={mentionInChat} />}
          {view === "scenes" && <ScenesPane state={state} online={online} send={send} />}
          {view === "tasks" && (
            <TasksPane
              state={state}
              online={online}
              send={send}
              transcripts={transcripts}
              fetchTranscript={fetchTranscript}
              notice={notice}
              selected={selected}
              onOpen={openTask}
              onNewTask={newTask}
            />
          )}
          {view === "devices" && <DevicesPane state={state} online={online} send={send} />}
          {state && !state.active ? (
            <NoProject {...folder} onNewProject={() => send({ type: "show_new_project", here: !!state.folder })} />
          ) : (
            <Canvas
              state={state}
              online={online}
              send={send}
              diffs={diffs}
              fetchDiff={fetchDiff}
              notice={notice}
              target={target}
              files={files}
              fetchFile={fetchFile}
              currentTask={task}
              onNewTask={newTask}
              transcripts={transcripts}
              fetchTranscript={fetchTranscript}
              onContinue={continueTask}
            />
          )}
          <ChatDock
            state={state}
            conn={conn}
            overGame={overGame}
            send={send}
            transcripts={transcripts}
            fetchTranscript={fetchTranscript}
            accepted={accepted}
            notice={notice}
            canvasWord={canvasWord(state)}
            // In Mini or its own window the game is already in view.
            onOpenGame={() => tabbed(placementOf(state?.active ? state.layouts[state.active] : null)) && openBeside({ kind: "game" })}
            selected={selected}
            onSelect={setSelected}
            onViewDiff={viewDiff}
            onCode={showCode}
            onOpenTask={(task) => openTask(task, false)}
            choseAt={choseAt}
            mention={mention}
          />
        </div>
      </div>
    </div>
    {state?.new_project && (
      <NewProjectModal
        {...folder}
        plan={plan}
        checkProject={checkProject}
        harness={pickHarness(state)}
      />
    )}
    {pairing.request && (
      <PairPrompt
        request={pairing.request}
        waiting={(state?.devices.requests.length ?? 1) - 1}
        online={online}
        send={send}
        onLater={pairing.later}
      />
    )}
    </PointingContext.Provider>
    </TransportContext.Provider>
  );
}

/**
 * When the pairing prompt shows. A request opens it by itself once the user
 * has not typed into a field (the composer) for a few seconds and holds no
 * pointer down; until then the pill is amber. Never over the new-project
 * modal. "Decide later" puts a request off until the pill is clicked;
 * requests queue, one prompt at a time.
 */
function usePairPrompt(state: AppState | null) {
  const requests = state?.devices.requests ?? [];
  const [open, setOpen] = useState<number | null>(null);
  const [later, setLater] = useState<number[]>([]);
  const typedAt = useRef(0);
  const pointerDown = useRef(false);
  useEffect(() => {
    const typed = (e: Event) => {
      if (isTyping(e.target as HTMLElement)) typedAt.current = Date.now();
    };
    const down = () => (pointerDown.current = true);
    const up = () => (pointerDown.current = false);
    document.addEventListener("keydown", typed, true);
    document.addEventListener("pointerdown", down, true);
    document.addEventListener("pointerup", up, true);
    document.addEventListener("pointercancel", up, true);
    return () => {
      document.removeEventListener("keydown", typed, true);
      document.removeEventListener("pointerdown", down, true);
      document.removeEventListener("pointerup", up, true);
      document.removeEventListener("pointercancel", up, true);
    };
  }, []);
  const shown = requests.find((r) => r.request === open) ?? null;
  const next = autoOpen(requests, later);
  const modal = !!state?.new_project;
  useEffect(() => {
    if (shown || !next || modal) return;
    const id = next.request;
    const tick = () => mayOpen(typedAt.current, Date.now(), pointerDown.current) && setOpen(id);
    tick();
    const timer = setInterval(tick, 250);
    return () => clearInterval(timer);
  }, [shown?.request, next?.request, modal]);
  return {
    request: modal ? null : shown,
    deferred: requests.length > 0 && !shown,
    show: () => {
      const first = requests[0];
      if (!first) return;
      setLater((l) => l.filter((id) => id !== first.request));
      setOpen(first.request);
    },
    later: () => {
      if (open !== null) setLater((l) => [...l, open]);
      setOpen(null);
    },
  };
}

/** The window's own hooks into the page; absent in a browser. */
type WindowHooks = {
  functorMenu?: (msg: ClientMsg) => void;
  ipc?: { postMessage: (text: string) => void };
};

/** The title bar's controls, which a press acts on instead of moving the window. */
const TITLEBAR_CONTROLS = "button, .pill";

/**
 * In the macOS window the page's bar is the title bar: a press on its empty
 * parts moves the window, a double press zooms it. A browser has no `ipc`.
 */
function titlebarPress(e: MouseEvent) {
  const ipc = (window as WindowHooks).ipc;
  if (!ipc || e.button !== 0 || (e.target as Element).closest(TITLEBAR_CONTROLS)) return;
  // As a native title bar: focus stays where it was, nothing is dragged out.
  e.preventDefault();
  ipc.postMessage(JSON.stringify({ titlebar: e.detail === 2 ? "zoom" : "drag" }));
}

/**
 * The window's menu bar: Open Folder and Open Recent arrive as messages to
 * send like a button's, and the recent projects go out for Open Recent.
 */
function useWindowMenu(state: AppState | null, send: Send) {
  const hooks = window as WindowHooks;
  useEffect(() => {
    hooks.functorMenu = (msg) => {
      if (msg.type === "pick_folder" || msg.type === "open_folder" || msg.type === "show_new_project") send(msg);
    };
  }, [send]);
  const listed = (state?.recents ?? []).filter((r) => !r.missing).map(({ name, path }) => ({ name, path }));
  const recents = JSON.stringify({ recents: listed });
  useEffect(() => {
    if (state) hooks.ipc?.postMessage(recents);
  }, [recents, state === null]);
}

/** Whether the window has room for tools over the game; below, the page is one column. */
function useWide(): boolean {
  const [query] = useState(() => matchMedia("(min-width: 761px)"));
  return useSyncExternalStore(
    (changed) => {
      query.addEventListener("change", changed);
      return () => query.removeEventListener("change", changed);
    },
    () => query.matches,
  );
}

/** The rail view last opened, if not closed since: kept in the URL hash so a reload reopens it. */
function useView(): [View | null, (v: View | null) => void] {
  const [view, setView] = useState<View | null>(() => VIEWS.find((v) => `#${v}` === location.hash) ?? null);
  const select = (v: View | null) => {
    history.replaceState(null, "", v ? `#${v}` : location.pathname + location.search);
    setView(v);
  };
  return [view, select];
}

function activeProject(state: AppState | null) {
  return state?.projects.find((p) => p.path === state.active) ?? null;
}

/** The focused tab, as the composer's context chip names it. */
function canvasWord(state: AppState | null): string {
  const layout = state?.active ? state.layouts[state.active] : undefined;
  if (homePane(layout)) return "Game";
  const pane = focusedPane(layout);
  const view = pane?.tabs[pane.active];
  if (!view) return "Nothing open";
  const views = panesOf(layout).flatMap((p) => p.tabs);
  return `${tabTitles(views, state?.tasks ?? []).get(viewKey(view))} tab`;
}

function TitleBar({
  state,
  conn,
  online,
  send,
  deferred,
  onHeadset,
}: {
  state: AppState | null;
  conn: Conn;
  online: boolean;
  send: Send;
  /** A pairing request is waiting behind the pill. */
  deferred: boolean;
  onHeadset: () => void;
}) {
  const headset = state?.devices.headset ?? "not_paired";
  // The project, else the open folder.
  const name = activeProject(state)?.name ?? (state?.folder ? basename(state.folder) : null);
  // Where the session runs: here, or on a headset (D5), and how it is.
  const layout = state?.active ? state.layouts[state.active] : null;
  const device = state?.devices.list.find((d) => d.id === layout?.game.headset);
  const pill = sessionPill(device, placementOf(layout) === "headset", state?.session);
  // The app window shows it as its title.
  useEffect(() => {
    document.title = name ? `Functor — ${name}` : "Functor";
  }, [name]);
  return (
    <header className="titlebar" onMouseDown={titlebarPress}>
      <span className="brand">
        <img src="icon.svg" alt="" width={28} height={28} />
        Functor
      </span>
      <span className="title-project">{name ?? (state ? "No folder open" : "")}</span>
      {awayFromGame(layout) && (
        <button
          type="button"
          className="button button-compact back-to-game"
          disabled={!online}
          title={`Fill the window with the game (${keysFor("home", navigator.platform)})${placementOf(layout) === "window" ? ". Restarts a running game" : ""}`}
          onClick={() => send({ type: "layout", op: { type: "home" } })}
        >
          <Icon name="back" />
          Back to game
        </button>
      )}
      {state?.git && (
        <span className="pill mono branch" title={`${state.git.branch} · ${state.git.commit}`}>
          {state.git.branch} · {state.git.commit}
        </span>
      )}
      <span className="spacer" />
      <span role="status" className="conn">
        {conn !== "open" && (
          <span className="pill pill-warn">
            {!HAS_TOKEN
              ? "No session token — open the URL functor-app printed"
              : conn === "connecting"
                ? "Connecting…"
                : "Reconnecting…"}
          </span>
        )}
      </span>
      {/* Dimmed while disconnected: the last state may no longer be true. */}
      <span className={`pill pill-session-${pill.word}${conn === "open" ? "" : " pill-stale"}`}>{pill.text}</span>
      {runOnChoices(state).map(({ device, label }) => (
        <button
          key={device}
          type="button"
          className="pill pill-button pill-run"
          data-testid="run-on-headset"
          disabled={!online}
          title={`Start the game on ${label}`}
          onClick={() => runOnMessages(device).forEach(send)}
        >
          Run on {label}
        </button>
      ))}
      <button
        type="button"
        className={`pill pill-button pill-hs-${headset}${deferred ? " pill-attention" : ""}${conn === "open" ? "" : " pill-stale"}`}
        data-testid="headset-pill"
        title="Devices"
        onClick={onHeadset}
      >
        Headset · {WORDS[headset]}
      </button>
    </header>
  );
}

/**
 * What is wrong with the `functor` the app runs (D40), under the title bar
 * until a check finds it fine. Try again checks anew, as one may have been
 * built meanwhile.
 */
function CliBanner({ problem, checking, online, send }: { problem: string; checking: boolean; online: boolean; send: Send }) {
  return (
    <div className="cli-banner" role="alert">
      <p>{problem}</p>
      <button type="button" className="button button-compact" disabled={!online || checking} onClick={() => send({ type: "check_cli" })}>
        {checking ? "Checking…" : "Try again"}
      </button>
    </div>
  );
}

/** `waiting`: the active project's tasks that need the user, badged on Tasks. */
function Rail({ view, onSelect, waiting }: { view: View | null; onSelect: (v: View) => void; waiting: number }) {
  return (
    <nav className="rail" aria-label="Views">
      {VIEWS.map((v) => {
        const badge = v === "tasks" && waiting > 0;
        const label = badge ? `${VIEW_LABELS[v]}, ${waiting} need${waiting === 1 ? "s" : ""} you` : VIEW_LABELS[v];
        return (
          <button key={v} type="button" aria-label={label} title={badge ? label : undefined} aria-pressed={v === view} onClick={() => onSelect(v)}>
            <Icon name={v} />
            <span>{VIEW_LABELS[v]}</span>
            {badge && (
              <span className="rail-badge" aria-hidden="true" data-testid="tasks-badge">
                {waiting > 9 ? "9+" : waiting}
              </span>
            )}
          </button>
        );
      })}
    </nav>
  );
}

function ExplorerPane(props: FolderProps) {
  const { state, online, send } = props;
  const openFile = (path: string, side: boolean) =>
    send({ type: "layout", op: { type: "open", view: { kind: "file", path }, target: { kind: side ? "side" : "focused" } } });
  return (
    <aside className="pane explorer" aria-label="Files">
      <ProjectPicker {...props} />
      <section className="stack">
        <h2 id="files-heading" className="files-heading">
          Files
        </h2>
        {/* A click opens the file in the focused pane; Alt-click or the side button, beside it. */}
        <ul className="files" aria-labelledby="files-heading">
          {(state?.files ?? []).map((f) => (
            <li key={f} className={f.endsWith(".fun") ? undefined : "dim"}>
              <button
                type="button"
                className="file-button"
                disabled={!online}
                title={`Open ${f} (Alt-click: to the side)`}
                onClick={(e) => openFile(f, e.altKey)}
              >
                {f}
              </button>
              <button
                type="button"
                className="file-side"
                disabled={!online}
                aria-label={`Open ${f} to the side`}
                title="Open to the side"
                onClick={() => openFile(f, true)}
              >
                <Icon name="split-right" />
              </button>
            </li>
          ))}
        </ul>
      </section>
    </aside>
  );
}

