import { useEffect, useState } from "react";
import { api, type App, type Field, type LaunchConfig, type Profile, type RunState, type StateEvent, type Target } from "../api";

interface Props {
  app: App;
  config: LaunchConfig;
  apps: App[];
  profile: Profile;
  running: boolean;
  states: Record<string, StateEvent>;
  onApp: (patch: Partial<App>) => void;
  onChange: (c: LaunchConfig) => void;
  onRemoveConfig: () => void;
  onRemoveApp: () => void;
}

const basename = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;
const targetMode = (t?: Target) => (t && "arg" in t ? "arg" : "env");
const targetText = (t?: Target) => (!t ? "" : "arg" in t ? t.arg : t.env);

export default function Settings({ app, config, apps, profile, running, states, onApp, onChange, onRemoveConfig, onRemoveApp }: Props) {
  const [options, setOptions] = useState<Record<string, string[]>>({});
  useEffect(() => {
    api.configOptions(config.id).then(setOptions).catch(() => setOptions({}));
  }, [config.id, config.folder]);

  const set = (key: string, value: unknown) => onChange({ ...config, values: { ...config.values, [key]: value } });
  const val = (f: Field) => config.values[f.key] ?? f.default;

  return (
    <div className="settings">
      {running && <p className="note">Changes apply the next time this configuration starts.</p>}

      <label className="field">
        <span>App name</span>
        <input value={app.name} onChange={(e) => onApp({ name: e.target.value })} />
      </label>
      <div className="field">
        <span>App folder</span>
        <code className="path">{app.path}</code>
      </div>
      <label className="check-row">
        <input type="checkbox" checked={app.waitForReady} onChange={(e) => onApp({ waitForReady: e.target.checked })} />
        <span>“Run all” waits for each configuration to be ready before starting the next</span>
      </label>

      <h3>Configuration</h3>
      <label className="field">
        <span>Name</span>
        <input value={config.name} onChange={(e) => onChange({ ...config, name: e.target.value })} />
      </label>
      <label className="field">
        <span>Working folder (relative to the app folder)</span>
        <input
          value={config.folder}
          placeholder="(app folder)"
          onChange={(e) => onChange({ ...config, folder: e.target.value })}
        />
      </label>

      <h3>{profile.name} launch settings</h3>
      {profile.fields.map((f) => (
        <FieldEditor
          key={f.key}
          field={f}
          config={config}
          apps={apps}
          states={states}
          running={running}
          value={val(f)}
          options={options[f.key] ?? []}
          onValue={(v) => set(f.key, v)}
          onTarget={(t) => onChange({ ...config, targets: { ...config.targets, [f.key]: t } })}
        />
      ))}

      <EnvEditor env={config.extraEnv} onChange={(extraEnv) => onChange({ ...config, extraEnv })} />

      <div className="danger-zone">
        {app.configs.length > 1 && <button className="danger" onClick={onRemoveConfig}>Remove this configuration</button>}
        <button className="danger" onClick={onRemoveApp}>Remove app from launcher</button>
        <small>Your project files are not touched.</small>
      </div>
    </div>
  );
}

interface FieldProps {
  field: Field;
  config: LaunchConfig;
  apps: App[];
  states: Record<string, StateEvent>;
  running: boolean;
  value: unknown;
  options: string[];
  onValue: (v: unknown) => void;
  onTarget: (t: Target) => void;
}

