import type { Terminal } from "@xterm/xterm";

/** Every log line in the terminal buffer, with soft-wrapped rows joined back together. */
export function bufferLines(term: Terminal): string[] {
  const buf = term.buffer.active;
  const out: string[] = [];
  for (let i = 0; i < buf.length; i++) {
    const line = buf.getLine(i);
    if (!line) continue;
    const text = line.translateToString(true);
    if (line.isWrapped && out.length) out[out.length - 1] += text;
    else out.push(text);
  }
  while (out.length && !out[out.length - 1].trim()) out.pop();
  return out;
}

const ERROR = /\b(ERROR|FATAL|SEVERE|FAILED|FAILURE)\b|\b[\w.$]+(Exception|Error)\b/;
const WARN = /\b(WARN|WARNING)\b/;
// stack trace continuation: "\tat x.y(Z.java:1)", "Caused by: ...", "... 12 more", "Suppressed: ..."
const CONTINUATION = /^\s+at\s|^\s*(Caused by:|Suppressed:|\.\.\. \d+ (more|common frames omitted))/;
// a new log entry starts with a timestamp or a level token
const NEW_ENTRY = /^\s*(\d{4}-\d\d-\d\d|\d\d:\d\d:\d\d|\[?(TRACE|DEBUG|INFO|WARN|ERROR)\b)/;

/** Lines matching `re`, each followed by the stack trace / continuation lines that belong to it. */
function select(lines: string[], re: RegExp): string[] {
  const out: string[] = [];
  let following = false;
  for (const l of lines) {
    if (re.test(l) && !CONTINUATION.test(l)) {
      out.push(l);
      following = true;
    } else if (following && (CONTINUATION.test(l) || (!NEW_ENTRY.test(l) && /^\s/.test(l)))) {
      out.push(l);
    } else {
      following = false;
      if (re.test(l)) out.push(l);
    }
  }
  return out;
}

export type CopyKind = "all" | "warnings" | "errors";

export function pick(lines: string[], kind: CopyKind): string[] {
  if (kind === "all") return lines;
  return select(lines, kind === "errors" ? ERROR : WARN);
}
