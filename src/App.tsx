import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type Group } from "./api";
import { useRunner } from "./useRunner";
import { disposeConsole } from "./terminals";
import Sidebar from "./components/Sidebar";
import AppView from "./components/AppView";
import GroupDialog from "./components/GroupDialog";

export default function App() {
  const r = useRunner();
  const [selected, setSelected] = useState<string | null>(null);
  const [editingGroup, setEditingGroup] = useState<Group | null>(null);

  const app = r.apps.find((a) => a.id === selected) ?? r.apps[0] ?? null;

  const addApp = () =>
    r.run(async () => {
      const dir = await open({ directory: true, title: "Choose an app folder" });
      if (typeof dir !== "string") return;
      const added = await api.addApp(dir);
      await r.refresh();
      setSelected(added.id);
    });

  const removeApp = (id: string) =>
    r.run(async () => {
      await api.removeApp(id);
      disposeConsole(id);
      await r.refresh();
      setSelected(null);
    });

  const newGroup = () =>
    setEditingGroup({ id: `group-${Date.now().toString(36)}`, name: "", appIds: [], waitForReady: true });

  return (
    <div className="layout">
      <Sidebar
        apps={r.apps}
        groups={r.groups}
        profiles={r.profiles}
        states={r.states}
        selectedId={app?.id ?? null}
        onSelect={setSelected}
        onAdd={addApp}
        onNewGroup={newGroup}
        onEditGroup={setEditingGroup}
        onStart={(id) => r.run(() => api.startApp(id))}
        onStop={(id) => r.run(() => api.stopApp(id))}
        onStartGroup={(id) => r.run(() => api.startGroup(id))}
        onStopGroup={(id) => r.run(() => api.stopGroup(id))}
      />
      <main className="main">
        {r.error && (
          <div className="banner" role="alert">
            <span>{r.error}</span>
            <button onClick={() => r.setError(null)}>Dismiss</button>
          </div>
        )}
        {app ? (
          <AppView
            key={app.id}
            app={app}
            apps={r.apps}
            profile={r.profiles.find((p) => p.id === app.profileId)}
            state={r.states[app.id]}
            states={r.states}
            onSave={(a) => r.run(async () => {
              r.setApps((list) => list.map((x) => (x.id === a.id ? a : x)));
              await api.saveApp(a);
            })}
            onStart={() => r.run(() => api.startApp(app.id))}
            onStop={() => r.run(() => api.stopApp(app.id))}
            onRestart={() => r.run(() => api.restartApp(app.id))}
            onRemove={() => removeApp(app.id)}
          />
        ) : (
          <div className="empty">
            <h2>No apps yet</h2>
            <p>Add a Spring Boot or TanStack Start project folder to get started.</p>
            <button className="primary" onClick={addApp}>Add app</button>
          </div>
        )}
      </main>
      {editingGroup && (
        <GroupDialog
          group={editingGroup}
          apps={r.apps}
          isNew={!r.groups.some((g) => g.id === editingGroup.id)}
          onCancel={() => setEditingGroup(null)}
          onSave={(g) => r.run(async () => {
            await api.saveGroup(g);
            await r.refresh();
            setEditingGroup(null);
          })}
          onDelete={(id) => r.run(async () => {
            await api.removeGroup(id);
            await r.refresh();
            setEditingGroup(null);
          })}
        />
      )}
    </div>
  );
}
