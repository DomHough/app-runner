import { useState } from "react";
import type { DockerStatus } from "../api";
import { useUpdate } from "../useUpdate";
import UpdateDialog from "./UpdateDialog";

interface Props {
  status: DockerStatus | null;
  starting: boolean;
  onStart: () => void;
}

export default function Topbar({ status, starting, onStart }: Props) {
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
  const [updating, setUpdating] = useState(false);
  return (
    <div className="topbar">
      <span className="brand">App Runner</span>
      <span className="grow" />
      {update.info?.available && (
        <button className="git-pull" onClick={() => setUpdating(true)} title="A newer version is on master">
          Update available
        </button>
      )}
      {updating && <UpdateDialog onClose={() => { setUpdating(false); update.check(); }} />}
      <div className="docker-status" title="Status of the Docker engine">
        <span className={`dot ${dot}`} /> {text}
        {status === "stopped" && !starting && <button onClick={onStart}>Start Docker</button>}
      </div>
    </div>
  );
}
