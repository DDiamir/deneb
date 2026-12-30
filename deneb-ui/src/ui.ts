import { DaemonClient, extractEndpointHost, normalizeEndpointUrl } from "./api";
import { getActiveProfile, state } from "./state";
import type { ServerProfile } from "./types";

let statusRenderer: () => void = () => {};
let refreshAllHandler: () => Promise<void> = async () => {};

export function registerStatusRenderer(fn: () => void): void {
  statusRenderer = fn;
}

export function notifyStatusChanged(): void {
  statusRenderer();
}

export function registerRefreshAll(fn: () => Promise<void>): void {
  refreshAllHandler = fn;
}

export function refreshAuxiliaryTabs(): Promise<void> {
  return refreshAllHandler();
}

export function $<T extends HTMLElement>(id: string): T {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element #${id}`);
  return el as T;
}

export function showToast(
  message: string,
  variant: "info" | "success" | "error" | "warn" = "info",
): void {
  const container = $("toast-container");
  const el = document.createElement("div");
  el.className = `toast toast-${variant}`;
  el.textContent = message;
  container.appendChild(el);
  window.setTimeout(() => {
    el.remove();
  }, 4200);
}

export function parseMemoryLimitBytes(mem: string, totalRamMb: number): number {
  const trimmed = (mem || "").trim();
  const match = trimmed.match(/^(\d+(?:\.\d+)?)\s*([mMgG])$/);
  if (match) {
    const val = Number(match[1]);
    const unit = match[2].toUpperCase();
    return unit === "G" ? val * 1024 ** 3 : val * 1024 ** 2;
  }
  if (totalRamMb > 0) {
    const seventy = Math.floor(totalRamMb * 0.7);
    const rounded = seventy >= 2048 ? Math.floor(seventy / 256) * 256 : seventy;
    return Math.max(2048, rounded) * 1024 ** 2;
  }
  return 0;
}

export function getInstanceGameAddress(): string {
  const profile = getActiveProfile();
  if (!profile) return "--";
  const host = state.connection?.host || extractEndpointHost(profile.primary_url);
  if (!host) return "--";
  const portEntry = state.properties.find((p) => p.key === "server-port");
  const port = portEntry?.value.trim() || "25565";
  return `${host}:${port}`;
}

export function getProfileEndpointLabel(profile: ServerProfile): string {
  const normalized = normalizeEndpointUrl(profile.primary_url);
  if (!normalized) return "Unconfigured";
  try {
    const parsed = new URL(normalized);
    const port = parsed.port || (parsed.protocol === "http:" ? "8765" : "");
    const hostDisplay = profile.host_name?.trim() || parsed.hostname;
    return port ? `${hostDisplay} · daemon :${port}` : hostDisplay;
  } catch {
    return normalized;
  }
}

export function formatBytesGiB(bytes: number): string {
  const gib = bytes / 1024 ** 3;
  return `${gib.toFixed(2)} GB`;
}

export function formatMbGiB(mb: number): string {
  if (!mb || mb <= 0) return "--";
  return `${(mb / 1024).toFixed(1)} GB (${mb} MB)`;
}

export function formatSize(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

export function formatBytesBinary(bytes: number): string {
  const value = Math.max(0, bytes || 0);
  if (value >= 1024 ** 4) return `${(value / 1024 ** 4).toFixed(2)} TiB`;
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(2)} GiB`;
  if (value >= 1024 ** 2) return `${(value / 1024 ** 2).toFixed(1)} MiB`;
  if (value >= 1024) return `${(value / 1024).toFixed(1)} KiB`;
  return `${Math.round(value)} B`;
}

export function formatUptime(secs: number): string {
  if (!secs || secs <= 0) return "--";
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (d > 0) return `${d}d ${h}h ${m}m`;
  if (h > 0) return `${h}h ${m}m ${s}s`;
  return `${m}m ${s}s`;
}

export function formatCountdownShort(remainingSecs: number): string {
  const secs = Math.max(0, Math.floor(remainingSecs));
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = secs % 60;
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m ${s}s`;
  return `${s}s`;
}

export function formatBackupTimestamp(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString([], {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

export function minutesToClockHours(minutes: number): number {
  const rawHours = Math.round((minutes || 360) / 60);
  return Math.min(12, Math.max(1, rawHours));
}

export function predictJavaForMc(mcVersion: string): string {
  const match = mcVersion.match(/^(\d+)\.(\d+)(?:\.(\d+))?/);
  if (!match) return "Temurin 21 JRE (Java 21)";
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3] ?? 0);
  if (major < 1 || (major === 1 && minor < 17)) {
    return "Temurin 8 JRE (Java 8)";
  }
  if (major === 1 && minor < 18) {
    return "Temurin 16 JRE (Java 16)";
  }
  if (major === 1 && (minor < 20 || (minor === 20 && patch < 5))) {
    return "Temurin 17 JRE (Java 17)";
  }
  if (major < 26 || (major === 26 && minor < 1)) {
    return "Temurin 21 JRE (Java 21)";
  }
  return "Temurin 25 JRE (Java 25)";
}

export async function runApiAction(fn: (client: DaemonClient) => Promise<void>): Promise<void> {
  if (!state.client) {
    showToast("Not connected to deneb-daemon", "error");
    return;
  }
  state.busyAction = true;
  notifyStatusChanged();
  try {
    await fn(state.client);
  } catch (e) {
    showToast((e as Error).message, "error");
  } finally {
    state.busyAction = false;
    notifyStatusChanged();
  }
}

let confirmResolver: ((ok: boolean) => void) | null = null;

export function askConfirm(
  title: string,
  message: string,
  okLabel = "Confirm",
  variant: "default" | "warning" = "default",
): Promise<boolean> {
  $("confirm-title").textContent = title;
  $("confirm-message").textContent = message;
  $("btn-confirm-ok").textContent = okLabel;
  $("confirm-warning-icon").classList.toggle("hidden", variant !== "warning");
  $("confirm-modal").classList.remove("hidden");
  return new Promise((resolve) => {
    confirmResolver = resolve;
  });
}

export function resolveConfirm(answer: boolean): void {
  $("confirm-modal").classList.add("hidden");
  if (confirmResolver) {
    const r = confirmResolver;
    confirmResolver = null;
    r(answer);
  }
}

export function wireConfirmModal(): void {
  $("btn-confirm-cancel").addEventListener("click", () => resolveConfirm(false));
  $("btn-confirm-ok").addEventListener("click", () => resolveConfirm(true));
}
