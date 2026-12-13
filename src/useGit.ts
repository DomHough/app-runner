import { useCallback, useEffect, useRef, useState } from "react";
import { api, type GitInfo } from "./api";

const POLL_MS = 5 * 60 * 1000;

/**
 * Git branch/upstream status for an app. Shows the local state immediately,
 * then fetches in the background and updates; refetches every few minutes.
 * Backend calls run off the UI thread with time limits, so this never blocks.
 */
export function useGit(appId: string) {
  const [info, setInfo] = useState<GitInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);

  const refresh = useCallback(
    async (fetch: boolean) => {
      const mine = ++seq.current;
      try {
        if (fetch) {
          setBusy(true);
          // Quick local read first so the branch shows while the fetch runs.
          const local = await api.gitStatus(appId, false);
          if (mine === seq.current) setInfo(local);
        }
        const full = await api.gitStatus(appId, fetch);
        if (mine === seq.current) setInfo(full);
      } catch {
        /* leave the previous info; the next refresh retries */
      } finally {
        if (mine === seq.current) setBusy(false);
      }
    },
    [appId],
  );

  useEffect(() => {
    setInfo(null);
    void refresh(true);
    const t = setInterval(() => void refresh(true), POLL_MS);
    const onFocus = () => void refresh(false);
    window.addEventListener("focus", onFocus);
    return () => {
      seq.current++;
      clearInterval(t);
      window.removeEventListener("focus", onFocus);
    };
  }, [refresh]);

  return { info, busy, refresh: () => refresh(true) };
}
