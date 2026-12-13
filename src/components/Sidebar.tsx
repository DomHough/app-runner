import { isActive, type App, type Group, type Profile, type StateEvent } from "../api";

interface Props {
  apps: App[];
  groups: Group[];
  profiles: Profile[];
  states: Record<string, StateEvent>;
  selectedId: string | null;
  onSelect: (id: string) => void;
  onAdd: () => void;
  onNewGroup: () => void;
  onEditGroup: (g: Group) => void;
  onStart: (id: string) => void;
  onStop: (id: string) => void;
  onStartGroup: (id: string) => void;
  onStopGroup: (id: string) => void;
}

export default function Sidebar(p: Props) {
  const profileName = (id: string) => p.profiles.find((x) => x.id === id)?.name ?? id;
  return (
    <aside className="sidebar">
      <div className="sidebar-scroll">
        {p.groups.length > 0 && <h3>Groups</h3>}
        {p.groups.map((g) => {
          const anyActive = g.appIds.some((id) => isActive(p.states[id]?.state));
          return (
            <div className="row group-row" key={g.id}>
              <span className="row-name" title="Edit group" onClick={() => p.onEditGroup(g)}>
                {g.name || "Untitled group"} <small>{g.appIds.length} apps</small>
              </span>
              {anyActive && <button title="Stop all in group" onClick={() => p.onStopGroup(g.id)}>■</button>}
              <button title="Start group" className="go" onClick={() => p.onStartGroup(g.id)}>▶</button>
            </div>
          );
        })}
        <h3>Apps</h3>
        {p.apps.map((a) => {
          const st = p.states[a.id]?.state ?? "stopped";
          return (
            <div
              key={a.id}
              className={`row app-row ${a.id === p.selectedId ? "selected" : ""}`}
              onClick={() => p.onSelect(a.id)}
            >
              <span className={`dot ${st}`} title={st} />
              <span className="row-name">
                {a.name} <small>{profileName(a.profileId)}</small>
              </span>
              {isActive(st) ? (
                <button title="Stop" onClick={(e) => { e.stopPropagation(); p.onStop(a.id); }}>■</button>
              ) : (
                <button title="Run" className="go" onClick={(e) => { e.stopPropagation(); p.onStart(a.id); }}>▶</button>
              )}
            </div>
          );
        })}
      </div>
      <div className="sidebar-actions">
        <button className="primary" onClick={p.onAdd}>+ Add app</button>
        <button onClick={p.onNewGroup} disabled={p.apps.length < 2}>+ Group</button>
      </div>
    </aside>
  );
}
