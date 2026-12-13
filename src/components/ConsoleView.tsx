import { useEffect, useRef, useState } from "react";
import { getConsole } from "../terminals";

export default function ConsoleView({ appId }: { appId: string }) {
  const host = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");

  useEffect(() => {
    const c = getConsole(appId);
    const box = host.current!;
    box.appendChild(c.el);
    const fit = () => {
      try {
        c.fit.fit();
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
  }, [appId]);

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
        <button onClick={() => getConsole(appId).term.scrollToBottom()}>Scroll to end</button>
        <button onClick={() => getConsole(appId).term.clear()}>Clear</button>
      </div>
      <div className="console-host" ref={host} />
    </div>
  );
}
