import { useCallback, useEffect, useState } from "react";
import { api, type ComposeInfo, type DockerStatus } from "../api";

interface Props {
  configId: string;
  file: string;
  dockerStatus: DockerStatus | null;
  dockerStarting: boolean;
  onStartDocker: () => void;
  onError: (msg: string) => void;
}

/** Shown when the configuration needs Docker (a compose file was found). */
export default function ComposePanel({ configId, file, dockerStatus, dockerStarting, onStartDocker, onError }: Props) {
  const [info, setInfo] = useState<ComposeInfo | null>(null);
  const [busy, setBusy] = useState<"up" | "stop" | null>(null);

  const refresh = useCallback(() => {
    api.composeInfo(configId).then(setInfo).catch(() => setInfo(null));
  }, [configId]);

  useEffect(() => {
    setInfo(null);
    refresh();
    const t = setInterval(refresh, 6000);
    return () => clearInterval(t);
  }, [refresh, dockerStatus]);

  const act = async (kind: "up" | "stop") => {
    setBusy(kind);
    try {
      await (kind === "up" ? api.composeUp(configId) : api.composeStop(configId));
    } catch (e) {
      onError(String(e));
    } finally {
      setBusy(null);
      refresh();
    }
  };

  const running = info?.running ?? [];
  const dockerUp = dockerStatus === "running";
  return (
    <div className="compose-bar">
      <span className="badge">Docker</span>
      <span>
        Needs services from <code>{file}</code>
        {dockerUp && (running.length ? ` (running: ${running.join(", ")})` : " (not running)")}
      </span>
      <span className="grow" />
      {!dockerUp ? (
        <button disabled={dockerStarting || dockerStatus !== "stopped"} onClick={onStartDocker}>
          {dockerStarting ? "Docker starting…" : "Start Docker first"}
        </button>
      ) : (
        <>
          <button disabled={busy !== null} onClick={() => void act("up")}>
            {busy === "up" ? "Starting services…" : "Start services"}
          </button>
          <button disabled={busy !== null || running.length === 0} onClick={() => void act("stop")}>
            {busy === "stop" ? "Stopping…" : "Stop services"}
          </button>
        </>
      )}
    </div>
  );
}
