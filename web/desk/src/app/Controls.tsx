// Handelskontrollen (029): every control between plan and market with the values the checks use
// now, gaps first, and a Markdown document of them for the control documentation (REMIT Art. 5a).
// The server decides status and values; the desk only words them.
import { useCallback } from "react";
import { api } from "../data/api.ts";
import { usePoll } from "../data/poll.ts";
import type { ControlsView, ControlView } from "../data/schema.ts";
import { berlinDateTime } from "../format/time.ts";
import type { Catalogue } from "../i18n/index.ts";
import { ProblemView } from "./ProblemView.tsx";
import { Mark } from "./Status.tsx";

/** A message by computed key; the id itself when the catalogue has none (a newer server). */
function word(t: Catalogue, key: string, fallback = ""): string {
  const v = (t as Record<string, unknown>)[key];
  return typeof v === "string" ? v : fallback;
}

export const controlName = (t: Catalogue, c: ControlView) => word(t, `controls.${c.id}`, c.id);
const what = (t: Catalogue, c: ControlView) => word(t, `controls.${c.id}.what`);
const closeBy = (t: Catalogue, c: ControlView) => word(t, `controls.${c.id}.gap`);
const groupName = (t: Catalogue, c: ControlView) => word(t, `controls.group.${c.group}`, c.group);

/**
 * One value as an inline code span that cannot leave its table cell (029-trading-controls/SR-004): pipes escaped,
 * line breaks flattened, and a backtick fence longer than any run of backticks inside.
 */
