import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, type App as AppModel, type Group } from "./api";
import { useRunner } from "./useRunner";
import { useDocker } from "./useDocker";
import Topbar from "./components/Topbar";
import { disposeConsole } from "./terminals";
import Sidebar from "./components/Sidebar";
import AppView from "./components/AppView";
import PortsView from "./components/PortsView";
import { usePorts } from "./usePorts";
import GroupDialog from "./components/GroupDialog";

export default function App() {
  const r = useRunner();
  const docker = useDocker(r.setError);
  const [selected, setSelected] = useState<string | null>(null);
  const [selectedConfig, setSelectedConfig] = useState<string | null>(null);
  const [view, setView] = useState<"apps" | "ports">("apps");
  const ports = usePorts(r.states, r.apps);
  const [editingGroup, setEditingGroup] = useState<Group | null>(null);

  const app = r.apps.find((a) => a.id === selected) ?? r.apps[0] ?? null;
  const configId = app?.configs.find((c) => c.id === selectedConfig)?.id ?? app?.configs[0]?.id ?? null;
  const select = (appId: string, cfgId: string | null) => {
    setView("apps");
    setSelected(appId);
    setSelectedConfig(cfgId);
  };

  const addApp = () =>
    r.run(async () => {
      const dir = await open({ directory: true, title: "Choose an app folder" });
      if (typeof dir !== "string") return;
      const added = await api.addApp(dir);
      await r.refresh();
      select(added.id, added.configs[0]?.id ?? null);
    });

  const removeApp = (a: AppModel) =>
    r.run(async () => {
      await api.removeApp(a.id);
      a.configs.forEach((c) => disposeConsole(c.id));
      await r.refresh();
      select("", null);
    });

  const addConfig = (a: AppModel, folder: string, profileId?: string) =>
    r.run(async () => {
      const c = await api.addConfig(a.id, folder, profileId);
      await r.refresh();
      select(a.id, c.id);
    });

  const removeConfig = (a: AppModel, id: string) =>
    r.run(async () => {
      await api.removeConfig(a.id, id);
      disposeConsole(id);
      await r.refresh();
      setSelectedConfig(null);
    });

  const newGroup = () =>
    setEditingGroup({ id: `group-${Date.now().toString(36)}`, name: "", configIds: [], waitForReady: true });

  return (
    <div className="shell">
    <Topbar view={view} onView={setView} conflicts={ports.conflicts} status={docker.status} starting={docker.starting} onStart={docker.start} />
    <div className="layout">
      <Sidebar
        apps={r.apps}
        groups={r.groups}
        profiles={r.profiles}
        states={r.states}
        compose={r.compose}
        selectedConfigId={configId}
        onSelect={select}
        onAdd={addApp}
        onNewGroup={newGroup}
        onEditGroup={setEditingGroup}
        onStartConfig={(id) => r.run(() => api.startConfig(id))}
        onStopConfig={(id) => r.run(() => api.stopConfig(id))}
        onStartApp={(id) => r.run(() => api.startApp(id))}
        onStopApp={(id) => r.run(() => api.stopApp(id))}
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
        {view === "ports" ? (
          <PortsView rows={ports.rows} loading={ports.loading} onRefresh={ports.refresh} />
        ) : app ? (
          <AppView
            key={`${app.id}:${app.configs.map((c) => c.id).join(",")}`}
            app={app}
            apps={r.apps}
            profiles={r.profiles}
            configId={configId}
            states={r.states}
            compose={r.compose}
            docker={docker}
            onError={r.setError}
            onSelectConfig={setSelectedConfig}
            onSave={(a) => r.run(async () => {
              r.setApps((list) => list.map((x) => (x.id === a.id ? a : x)));
              await api.saveApp(a);
            })}
            onStart={(id) => r.run(() => api.startConfig(id))}
            onStop={(id) => r.run(() => api.stopConfig(id))}
            onRestart={(id) => r.run(() => api.restartConfig(id))}
            onStartAll={() => r.run(() => api.startApp(app.id))}
            onStopAll={() => r.run(() => api.stopApp(app.id))}
            onAddConfig={(folder, pid) => addConfig(app, folder, pid)}
            onRemoveConfig={(id) => removeConfig(app, id)}
            onRemoveApp={() => removeApp(app)}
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
    </div>
  );
}
