import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import type { App, Profile } from "../api";

interface Props {
  app: App;
  profiles: Profile[];
  onCancel: () => void;
  onAdd: (folder: string, profileId?: string) => void;
}

const norm = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "");

/** Folder relative to the app root when inside it (monorepo sub-project), else absolute. */
function relativeTo(root: string, dir: string) {
  const r = norm(root);
  const d = norm(dir);
  return d.toLowerCase() === r.toLowerCase() ? "" : d.toLowerCase().startsWith(r.toLowerCase() + "/") ? d.slice(r.length + 1) : dir;
}

export default function AddConfigDialog({ app, profiles, onCancel, onAdd }: Props) {
  const [folder, setFolder] = useState("");
  const [profileId, setProfileId] = useState("");

  const browse = async () => {
    const dir = await open({ directory: true, defaultPath: app.path, title: "Choose the project folder for this configuration" });
    if (typeof dir === "string") setFolder(relativeTo(app.path, dir));
  };

  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h2>Add launch configuration</h2>
        <div className="field">
          <span>Working folder</span>
          <div className="inline">
            <input value={folder} placeholder="(app folder) or e.g. apps/web" onChange={(e) => setFolder(e.target.value)} />
            <button onClick={() => void browse()}>Browse…</button>
          </div>
          <small className="muted">Relative to {app.path}. Use a sub-folder to run another project from the same repository.</small>
        </div>
        <label className="field">
          <span>Type</span>
          <select value={profileId} onChange={(e) => setProfileId(e.target.value)}>
            <option value="">Auto-detect from folder</option>
            {profiles.map((p) => (
              <option key={p.id} value={p.id}>{p.name}</option>
            ))}
          </select>
        </label>
        <div className="modal-actions">
          <span className="grow" />
          <button onClick={onCancel}>Cancel</button>
          <button className="primary" onClick={() => onAdd(folder.trim(), profileId || undefined)}>Add</button>
        </div>
      </div>
    </div>
  );
}
