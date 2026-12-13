import { useEffect, useState } from "react";
import { api, type App, type CommandPreview as Preview, type LaunchConfig } from "../api";

const quote = (s: string) => (/\s/.test(s) ? `"${s}"` : s);

/** Read-only view of the command a configuration launches, live as settings change. */
export default function CommandPreview({ app, config }: { app: App; config: LaunchConfig }) {
  const [pv, setPv] = useState<Preview | null>(null);
  const [error, setError] = useState("");
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    const t = setTimeout(() => {
      api.previewCommand(app.path, config).then((p) => { setPv(p); setError(""); }).catch((e) => { setPv(null); setError(String(e)); });
    }, 150);
    return () => clearTimeout(t);
  }, [app.path, config]);

  const script = pv
    ? [`cd /d ${quote(pv.cwd)}`, ...Object.entries(pv.env).map(([k, v]) => `set ${quote(`${k}=${v}`)}`), pv.command].join("\r\n")
    : "";

  return (
    <div className="field">
      <span>Launch command (read-only)</span>
      {error ? (
        <small className="warn">{error}</small>
      ) : pv ? (
        <>
          <pre className="cmd">{pv.command}</pre>
          <small className="muted">in {pv.cwd}</small>
          {Object.keys(pv.env).length > 0 && (
            <pre className="cmd env-lines">{Object.entries(pv.env).map(([k, v]) => `${k}=${v}`).join("\n")}</pre>
          )}
          <div>
            <button
              onClick={() => {
                void navigator.clipboard.writeText(script).then(() => {
                  setCopied(true);
                  setTimeout(() => setCopied(false), 1200);
                });
              }}
            >
              {copied ? "Copied" : "Copy as script"}
            </button>
          </div>
        </>
      ) : null}
    </div>
  );
}
