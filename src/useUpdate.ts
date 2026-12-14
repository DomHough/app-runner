import { useCallback, useEffect, useState } from "react";
import { api, type UpdateInfo } from "./api";

const POLL_MS = 10 * 60 * 1000;

/** Whether master on origin is ahead of the commit this launcher was built from. */
export function useUpdate() {
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const check = useCallback(() => {
    api.updateCheck().then(setInfo).catch(() => {});
  }, []);
  useEffect(() => {
    check();
    const t = setInterval(check, POLL_MS);
    return () => clearInterval(t);
  }, [check]);
  return { info, check };
}
