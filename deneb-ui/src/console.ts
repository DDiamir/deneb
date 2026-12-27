import { recordHistory } from "./history";
import { CONSOLE_NOISE_PATTERNS, MAX_RENDERED_LINES, state } from "./state";
import type { ConsoleLine } from "./types";
import { $, runApiAction, showToast } from "./ui";

function normalizeConsoleLevel(raw: string): "INFO" | "WARN" | "ERROR" {
  const upper = raw.toUpperCase();
  if (upper.includes("ERR") || upper.includes("FATAL")) return "ERROR";
  if (upper.includes("WARN")) return "WARN";
  return "INFO";
}

function compileConsoleSearch(raw: string): {
  matcher: ((text: string) => boolean) | null;
  invalid: boolean;
} {
  const trimmed = raw.trim();
  if (!trimmed) return { matcher: null, invalid: false };
  if (trimmed.startsWith("/") && trimmed.length >= 2) {
    const lastSlash = trimmed.lastIndexOf("/");
    if (lastSlash > 0) {
      const pattern = trimmed.slice(1, lastSlash);
      const flags = trimmed.slice(lastSlash + 1);
      try {
        const re = new RegExp(pattern, flags || "i");
        return { matcher: (text) => re.test(text), invalid: false };
      } catch {
        return { matcher: null, invalid: true };
      }
    }
  }
  const needle = trimmed.toLowerCase();
  return { matcher: (text) => text.toLowerCase().includes(needle), invalid: false };
}

function lineMatchesConsoleFilters(
  line: ConsoleLine,
  compiled: { matcher: ((text: string) => boolean) | null; invalid: boolean },
): boolean {
  const lvl = normalizeConsoleLevel(line.level);
  if (!state.consoleLevels[lvl]) return false;
  if (state.consoleHideNoise && CONSOLE_NOISE_PATTERNS.some((re) => re.test(line.text))) {
    return false;
  }
  if (compiled.invalid) return false;
  if (compiled.matcher && !compiled.matcher(line.text)) return false;
  return true;
}

function updateConsoleCountLabel(shown: number, total: number): void {
  const el = $("console-line-count");
  el.textContent =
    shown === total ? `${total} ${total === 1 ? "line" : "lines"}` : `${shown} / ${total} lines`;
}

function createConsoleLineEl(line: ConsoleLine): HTMLDivElement {
  const row = document.createElement("div");
  row.className = `console-line level-${line.level} stream-${line.stream}`;

  const ts = document.createElement("span");
  ts.className = "console-line-ts";
  const d = new Date(line.timestamp);
  ts.textContent = Number.isNaN(d.getTime())
    ? ""
    : d.toLocaleTimeString([], {
        hour12: false,
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      });

  const text = document.createElement("span");
  text.className = "console-line-text";
  text.textContent = line.text;

  row.append(ts, text);
  return row;
}

export function renderConsoleFull(): void {
  const container = $("console-output");
  const rawFilter = $<HTMLInputElement>("console-filter").value;
  const compiled = compileConsoleSearch(rawFilter);
  $("console-filter-error").classList.toggle("hidden", !compiled.invalid);

  const frag = document.createDocumentFragment();
  let shown = 0;
  for (const line of state.consoleLines) {
    if (!lineMatchesConsoleFilters(line, compiled)) continue;
    frag.appendChild(createConsoleLineEl(line));
    shown++;
  }

  container.innerHTML = "";
  container.appendChild(frag);
  updateConsoleCountLabel(shown, state.consoleLines.length);

  if ($<HTMLInputElement>("console-autoscroll").checked) {
    container.scrollTop = container.scrollHeight;
  }
}

export function appendConsoleLine(line: ConsoleLine): void {
  state.consoleLines.push(line);
  if (state.consoleLines.length > MAX_RENDERED_LINES) {
    state.consoleLines.shift();
  }

  const rawFilter = $<HTMLInputElement>("console-filter").value;
  const compiled = compileConsoleSearch(rawFilter);
  const container = $("console-output");

  if (!lineMatchesConsoleFilters(line, compiled)) {
    updateConsoleCountLabel(container.childElementCount, state.consoleLines.length);
    return;
  }

  container.appendChild(createConsoleLineEl(line));
  while (container.childElementCount > MAX_RENDERED_LINES) {
    container.firstElementChild?.remove();
  }

  updateConsoleCountLabel(container.childElementCount, state.consoleLines.length);

  if ($<HTMLInputElement>("console-autoscroll").checked) {
    container.scrollTop = container.scrollHeight;
  }
}

export function wireConsoleEvents(): void {
  const consoleInput = $<HTMLInputElement>("console-input");
  $("console-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const cmd = consoleInput.value.trim();
    if (!cmd) return;
    state.commandHistory.push(cmd);
    if (state.commandHistory.length > 100) state.commandHistory.shift();
    state.historyIndex = state.commandHistory.length;
    consoleInput.value = "";

    await runApiAction(async (c) => {
      await c.sendCommand(cmd);
    });
  });

  consoleInput.addEventListener("keydown", (e) => {
    if (e.key === "ArrowUp") {
      e.preventDefault();
      if (state.commandHistory.length === 0) return;
      state.historyIndex = Math.max(0, state.historyIndex - 1);
      consoleInput.value = state.commandHistory[state.historyIndex] ?? "";
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (state.commandHistory.length === 0) return;
      state.historyIndex = Math.min(state.commandHistory.length, state.historyIndex + 1);
      consoleInput.value = state.commandHistory[state.historyIndex] ?? "";
    }
  });

  document.querySelectorAll<HTMLButtonElement>("[data-log-level]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const lvl = btn.dataset.logLevel as "INFO" | "WARN" | "ERROR";
      state.consoleLevels[lvl] = !state.consoleLevels[lvl];
      btn.classList.toggle("active", state.consoleLevels[lvl]);
      renderConsoleFull();
    });
  });

  $<HTMLInputElement>("console-hide-noise").addEventListener("change", (e) => {
    state.consoleHideNoise = (e.target as HTMLInputElement).checked;
    renderConsoleFull();
  });

  $("console-filter").addEventListener("input", renderConsoleFull);
  $("btn-console-clear").addEventListener("click", () => {
    state.consoleLines = [];
    renderConsoleFull();
  });

  // Quick In-Game Announcement bar (reuses POST /api/server/command)
  const announceMode = $<HTMLSelectElement>("announce-mode");
  const announceColor = $<HTMLSelectElement>("announce-color");
  announceMode.addEventListener("change", () => {
    announceColor.classList.toggle("hidden", announceMode.value !== "styled");
  });

  $("console-announce-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const inp = $<HTMLInputElement>("announce-input");
    const msg = inp.value.trim();
    if (!msg) return;
    const mode = announceMode.value;
    const color = announceColor.value || "gold";
    const cmd =
      mode === "styled"
        ? `tellraw @a ${JSON.stringify([
            { text: "[Server] ", color, bold: true },
            { text: msg, color: "white" },
          ])}`
        : `say ${msg}`;

    await runApiAction(async (c) => {
      await c.sendCommand(cmd);
      inp.value = "";
      recordHistory(
        "console",
        "Broadcast announcement",
        mode === "styled" ? `[tellraw/${color}] ${msg}` : `[say] ${msg}`,
        "info",
      );
      showToast("Announcement sent", "success");
    });
  });
}
