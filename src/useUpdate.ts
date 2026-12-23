import { useCallback, useEffect, useRef, useState } from "react";
import { api, type ReleaseChannel, type UpdateInfo } from "./api";

const POLL_MS = 10 * 60 * 1000;

export function useUpdate() {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [changing, setChanging] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);
  const check = useCallback(async () => {
    const id = ++request.current;
    try {
      const result = await api.updateCheck();
      if (id === request.current) {
        setInfo(result);
        setError(result.error);
      }
    } catch (e) {
      if (id === request.current) setError(String(e));
    }
  }, []);
  useEffect(() => {
    void check();
    const timer = setInterval(check, POLL_MS);
    return () => clearInterval(timer);
  }, [check]);

  const setChannel = async (channel: ReleaseChannel) => {
    setChanging(true);
    ++request.current;
    try {
      await api.setReleaseChannel(channel);
      setInfo((old) => old && { ...old, channel, available: false, latest: null, error: null });
      await check();
    } catch (e) {
      setError(String(e));
    } finally {
      setChanging(false);
    }
  };
  return { info, check, setChannel, changing, error };
}
