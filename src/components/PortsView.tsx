import { type PortConflict, type PortRow } from "../api";

interface Props {
  rows: PortRow[];
  loading: boolean;
  onRefresh: () => void;
}

function describe(c: PortConflict): string {
  switch (c.type) {
    case "duplicate":
      return `Same port as ${c.with.join(", ")}`;
    case "inUse":
      return `Port is held by ${c.process} (PID ${c.pid})`;
    case "different":
      return `Listening on ${c.actual.join(", ")} instead`;
  }
}

export default function PortsView({ rows, loading, onRefresh }: Props) {
  const sorted = [...rows].sort(
    (a, b) => (a.port ?? 1e6) - (b.port ?? 1e6) || a.app.localeCompare(b.app) || a.name.localeCompare(b.name),
  );
  const bad = rows.filter((r) => r.conflicts.length > 0).length;
  return (
    <div className="ports-view">
      <div className="ports-head">
        <h2>Ports</h2>
        {bad > 0 ? (
          <span className="badge conflict-badge">{bad} with conflicts</span>
        ) : (
          !loading && <span className="badge">no conflicts</span>
        )}
        <span className="grow" />
        <button onClick={onRefresh}>Refresh</button>
      </div>
      <p className="muted">
        Declared ports come from each launch configuration (port field, <code>--port</code>, <code>SERVER_PORT</code>/<code>PORT</code>, Spring
        <code> application*.yml</code>, Vite config) and Docker compose files. Actual ports are the sockets the running process tree listens on.
      </p>
      {rows.length === 0 ? (
        <p className="muted">{loading ? "Reading ports…" : "No apps yet."}</p>
      ) : (
        <table className="ports-table">
          <thead>
            <tr>
              <th>Port</th>
              <th>App</th>
              <th>Config</th>
              <th>Source</th>
              <th>Status</th>
              <th>Listening</th>
              <th>Conflicts</th>
            </tr>
          </thead>
          <tbody>
            {sorted.map((r) => (
              <tr key={r.id} className={r.conflicts.length ? "has-conflict" : ""}>
                <td className="port">{r.port ?? <span className="muted">unknown</span>}</td>
                <td>{r.app}</td>
                <td>
                  {r.name} {r.kind === "docker" && <span className="badge">docker</span>}
                </td>
                <td className="muted">{r.source ?? ""}</td>
                <td>
                  <span className={`dot ${r.running ? "running" : "stopped"}`} /> {r.running ? (r.kind === "docker" ? "up" : "running") : "stopped"}
                </td>
                <td>{r.actual.length ? r.actual.join(", ") : <span className="muted">-</span>}</td>
                <td>
                  {r.conflicts.length === 0 ? (
                    <span className="muted">-</span>
                  ) : (
                    r.conflicts.map((c, i) => (
                      <div key={i} className="conflict-text">⚠ {describe(c)}</div>
                    ))
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
