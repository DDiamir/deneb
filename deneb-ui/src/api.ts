import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  BackupItem,
  BackupsListResponse,
  CreateInstanceResponse,
  DaemonConfigResponse,
  DatapackItem,
  DatapacksListResponse,
  EndpointProbeResult,
  EngineBuildsResponse,
  FabricUpdateResponse,
  FabricVersionsResponse,
  JavaRuntimeInfo,
  JavaRuntimesResponse,
  ModItem,
  PaperBuildsResponse,
  PlayersOverview,
  PluginItem,
  PropertyEntry,
  ServerProfile,
  SoftwareInstallRequest,
  SoftwareInstallResponse,
  SoftwareUninstallResponse,
  SoftwareVersionsResponse,
  StatusResponse,
  UpdateDaemonConfigRequest,
} from "./types";

const STORAGE_KEY_V2 = "deneb_ui_settings_v2";
const STORAGE_KEY_V1 = "deneb_ui_settings_v1";

function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/**
 * Normalizes an endpoint input:
 * - Prepends `http://` if missing scheme
 * - Appends `:8765` if scheme is `http` and port is missing
 * - Strips trailing `/`
 */
export function normalizeEndpointUrl(raw: string): string {
  const trimmed = raw.trim().replace(/\/+$/, "");
  if (!trimmed) return "";

  const withScheme = /^https?:\/\//i.test(trimmed) ? trimmed : `http://${trimmed}`;
  try {
    const parsed = new URL(withScheme);
    if (parsed.protocol === "http:" && !parsed.port) {
      parsed.port = "8765";
    }
    return parsed.toString().replace(/\/+$/, "");
  } catch {
    return withScheme.replace(/\/+$/, "");
  }
}

export function extractEndpointHost(raw: string): string {
  const normalized = normalizeEndpointUrl(raw);
  if (!normalized) return "";
  try {
    return new URL(normalized).hostname.toLowerCase();
  } catch {
    return "";
  }
}

export function replaceEndpointPort(raw: string, newPort: number): string {
  if (!raw.trim()) return "";
  const normalized = normalizeEndpointUrl(raw);
  if (!normalized) return "";
  try {
    const parsed = new URL(normalized);
    parsed.port = String(newPort);
    return parsed.toString().replace(/\/+$/, "");
  } catch {
    return normalized;
  }
}

