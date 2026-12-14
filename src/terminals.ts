import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { openUrl } from "@tauri-apps/plugin-opener";
import "@xterm/xterm/css/xterm.css";

export interface Console {
  term: Terminal;
  fit: FitAddon;
  search: SearchAddon;
  el: HTMLDivElement;
  /** Output received while the user is selecting text; flushed once the selection is gone. */
  pending: string[];
  dragging: boolean;
}

// IntelliJ-like dark console palette.
export const termTheme = {
  background: "#1e1f22",
  foreground: "#bcbec4",
  cursor: "#1e1f22",
  selectionBackground: "#3b5a99",
  selectionInactiveBackground: "#34476e",
  black: "#000000",
  red: "#f0524f",
  green: "#5fad65",
  yellow: "#d9a343",
  blue: "#548af7",
  magenta: "#a571e6",
  cyan: "#2aacb8",
  white: "#bcbec4",
  brightBlack: "#6f737a",
  brightRed: "#ff7b72",
  brightGreen: "#7ec482",
  brightYellow: "#f2c55c",
  brightBlue: "#79a6ff",
  brightMagenta: "#c297ff",
  brightCyan: "#56c8d4",
  brightWhite: "#ffffff",
};

/** Columns used when lines are not wrapped (matches the width of the app's pty). */
export const NOWRAP_COLS = 1000;

export type LogWrap = "wrap" | "nowrap";

export function getLogWrap(): LogWrap {
  return localStorage.getItem("logWrap") === "nowrap" ? "nowrap" : "wrap";
}

export function setLogWrap(mode: LogWrap) {
  localStorage.setItem("logWrap", mode);
}

const consoles = new Map<string, Console>();

/** One long-lived read-only terminal per app, so switching apps keeps scrollback. */
export function getConsole(id: string): Console {
  let c = consoles.get(id);
  if (!c) {
    const term = new Terminal({
      theme: termTheme,
      disableStdin: true,
      cursorBlink: false,
      cursorStyle: "bar",
      cursorInactiveStyle: "none",
      scrollback: 20000,
      fontFamily: "'Cascadia Mono', Consolas, 'Courier New', monospace",
      fontSize: 13,
      allowProposedApi: true,
    });
    const fit = new FitAddon();
    const search = new SearchAddon();
    term.loadAddon(fit);
    term.loadAddon(search);
    term.loadAddon(new WebLinksAddon((_e, uri) => void openUrl(uri)));
    const el = document.createElement("div");
    el.className = "term-host";
    term.open(el);
    const con: Console = { term, fit, search, el, pending: [], dragging: false };
    c = con;
    consoles.set(id, c);

    const copySelection = () => {
      const text = term.getSelection();
      if (text) void navigator.clipboard.writeText(text).catch(() => undefined);
      return text.length > 0;
    };
    // Ctrl+C / Ctrl+Insert copy the selection instead of being swallowed by the (stdin-less) terminal.
    term.attachCustomKeyEventHandler((e) => {
      if (e.type === "keydown" && e.ctrlKey && !e.altKey && (e.code === "KeyC" || e.code === "Insert") && term.hasSelection()) {
        copySelection();
        e.preventDefault();
        return false;
      }
      if (e.type === "keydown" && e.key === "Escape" && term.hasSelection()) term.clearSelection();
      return true;
    });
    // Right-click copies the selection (no native menu on the canvas-backed terminal).
    el.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      copySelection();
    });
    // Hold new output while a selection exists or the mouse is dragging, so it isn't scrolled away or lost.
    el.addEventListener("mousedown", (e) => {
      if (e.button !== 0) return;
      con.dragging = true;
      const up = () => {
        con.dragging = false;
        window.removeEventListener("mouseup", up, true);
        flushPending(con);
      };
      window.addEventListener("mouseup", up, true);
    });
    limitSelectionToText(term);
    term.onSelectionChange(() => flushPending(con));
  }
  return c;
}

/**
 * Keep a selection inside text that was actually printed, like a text input: after a drag ends (or
 * select-all) the selection is trimmed so it never covers the blank area below the last line or past
 * a line's end. Nothing is touched while the mouse button is down, so dragging stays native and live.
 * `keepCursorRow` (interactive shells) counts the cursor's row and column as content.
 */
export function limitSelectionToText(term: Terminal, keepCursorRow = false): void {
  let busy = false;
  let down = false;

  const clamp = () => {
    const pos = term.getSelectionPosition();
    if (!pos) return;
    const buf = term.buffer.active;
    const cur = keepCursorRow ? { x: buf.cursorX, y: buf.baseY + buf.cursorY } : null;
    const len = (y: number) => {
      const n = buf.getLine(y)?.translateToString(true).length ?? 0;
      return cur && y === cur.y ? Math.max(n, cur.x) : n;
    };
    let last = buf.length - 1;
    while (last >= 0 && len(last) === 0) last--;
    if (cur && cur.y > last) last = cur.y;

    let { x: sx, y: sy } = pos.start;
    let { x: ex, y: ey } = pos.end; // end is exclusive
    if (sy > ey || (sy === ey && sx > ex)) [sx, sy, ex, ey] = [ex, ey, sx, sy];
    // a start past the end of its line begins on the next line
    if (sx >= len(sy) && sy < ey) { sy++; sx = 0; }
    if (ey > last) { ey = last; ex = len(last); }
    if (ex > len(ey)) ex = len(ey);
    if (sx === pos.start.x && sy === pos.start.y && ex === pos.end.x && ey === pos.end.y) return;
    busy = true;
    try {
      if (sy > ey || (sy === ey && sx >= ex)) term.clearSelection();
      else term.select(sx, sy, (ey - sy) * term.cols + ex - sx);
    } finally {
      busy = false;
    }
  };

  term.element?.addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    down = true;
    const up = () => {
      down = false;
      window.removeEventListener("mouseup", up, true);
      setTimeout(clamp, 0); // after xterm has finished its own mouseup handling
    };
    window.addEventListener("mouseup", up, true);
  });
  term.onSelectionChange(() => {
    if (!down && !busy) clamp(); // select-all, keyboard or programmatic selections
  });
}

function flushPending(c: Console) {
  if (c.dragging || c.term.hasSelection() || !c.pending.length) return;
  const data = c.pending.join("");
  c.pending = [];
  c.term.write(data);
}

/** Write log output, holding it back while the user is selecting or has a selection. */
export function writeLog(id: string, data: string) {
  const c = getConsole(id);
  if (c.dragging || c.term.hasSelection()) {
    c.pending.push(data);
    // bound memory if the selection is left in place for long
    if (c.pending.length > 20000) c.pending.splice(0, c.pending.length - 20000);
    return;
  }
  c.term.write(data);
}

export function resetLog(id: string) {
  const c = getConsole(id);
  c.pending = [];
  c.term.reset();
}

export function disposeConsole(id: string) {
  const c = consoles.get(id);
  if (c) {
    c.term.dispose();
    consoles.delete(id);
  }
}
