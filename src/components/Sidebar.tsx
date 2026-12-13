import { combinedState, isActive, type App, type Group, type Profile, type StateEvent } from "../api";

interface Props {
  apps: App[];
  groups: Group[];
  profiles: Profile[];
  states: Record<string, StateEvent>;
  compose: Record<string, string>;
  selectedConfigId: string | null;
  onSelect: (appId: string, configId: string | null) => void;
  onAdd: () => void;
  onNewGroup: () => void;
  onEditGroup: (g: Group) => void;
  onStartConfig: (id: string) => void;
  onStopConfig: (id: string) => void;
  onStartApp: (id: string) => void;
  onStopApp: (id: string) => void;
  onStartGroup: (id: string) => void;
  onStopGroup: (id: string) => void;
}

export default function Sidebar(p: Props) {
  const profileName = (id: string) => p.profiles.find((x) => x.id === id)?.name ?? id;
  const configCount = p.apps.reduce((n, a) => n + a.configs.length, 0);
  return (
    <aside className="sidebar">
      <div className="sidebar-scroll">
        {p.groups.length > 0 && <h3>Groups</h3>}
        {p.groups.map((g) => {
          const anyActive = g.configIds.some((id) => isActive(p.states[id]?.state));
          return (
            <div className="row group-row" key={g.id}>
              <span className="row-name" title="Edit group" onClick={() => p.onEditGroup(g)}>
                {g.name || "Untitled group"} <small>{g.configIds.length} configs</small>
              </span>
              {anyActive && <button title="Stop all in group" onClick={() => p.onStopGroup(g.id)}>■</button>}
              <button title="Start group" className="go" onClick={() => p.onStartGroup(g.id)}>▶</button>
            </div>
          );
        })}
        <h3>Apps</h3>
        {p.apps.map((a) => {
          const appState = combinedState(a.configs.map((c) => p.states[c.id]?.state));
          return (
            <div className="app-block" key={a.id}>
              <div className="row app-row" onClick={() => p.onSelect(a.id, a.configs[0]?.id ?? null)}>
                <span className={`dot ${appState}`} title={appState} />
                <span className="row-name">
                  <strong>{a.name}</strong>
                </span>
                {a.configs.length > 1 && isActive(appState) && (
                  <button title="Stop all configurations" onClick={(e) => { e.stopPropagation(); p.onStopApp(a.id); }}>■</button>
                )}
                {a.configs.length > 1 && (
                  <button title="Run all configurations" className="go" onClick={(e) => { e.stopPropagation(); p.onStartApp(a.id); }}>▶▶</button>
                )}
              </div>
              {a.configs.map((c) => {
                const st = p.states[c.id]?.state ?? "stopped";
                return (
                  <div
                    key={c.id}
                    className={`row config-row ${c.id === p.selectedConfigId ? "selected" : ""}`}
                    onClick={() => p.onSelect(a.id, c.id)}
                  >
                    <span className={`dot ${st}`} title={st} />
                    <span className="row-name">
                      {c.name} <small>{profileName(c.profileId)}{c.folder ? ` · ${c.folder}` : ""}</small>
                      {p.compose[c.id] && <span className="badge" title={`Uses ${p.compose[c.id]}`}>docker</span>}
                    </span>
                    {isActive(st) ? (
                      <button title="Stop" onClick={(e) => { e.stopPropagation(); p.onStopConfig(c.id); }}>■</button>
                    ) : (
                      <button title="Run" className="go" onClick={(e) => { e.stopPropagation(); p.onStartConfig(c.id); }}>▶</button>
                    )}
                  </div>
                );
              })}
            </div>
          );
        })}
      </div>
      <div className="sidebar-actions">
        <button className="primary" onClick={p.onAdd}>+ Add app</button>
        <button onClick={p.onNewGroup} disabled={configCount < 2}>+ Group</button>
      </div>
    </aside>
  );
}
