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
}

// IntelliJ-like dark console palette.
const theme = {
  background: "#1e1f22",
  foreground: "#bcbec4",
  cursor: "#1e1f22",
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
      theme,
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
    c = { term, fit, search, el };
    consoles.set(id, c);
  }
  return c;
}

export function disposeConsole(id: string) {
  const c = consoles.get(id);
  if (c) {
    c.term.dispose();
    consoles.delete(id);
  }
}
