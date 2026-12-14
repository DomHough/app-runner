import { useEffect, useRef, useState } from "react";
import { bufferLines, pick, type CopyKind } from "../logFilter";
import { NOWRAP_COLS, getConsole, getLogWrap, setLogWrap, type LogWrap } from "../terminals";

export default function ConsoleView({ appId }: { appId: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [atBottom, setAtBottom] = useState(true);
  const [wrap, setWrap] = useState<LogWrap>(getLogWrap);

  useEffect(() => {
    const c = getConsole(appId);
    const box = host.current!;
    box.appendChild(c.el);
    const fit = () => {
      try {
        if (wrap === "nowrap") {
          // one line per log entry: a fixed, very wide terminal that the host scrolls sideways
          const rows = c.fit.proposeDimensions()?.rows ?? c.term.rows;
          if (c.term.cols !== NOWRAP_COLS || c.term.rows !== rows) c.term.resize(NOWRAP_COLS, rows);
        } else {
          c.fit.fit();
        }
      } catch {
        /* host not laid out yet */
      }
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(box);
    // xterm follows new output only while the view is at the bottom; scrolling up pauses that.
    const check = () => {
      const b = c.term.buffer.active;
      setAtBottom(b.viewportY >= b.baseY);
    };
    check();
    const subs = [c.term.onScroll(check), c.term.onWriteParsed(check)];
    return () => {
      subs.forEach((d) => d.dispose());
      ro.disconnect();
      if (c.el.parentElement === box) box.removeChild(c.el);
    };
  }, [appId, wrap]);

  const [copied, setCopied] = useState("");
  const copy = async (kind: CopyKind) => {
    const lines = pick(bufferLines(getConsole(appId).term), kind);
    if (!lines.length) return setCopied(`No ${kind} found`);
    try {
      await navigator.clipboard.writeText(lines.join("\n"));
      setCopied(`Copied ${lines.length} line${lines.length === 1 ? "" : "s"}`);
    } catch {
      setCopied("Copy failed");
    }
    setTimeout(() => setCopied(""), 2500);
  };

  const find = (back: boolean) => {
    const { search } = getConsole(appId);
    if (!query) return;
    if (back) search.findPrevious(query);
    else search.findNext(query);
  };

  return (
    <div className="console">
      <div className="console-bar">
        <input
          placeholder="Search output"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && find(e.shiftKey)}
        />
        <button onClick={() => find(true)} title="Previous match">↑</button>
        <button onClick={() => find(false)} title="Next match">↓</button>
        <span className="grow" />
        {copied && <small>{copied}</small>}
        <button onClick={() => void copy("all")} title="Copy the whole log">Copy all</button>
        <button onClick={() => void copy("warnings")} title="Copy WARN lines">Copy warnings</button>
        <button onClick={() => void copy("errors")} title="Copy errors and exceptions with their stack traces">Copy errors</button>
        <select
          title="Long log lines"
          value={wrap}
          onChange={(e) => {
            const m = e.target.value as LogWrap;
            setLogWrap(m);
            setWrap(m);
          }}
        >
          <option value="wrap">Wrap lines</option>
          <option value="nowrap">One line per entry</option>
        </select>
        {!atBottom && (
          <button className="primary" onClick={() => getConsole(appId).term.scrollToBottom()}>
            Jump to latest ↓
          </button>
        )}
        <button onClick={() => { const c = getConsole(appId); c.pending = []; c.term.clear(); }}>Clear</button>
      </div>
      <div className={`console-host ${wrap}`} ref={host} />
    </div>
  );
}
