// Screen state lives in the URL, so every view can be linked:
// ?view=…&day=…&lang=…&pool=…&kind=…&quality=…&q=…&asset=…&alarm=…&model=…&risk=…&why=…&wi=…
import { useCallback, useEffect, useRef, useState } from "react";
import type { Lang } from "../i18n/index.ts";

export type View =
  | "overview"
  | "timeline"
  | "assets"
  | "alarms"
  | "handover"
  | "integrations"
  | "plan"
  | "book"
  | "flex"
  | "pq"
  | "gallery"
  | "notfound";
export type ScreenState = {
  view: View;
  day: string | undefined;
  lang: Lang;
  pool: string | undefined;
  kind: string | undefined;
  quality: string | undefined;
  q: string | undefined;
  asset: string | undefined;
  alarm: string | undefined;
  model: string | undefined;
  risk: string | undefined;
  /** *Warum?* open on `<pool>@<start>` (036). */
  why: string | undefined;
  /** The what-if asked in it (036). */
  wi: string | undefined;
};

const VIEWS: View[] = [
  "overview",
  "timeline",
  "plan",
  "book",
  "flex",
  "pq",
  "assets",
  "alarms",
  "handover",
  "integrations",
  "gallery",
];

export function parse(search: string): ScreenState {
  const q = new URLSearchParams(search);
  const v = (q.get("view") ?? "overview") as View;
  const opt = (k: string) => q.get(k) || undefined;
  return {
    view: VIEWS.includes(v) ? v : "notfound",
    day: opt("day"),
    lang: q.get("lang") === "en" ? "en" : "de",
    pool: opt("pool"),
    kind: opt("kind"),
    quality: opt("quality"),
    q: opt("q"),
    asset: opt("asset"),
    alarm: opt("alarm"),
    model: opt("model"),
    risk: opt("risk"),
    why: opt("why"),
    wi: opt("wi"),
  };
}

export function serialise(s: ScreenState): string {
  const q = new URLSearchParams();
  if (s.view !== "overview") q.set("view", s.view);
  for (const k of [
    "day",
    "pool",
    "kind",
    "quality",
    "q",
    "asset",
    "alarm",
    "model",
    "risk",
    "why",
    "wi",
  ] as const) {
    const v = s[k];
    if (v) q.set(k, v);
  }
  if (s.lang !== "de") q.set("lang", s.lang);
  const text = q.toString();
  return text ? `?${text}` : window.location.pathname;
}

/** The screen state and an updater; `replace` keeps typing out of the history. */
export function useScreen(): [
  ScreenState,
  (patch: Partial<ScreenState>, replace?: boolean) => void,
] {
  const [state, setState] = useState(() => parse(window.location.search));
  const current = useRef(state);
  useEffect(() => {
    const onPop = () => {
      current.current = parse(window.location.search);
      setState(current.current);
    };
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);
  const update = useCallback((patch: Partial<ScreenState>, replace = false) => {
    const next = { ...current.current, ...patch };
    current.current = next;
    // The history entry is written here, once — not inside a state updater, which React may
    // run twice.
    if (replace) window.history.replaceState(null, "", serialise(next));
    else window.history.pushState(null, "", serialise(next));
    setState(next);
  }, []);
  return [state, update];
}
