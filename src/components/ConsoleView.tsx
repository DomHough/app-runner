import { useEffect, useRef, useState } from "react";
import { NOWRAP_COLS, getConsole, getLogWrap, setLogWrap, type LogWrap } from "../terminals";

export default function ConsoleView({ appId }: { appId: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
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
    return () => {
      ro.disconnect();
      if (c.el.parentElement === box) box.removeChild(c.el);
    };
  }, [appId, wrap]);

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
        <button onClick={() => getConsole(appId).term.scrollToBottom()}>Scroll to end</button>
        <button onClick={() => getConsole(appId).term.clear()}>Clear</button>
      </div>
      <div className={`console-host ${wrap}`} ref={host} />
    </div>
  );
}
