import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { listen } from "@tauri-apps/api/event";
import { api } from "../api";
import { limitSelectionToText, termTheme } from "../terminals";
import "@xterm/xterm/css/xterm.css";

/**
 * A one-off interactive terminal in the app folder (or the selected configuration's
 * folder). Lives only while this view is mounted: leaving the tab or app, or
 * pressing Close, kills the shell. Never saved or restored.
 */
export default function ShellView({ appId, configId, onClose }: { appId: string; configId: string | null; onClose: () => void }) {
  const host = useRef<HTMLDivElement>(null);
  const [exited, setExited] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    const term = new Terminal({
      theme: { ...termTheme, cursor: "#bcbec4" },
      cursorBlink: true,
      scrollback: 5000,
      fontFamily: "'Cascadia Mono', Consolas, 'Courier New', monospace",
      fontSize: 13,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host.current!);
    limitSelectionToText(term, true);
    let sid: string | null = null;
    let disposed = false;
    const unlisten: Array<() => void> = [];

    const doFit = () => {
      try {
        fit.fit();
        if (sid) void api.resizeShell(sid, term.rows, term.cols);
      } catch {
        /* not laid out yet */
      }
    };
    doFit();
    const ro = new ResizeObserver(doFit);
    ro.observe(host.current!);

    // Ctrl+C copies a selection; otherwise it goes to the shell as an interrupt. Ctrl+V pastes.
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown" || !e.ctrlKey || e.altKey) return true;
      if (e.code === "KeyC" && term.hasSelection()) {
        void navigator.clipboard.writeText(term.getSelection()).catch(() => undefined);
        term.clearSelection();
        return false;
      }
      return true;
    });

    (async () => {
      const out = await listen<{ id: string; data: string }>("shell-output", (e) => {
        if (e.payload.id === sid) term.write(e.payload.data);
      });
      const ex = await listen<{ id: string }>("shell-exit", (e) => {
        if (e.payload.id === sid) {
          setExited(true);
          term.write("\r\n\x1b[2m[shell closed]\x1b[0m\r\n");
        }
      });
      unlisten.push(out, ex);
      if (disposed) return unlisten.forEach((u) => u());
      try {
        sid = await api.openShell(appId, configId, term.rows, term.cols);
      } catch (e) {
        setError(String(e));
        return;
      }
      if (disposed) {
        void api.closeShell(sid);
        return;
      }
      term.onData((d) => {
        if (sid) void api.writeShell(sid, d).catch(() => undefined);
      });
      term.focus();
    })();

    return () => {
      disposed = true;
      ro.disconnect();
      unlisten.forEach((u) => u());
      if (sid) void api.closeShell(sid);
      term.dispose();
    };
  }, [appId, configId]);

  return (
    <div className="console">
      <div className="console-bar">
        <small>One-off terminal (not saved, closes with the launcher)</small>
        <span className="grow" />
        {exited && <small>Shell exited</small>}
        {error && <small className="error">{error}</small>}
        <button onClick={onClose}>Close terminal</button>
      </div>
      <div className="console-host wrap" ref={host} />
    </div>
  );
}
