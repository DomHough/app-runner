import { useEffect, useRef, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { isActive, type App, type Profile, type StateEvent } from "../api";
import ConsoleView from "./ConsoleView";
import Settings from "./Settings";

interface Props {
  app: App;
  apps: App[];
  profile?: Profile;
  state?: StateEvent;
  states: Record<string, StateEvent>;
  onSave: (a: App) => void;
  onStart: () => void;
  onStop: () => void;
  onRestart: () => void;
  onRemove: () => void;
}

export default function AppView(p: Props) {
  const [tab, setTab] = useState<"console" | "settings">("console");
  const [draft, setDraft] = useState(p.app);

  // Auto-save edits shortly after the last change; flush when leaving.
  const pending = useRef<App | null>(null);
  const save = useRef(p.onSave);
  save.current = p.onSave;
  useEffect(() => {
    if (draft === p.app) return;
    pending.current = draft;
    const t = setTimeout(() => {
      pending.current = null;
      save.current(draft);
    }, 400);
    return () => clearTimeout(t);
  }, [draft, p.app]);
  useEffect(
    () => () => {
      if (pending.current) save.current(pending.current);
    },
    [],
  );

  const st = p.state?.state ?? "stopped";
  const active = isActive(st);
  const label = st === "crashed" ? `crashed (exit ${p.state?.exitCode})` : st;

  return (
    <div className="appview">
      <header className="app-header">
        <div>
          <h1>{draft.name}</h1>
          <div className="sub">
            <span className={`dot ${st}`} /> {label}
            {p.state?.url && st !== "stopped" && (
              <a href="#" onClick={(e) => { e.preventDefault(); void openUrl(p.state!.url!); }}>{p.state.url}</a>
            )}
          </div>
        </div>
        <div className="actions">
          {p.state?.url && st === "running" && <button onClick={() => void openUrl(p.state!.url!)}>Open in browser</button>}
          <button disabled={!active} onClick={p.onRestart}>Restart</button>
          {active ? (
            <button className="danger" disabled={st === "stopping"} onClick={p.onStop}>Stop</button>
          ) : (
            <button className="primary" onClick={p.onStart}>Run</button>
          )}
        </div>
      </header>
      <nav className="tabs">
        <button className={tab === "console" ? "active" : ""} onClick={() => setTab("console")}>Console</button>
        <button className={tab === "settings" ? "active" : ""} onClick={() => setTab("settings")}>Settings</button>
      </nav>
      <div className="tab-body">
        {tab === "console" ? (
          <ConsoleView appId={p.app.id} />
        ) : p.profile ? (
          <Settings
            app={draft}
            apps={p.apps}
            profile={p.profile}
            running={active}
            states={p.states}
            onChange={setDraft}
            onRemove={p.onRemove}
          />
        ) : (
          <p className="note">Unknown profile “{draft.profileId}”.</p>
        )}
      </div>
    </div>
  );
}
