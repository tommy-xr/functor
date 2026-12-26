// The file sidebar, and the editor tab that names the open file. Both
// render one store — the project's file paths plus the active one — so opening,
// adding, or deleting a file is a single `set` on the page's side instead of a
// hand-built teardown-and-rebuild of the list.
//
// The page still owns the project itself (the buffers, localStorage, the push
// to the preview); this island only shows the paths and reports clicks.
//
// A sample's file set is `fixed`: the list only switches files, with no + or ×.

import { useSyncExternalStore } from "react";
import type { Store } from "../store.js";
import { fileName } from "../protocol.js";

/** What the sidebar and the editor tab render: the paths, and which is open. */
export interface FileListState {
  files: string[];
  active: string;
  /** The set is a sample's: files can be opened and edited, not added or deleted. */
  fixed?: boolean;
}

export interface FilePaneProps {
  store: Store<FileListState>;
  onOpen: (path: string) => void;
  onDelete: (path: string) => void;
  onNew: () => void;
}

// A sandbox example lives in a directory (`examples/netpong/server.fun`), and
// the module is the STEM either way — so the row shows the file name and the
// tooltip keeps the full path.

// The Functor mark, shown on every .fun file row — the same art as the site
// favicon and the VS Code file icon (docs/media/functor-icon.svg).
const FileIcon = () => (
  <svg className="file-icon" viewBox="366 163 385 690" fill="currentColor" aria-hidden="true">
    <path d="M382 341 545 179H735L615 300H548L382 466Z" />
    <path d="M382 493 497 380V748L382 837Z" />
    <path d="M518 426H693L597 522H518Z" />
  </svg>
);

export const FilePane = ({ store, onOpen, onDelete, onNew }: FilePaneProps) => {
  const { files, active, fixed } = useSyncExternalStore(store.subscribe, store.getSnapshot);
  const root = files[0]; // the program root, which can't be deleted

  return (
    <>
      <div className="file-pane-head">
        <span className="file-pane-title">Files</span>
        {!fixed && (
          <button id="new-file" type="button" title="New .fun file" onClick={onNew}>
            +
          </button>
        )}
      </div>
      <div id="file-list" className="file-list">
        {files.map((path) => (
          <div className={`file-row${path === active ? " active" : ""}`} key={path}>
            <button
              className="file-name"
              title={path === root ? `${path} — the program entry` : path}
              onClick={() => onOpen(path)}
            >
              <FileIcon />
              <span className="file-label">{fileName(path)}</span>
            </button>
            {/* Every file but the entry can be deleted (the entry is the root). */}
            {!fixed && path !== root && (
              <button
                className="file-delete"
                title={`Delete ${path}`}
                onClick={(event) => {
                  event.stopPropagation();
                  onDelete(path);
                }}
              >
                ×
              </button>
            )}
          </div>
        ))}
      </div>
    </>
  );
};