function FieldEditor({ field: f, config, apps, states, running, value, options, onValue, onTarget }: FieldProps) {
  const active = (s?: RunState) => s === "starting" || s === "running" || s === "stopping";
  const [inUse, setInUse] = useState(false);
  const port = typeof value === "number" ? value : Number(value);

  useEffect(() => {
    if (f.kind !== "port" || running || !Number.isInteger(port)) return setInUse(false);
    let live = true;
    api.portIsFree(port).then((free) => live && setInUse(!free)).catch(() => {});
    return () => {
      live = false;
    };
  }, [f.kind, port, running]);

  if (f.kind === "port") {
    // another running configuration (of any app) using the same port
    const clash = apps
      .flatMap((a) => a.configs.map((c) => ({ app: a, cfg: c })))
      .find(
        ({ cfg }) => cfg.id !== config.id && cfg.profileId === config.profileId && active(states[cfg.id]?.state) && Number(cfg.values[f.key] ?? f.default) === port,
      );
    const target = config.targets[f.key] ?? f.target;
    return (
      <div className="field">
        <span>{f.label}</span>
        <div className="inline">
          <input
            type="number"
            min={1}
            max={65535}
            value={Number.isFinite(port) ? port : ""}
            onChange={(e) => onValue(e.target.value === "" ? null : Number(e.target.value))}
          />
          <button onClick={async () => { const p = await api.freePort(Number.isFinite(port) ? port : 3000); if (p) onValue(p); }}>
            Pick free port
          </button>
          {!running && inUse && <span className="warn">Port {port} is in use</span>}
          {clash && <span className="warn">Also used by {clash.app.name} / {clash.cfg.name}</span>}
        </div>
        {f.targetEditable && (
          <div className="inline target">
            <small>Pass to app as</small>
            <select
              value={targetMode(target)}
              onChange={(e) => onTarget(e.target.value === "arg" ? { arg: "--port {value}" } : { env: "PORT" })}
            >
              <option value="env">environment variable</option>
              <option value="arg">command-line argument</option>
            </select>
            <input
              value={targetText(target)}
              onChange={(e) => onTarget(targetMode(target) === "arg" ? { arg: e.target.value } : { env: e.target.value })}
            />
          </div>
        )}
      </div>
    );
  }

  if (f.kind === "select") {
    return (
      <label className="field">
        <span>{f.label}</span>
        <select value={typeof value === "string" ? value : ""} onChange={(e) => onValue(e.target.value || null)}>
          <option value="">{f.key === "jdk" ? "Default (from PATH / JAVA_HOME)" : "Auto-detect"}</option>
          {options.map((o) => (
            <option key={o} value={o}>{basename(o)}</option>
          ))}
        </select>
      </label>
    );
  }

  if (f.kind === "multiselect") {
    const chosen = Array.isArray(value) ? (value as string[]) : [];
    // keep profiles that are selected but no longer have a file, so they can be unselected
    const all = [...options, ...chosen.filter((c) => !options.includes(c))];
    return (
      <div className="field">
        <span>{f.label}</span>
        <div className="chips">
          {all.length === 0 && <small className="muted">No application-*.yml / .properties files found in this folder's src/main/resources</small>}
          {all.map((o) => (
            <button
              key={o}
              className={`chip ${chosen.includes(o) ? "on" : ""}`}
              title={options.includes(o) ? undefined : "No application-" + o + " file found"}
              onClick={() => onValue(chosen.includes(o) ? chosen.filter((x) => x !== o) : [...chosen, o])}
            >
              {o}
            </button>
          ))}
        </div>
        <small className="chip-hint">
          {chosen.length ? `Active: ${chosen.join(", ")}` : "None selected: Spring uses its default profile"}
        </small>
      </div>
    );
  }

  if (f.kind === "toggle") {
    return (
      <label className="check-row">
        <input type="checkbox" checked={value === true} onChange={(e) => onValue(e.target.checked)} />
        <span>{f.label}</span>
      </label>
    );
  }

  return (
    <label className="field">
      <span>{f.label}</span>
      <input value={typeof value === "string" ? value : ""} onChange={(e) => onValue(e.target.value)} />
    </label>
  );
}

function EnvEditor({ env, onChange }: { env: Record<string, string>; onChange: (e: Record<string, string>) => void }) {
  const rows = Object.entries(env);
  const [draftKey, setDraftKey] = useState("");
  const add = () => {
    const k = draftKey.trim();
    if (!k || k in env) return;
    onChange({ ...env, [k]: "" });
    setDraftKey("");
  };
  return (
    <div className="field">
      <span>Environment variables</span>
      <table className="env">
        <tbody>
          {rows.map(([k, v]) => (
            <tr key={k}>
              <td><code>{k}</code></td>
              <td><input value={v} onChange={(e) => onChange({ ...env, [k]: e.target.value })} /></td>
              <td>
                <button title="Remove" onClick={() => { const { [k]: _gone, ...rest } = env; onChange(rest); }}>×</button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="inline">
        <input
          placeholder="NEW_VARIABLE"
          value={draftKey}
          onChange={(e) => setDraftKey(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
        />
        <button onClick={add}>Add</button>
      </div>
    </div>
  );
}
