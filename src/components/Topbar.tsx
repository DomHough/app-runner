import { useEffect, useState } from "react";
import { api, type DockerStatus, type HostInfo, type ReleaseChannel } from "../api";
import { useUpdate } from "../useUpdate";
import UpdateDialog from "./UpdateDialog";

interface Props {
  view: "apps" | "ports";
  onView: (v: "apps" | "ports") => void;
  /** Number of port conflicts. */
  conflicts: number;
  status: DockerStatus | null;
  starting: boolean;
  onStart: () => void;
}

export default function Topbar({ view, onView, conflicts, status, starting, onStart }: Props) {
  const running = status === "running";
  const dot = running ? "running" : starting ? "starting" : status === "missing" ? "crashed" : "stopped";
  const text = running
    ? "Docker is running"
    : starting
      ? "Docker is starting…"
      : status === "missing"
        ? "Docker not found"
        : status === "stopped"
          ? "Docker is not running"
          : "Checking Docker…";
  const update = useUpdate();
  const [updating, setUpdating] = useState<{ version: string; current: string } | null>(null);
  const [host, setHost] = useState<HostInfo | null>(null);
  useEffect(() => {
    api.hostInfo().then(setHost).catch(() => {});
  }, []);
  const toggleHost = async (enabled: boolean) => {
    await api.setBackgroundHost(enabled).catch(() => {});
    setHost(await api.hostInfo());
  };
  const pending = host && host.enabled !== host.active && !host.stale && !host.notice;
  return (
    <div className="topbar">
      <span className="brand">App Runner</span>
      <button
        className={view === "ports" ? "tab-active" : ""}
        onClick={() => onView(view === "ports" ? "apps" : "ports")}
        title="Which ports every app uses, and where they clash"
      >
        Ports{conflicts > 0 && <span className="badge conflict-badge" title={`${conflicts} port conflict(s)`}>{conflicts}</span>}
      </button>
      <span className="grow" />
      {host?.notice && <span className="error" title={host.notice}>Background host unavailable</span>}
      {host?.stale && (
        <button onClick={() => api.hostKillStale().then(() => api.hostInfo().then(setHost)).catch(() => {})} title={host.notice ?? ""}>
          Terminate old host
        </button>
      )}
      {host && (
        <label
          className="check-row"
          title="Runs apps in a small background process so they keep running when the launcher closes or updates, and are reattached when it starts again."
        >
          <input type="checkbox" checked={host.enabled} onChange={(e) => toggleHost(e.target.checked)} />
          <span>Keep apps running{pending ? " (after restart)" : ""}</span>
        </label>
      )}
      {update.info && (
        <label className="check-row" title={update.error ?? `Installed version ${update.info.current}`}>
          <span>Releases</span>
          <select aria-label="Release channel" value={update.info.channel} disabled={!!updating || update.changing} onChange={(e) => void update.setChannel(e.target.value as ReleaseChannel)}>
            <option value="prod">Production</option>
            <option value="dev">Development</option>
          </select>
        </label>
      )}
      {update.info?.available && (
        <button className="git-pull" onClick={() => { if (update.info?.latest) setUpdating({ version: update.info.latest, current: update.info.current }); }} title={`Version ${update.info.latest} is available`}>
          Update available
        </button>
      )}
      {updating && <UpdateDialog {...updating} onClose={() => { setUpdating(null); void update.check(); }} />}
      {update.error && <button title={update.error} onClick={() => void update.check()}>Update check failed · retry</button>}
      <div className="docker-status" title="Status of the Docker engine">
        <span className={`dot ${dot}`} /> {text}
        {status === "stopped" && !starting && <button onClick={onStart}>Start Docker</button>}
      </div>
    </div>
  );
}
