import type { AppState, AssetKind } from "./generated/protocol";

const KINDS: [AssetKind, string][] = [
  ["model", "Models"],
  ["texture", "Textures"],
  ["sound", "Sounds"],
];

/** The project's models, textures and sounds. A click names one in the message being written. */
export function AssetsPane({ state, onMention }: { state: AppState | null; onMention: (text: string) => void }) {
  const assets = state?.assets ?? [];
  return (
    <aside className="pane assets-pane" aria-label="Assets">
      <h2 className="pane-title">Assets</h2>
      {state && assets.length === 0 && (
        <p className="hint" data-testid="assets-empty">
          No assets yet. Put models, textures or sounds in the project's folder, beside its code, then ask the agent to import them.
        </p>
      )}
      {assets.length > 0 && <p className="hint">Click one to name it in your message.</p>}
      {KINDS.map(([kind, title]) => {
        const listed = assets.filter((a) => a.kind === kind);
        if (listed.length === 0) return null;
        const id = `assets-${kind}`;
        return (
          <section key={kind} className="stack">
            <h3 id={id} className="files-heading">
              {title}
            </h3>
            <ul className="files" aria-labelledby={id}>
              {listed.map(({ name, locator }) => (
                <li key={name}>
                  <button
                    type="button"
                    className="file-button asset"
                    title={`${locator}\nIn code: Assets.${name}`}
                    onClick={() => onMention(`Assets.${name}`)}
                  >
                    <span className="asset-name">{name}</span>
                    <span className="asset-file">{locator}</span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </aside>
  );
}
