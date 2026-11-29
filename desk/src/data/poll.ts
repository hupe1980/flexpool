// Polling with age and quality: a value is `live` when fresh, `stale` when old or the last fetch
// failed (the last good value stays visible, marked), `bad` when it never loaded.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Problem, Result } from "./api.ts";

export type Quality = "live" | "stale" | "bad";

export type Live<T> = {
  data?: T;
  fetchedAt?: number;
  problem?: Problem;
  failures: number;
};

export const STALE_AFTER_MS = 15_000;

/** The quality of a value at `now`. */
export function quality<T>(v: Live<T>, now: number): Quality {
  if (v.data === undefined || v.fetchedAt === undefined) return "bad";
  if (v.failures > 0 || now - v.fetchedAt >= STALE_AFTER_MS) return "stale";
  return "live";
}

/** Two consecutive failures mean the connection is disturbed (visible within 10 s at 5 s). */
export function connectionLost<T>(v: Live<T>): boolean {
  return v.failures >= 2;
}

/** A transport failure or a server error: the daemon could not answer. A 4xx is an answer. */
function failed(p: Problem): boolean {
  return p.code === "unreachable" || p.status >= 500;
}

export function usePoll<T>(
  fetcher: () => Promise<Result<T>>,
  periodMs = 5000,
  enabled = true,
): Live<T> & { refresh: () => Promise<void> } {
  const [state, setState] = useState<Live<T>>({ failures: 0 });
  const fetchRef = useRef(fetcher);
  fetchRef.current = fetcher;
  const seq = useRef(0);

  const refresh = useCallback(async () => {
    const id = ++seq.current;
    const result = await fetchRef.current();
    // A newer request was started while this one ran: its answer wins, this one is dropped.
    if (id !== seq.current) return;
    setState((prev) => {
      if (result.ok) return { data: result.data, fetchedAt: Date.now(), failures: 0 };
      if (failed(result.problem)) {
        // Keep the last good value, marked stale by the failure count.
        const next: Live<T> = { failures: prev.failures + 1, problem: result.problem };
        if (prev.data !== undefined) next.data = prev.data;
        if (prev.fetchedAt !== undefined) next.fetchedAt = prev.fetchedAt;
        return next;
      }
      return { failures: 0, problem: result.problem, fetchedAt: Date.now() };
    });
  }, []);

  // A changed fetcher (e.g. the day became known) fetches at once rather than at the next tick.
  useEffect(() => {
    if (!enabled) return;
    void fetcher;
    void refresh();
    const id = window.setInterval(() => void refresh(), periodMs);
    return () => window.clearInterval(id);
  }, [refresh, periodMs, enabled, fetcher]);

  return useMemo(() => ({ ...state, refresh }), [state, refresh]);
}

/** A clock that re-renders every second, for ages and countdowns. */
export function useNow(periodMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), periodMs);
    return () => window.clearInterval(id);
  }, [periodMs]);
  return now;
}
