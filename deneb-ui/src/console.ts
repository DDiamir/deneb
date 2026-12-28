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

const LEADING_TIMESTAMP_RE =
  /^\s*(?:\[(?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d{1,3})?\]|(?:[01]\d|2[0-3]):[0-5]\d:[0-5]\d(?:\.\d{1,3})?)(?=$|\s|\[)/;

export interface FormattedConsoleLine {
  prefixTs: string;
  text: string;
  copyText: string;
}

function formatEventTimestamp(timestamp: string): string {
  const d = new Date(timestamp);
  return Number.isNaN(d.getTime())
    ? ""
    : d.toLocaleTimeString([], {
        hour12: false,
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      });
}

export function formatConsoleLine(line: ConsoleLine): FormattedConsoleLine {
  const text = line.text;
  if (LEADING_TIMESTAMP_RE.test(text)) {
    return { prefixTs: "", text, copyText: text };
  }
  const prefixTs = formatEventTimestamp(line.timestamp);
  const copyText = prefixTs ? (text ? `${prefixTs} ${text}` : prefixTs) : text;
  return { prefixTs, text, copyText };
}

function getSelectedSliceWithin(range: Range, el: Element): string {
  if (!range.intersectsNode(el)) return "";
  const sub = document.createRange();
  sub.selectNodeContents(el);
  if (range.compareBoundaryPoints(Range.START_TO_END, sub) <= 0) return "";
  if (range.compareBoundaryPoints(Range.END_TO_START, sub) >= 0) return "";
  if (range.compareBoundaryPoints(Range.START_TO_START, sub) > 0) {
    sub.setStart(range.startContainer, range.startOffset);
  }
  if (range.compareBoundaryPoints(Range.END_TO_END, sub) < 0) {
    sub.setEnd(range.endContainer, range.endOffset);
  }
  return sub.toString();
}

function createConsoleLineEl(line: ConsoleLine): HTMLDivElement {
  const formatted = formatConsoleLine(line);
  const row = document.createElement("div");
  row.className = `console-line level-${line.level} stream-${line.stream}`;
  row.dataset.copyText = formatted.copyText;

  if (formatted.prefixTs) {
    const ts = document.createElement("span");
    ts.className = "console-line-ts";
    ts.textContent = formatted.prefixTs;
    row.append(ts);
  }

  const text = document.createElement("span");
  text.className = "console-line-text";
  text.textContent = formatted.text;

  row.append(text);
  return row;
}

const BOTTOM_THRESHOLD_PX = 24;
let userScrolledUp = false;
let savedScrollTop: number | null = null;
let pendingScrollOnShow = false;
let pendingScrollRaf1: number | null = null;
let pendingScrollRaf2: number | null = null;
let ignoringLayoutScroll = false;

function isAutoscrollChecked(): boolean {
  return $<HTMLInputElement>("console-autoscroll").checked;
}

function shouldAutoScroll(): boolean {
  return isAutoscrollChecked() && !userScrolledUp;
}

function isNearConsoleBottom(container: HTMLElement): boolean {
  return container.scrollHeight - container.scrollTop - container.clientHeight <= BOTTOM_THRESHOLD_PX;
}

function cancelPendingScroll(): void {
  if (pendingScrollRaf1 !== null) {
    window.cancelAnimationFrame(pendingScrollRaf1);
    pendingScrollRaf1 = null;
  }
  if (pendingScrollRaf2 !== null) {
    window.cancelAnimationFrame(pendingScrollRaf2);
    pendingScrollRaf2 = null;
  }
  ignoringLayoutScroll = false;
}

function applyScrollToBottomNow(container: HTMLElement): boolean {
  if (container.clientHeight === 0) {
    pendingScrollOnShow = true;
    return false;
  }
  container.scrollTop = container.scrollHeight;
  pendingScrollOnShow = false;
  userScrolledUp = false;
  savedScrollTop = null;
  return true;
}

function scheduleScrollToBottom(): void {
  cancelPendingScroll();
  const container = $("console-output");
  if (container.clientHeight === 0) {
    pendingScrollOnShow = true;
    return;
  }
  ignoringLayoutScroll = true;
  applyScrollToBottomNow(container);
  pendingScrollRaf1 = window.requestAnimationFrame(() => {
    pendingScrollRaf1 = null;
    applyScrollToBottomNow(container);
    pendingScrollRaf2 = window.requestAnimationFrame(() => {
      pendingScrollRaf2 = null;
      applyScrollToBottomNow(container);
      ignoringLayoutScroll = false;
    });
  });
}

export function onConsoleTabActivated(): void {
  const container = $("console-output");
  if (pendingScrollOnShow || shouldAutoScroll()) {
    pendingScrollOnShow = false;
    userScrolledUp = false;
    savedScrollTop = null;
    scheduleScrollToBottom();
  } else if (userScrolledUp && savedScrollTop !== null) {
    const targetTop = savedScrollTop;
    window.requestAnimationFrame(() => {
      if (container.clientHeight > 0 && userScrolledUp) {
        container.scrollTop = Math.min(targetTop, container.scrollHeight);
      }
    });
  }
}

export function renderConsoleFull(options?: { resetScrollState?: boolean }): void {
  if (options?.resetScrollState) {
    cancelPendingScroll();
    userScrolledUp = false;
    savedScrollTop = null;
    pendingScrollOnShow = false;
  }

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

  if (shouldAutoScroll()) {
    scheduleScrollToBottom();
  }
}

export function appendConsoleLine(line: ConsoleLine): void {
  const follow = shouldAutoScroll();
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

  if (follow) {
    scheduleScrollToBottom();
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

  $("console-filter").addEventListener("input", () => renderConsoleFull());
  $("btn-console-clear").addEventListener("click", () => {
    state.consoleLines = [];
    renderConsoleFull({ resetScrollState: true });
  });

  $<HTMLInputElement>("console-autoscroll").addEventListener("change", (e) => {
    if ((e.target as HTMLInputElement).checked) {
      userScrolledUp = false;
      savedScrollTop = null;
      scheduleScrollToBottom();
    }
  });

  const consoleOutput = $("console-output");
  consoleOutput.addEventListener(
    "wheel",
    () => {
      if (pendingScrollRaf1 !== null || pendingScrollRaf2 !== null) {
        cancelPendingScroll();
      }
    },
    { passive: true },
  );
  consoleOutput.addEventListener("scroll", () => {
    if (consoleOutput.clientHeight === 0 || ignoringLayoutScroll) return;
    if (isNearConsoleBottom(consoleOutput)) {
      userScrolledUp = false;
      savedScrollTop = null;
    } else {
      userScrolledUp = true;
      savedScrollTop = consoleOutput.scrollTop;
    }
  });
  consoleOutput.addEventListener("copy", (e) => {
    const selection = window.getSelection();
    if (!selection || selection.isCollapsed || selection.rangeCount === 0 || !e.clipboardData) {
      return;
    }
    const range = selection.getRangeAt(0);
    if (!consoleOutput.contains(range.commonAncestorContainer)) {
      return;
    }

    const copiedLines: string[] = [];
    consoleOutput.querySelectorAll<HTMLElement>(".console-line").forEach((row) => {
      if (!range.intersectsNode(row)) return;
      const tsEl = row.querySelector(".console-line-ts");
      const textEl = row.querySelector(".console-line-text");
      const tsPart = tsEl ? getSelectedSliceWithin(range, tsEl) : "";
      const textPart = textEl ? getSelectedSliceWithin(range, textEl) : "";
      if (!tsPart && !textPart) return;
      copiedLines.push(tsPart && textPart ? `${tsPart} ${textPart}` : tsPart || textPart);
    });

    if (copiedLines.length > 0) {
      e.preventDefault();
      e.clipboardData.setData("text/plain", copiedLines.join("\n"));
    }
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
