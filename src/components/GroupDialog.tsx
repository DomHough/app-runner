import { useState } from "react";
import type { App, Group } from "../api";

interface Props {
  group: Group;
  apps: App[];
  isNew: boolean;
  onCancel: () => void;
  onSave: (g: Group) => void;
  onDelete: (id: string) => void;
}

export default function GroupDialog({ group, apps, isNew, onCancel, onSave, onDelete }: Props) {
  const [g, setG] = useState(group);
  const toggle = (id: string) =>
    setG((cur) => ({
      ...cur,
      appIds: cur.appIds.includes(id) ? cur.appIds.filter((x) => x !== id) : [...cur.appIds, id],
    }));
  const move = (id: string, dir: -1 | 1) =>
    setG((cur) => {
      const ids = [...cur.appIds];
      const i = ids.indexOf(id);
      const j = i + dir;
      if (i < 0 || j < 0 || j >= ids.length) return cur;
      [ids[i], ids[j]] = [ids[j], ids[i]];
      return { ...cur, appIds: ids };
    });
  const valid = g.name.trim() !== "" && g.appIds.length > 0;

  return (
    <div className="modal-backdrop" onClick={onCancel}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h2>{isNew ? "New group" : "Edit group"}</h2>
        <label className="field">
          <span>Name</span>
          <input autoFocus value={g.name} onChange={(e) => setG({ ...g, name: e.target.value })} placeholder="API + frontend" />
        </label>
        <div className="field">
          <span>Apps, started in this order</span>
          <div className="checklist">
            {g.appIds.map((id) => (
              <div className="check-row" key={id}>
                <input type="checkbox" checked onChange={() => toggle(id)} />
                <span className="grow">{apps.find((a) => a.id === id)?.name ?? id}</span>
                <button onClick={() => move(id, -1)}>↑</button>
                <button onClick={() => move(id, 1)}>↓</button>
              </div>
            ))}
            {apps.filter((a) => !g.appIds.includes(a.id)).map((a) => (
              <div className="check-row" key={a.id}>
                <input type="checkbox" checked={false} onChange={() => toggle(a.id)} />
                <span className="grow muted">{a.name}</span>
              </div>
            ))}
          </div>
        </div>
        <label className="check-row">
          <input
            type="checkbox"
            checked={g.waitForReady}
            onChange={(e) => setG({ ...g, waitForReady: e.target.checked })}
          />
          <span>Wait for each app to be ready before starting the next</span>
        </label>
        <div className="modal-actions">
          {!isNew && <button className="danger" onClick={() => onDelete(g.id)}>Delete</button>}
          <span className="grow" />
          <button onClick={onCancel}>Cancel</button>
          <button className="primary" disabled={!valid} onClick={() => onSave({ ...g, name: g.name.trim() })}>Save</button>
        </div>
      </div>
    </div>
  );
}