export function code(value: string): string {
  const flat = value.replace(/[\r\n]+/g, " ").replace(/\|/g, "\\|");
  const longest = Math.max(0, ...(flat.match(/`+/g) ?? []).map((run) => run.length));
  const fence = "`".repeat(longest + 1);
  const pad = flat.startsWith("`") || flat.endsWith("`") ? " " : "";
  return `${fence}${pad}${flat}${pad}${fence}`;
}

/** Plain text for a table cell: pipes escaped, one line. */
const cell = (text: string) => text.replace(/[\r\n]+/g, " ").replace(/\|/g, "\\|");

const settingsCell = (c: ControlView) =>
  c.settings.map((s) => `${code(s.key)} = ${code(s.value)}`).join("<br>") || "—";

/** The controls as a Markdown document in the reader's language (029 US1). */
export function controlsMarkdown(t: Catalogue, v: ControlsView, madeAt: string): string {
  const gaps = v.controls.filter((c) => c.status === "gap");
  const inForce = v.controls.filter((c) => c.status !== "gap");
  const lines = [
    `# ${cell(t["controls.doc.title"](v.version))}`,
    "",
    `${cell(t["controls.doc.meta"](v.day, madeAt))}  `,
    `${t["controls.fingerprint"]}: ${code(v.fingerprint)}`,
    "",
    `> ${cell(t["controls.lead"])}`,
  ];
  if (v.sandbox) lines.push(">", `> ${cell(t["controls.sandbox"])}`);
  if (gaps.length > 0) {
    lines.push(
      "",
      `## ${t["controls.gaps"]}`,
      "",
      `| ${t["controls.col.control"]} | ${t["controls.col.group"]} | ${t["controls.col.settings"]} | ${t["controls.close"]} |`,
      "|---|---|---|---|",
      ...gaps.map(
        (c) =>
          `| ${cell(controlName(t, c))} | ${cell(groupName(t, c))} | ${settingsCell(c)} | ${cell(closeBy(t, c))} |`,
      ),
    );
  }
  lines.push(
    "",
    `## ${t["controls.inforce"](inForce.length)}`,
    "",
    `| ${t["controls.col.control"]} | ${t["controls.col.group"]} | ${t["controls.col.settings"]} | ${t["controls.evidence"]} |`,
    "|---|---|---|---|",
    ...inForce.map(
      (c) =>
        `| ${cell(controlName(t, c))}<br>${cell(what(t, c))} | ${cell(groupName(t, c))} | ${settingsCell(c)} | ${c.evidence.map(code).join("<br>")} |`,
    ),
    "",
    `## ${t["controls.algorithm"]}`,
    "",
    `- ${t["controls.models"]}: ${v.algorithm.models.map(code).join(", ") || t["controls.none"]}`,
    `- ${t["controls.risks"]}: ${v.algorithm.risks.map(code).join(", ") || t["controls.none"]}`,
    `- ${t["controls.rules"]}: ${code(v.algorithm.rules)}`,
    "",
  );
  return lines.join("\n");
}

/** `flexpool-controls-<first 8 hex of the fingerprint>.md`: one name per set of controls. */
export function controlsFilename(v: ControlsView): string {
  return `flexpool-controls-${v.fingerprint.replace(/^sha256:/, "").slice(0, 8)}.md`;
}

function Settings({ c }: { c: ControlView }) {
  if (c.settings.length === 0) return null;
  return (
    <ul className="m-0 flex list-none flex-wrap gap-x-3 gap-y-0.5 p-0 text-callout">
      {c.settings.map((s) => (
        <li key={s.key} className="font-mono break-all">
          <span className="text-[var(--text-2)]">{s.key}</span> = {s.value}
        </li>
      ))}
    </ul>
  );
}

function Control({ t, c }: { t: Catalogue; c: ControlView }) {
  const gap = c.status === "gap";
  return (
    <li className="flex flex-col gap-1 border-t border-[var(--separator)] py-2 first:border-t-0">
      <p className="m-0 flex flex-wrap items-baseline gap-x-2 text-body">
        <span className={gap ? "text-[var(--p2)]" : "text-[var(--done)]"}>
          <Mark icon={gap ? "warn" : "check"} />
        </span>
        <span className="font-semibold">{controlName(t, c)}</span>
        {gap ? <span className="sr-only">{t["controls.gap"]}</span> : null}
        <span className="text-callout text-[var(--text-2)]">{groupName(t, c)}</span>
      </p>
      <p className="m-0 text-body text-[var(--text-2)]">{what(t, c)}</p>
      {gap && closeBy(t, c) ? (
        <p className="m-0 text-body">
          <span className="font-semibold">{t["controls.close"]}:</span> {closeBy(t, c)}
        </p>
      ) : null}
      <Settings c={c} />
      {!gap && c.evidence.length > 0 ? (
        <p className="m-0 text-callout text-[var(--text-2)]">
          {t["controls.evidence"]}:{" "}
          <span className="font-mono break-all">{c.evidence.join(", ")}</span>
        </p>
      ) : null}
    </li>
  );
}

/** *Book › Trading controls*: gaps open, the controls in force one click away. */
export function Controls({ t, loc, day }: { t: Catalogue; loc: string; day: string }) {
  const fetchControls = useCallback(() => api.controls(day), [day]);
  const controls = usePoll(fetchControls, 60_000, true);
  const v = controls.data;
  if (!v) {
    return controls.problem ? <ProblemView problem={controls.problem} /> : null;
  }
  const gaps = v.controls.filter((c) => c.status === "gap");
  const inForce = v.controls.filter((c) => c.status !== "gap");
  const download = () => {
    const md = controlsMarkdown(t, v, berlinDateTime(new Date().toISOString(), loc));
    const href = URL.createObjectURL(new Blob([md], { type: "text/markdown;charset=utf-8" }));
    const a = document.createElement("a");
    a.href = href;
    a.download = controlsFilename(v);
    a.click();
    setTimeout(() => URL.revokeObjectURL(href), 0);
  };
  return (
    <section
      aria-labelledby="book-controls"
      className="flex flex-col gap-3 rounded-xl border border-[var(--separator)] bg-[var(--surface)] p-4"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="book-controls" className="m-0 text-title2 font-semibold">
          {t["controls.heading"]}
        </h2>
        <button
          type="button"
          onClick={download}
          className="text-body text-[var(--accent)] underline"
        >
          {t["controls.download"]}
        </button>
      </div>
      <p className="m-0 max-w-3xl text-body text-[var(--text-2)]">{t["controls.lead"]}</p>
      <p className="m-0 flex flex-wrap items-baseline gap-x-3 gap-y-1 text-body">
        <span
          className={`rounded-md px-2 py-0.5 font-semibold ${gaps.length > 0 ? "bg-[var(--p2-fill)] text-[var(--text)]" : "bg-[var(--done-fill)] text-[var(--done)]"}`}
        >
          <Mark icon={gaps.length > 0 ? "warn" : "check"} />
          {t["controls.summary"](gaps.length, inForce.length)}
        </span>
        <span className="font-mono text-callout break-all text-[var(--text-2)]">
          {t["controls.fingerprint"]} {v.fingerprint}
        </span>
      </p>
      {v.sandbox ? (
        <p className="m-0 text-callout text-[var(--text-2)]">{t["controls.sandbox"]}</p>
      ) : null}
      {gaps.length > 0 ? (
        <div>
          <h3 className="m-0 text-body font-semibold">{t["controls.gaps"]}</h3>
          <ul className="m-0 list-none p-0">
            {gaps.map((c) => (
              <Control key={c.id} t={t} c={c} />
            ))}
          </ul>
        </div>
      ) : null}
      <details className="group">
        <summary className="cursor-pointer text-body font-semibold">
          {t["controls.inforce"](inForce.length)}
        </summary>
        <ul className="m-0 mt-1 list-none p-0">
          {inForce.map((c) => (
            <Control key={c.id} t={t} c={c} />
          ))}
        </ul>
        <dl className="m-0 mt-2 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-body">
          <dt className="font-semibold">{t["controls.models"]}</dt>
          <dd className="m-0 font-mono text-callout">{v.algorithm.models.join(", ")}</dd>
          <dt className="font-semibold">{t["controls.risks"]}</dt>
          <dd className="m-0 font-mono text-callout">{v.algorithm.risks.join(", ")}</dd>
          <dt className="font-semibold">{t["controls.rules"]}</dt>
          <dd className="m-0 font-mono text-callout break-all">{v.algorithm.rules}</dd>
        </dl>
      </details>
    </section>
  );
}
