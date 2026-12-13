import type { GitInfo } from "../api";

interface Props {
  info: GitInfo | null;
  busy: boolean;
  onRefresh: () => void;
}

/** Branch name plus whether it is up to date with its upstream. */
export default function GitStatus({ info, busy, onRefresh }: Props) {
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
      <span className="git-branch">⎇ {info.branch ?? "(no commits)"}{info.dirty && <span title="Uncommitted changes">*</span>}</span>
      <span className={`git-badge ${cls}`}>{text}</span>
      {info.fetchFailed && <span className="git-badge muted">offline?</span>}
      <button className="link-btn" disabled={busy} onClick={onRefresh} title="Fetch and re-check">
        {busy ? "checking…" : "↻"}
      </button>
    </span>
  );
}
