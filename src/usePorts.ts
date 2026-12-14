import { useCallback, useEffect, useMemo, useState } from "react";
import { api, type App, type PortRow, type StateEvent } from "./api";

const POLL_MS = 4000;

/** Ports matrix data: refreshed on a timer and whenever a config changes state or the app list changes. */
export function usePorts(states: Record<string, StateEvent>, apps: App[]) {
  const [rows, setRows] = useState<PortRow[]>([]);
  const [loading, setLoading] = useState(true);

  const refresh = useCallback(async () => {
    try {
      setRows(await api.portsOverview());
    } catch {
      /* transient; next tick retries */
    } finally {
      setLoading(false);
    }
  }, []);

  const stateKey = useMemo(
    () => Object.values(states).map((s) => `${s.id}:${s.state}`).join(","),
    [states],
  );
  const appKey = useMemo(() => JSON.stringify(apps), [apps]);

  useEffect(() => {
    void refresh();
    const t = setInterval(() => void refresh(), POLL_MS);
    return () => clearInterval(t);
  }, [refresh, stateKey, appKey]);

  const conflicts = rows.filter((r) => r.conflicts.length > 0).length;
  return { rows, loading, conflicts, refresh };
}
