// The shortcut sheet (`?`): a modal dialog that returns focus to where it was opened from, and the
// switch that turns single-key shortcuts off (WCAG 2.1.4).
import { useEffect, useRef } from "react";
import { useT } from "../i18n/index.ts";

type Props = { onClose: () => void; enabled: boolean; onToggle: (on: boolean) => void };

export function Shortcuts({ onClose, enabled, onToggle }: Props) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialog.current?.showModal();
    // Unmounting (closed by `?`, Escape or the button) gives focus back to the opener.
    return () => opener?.focus();
  }, []);
  const rows: [string[], string][] = [
    [["g", "l"], t["shortcuts.lage"]],
    [["g", "z"], t["shortcuts.zeitstrahl"]],
    [["g", "p"], t["shortcuts.plan"]],
    [["g", "b"], t["shortcuts.buch"]],
    [["g", "f"], t["shortcuts.flex"]],
    [["g", "q"], t["shortcuts.pq"]],
    [["g", "a"], t["shortcuts.anlagen"]],
    [["g", "m"], t["shortcuts.meldungen"]],
    [["g", "u"], t["shortcuts.uebergabe"]],
    [["g", "i"], t["shortcuts.integrationen"]],
    [["/"], t["shortcuts.search"]],
    [["n"], t["shortcuts.next"]],
    [["t"], t["shortcuts.theme"]],
    [["?"], t["shortcuts.help"]],
  ];
  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      aria-labelledby="shortcuts-title"
      className="m-auto rounded-xl border border-[var(--separator)] bg-[var(--surface-raised)] p-5 text-[var(--text)] shadow-[var(--shadow-popover)] backdrop:bg-[var(--scrim)]"
    >
      <h2 id="shortcuts-title" className="m-0 mb-3 text-title3 font-semibold">
        {t["shortcuts.title"]}
      </h2>
      <dl className="m-0 grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-body">
        {rows.map(([keys, label]) => (
          <div key={label} className="contents">
            <dt className="flex gap-1">
              {keys.map((k) => (
                <kbd key={k}>{k}</kbd>
              ))}
            </dt>
            <dd className="m-0">{label}</dd>
          </div>
        ))}
      </dl>
      <label className="mt-4 flex items-center gap-2 text-body">
        <input type="checkbox" checked={enabled} onChange={(e) => onToggle(e.target.checked)} />
        {t["shortcuts.enabled"]}
      </label>
      <form method="dialog" className="mt-4 text-right">
        <button type="submit" className="rounded-lg bg-[var(--fill-strong)] px-3 py-1 text-body">
          {t["shortcuts.close"]}
        </button>
      </form>
    </dialog>
  );
}
