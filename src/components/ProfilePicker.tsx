import { useEffect, useMemo, useRef, useState } from "react";
import { api, type LaunchConfig } from "../api";

interface Props {
  config: LaunchConfig;
  onChange: (c: LaunchConfig) => void;
  /** Smaller button for the header. */
  compact?: boolean;
}

const KEY = "profiles";
const PRESETS = "profilePresets";
const same = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));

/** Searchable multi-select of Spring profiles, with saved combinations per configuration. */
export default function ProfilePicker({ config, onChange, compact }: Props) {
  const [options, setOptions] = useState<string[]>([]);
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    api.configOptions(config.id).then((o) => setOptions(o[KEY] ?? [])).catch(() => setOptions([]));
  }, [config.id, config.folder, open]);

  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", away);
    return () => document.removeEventListener("mousedown", away);
  }, [open]);

  const chosen = Array.isArray(config.values[KEY]) ? (config.values[KEY] as string[]) : [];
  const presets = Array.isArray(config.values[PRESETS]) ? (config.values[PRESETS] as string[][]) : [];
  const all = useMemo(() => [...options, ...chosen.filter((c) => !options.includes(c))], [options, chosen]);
  const shown = all.filter((o) => o.toLowerCase().includes(q.trim().toLowerCase()));

  const setValues = (patch: Record<string, unknown>) => onChange({ ...config, values: { ...config.values, ...patch } });
  const toggle = (o: string) => setValues({ [KEY]: chosen.includes(o) ? chosen.filter((x) => x !== o) : [...chosen, o] });
  const label = chosen.length ? chosen.join(", ") : "default";
  const canSave = chosen.length > 0 && !presets.some((p) => same(p, chosen));

  return (
    <div className={`pp ${compact ? "compact" : ""}`} ref={box}>
      <button className="pp-btn" title="Spring profiles" onClick={() => setOpen(!open)}>
        {compact && <span className="muted">Profile: </span>}
        <span className="pp-label">{label}</span> ▾
      </button>
      {open && (
        <div className="pp-pop">
          <input
            autoFocus
            placeholder="Search profiles…"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setOpen(false);
              if (e.key === "Enter" && shown.length === 1) toggle(shown[0]);
            }}
          />
          <div className="pp-list">
            {all.length === 0 && <small className="muted">No application-*.yml / .properties profiles found</small>}
            {all.length > 0 && shown.length === 0 && <small className="muted">No match</small>}
            {shown.map((o) => (
              <label key={o} className="pp-item" title={options.includes(o) ? undefined : `No application-${o} file found`}>
                <input type="checkbox" checked={chosen.includes(o)} onChange={() => toggle(o)} />
                <span>{o}</span>
              </label>
            ))}
          </div>
          {presets.length > 0 && (
            <div className="pp-presets">
              {presets.map((p) => (
                <span key={p.join(",")} className={`chip ${same(p, chosen) ? "on" : ""}`}>
                  <button className="link" onClick={() => setValues({ [KEY]: p })}>{p.join(" + ")}</button>
                  <button className="link" title="Remove preset" onClick={() => setValues({ [PRESETS]: presets.filter((x) => x !== p) })}>×</button>
                </span>
              ))}
            </div>
          )}
          <div className="pp-foot">
            <button disabled={!chosen.length} onClick={() => setValues({ [KEY]: [] })}>Clear</button>
            <button disabled={!canSave} onClick={() => setValues({ [PRESETS]: [...presets, chosen] })}>Save as preset</button>
          </div>
        </div>
      )}
    </div>
  );
}
