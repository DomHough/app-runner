import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { api, type HostInfo, type UpdateProgress } from "../api";

export default function UpdateDialog({ onClose }: { onClose: () => void }) {
  const [p, setP] = useState<UpdateProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [host, setHost] = useState<HostInfo | null>(null);
  const logRef = useRef<HTMLPreElement>(null);
  const started = p !== null;
  const [stalled, setStalled] = useState(false);

  useEffect(() => {
    api.hostInfo().then(setHost).catch(() => {});
  }, []);

  // Reopening the dialog while a build runs or is waiting for the restart click resumes it.
  useEffect(() => {
    api.updateProgress().then((q) => {
      if (q.phase === "building" || q.phase === "ready") setP(q);
    }).catch(() => {});
  }, []);
  useEffect(() => {
    if (!started) return;
    const begun = Date.now();
    const t = setInterval(
      () =>
        api
          .updateProgress()
          .then((q) => {
            setP(q);
            // no output at all after 20 s: the helper never started or can't write its log
            setStalled(q.phase === "building" && q.log.trim() === "" && Date.now() - begun > 20000);
          })
          .catch((e) => setError(`Could not read update progress: ${e}`)),
      1000,
    );
    return () => clearInterval(t);
  }, [started]);
  useEffect(() => {
    logRef.current?.scrollTo(0, logRef.current.scrollHeight);
  }, [p?.log]);

  const start = async () => {
    setError(null);
    try {
      await api.updateStart();
      setP({ phase: "building", log: "" });
    } catch (e) {
      setError(String(e));
    }
  };
  const phase = p?.phase;
  const busy = (phase === "building" && !stalled) || phase === "installing";

  return createPortal(
    <div className="modal-backdrop" onClick={busy ? undefined : onClose}>
      <div className="modal" style={{ width: 620 }} onClick={(e) => e.stopPropagation()}>
        <h2>Update App Runner</h2>
        {!started && (
          <>
            <p>
              This pulls the latest <code>master</code>, builds it, then reinstalls and restarts the launcher. The
              build runs in the background and the current version keeps working; if it fails nothing changes.
            </p>
            {host?.active ? (
              <p>Apps run in the background host, so when it is time to restart you can choose to leave them running.</p>
            ) : (
              <p>
                <strong>Restarting stops all running apps</strong>, as closing the launcher does. Enable “Keep apps
                running” in the top bar to be able to leave them running across updates.
              </p>
            )}
          </>
        )}
        {stalled && (
          <p className="error">
            The update helper has produced no output after 20 seconds, so it probably failed to start (PowerShell
            blocked or missing?). Close this and retry; the current version is unchanged.
          </p>
        )}
        {phase === "building" && !stalled && <p>Building… this can take a few minutes.</p>}
        {phase === "ready" && <p>Build finished. It installs only when you restart here; closing the launcher any other way discards it.{host?.active ? " Open terminals are closed either way." : " Running apps will be stopped."}</p>}
        {phase === "installing" && <p>Installing; the launcher reopens automatically.</p>}
        {phase === "failed" && <p className="error">The update failed. The current version is unchanged.</p>}
        {error && <p className="error">{error}</p>}
        {started && <pre ref={logRef} className="update-log">{p.log || "Waiting for the update helper…"}</pre>}
        <div className="modal-actions">
          {!started && <button className="primary" onClick={start}>Build update</button>}
          {phase === "ready" && host?.active && (
            <>
              <button className="primary" title="Apps keep running and are reattached after the restart" onClick={() => api.updateRestart(true).catch((e) => setError(String(e)))}>Continue: keep apps running</button>
              <button title="Stops every app, then restarts" onClick={() => api.updateRestart(false).catch((e) => setError(String(e)))}>Terminate apps and restart</button>
            </>
          )}
          {phase === "ready" && !host?.active && <button className="primary" onClick={() => api.updateRestart(false).catch((e) => setError(String(e)))}>Stop apps and restart</button>}
          {(phase === "failed" || phase === "cancelled" || stalled) && <button onClick={start}>Retry</button>}
          <span className="grow" />
          {!busy && <button onClick={onClose}>{phase === "ready" ? "Later" : "Close"}</button>}
        </div>
      </div>
    </div>,
    document.body,
  );
}
