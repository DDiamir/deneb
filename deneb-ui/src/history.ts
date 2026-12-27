import { generateProfileId } from "./api";
import {
  getActiveProfile,
  HISTORY_STORAGE_KEY,
  MAX_HISTORY_PER_SERVER,
  MAX_HISTORY_TOTAL,
  state,
} from "./state";
import type { HistoryCategory, HistoryEntry, HistoryOutcome, ServerProfile } from "./types";
import { $, askConfirm, formatBackupTimestamp, showToast } from "./ui";

const HISTORY_CATEGORY_LABELS: Record<HistoryCategory, string> = {
  power: "Power",
  maintenance: "Maintenance",
  backup: "Backup",
  instance: "Instance",
  config: "Config / Mods",
  players: "Players",
  fabric: "Fabric",
  console: "World / Chat",
};

type HistoryActionTone =
  | "start"
  | "stop"
  | "restart"
  | "maintenance-open"
  | "maintenance-close"
  | "restore"
  | "delete"
  | "grant"
  | "disable"
  | "config"
  | "fabric"
  | "world";

function getHistoryActionTone(entry: HistoryEntry): HistoryActionTone {
  const act = entry.action.toLowerCase();
  const detail = entry.detail.toLowerCase();

  if (act.includes("status changed")) {
    const target = detail.includes("→") ? detail.split("→").pop()!.trim() : detail;
    if (target.includes("online")) return "start";
    if (target.includes("offline") || target.includes("stopping")) return "stop";
    if (target.includes("starting")) return "restart";
    if (target.includes("maintenance")) return "maintenance-open";
  }

  if (act.includes("maintenance") || act.includes("ftp")) {
    return act.includes("closed") || act.includes("disabled")
      ? "maintenance-close"
      : "maintenance-open";
  }

  if (act.includes("stop - backup")) return "stop";
  if (act.includes("restart - backup")) return "restart";
  if (act.includes("auto-restart")) return "restart";
  if (act.includes("stop") && !act.includes("restart")) return "stop";
  if (act.includes("restart")) return "restart";
  if (act.includes("start") || act.includes("eula")) return "start";

  if (act.includes("restor") || act.includes("retention")) return "restore";
  if (act.includes("delet") || act.includes("kick")) return "delete";
  if (act.includes("disabled mod") || act.includes("revok") || act.includes("remov")) return "disable";
  if (
    act.includes("enabled mod") ||
    act.includes("grant") ||
    act.includes("added to whitelist") ||
    act.includes("created server instance") ||
    act.includes("added external server")
  ) {
    return "grant";
  }
  if (act.includes("fabric")) return "fabric";
  if (
    act.includes("server.properties") ||
    act.includes("daemon config") ||
    act.includes("updated profile")
  ) {
    return "config";
  }
  if (act.includes("world") || act.includes("announcement") || act.includes("broadcast")) {
    return "world";
  }

  switch (entry.category) {
    case "power":
      return "restart";
    case "maintenance":
      return "maintenance-open";
    case "backup":
      return "restore";
    case "fabric":
      return "fabric";
    case "console":
      return "world";
    case "players":
      return "grant";
    case "instance":
    case "config":
    default:
      return "config";
  }
}

export function loadHistoryStore(): HistoryEntry[] {
  try {
    const raw = localStorage.getItem(HISTORY_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.slice(-MAX_HISTORY_TOTAL) as HistoryEntry[];
  } catch {
    return [];
  }
}

export function saveHistoryStore(): void {
  try {
    localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(state.historyEntries));
  } catch {
    // ignore storage quota errors
  }
}

export function recordHistory(
  category: HistoryCategory,
  action: string,
  detail: string,
  outcome: HistoryOutcome = "info",
  serverOverride?: Pick<ServerProfile, "id" | "server_name">,
): void {
  const srv = serverOverride ?? getActiveProfile();
  const entry: HistoryEntry = {
    id: generateProfileId(),
    timestamp: new Date().toISOString(),
    server_id: srv?.id ?? "global",
    server_name: srv?.server_name ?? "Deneb",
    category,
    action,
    detail,
    outcome,
  };
  state.historyEntries.push(entry);

  // Enforce per-server and global retention caps
  const serverEntries = state.historyEntries.filter((h) => h.server_id === entry.server_id);
  if (serverEntries.length > MAX_HISTORY_PER_SERVER) {
    const dropIds = new Set(
      serverEntries.slice(0, serverEntries.length - MAX_HISTORY_PER_SERVER).map((h) => h.id),
    );
    state.historyEntries = state.historyEntries.filter((h) => !dropIds.has(h.id));
  }
  if (state.historyEntries.length > MAX_HISTORY_TOTAL) {
    state.historyEntries = state.historyEntries.slice(-MAX_HISTORY_TOTAL);
  }

  saveHistoryStore();
  if (state.activeTab === "history") {
    renderHistory();
  }
}

