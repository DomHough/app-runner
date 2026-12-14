import { useEffect, useState } from "react";
import { api, type GitBranches, type GitInfo } from "../api";

interface Props {
  info: GitInfo | null;
  busy: boolean;
  appId: string;
  /** Any of the app's configurations is running: switching branches is blocked; pulling is allowed (hot reload picks changes up). */
  running: boolean;
  onRefresh: () => void;
  onError: (msg: string) => void;
}

/** Branch name plus whether it is up to date with its upstream. */
export default function GitStatus({ info, busy, appId, running, onRefresh, onError }: Props) {
  const [branches, setBranches] = useState<GitBranches | null>(null);
  const [working, setWorking] = useState<string | null>(null);
  const ok = info?.state === "ok";
  const branch = info?.branch;
  useEffect(() => {
    if (!ok) return;
    api.gitBranches(appId).then(setBranches).catch(() => setBranches(null));
  }, [appId, ok, branch]);

  const act = async (label: string, f: () => Promise<unknown>) => {
    setWorking(label);
    try {
      await f();
    } catch (e) {
      onError(`Git: ${String(e)}`);
    } finally {
      setWorking(null);
      onRefresh();
    }
  };
  const switchTo = (b: string) => b && b !== info?.branch && act("Switching…", () => api.gitCheckout(appId, b));
  const blocked = running ? "Stop the running configurations first" : undefined;

  if (!info) return <span className="git muted">git…</span>;
  if (info.state === "missing") return <span className="git muted" title="Install Git for Windows to see branch info">git not installed</span>;
  if (info.state === "notrepo") return <span className="git muted">not a git repository</span>;

  let text: string;
  let cls = "ok";
  if (info.detached) {
    text = "detached HEAD";
    cls = "warn";
  } else if (!info.upstream) {
    text = "no upstream";
    cls = "muted";
  } else if (info.ahead && info.behind) {
    text = `diverged: ${info.ahead} ahead, ${info.behind} behind`;
    cls = "warn";
  } else if (info.behind) {
    text = `${info.behind} behind`;
    cls = "warn";
  } else if (info.ahead) {
    text = `${info.ahead} ahead`;
    cls = "info";
  } else {
    text = "up to date";
  }
  const tip = [
    info.upstream ? `Tracking ${info.upstream}` : "This branch has no upstream",
    info.fetchFailed ? "Could not reach the remote; counts may be out of date" : "",
    info.dirty ? "Uncommitted changes" : "",
  ].filter(Boolean).join("\n");

  return (
    <span className="git" title={tip}>
      <span className="git-branch">⎇ </span>
      {branches && !info.detached ? (
        <select
          className="git-select"
          value={info.branch ?? ""}
          disabled={!!working || running}
          title={blocked ?? "Switch branch"}
          onChange={(e) => void switchTo(e.target.value)}
        >
          <optgroup label="Local">
            {branches.local.map((b) => <option key={b} value={b}>{b}</option>)}
          </optgroup>
          {branches.remote.length > 0 && (
            <optgroup label="Remote (creates a local branch)">
              {branches.remote.map((b) => <option key={b} value={b}>{b}</option>)}
            </optgroup>
          )}
        </select>
      ) : (
        <span className="git-branch">{info.branch ?? "(no commits)"}</span>
      )}
      {info.dirty && <span className="git-branch" title="Uncommitted changes">*</span>}
      <span className={`git-badge ${cls}`}>{text}</span>
      {info.upstream && info.behind > 0 && !info.ahead && (
        <button
          className={`git-pull${working === "Pulling…" ? " pulling" : ""}`}
          disabled={!!working || busy}
          title={running
            ? "Fast-forward to the latest. Running apps with hot reload will pick the changes up; others need a restart."
            : "Fast-forward to the latest"}
          onClick={() => void act("Pulling…", () => api.gitPull(appId))}
        >
          {working === "Pulling…" ? <><span className="git-spin" />Pulling…</> : <>↓ Pull {info.behind}</>}
        </button>
      )}
      {working === "Switching…" && <span className="git-badge muted">Switching…</span>}
      {info.fetchFailed && <span className="git-badge muted">offline?</span>}
      <button className="link-btn" disabled={busy} onClick={onRefresh} title="Fetch and re-check">
        {busy ? "checking…" : "↻"}
      </button>
    </span>
  );
}
