import { $ } from "./ui";

interface ColorDef {
  code: string;
  name: string;
  hex: string;
}

interface FormatDef {
  code: string;
  label: string;
  title: string;
}

const DEFAULT_MOTD_COLOR = "#AAAAAA";

const MOTD_COLORS: ColorDef[] = [
  { code: "0", name: "Black", hex: "#000000" },
  { code: "1", name: "Dark Blue", hex: "#0000AA" },
  { code: "2", name: "Dark Green", hex: "#00AA00" },
  { code: "3", name: "Dark Aqua", hex: "#00AAAA" },
  { code: "4", name: "Dark Red", hex: "#AA0000" },
  { code: "5", name: "Dark Purple", hex: "#AA00AA" },
  { code: "6", name: "Gold", hex: "#FFAA00" },
  { code: "7", name: "Gray", hex: "#AAAAAA" },
  { code: "8", name: "Dark Gray", hex: "#555555" },
  { code: "9", name: "Blue", hex: "#5555FF" },
  { code: "a", name: "Green", hex: "#55FF55" },
  { code: "b", name: "Aqua", hex: "#55FFFF" },
  { code: "c", name: "Red", hex: "#FF5555" },
  { code: "d", name: "Light Purple", hex: "#FF55FF" },
  { code: "e", name: "Yellow", hex: "#FFFF55" },
  { code: "f", name: "White", hex: "#FFFFFF" },
];

const COLOR_MAP = new Map<string, string>(MOTD_COLORS.map((c) => [c.code, c.hex]));

const MOTD_FORMATS: FormatDef[] = [
  { code: "l", label: "B", title: "Bold (§l)" },
  { code: "o", label: "I", title: "Italic (§o)" },
  { code: "n", label: "U", title: "Underline (§n)" },
  { code: "m", label: "S", title: "Strikethrough (§m)" },
  { code: "k", label: "K", title: "Obfuscated (§k)" },
  { code: "r", label: "Reset", title: "Reset formatting (§r)" },
];

const FORMAT_CODE_GLOBAL_RE = /[§&]([0-9a-fk-orA-FK-OR])/g;

interface StyleState {
  color: string;
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strikethrough: boolean;
  obfuscated: boolean;
}

function defaultStyle(): StyleState {
  return {
    color: DEFAULT_MOTD_COLOR,
    bold: false,
    italic: false,
    underline: false,
    strikethrough: false,
    obfuscated: false,
  };
}

/**
 * Decodes a Java `.properties` MOTD string into `[line1, line2]` for editing.
 */
export function decodePropertiesMotd(raw: string): [string, string] {
  let decoded = "";
  for (let i = 0; i < raw.length; i++) {
    const ch = raw[i];
    if (ch === "\\" && i + 1 < raw.length) {
      const next = raw[i + 1];
      if (next === "u" && i + 5 < raw.length) {
        const hex = raw.slice(i + 2, i + 6);
        if (/^[0-9a-fA-F]{4}$/.test(hex)) {
          decoded += String.fromCharCode(parseInt(hex, 16));
          i += 5;
          continue;
        }
      }
      if (next === "n") {
        decoded += "\n";
        i++;
        continue;
      }
      if (next === "r") {
        i++;
        continue;
      }
      if (next === "t") {
        decoded += "\t";
        i++;
        continue;
      }
      if (
        next === "\\" ||
        next === ":" ||
        next === "=" ||
        next === "!" ||
        next === "#" ||
        next === " "
      ) {
        decoded += next;
        i++;
        continue;
      }
    }
    decoded += ch;
  }

  const normalized = decoded.replace(/\r/g, "");
  const parts = normalized.split("\n");
  if (parts.length <= 1) {
    return [parts[0] ?? "", ""];
  }
  return [parts[0], parts.slice(1).join(" ")];
}

function encodeMotdSegment(segment: string): string {
  // Normalize valid §x / &x codes to \u00A7x, escape literal backslashes and non-ASCII.
  let out = "";
  for (let i = 0; i < segment.length; i++) {
    const ch = segment[i];
    if (ch === "\r" || ch === "\n") continue;
    if ((ch === "§" || ch === "&") && i + 1 < segment.length) {
      const next = segment[i + 1].toLowerCase();
      if (/^[0-9a-fk-or]$/.test(next)) {
        out += `\\u00A7${next}`;
        i++;
        continue;
      }
    }
    if (ch === "\\") {
      out += "\\\\";
      continue;
    }
    const code = segment.charCodeAt(i);
    if (code > 0x7f) {
      out += `\\u${code.toString(16).toUpperCase().padStart(4, "0")}`;
      continue;
    }
    out += ch;
  }
  return out;
}

/**
 * Encodes `[line1, line2]` safely for Java `server.properties` (`motd=...`).
 */
export function encodePropertiesMotd(line1: string, line2: string): string {
  let encoded1 = encodeMotdSegment(line1);
  if (encoded1.startsWith(" ")) {
    encoded1 = `\\ ${encoded1.slice(1)}`;
  }
  const encoded2 = encodeMotdSegment(line2);
  return encoded2.length > 0 ? `${encoded1}\\n${encoded2}` : encoded1;
}

function appendStyledRun(parent: HTMLElement, text: string, style: StyleState): void {
  if (!text) return;
  const span = document.createElement("span");
  span.style.color = style.color;
  if (style.bold) span.style.fontWeight = "700";
  if (style.italic) span.style.fontStyle = "italic";
  const decorations: string[] = [];
  if (style.underline) decorations.push("underline");
  if (style.strikethrough) decorations.push("line-through");
  if (decorations.length > 0) {
    span.style.textDecoration = decorations.join(" ");
  }
  if (style.obfuscated) {
    span.className = "motd-obfuscated";
    span.title = "Obfuscated text (§k)";
  }
  span.textContent = text;
  parent.appendChild(span);
}