export function getFilteredHistory(): HistoryEntry[] {
  const active = getActiveProfile();
  const filter =
    (document.getElementById("history-filter") as HTMLInputElement | null)?.value
      .trim()
      .toLowerCase() ?? "";
  const category =
    (document.getElementById("history-category-filter") as HTMLSelectElement | null)?.value ??
    "all";

  return state.historyEntries
    .filter((entry) => !active || entry.server_id === active.id)
    .filter((entry) => category === "all" || entry.category === category)
    .filter((entry) => {
      if (!filter) return true;
      return (
        entry.action.toLowerCase().includes(filter) ||
        entry.detail.toLowerCase().includes(filter) ||
        entry.category.toLowerCase().includes(filter)
      );
    })
    .slice()
    .reverse();
}

export function renderHistory(): void {
  const tbody = document.getElementById("history-list");
  const countEl = document.getElementById("history-count");
  if (!tbody || !countEl) return;

  const entries = getFilteredHistory();
  countEl.textContent = `${entries.length} ${entries.length === 1 ? "event" : "events"}`;
  tbody.innerHTML = "";

  if (entries.length === 0) {
    tbody.innerHTML = `<tr><td colspan="4" class="empty-state">No recorded client-side events match the current filter.</td></tr>`;
    return;
  }

  for (const entry of entries) {
    const tone = getHistoryActionTone(entry);
    const tr = document.createElement("tr");
    tr.className = `history-outcome-${entry.outcome} history-tone-${tone}`;

    const tdTs = document.createElement("td");
    tdTs.className = "history-ts";
    tdTs.textContent = formatBackupTimestamp(entry.timestamp);

    const tdCat = document.createElement("td");
    tdCat.className = "history-cat-cell";
    const catBadge = document.createElement("span");
    catBadge.className = `badge history-cat-badge history-cat-${entry.category}`;
    catBadge.textContent = HISTORY_CATEGORY_LABELS[entry.category] ?? entry.category;
    tdCat.appendChild(catBadge);

    const tdAction = document.createElement("td");
    tdAction.className = "history-action";
    const actionPill = document.createElement("span");
    actionPill.className = `history-action-pill history-tone-${tone}`;
    actionPill.textContent = entry.action;
    tdAction.appendChild(actionPill);

    const tdDetail = document.createElement("td");
    tdDetail.className = "history-detail";
    tdDetail.textContent = entry.detail;

    tr.append(tdTs, tdCat, tdAction, tdDetail);
    tbody.appendChild(tr);
  }
}

function triggerFileDownload(filename: string, content: string, mimeType: string): void {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function escapeCsvCell(value: string): string {
  const safe = value.replace(/"/g, '""');
  return `"${safe}"`;
}

export function exportHistoryAsJson(): void {
  const entries = getFilteredHistory();
  if (entries.length === 0) {
    showToast("No history events to export", "warn");
    return;
  }
  const activeName = (getActiveProfile()?.server_name || "deneb")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-");
  triggerFileDownload(
    `deneb-history-${activeName}.json`,
    JSON.stringify(entries, null, 2),
    "application/json",
  );
  showToast(`Exported ${entries.length} history events (JSON)`, "success");
}

export function exportHistoryAsCsv(): void {
  const entries = getFilteredHistory();
  if (entries.length === 0) {
    showToast("No history events to export", "warn");
    return;
  }
  const header = "timestamp,server_name,category,outcome,action,detail";
  const rows = entries.map((e) =>
    [e.timestamp, e.server_name, e.category, e.outcome, e.action, e.detail]
      .map(escapeCsvCell)
      .join(","),
  );
  const activeName = (getActiveProfile()?.server_name || "deneb")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-");
  triggerFileDownload(
    `deneb-history-${activeName}.csv`,
    [header, ...rows].join("\n"),
    "text/csv;charset=utf-8",
  );
  showToast(`Exported ${entries.length} history events (CSV)`, "success");
}

export function wireHistoryEvents(): void {
  $("history-filter").addEventListener("input", renderHistory);
  $("history-category-filter").addEventListener("change", renderHistory);
  $("btn-history-export-json").addEventListener("click", exportHistoryAsJson);
  $("btn-history-export-csv").addEventListener("click", exportHistoryAsCsv);
  $("btn-history-clear").addEventListener("click", async () => {
    const active = getActiveProfile();
    const ok = await askConfirm(
      "Clear local history",
      `Clear all locally stored client-side history events for "${active?.server_name ?? "this server"}"?`,
      "Clear history",
      "warning",
    );
    if (!ok) return;
    state.historyEntries = active
      ? state.historyEntries.filter((e) => e.server_id !== active.id)
      : [];
    saveHistoryStore();
    renderHistory();
    showToast("Client-side history cleared", "info");
  });
}
