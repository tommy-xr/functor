// The header's game button, and the chooser it opens: every game and example
// with a picture, and the visitor's own.

import { useRef, useSyncExternalStore } from "react";
import { EXAMPLES, SHELVES, examplePicture } from "../examples.js";
import type { Store } from "../store.js";

/** A row with no picture: the visitor's own game, a new one, or a link's. */
export interface OwnRow {
  value: string;
  label: string;
  hint: string;
}

export interface PickerState {
  own: OwnRow[];
  selected: string;
}

export interface GamePickerProps {
  picker: Store<PickerState>;
  /** False if the visitor changed their mind: the chooser stays open. */
  onSelect: (value: string) => boolean;
  /** Something was picked: hand the keyboard to the game. */
  onPicked: () => void;
}

// The landing page's games come first, in its order.
const order = ({ gallery }: (typeof EXAMPLES)[number]) => gallery?.order ?? 1000;
const shelves = SHELVES.map((title) => ({
  title,
  examples: EXAMPLES.filter(({ shelf }) => shelf === title).sort((a, b) => order(a) - order(b)),
}));

export const GamePicker = ({ picker, onSelect, onPicked }: GamePickerProps) => {
  const { own, selected } = useSyncExternalStore(picker.subscribe, picker.getSnapshot);
  const dialog = useRef<HTMLDialogElement>(null);
  const name = [...own.map((row) => ({ id: row.value, label: row.label })), ...EXAMPLES].find(
    ({ id }) => id === selected
  )!.label;

  const pick = (value: string) => {
    // Picking what is open keeps it, edits and all.
    if (value !== selected && !onSelect(value)) return;
    dialog.current!.close();
    onPicked();
  };
  const card = (value: string, label: string, hint: string, picture?: string) => (
    <button
      type="button"
      key={value}
      value={value}
      aria-current={value === selected}
      onClick={() => pick(value)}
    >
      {picture && <img src={picture} alt="" loading="lazy" />}
      <b>{label}</b>
      <small>{hint}</small>
    </button>
  );

  return (
    <>
      <button
        id="example-picker"
        type="button"
        value={selected}
        title="Choose a game"
        aria-haspopup="dialog"
        onClick={() => dialog.current!.showModal()}
      >
        {name}
      </button>
      <dialog
        id="games"
        ref={dialog}
        aria-labelledby="games-title"
        // Only a click on the backdrop has the dialog itself as its target.
        onClick={(event) => event.target === dialog.current && dialog.current!.close()}
      >
        <header>
          <h2 id="games-title">Choose a game</h2>
          <button type="button" aria-label="Close" onClick={() => dialog.current!.close()}>
            ✕
          </button>
        </header>
        <div className="shelf own">
          {own.map(({ value, label, hint }) => card(value, label, hint))}
        </div>
        {shelves.map(({ title, examples }) => (
          <section key={title}>
            <h3>{title}</h3>
            <div className="shelf">
              {examples.map((example) =>
                card(example.id, example.label, example.hint, examplePicture(example))
              )}
            </div>
          </section>
        ))}
      </dialog>
    </>
  );
};
