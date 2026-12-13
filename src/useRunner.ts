import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, isActive, type App, type Group, type Profile, type StateEvent } from "./api";
import { getConsole } from "./terminals";

export function useRunner() {
  const [apps, setApps] = useState<App[]>([]);
  const [groups, setGroups] = useState<Group[]>([]);
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [compose, setCompose] = useState<Record<string, string>>({});
  const [states, setStates] = useState<Record<string, StateEvent>>({});
  const [error, setError] = useState<string | null>(null);
  const statesRef = useRef<Record<string, StateEvent>>({});

  const refresh = useCallback(async () => {
    const snap = await api.getState();
    setApps(snap.config.apps);
    setGroups(snap.config.groups);
    setProfiles(snap.profiles);
    setCompose(snap.compose ?? {});
    return snap;
  }, []);

  useEffect(() => {
    const unlisten: Array<() => void> = [];
    let cancelled = false;
    (async () => {
      const out = await listen<{ id: string; data: string }>("app-output", (e) => {
        getConsole(e.payload.id).term.write(e.payload.data);
      });
      const st = await listen<StateEvent>("app-state", (e) => {
        const was = statesRef.current[e.payload.id]?.state;
        // a fresh run begins: clear the previous run's output
        if (!isActive(was) && (e.payload.state === "starting" || e.payload.state === "running")) {
          getConsole(e.payload.id).term.reset();
        }
        statesRef.current = { ...statesRef.current, [e.payload.id]: e.payload };
        setStates(statesRef.current);
      });
      unlisten.push(out, st);
      if (cancelled) return unlisten.forEach((u) => u());
      const snap = await refresh();
      statesRef.current = Object.fromEntries(snap.states.map((s) => [s.id, s]));
      setStates(statesRef.current);
      // replay output of runs that started before this window loaded
      for (const s of snap.states) {
        const buf = await api.getBuffer(s.id);
        if (buf) getConsole(s.id).term.write(buf);
      }
    })().catch((e) => setError(String(e)));
    return () => {
      cancelled = true;
      unlisten.forEach((u) => u());
    };
  }, [refresh]);

  /** Run an action, surfacing any backend error in the banner. */
  const run = useCallback(async (fn: () => Promise<unknown>) => {
    try {
      setError(null);
      await fn();
    } catch (e) {
      setError(String(e));
    }
  }, []);

  return { compose, apps, groups, profiles, states, error, setError, refresh, run, setApps };
}