function renderFormattedLine(
  container: HTMLElement,
  line: string,
  style: StyleState,
): void {
  let buffer = "";
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if ((ch === "§" || ch === "&") && i + 1 < line.length) {
      const code = line[i + 1].toLowerCase();
      const colorHex = COLOR_MAP.get(code);
      if (colorHex) {
        appendStyledRun(container, buffer, style);
        buffer = "";
        style.color = colorHex;
        style.bold = false;
        style.italic = false;
        style.underline = false;
        style.strikethrough = false;
        style.obfuscated = false;
        i++;
        continue;
      }
      if (code === "l" || code === "o" || code === "n" || code === "m" || code === "k" || code === "r") {
        appendStyledRun(container, buffer, style);
        buffer = "";
        if (code === "l") style.bold = true;
        else if (code === "o") style.italic = true;
        else if (code === "n") style.underline = true;
        else if (code === "m") style.strikethrough = true;
        else if (code === "k") style.obfuscated = true;
        else if (code === "r") {
          const reset = defaultStyle();
          style.color = reset.color;
          style.bold = reset.bold;
          style.italic = reset.italic;
          style.underline = reset.underline;
          style.strikethrough = reset.strikethrough;
          style.obfuscated = reset.obfuscated;
        }
        i++;
        continue;
      }
    }
    buffer += ch;
  }
  appendStyledRun(container, buffer, style);
}

export function renderMotdPreview(
  line1: string,
  line2: string,
  meta?: { serverName?: string; maxPlayers?: string },
): void {
  const nameEl = document.getElementById("motd-preview-name");
  if (nameEl && meta?.serverName !== undefined) {
    nameEl.textContent = meta.serverName || "Minecraft Server";
  }
  const playersEl = document.getElementById("motd-preview-players");
  if (playersEl && meta?.maxPlayers !== undefined) {
    const max = meta.maxPlayers.trim() || "20";
    playersEl.textContent = `0/${max}`;
  }

  const previewEl = document.getElementById("motd-preview");
  if (!previewEl) return;

  previewEl.innerHTML = "";
  const style = defaultStyle();

  const row1 = document.createElement("div");
  row1.className = "motd-preview-line";
  renderFormattedLine(row1, line1, style);
  if (row1.childNodes.length === 0) {
    row1.textContent = "\u00a0";
  }
  previewEl.appendChild(row1);

  if (line2.length > 0) {
    const row2 = document.createElement("div");
    row2.className = "motd-preview-line";
    renderFormattedLine(row2, line2, style);
    previewEl.appendChild(row2);
  }

  const encodedEl = document.getElementById("motd-encoded-preview");
  if (encodedEl) {
    encodedEl.textContent = encodePropertiesMotd(line1, line2) || "(empty)";
  }
}

export function syncMotdBuilderFromRaw(
  raw: string,
  meta?: { serverName?: string; maxPlayers?: string },
): void {
  const line1El = document.getElementById("motd-line-1") as HTMLInputElement | null;
  const line2El = document.getElementById("motd-line-2") as HTMLInputElement | null;
  const [line1, line2] = decodePropertiesMotd(raw);
  if (line1El) line1El.value = line1;
  if (line2El) line2El.value = line2;
  renderMotdPreview(line1, line2, meta);
}

let motdWired = false;

export function wireMotdBuilder(onChange: (encoded: string) => void): void {
  if (motdWired) return;
  motdWired = true;

  const line1El = $<HTMLInputElement>("motd-line-1");
  const line2El = $<HTMLInputElement>("motd-line-2");
  const paletteEl = $("motd-color-palette");
  const formatEl = $("motd-format-toolbar");

  let activeInput: HTMLInputElement = line1El;
  line1El.addEventListener("focus", () => {
    activeInput = line1El;
  });
  line2El.addEventListener("focus", () => {
    activeInput = line2El;
  });

  const emitChange = (): void => {
    renderMotdPreview(line1El.value, line2El.value);
    onChange(encodePropertiesMotd(line1El.value, line2El.value));
  };

  const insertCode = (code: string): void => {
    const token = `§${code}`;
    const start = activeInput.selectionStart ?? activeInput.value.length;
    const end = activeInput.selectionEnd ?? activeInput.value.length;
    activeInput.value =
      activeInput.value.slice(0, start) + token + activeInput.value.slice(end);
    activeInput.focus();
    const caret = start + token.length;
    activeInput.setSelectionRange(caret, caret);
    emitChange();
  };

  paletteEl.innerHTML = "";
  for (const c of MOTD_COLORS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "motd-swatch";
    btn.style.backgroundColor = c.hex;
    btn.title = `${c.name} (§${c.code})`;
    btn.setAttribute("aria-label", `Insert ${c.name} color (§${c.code})`);
    btn.addEventListener("click", () => insertCode(c.code));
    paletteEl.appendChild(btn);
  }

  formatEl.innerHTML = "";
  for (const f of MOTD_FORMATS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `btn btn-secondary btn-sm motd-fmt-btn motd-fmt-${f.code}`;
    btn.textContent = f.label;
    btn.title = f.title;
    btn.addEventListener("click", () => insertCode(f.code));
    formatEl.appendChild(btn);
  }

  line1El.addEventListener("input", emitChange);
  line2El.addEventListener("input", emitChange);

  $("btn-motd-clear-fmt").addEventListener("click", () => {
    line1El.value = line1El.value.replace(FORMAT_CODE_GLOBAL_RE, "");
    line2El.value = line2El.value.replace(FORMAT_CODE_GLOBAL_RE, "");
    emitChange();
  });
}