export function generateProfileId(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) {
    return crypto.randomUUID();
  }
  return `srv-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

function normalizeProfile(profile: Partial<ServerProfile>): ServerProfile {
  const hostName = profile.host_name?.trim();
  return {
    id: profile.id?.trim() || generateProfileId(),
    server_name: profile.server_name?.trim() || "Minecraft Server",
    ...(hostName ? { host_name: hostName } : {}),
    primary_url: normalizeEndpointUrl(profile.primary_url || ""),
    secondary_url: normalizeEndpointUrl(profile.secondary_url || ""),
    auth_token: (profile.auth_token || "").trim(),
    ftp_user: (profile.ftp_user || "").trim(),
  };
}

function normalizeAppSettings(settings: Partial<AppSettings>): AppSettings {
  const servers = (settings.servers ?? []).map(normalizeProfile);
  let active_server_id = settings.active_server_id || "";
  if (servers.length === 0) {
    active_server_id = "";
  } else if (!servers.some((s) => s.id === active_server_id)) {
    active_server_id = servers[0].id;
  }
  return { active_server_id, servers };
}

export async function loadSettings(): Promise<AppSettings> {
  if (isTauriEnv()) {
    const loaded = await invoke<AppSettings>("get_settings");
    return normalizeAppSettings(loaded);
  }

  try {
    const rawV2 = localStorage.getItem(STORAGE_KEY_V2);
    if (rawV2) {
      return normalizeAppSettings(JSON.parse(rawV2) as Partial<AppSettings>);
    }

    // Automatic migration from v1 single-server localStorage
    const rawV1 = localStorage.getItem(STORAGE_KEY_V1);
    if (rawV1) {
      const legacy = JSON.parse(rawV1) as Partial<ServerProfile>;
      const primary = normalizeEndpointUrl(legacy.primary_url || "");
      if (primary) {
        const profile = normalizeProfile({
          id: "default",
          server_name: legacy.server_name || "Minecraft Server",
          primary_url: primary,
          secondary_url: legacy.secondary_url || "",
          auth_token: legacy.auth_token || "",
          ftp_user: legacy.ftp_user || "",
        });
        const migrated: AppSettings = {
          active_server_id: profile.id,
          servers: [profile],
        };
        localStorage.setItem(STORAGE_KEY_V2, JSON.stringify(migrated));
        return migrated;
      }
    }
  } catch {
    // ignore corrupted storage
  }

  return { active_server_id: "", servers: [] };
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  const normalized = normalizeAppSettings(settings);
  if (isTauriEnv()) {
    return invoke<AppSettings>("save_settings", { settings: normalized });
  }
  localStorage.setItem(STORAGE_KEY_V2, JSON.stringify(normalized));
  return normalized;
}

async function probeBrowserSingle(
  mode: "PRIMARY" | "SECONDARY",
  baseUrl: string,
  token: string,
): Promise<EndpointProbeResult> {
  const trimmed = normalizeEndpointUrl(baseUrl);
  if (!trimmed) {
    throw new Error(`Empty ${mode} URL`);
  }
  const ctrl = new AbortController();
  const timer = window.setTimeout(() => ctrl.abort(), 800);
  const start = performance.now();
  try {
    const res = await fetch(`${trimmed}/api/health`, {
      headers: token ? { "X-Auth-Token": token } : {},
      signal: ctrl.signal,
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (!data.ok) throw new Error("Health not ok");
    const host = new URL(trimmed).hostname;
    return {
      connected: true,
      mode,
      base_url: trimmed,
      host,
      auth_ok: Boolean(data.auth_ok),
      latency_ms: Math.round(performance.now() - start),
      total_ram_mb: typeof data.total_ram_mb === "number" ? data.total_ram_mb : null,
      server_jar_present:
        typeof data.server_jar_present === "boolean" ? data.server_jar_present : null,
      eula_accepted: typeof data.eula_accepted === "boolean" ? data.eula_accepted : null,
      ftp_available: typeof data.ftp_available === "boolean" ? data.ftp_available : null,
      host_name:
        typeof data.host_name === "string" && data.host_name.trim()
          ? data.host_name.trim()
          : null,
      daemon_port: typeof data.daemon_port === "number" ? data.daemon_port : null,
      instance_id:
        typeof data.instance_id === "string" && data.instance_id.trim()
          ? data.instance_id.trim()
          : null,
      error: null,
    };
  } finally {
    window.clearTimeout(timer);
  }
}

export async function detectBestEndpoint(
  profile: Pick<ServerProfile, "primary_url" | "secondary_url" | "auth_token">,
): Promise<EndpointProbeResult> {
  const primary = normalizeEndpointUrl(profile.primary_url);
  const secondary = normalizeEndpointUrl(profile.secondary_url);

  if (!primary) {
    return {
      connected: false,
      mode: "NONE",
      base_url: "",
      host: "",
      auth_ok: false,
      latency_ms: null,
      total_ram_mb: null,
      server_jar_present: null,
      eula_accepted: null,
      ftp_available: null,
      host_name: null,
      daemon_port: null,
      instance_id: null,
      error: "Configure the primary endpoint to connect to deneb-daemon.",
    };
  }

  if (isTauriEnv()) {
    return invoke<EndpointProbeResult>("detect_best_endpoint", {
      primaryUrl: primary,
      secondaryUrl: secondary,
      authToken: profile.auth_token,
    });
  }

  try {
    if (!secondary) {
      return await probeBrowserSingle("PRIMARY", primary, profile.auth_token);
    }
    return await Promise.any([
      probeBrowserSingle("PRIMARY", primary, profile.auth_token),
      probeBrowserSingle("SECONDARY", secondary, profile.auth_token),
    ]);
  } catch {
    return {
      connected: false,
      mode: "NONE",
      base_url: "",
      host: "",
      auth_ok: false,
      latency_ms: null,
      total_ram_mb: null,
      server_jar_present: null,
      eula_accepted: null,
      ftp_available: null,
      host_name: null,
      daemon_port: null,
      instance_id: null,
      error: secondary
        ? "Could not connect to the primary or secondary endpoint within 800ms."
        : "Could not connect to the primary endpoint within 800ms.",
    };
  }
}

export class DaemonClient {
  private baseUrl: string;
  private token: string;

  constructor(baseUrl: string, token: string) {
    this.baseUrl = baseUrl.replace(/\/+$/, "");
    this.token = token;
  }

  createWsTicket(): Promise<{ ticket: string; expires_in_secs: number }> {
    return this.request("/api/ws-ticket", { method: "POST" });
  }

  public getWsUrl(ticket: string): string {
    const wsBase = this.baseUrl.replace(/^http:\/\//i, "ws://").replace(/^https:\/\//i, "wss://");
    return `${wsBase}/ws?ticket=${encodeURIComponent(ticket)}`;
  }

  private async request<T>(path: string, init: RequestInit = {}): Promise<T> {
    const headers = new Headers(init.headers);
    headers.set("X-Auth-Token", this.token);
    if (!(init.body instanceof FormData) && init.body !== undefined) {
      headers.set("Content-Type", "application/json");
    }

    const res = await fetch(`${this.baseUrl}${path}`, {
      ...init,
      headers,
    });

    const text = await res.text();
    let payload: unknown = null;
    if (text) {
      try {
        payload = JSON.parse(text);
      } catch {
        payload = { error: text };
      }
    }

    if (!res.ok) {
      const errMsg =
        payload && typeof payload === "object" && "error" in payload
          ? String((payload as { error: unknown }).error)
          : `HTTP Error ${res.status}`;
      throw new Error(errMsg);
    }

    return payload as T;
  }

  getStatus(): Promise<StatusResponse> {
    return this.request("/api/status");
  }

  getDaemonConfig(): Promise<DaemonConfigResponse> {
    return this.request("/api/config");
  }

  saveDaemonConfig(cfg: UpdateDaemonConfigRequest): Promise<DaemonConfigResponse> {
    return this.request("/api/config", {
      method: "PUT",
      body: JSON.stringify(cfg),
    });
  }

  getJavaRuntimes(): Promise<JavaRuntimesResponse> {
    return this.request("/api/java");
  }

  installJavaRuntime(major: number): Promise<JavaRuntimeInfo> {
    return this.request(`/api/java/${encodeURIComponent(String(major))}/install`, {
      method: "POST",
    });
  }

  deleteJavaRuntime(major: number): Promise<JavaRuntimeInfo> {
    return this.request(`/api/java/${encodeURIComponent(String(major))}`, {
      method: "DELETE",
    });
  }

  createInstance(serverName?: string): Promise<CreateInstanceResponse> {
    const trimmed = serverName?.trim();
    if (trimmed) {
      return this.request("/api/instances", {
        method: "POST",
        body: JSON.stringify({ server_name: trimmed }),
      });
    }
    return this.request("/api/instances", { method: "POST" });
  }

  acceptEula(): Promise<{ ok: boolean; eula_accepted: boolean }> {
    return this.request("/api/eula/accept", { method: "POST" });
  }

  startServer(): Promise<{ ok: boolean }> {
    return this.request("/api/server/start", { method: "POST" });
  }

  stopServer(): Promise<{ ok: boolean }> {
    return this.request("/api/server/stop", { method: "POST" });
  }

  restartServer(): Promise<{ ok: boolean }> {
    return this.request("/api/server/restart", { method: "POST" });
  }

  stopServerWithBackup(): Promise<{ ok: boolean; backup: BackupItem }> {
    return this.request("/api/server/stop-backup", { method: "POST" });
  }

  restartServerWithBackup(): Promise<{ ok: boolean; backup: BackupItem }> {
    return this.request("/api/server/restart-backup", { method: "POST" });
  }

  listBackups(): Promise<BackupsListResponse> {
    return this.request("/api/backups");
  }

  restoreBackup(filename: string): Promise<{ ok: boolean; restore_locked: boolean }> {
    return this.request("/api/backups/restore", {
      method: "POST",
      body: JSON.stringify({ filename }),
    });
  }

  deleteBackup(filename: string): Promise<{ ok: boolean }> {
    return this.request(`/api/backups/${encodeURIComponent(filename)}`, {
      method: "DELETE",
    });
  }

  sendCommand(command: string): Promise<{ ok: boolean }> {
    return this.request("/api/server/command", {
      method: "POST",
      body: JSON.stringify({ command }),
    });
  }

  enableMaintenance(): Promise<{ ok: boolean }> {
    return this.request("/api/maintenance/enable", { method: "POST" });
  }

  disableMaintenance(): Promise<{ ok: boolean }> {
    return this.request("/api/maintenance/disable", { method: "POST" });
  }

  getPlayers(): Promise<PlayersOverview> {
    return this.request("/api/players");
  }

  refreshPlayers(): Promise<PlayersOverview> {
    return this.request("/api/players/refresh", { method: "POST" });
  }

  kickPlayer(player: string, reason?: string): Promise<{ ok: boolean }> {
    return this.request("/api/players/kick", {
      method: "POST",
      body: JSON.stringify({ player, reason: reason || null }),
    });
  }

  manageWhitelist(action: "add" | "remove", player: string): Promise<PlayersOverview> {
    return this.request("/api/players/whitelist", {
      method: "POST",
      body: JSON.stringify({ action, player }),
    });
  }

  manageOp(action: "op" | "deop", player: string): Promise<PlayersOverview> {
    return this.request("/api/players/op", {
      method: "POST",
      body: JSON.stringify({ action, player }),
    });
  }

  async getProperties(): Promise<PropertyEntry[]> {
    const data = await this.request<{ entries: PropertyEntry[] }>("/api/properties");
    return data.entries;
  }

  saveProperties(entries: PropertyEntry[]): Promise<{ ok: boolean }> {
    return this.request("/api/properties", {
      method: "PUT",
      body: JSON.stringify({ entries }),
    });
  }

  async resetProperties(): Promise<PropertyEntry[]> {
    const data = await this.request<{ ok: boolean; entries: PropertyEntry[] }>(
      "/api/properties/reset",
      { method: "POST" },
    );
    return data.entries;
  }

  async listMods(): Promise<ModItem[]> {
    const data = await this.request<{ mods: ModItem[] }>("/api/mods");
    return data.mods;
  }

  disableMod(filename: string): Promise<ModItem> {
    return this.request("/api/mods/disable", {
      method: "POST",
      body: JSON.stringify({ filename }),
    });
  }

  async listPlugins(): Promise<PluginItem[]> {
    const data = await this.request<{ plugins: PluginItem[] }>("/api/plugins");
    return data.plugins;
  }

  disablePlugin(filename: string): Promise<PluginItem> {
    return this.request("/api/plugins/disable", {
      method: "POST",
      body: JSON.stringify({ filename }),
    });
  }

  listDatapacks(): Promise<DatapacksListResponse> {
    return this.request("/api/datapacks");
  }

  disableDatapack(name: string): Promise<DatapackItem> {
    return this.request("/api/datapacks/disable", {
      method: "POST",
      body: JSON.stringify({ name }),
    });
  }

  getFabricVersions(): Promise<FabricVersionsResponse> {
    return this.request("/api/fabric/versions");
  }

  updateFabric(
    mc_version: string,
    loader_version: string,
    installer_version?: string,
  ): Promise<FabricUpdateResponse> {
    return this.request("/api/fabric/update", {
      method: "POST",
      body: JSON.stringify({
        mc_version,
        loader_version,
        installer_version: installer_version || null,
      }),
    });
  }

  getSoftwareVersions(): Promise<SoftwareVersionsResponse> {
    return this.request("/api/software/versions");
  }

  getPaperBuilds(mcVersion: string): Promise<PaperBuildsResponse> {
    return this.request(`/api/software/paper/${encodeURIComponent(mcVersion)}/builds`);
  }

  getForgeBuilds(mcVersion: string): Promise<EngineBuildsResponse> {
    return this.request(`/api/software/forge/${encodeURIComponent(mcVersion)}/builds`);
  }

  getNeoForgeBuilds(mcVersion: string): Promise<EngineBuildsResponse> {
    return this.request(`/api/software/neoforge/${encodeURIComponent(mcVersion)}/builds`);
  }

  installSoftware(req: SoftwareInstallRequest): Promise<SoftwareInstallResponse> {
    return this.request("/api/software/install", {
      method: "POST",
      body: JSON.stringify(req),
    });
  }

  uninstallSoftware(): Promise<SoftwareUninstallResponse> {
    return this.request("/api/software", { method: "DELETE" });
  }
}
