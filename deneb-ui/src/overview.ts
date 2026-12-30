import { extractEndpointHost, normalizeEndpointUrl } from "./api";
import {
  renderAutoRestartBadge,
  renderAutoRestartTab,
  renderBackupsPanel,
  updateAutoRestartScheduleSummary,
} from "./backups";
import { recordHistory } from "./history";
import { getActiveProfile, state } from "./state";
import type { MetricsSnapshot } from "./types";
import {
  $,
  askConfirm,
  formatBytesBinary,
  formatBytesGiB,
  formatUptime,
  getInstanceGameAddress,
  minutesToClockHours,
  parseMemoryLimitBytes,
  refreshAuxiliaryTabs,
  runApiAction,
  showToast,
} from "./ui";

export async function copyServerAddress(btn?: HTMLElement, labelEl?: HTMLElement): Promise<void> {
  const addr = getInstanceGameAddress();
  if (!addr || addr === "--") {
    showToast("No server address available to copy", "warn");
    return;
  }
  try {
    await navigator.clipboard.writeText(addr);
    if (labelEl) {
      const original = labelEl.dataset.originalLabel ?? (labelEl.textContent || "Copy Address");
      labelEl.dataset.originalLabel = original;
      labelEl.textContent = "Copied";
      btn?.classList.add("copied");
      window.setTimeout(() => {
        labelEl.textContent = original;
        btn?.classList.remove("copied");
      }, 1800);
    }
    showToast(`Copied server address: ${addr}`, "success");
  } catch {
    showToast("Could not access clipboard", "warn");
  }
}

export function renderConnectionBadge(
  status: "connecting" | "primary" | "secondary" | "disconnected",
  latencyMs?: number | null,
): void {
  const badge = $("conn-badge");
  badge.className = "conn-badge";

  if (latencyMs !== undefined) {
    state.linkLatencyMs = latencyMs;
  }

  const rtt = state.linkLatencyMs;
  const host = state.connection?.host || "";
  const route =
    state.linkRouteLabel || (status === "primary" ? "Primary" : status === "secondary" ? "Secondary" : "");

  if (status === "primary" || status === "secondary") {
    badge.classList.add(status === "primary" ? "conn-primary" : "conn-secondary");
    badge.textContent = rtt != null ? `${route} · ${rtt}ms` : route;
    const modeLabel = status === "primary" ? "Primary" : "Secondary";
    badge.title = [
      `Connected via ${route} (${modeLabel})`,
      host ? `Host: ${host}` : "",
      rtt != null ? `RTT: ${rtt} ms` : "",
    ]
      .filter(Boolean)
      .join(" · ");
  } else if (status === "connecting") {
    badge.classList.add("conn-connecting");
    badge.textContent = "Connecting...";
    badge.title = "Probing primary and secondary endpoints...";
  } else {
    const cause = state.linkDisconnectCause;
    if (cause === "auth") {
      badge.classList.add("conn-auth");
      badge.textContent = "Auth Error";
      badge.title =
        state.linkLastError ||
        "Daemon is reachable, but the authentication token is invalid or missing.";
    } else if (cause === "network") {
      badge.classList.add("conn-disconnected");
      badge.textContent = "Offline (Network)";
      badge.title = state.linkLastError || "Network unreachable or timed out.";
    } else if (cause === "service") {
      badge.classList.add("conn-disconnected");
      badge.textContent = "Offline (Daemon)";
      badge.title = state.linkLastError || "Host reachable, but deneb-daemon refused or failed.";
    } else {
      badge.classList.add("conn-disconnected");
      badge.textContent = "Disconnected";
      badge.title = state.linkLastError || "Not connected to deneb-daemon.";
    }
  }
}

export function renderStorageFreshness(): void {
  const el = document.getElementById("metric-storage-freshness");
  if (!el) return;
  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  if (!connected) {
    el.textContent = "";
    return;
  }
  const iso = state.latestMetrics?.storage_updated_at;
  if (!iso) {
    el.textContent = "Scanning...";
    return;
  }
  const ts = new Date(iso).getTime();
  if (Number.isNaN(ts)) {
    el.textContent = "";
    return;
  }
  const ageSecs = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (ageSecs < 5) {
    el.textContent = "Updated just now";
  } else if (ageSecs < 60) {
    el.textContent = `Updated ${ageSecs}s ago`;
  } else {
    const mins = Math.floor(ageSecs / 60);
    el.textContent = `Updated ${mins}m ago`;
  }
}

export function renderMetrics(m: MetricsSnapshot): void {
  state.latestMetrics = m;
  const cpuPct = Math.max(0, Math.min(100, m.host_cpu_percent || 0));
  $("metric-cpu").textContent = `${cpuPct.toFixed(1)}%`;
  $("metric-cpu-bar").style.width = `${cpuPct.toFixed(0)}%`;

  const usedRam = m.host_ram_used_bytes || 0;
  const totalRam = m.host_ram_total_bytes || 1;
  $("metric-host-ram-sub").textContent = `Host RAM: ${formatBytesGiB(usedRam)} / ${formatBytesGiB(totalRam)}`;

  const allocBytes = parseMemoryLimitBytes(state.memory, state.totalRamMb);
  const javaRss = m.java_rss_bytes || 0;
  if (allocBytes > 0) {
    const javaPct = Math.min(100, (javaRss / allocBytes) * 100);
    $("metric-java-ram").textContent = `${formatBytesGiB(javaRss)} / ${formatBytesGiB(allocBytes)}`;
    $("metric-java-ram-bar").style.width = `${javaPct.toFixed(0)}%`;
    $("metric-java-ram-sub").textContent = `Allocated: ${state.memory}`;
  } else {
    $("metric-java-ram").textContent = formatBytesGiB(javaRss);
    $("metric-java-ram-bar").style.width = "0%";
    $("metric-java-ram-sub").textContent = `Limit: ${state.memory || "--"}`;
  }

  $("metric-uptime").textContent = formatUptime(m.mc_uptime_secs);
  $("metric-uptime-bar").style.width = m.mc_uptime_secs > 0 ? "100%" : "0%";
  $("metric-host-uptime-sub").textContent = `Host Uptime: ${formatUptime(m.host_uptime_secs)}`;

  // Instance Storage & Host Disk Usage
  const hasInstanceDisk = typeof m.instance_disk_bytes === "number";
  const hasHostDisk = typeof m.host_disk_total_bytes === "number" && m.host_disk_total_bytes > 0;
  const instDiskEl = $("metric-instance-disk");
  const instDiskShareEl = $("metric-instance-disk-share");
  const instDiskBarEl = $("metric-instance-disk-bar");
  const instDiskSubEl = $("metric-instance-disk-sub");
  const overviewInstSizeEl = $("overview-instance-size");

  if (hasInstanceDisk && (hasHostDisk || m.instance_disk_bytes! > 0)) {
    const instBytes = Math.max(0, m.instance_disk_bytes!);
    const formattedInst = formatBytesBinary(instBytes);
    instDiskEl.textContent = formattedInst;
    overviewInstSizeEl.textContent = formattedInst;
    if (hasHostDisk) {
      const sharePct = Math.min(100, (instBytes / m.host_disk_total_bytes!) * 100);
      const shareLabel = sharePct < 0.1 && instBytes > 0 ? "<0.1%" : `${sharePct.toFixed(1)}%`;
      instDiskShareEl.textContent = shareLabel;
      instDiskShareEl.className = "metric-pct-pill metric-pct-ok";
      instDiskBarEl.style.width = `${instBytes > 0 ? Math.max(1, Math.min(100, sharePct)).toFixed(1) : "0"}%`;
      instDiskSubEl.textContent = `${shareLabel} of host capacity`;
    } else {
      instDiskShareEl.textContent = "--%";
      instDiskShareEl.className = "metric-pct-pill";
      instDiskBarEl.style.width = "0%";
      instDiskSubEl.textContent = "Active instance folder size";
    }
  } else {
    instDiskEl.textContent = "--";
    overviewInstSizeEl.textContent = "--";
    instDiskShareEl.textContent = "--%";
    instDiskShareEl.className = "metric-pct-pill";
    instDiskBarEl.style.width = "0%";
    instDiskSubEl.textContent = "Active instance folder size";
  }

  const hostDiskEl = $("metric-host-disk");
  const hostDiskPctEl = $("metric-host-disk-pct");
  const hostDiskBarEl = $("metric-host-disk-bar");
  const hostDiskSubEl = $("metric-host-disk-sub");
  const hostDiskAlertEl = $("metric-host-disk-alert");

  if (hasHostDisk) {
    const totalDisk = m.host_disk_total_bytes!;
    const usedDisk = Math.min(totalDisk, Math.max(0, m.host_disk_used_bytes ?? 0));
    const freeDisk = Math.max(0, totalDisk - usedDisk);
    const usedPct = Math.min(100, (usedDisk / totalDisk) * 100);

    hostDiskEl.textContent = `${formatBytesBinary(usedDisk)} / ${formatBytesBinary(totalDisk)}`;
    hostDiskPctEl.textContent = `${usedPct.toFixed(1)}%`;
    hostDiskBarEl.style.width = `${usedPct.toFixed(1)}%`;
    hostDiskSubEl.textContent = `${usedPct.toFixed(1)}% used · ${formatBytesBinary(freeDisk)} free`;

    if (usedPct >= 90) {
      hostDiskBarEl.className = "metric-bar-fill metric-bar-danger";
      hostDiskPctEl.className = "metric-pct-pill metric-pct-danger";
      hostDiskAlertEl.className = "metric-disk-alert metric-disk-alert-danger";
      hostDiskAlertEl.textContent = "Critical disk space";
    } else if (usedPct >= 80) {
      hostDiskBarEl.className = "metric-bar-fill metric-bar-warn";
      hostDiskPctEl.className = "metric-pct-pill metric-pct-warn";
      hostDiskAlertEl.className = "metric-disk-alert metric-disk-alert-warn";
      hostDiskAlertEl.textContent = "Low disk space";
    } else {
      hostDiskBarEl.className = "metric-bar-fill metric-bar-disk";
      hostDiskPctEl.className = "metric-pct-pill metric-pct-ok";
      hostDiskAlertEl.className = "metric-disk-alert hidden";
      hostDiskAlertEl.textContent = "";
    }
  } else {
    hostDiskEl.textContent = "-- / --";
    hostDiskPctEl.textContent = "--%";
    hostDiskPctEl.className = "metric-pct-pill";
    hostDiskBarEl.className = "metric-bar-fill metric-bar-disk";
    hostDiskBarEl.style.width = "0%";
    hostDiskSubEl.textContent = "Free: --";
    hostDiskAlertEl.className = "metric-disk-alert hidden";
    hostDiskAlertEl.textContent = "";
  }

  renderStorageFreshness();
}

export function resetMetricsDisplay(): void {
  state.latestMetrics = null;
  $("metric-cpu").textContent = "--%";
  $("metric-cpu-bar").style.width = "0%";
  $("metric-host-ram-sub").textContent = "Host RAM: -- / --";
  $("metric-java-ram").textContent = "0.00 GB";
  $("metric-java-ram-bar").style.width = "0%";
  $("metric-java-ram-sub").textContent = "Limit: --";
  $("metric-uptime").textContent = "--";
  $("metric-uptime-bar").style.width = "0%";
  $("metric-host-uptime-sub").textContent = "Host Uptime: --";
  $("metric-players").textContent = "0";
  $("metric-players-bar").style.width = "0%";
  $("metric-players-sub").textContent = "Whitelist: 0 · Ops: 0";
  $("metric-instance-disk").textContent = "--";
  $("metric-instance-disk-share").textContent = "--%";
  $("metric-instance-disk-share").className = "metric-pct-pill";
  $("metric-instance-disk-bar").style.width = "0%";
  $("metric-instance-disk-sub").textContent = "Active instance folder size";
  $("metric-storage-freshness").textContent = "";
  $("metric-host-disk").textContent = "-- / --";
  $("metric-host-disk-pct").textContent = "--%";
  $("metric-host-disk-pct").className = "metric-pct-pill";
  $("metric-host-disk-bar").className = "metric-bar-fill metric-bar-disk";
  $("metric-host-disk-bar").style.width = "0%";
  $("metric-host-disk-sub").textContent = "Free: --";
  $("metric-host-disk-alert").className = "metric-disk-alert hidden";
  $("metric-host-disk-alert").textContent = "";
  $("overview-instance-size").textContent = "--";
}

export function renderStatusAndControls(): void {
  const badge = $("server-status-badge");
  const st = state.status;
  badge.className = `status-badge status-${st.toLowerCase()}`;
  badge.textContent = st === "MAINTENANCE_FTP" ? "MAINTENANCE FTP" : st;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  const profile = getActiveProfile();
  const serverLabel = profile?.server_name.trim() || "Minecraft Server";

  const btnStart = $<HTMLButtonElement>("btn-start");
  const btnStop = $<HTMLButtonElement>("btn-stop");
  const btnRestart = $<HTMLButtonElement>("btn-restart");
  const btnStopBackup = $<HTMLButtonElement>("btn-stop-backup");
  const btnRestartBackup = $<HTMLButtonElement>("btn-restart-backup");
  const btnRestoreBackup = $<HTMLButtonElement>("btn-restore-backup");
  const btnMaintEnable = $<HTMLButtonElement>("btn-maintenance-enable");
  const btnMaintEnableLabel = $("btn-maintenance-enable-label");
  const btnMaintDisable = $<HTMLButtonElement>("btn-maintenance-disable");
  const ftpHint = $("ftp-unavailable-hint");

  btnStart.disabled = !connected || state.busyAction || st !== "OFFLINE";
  btnStop.disabled = !connected || state.busyAction || (st !== "ONLINE" && st !== "STARTING");
  btnRestart.disabled = !connected || state.busyAction || (st !== "ONLINE" && st !== "STARTING");
  btnStopBackup.disabled =
    !connected || state.busyAction || st === "STOPPING" || st === "MAINTENANCE_FTP";
  btnRestartBackup.disabled =
    !connected || state.busyAction || (st !== "ONLINE" && st !== "STARTING");

  const restoreBlockedByState = st !== "OFFLINE";
  const restoreBlockedByLock = state.restoreLocked;
  btnRestoreBackup.disabled =
    !connected || state.busyAction || restoreBlockedByState || restoreBlockedByLock;
  if (!connected) {
    btnRestoreBackup.title = "Connect to a server to restore backups";
  } else if (restoreBlockedByState) {
    btnRestoreBackup.title = "Available only when the server is completely stopped (OFFLINE)";
  } else if (restoreBlockedByLock) {
    btnRestoreBackup.title =
      "Locked after restore: start and run the server again before restoring another backup";
  } else {
    btnRestoreBackup.title = "List and restore available backups";
  }

  const ftpBlocked = connected && !state.ftpAvailable;
  if (st === "MAINTENANCE_FTP") {
    btnMaintEnable.className = "btn btn-warning";
    btnMaintEnableLabel.textContent = "Close Maintenance Mode (FTP)";
    btnMaintEnable.disabled = !connected || state.busyAction;
    btnMaintEnable.title = "Stops vsftpd and leaves the server OFFLINE until you click Start";
    ftpHint.classList.add("hidden");
  } else {
    btnMaintEnable.className = "btn btn-maintenance-open";
    btnMaintEnableLabel.textContent = "Maintenance Mode (FTP)";
    btnMaintEnable.disabled = !connected || state.busyAction || ftpBlocked;
    btnMaintEnable.title = ftpBlocked
      ? "Maintenance Mode disabled: vsftpd and sudoers are not configured on the server."
      : "Stops this Minecraft instance cleanly and starts vsftpd for FileZilla";
    ftpHint.classList.toggle("hidden", !ftpBlocked);
  }

  btnMaintDisable.disabled = !connected || state.busyAction || st !== "MAINTENANCE_FTP";

  // Header & Overview identity / address / summary
  $("active-server-title").textContent = profile ? serverLabel : "No Server Selected";
  const gameAddr = getInstanceGameAddress();
  $("header-server-address").textContent = gameAddr;
  $("overview-server-address").textContent = gameAddr;
  const hostName = profile?.host_name?.trim() || state.hostName || "";
  const hostIp = state.connection?.host || extractEndpointHost(profile?.primary_url || "");
  $("overview-host-text").textContent =
    hostName && hostIp && hostName.toLowerCase() !== hostIp.toLowerCase()
      ? `${hostName} (${hostIp})`
      : hostName || hostIp || "--";
  let daemonPort: number | null = state.daemonPort;
  if (!daemonPort && profile?.primary_url) {
    try {
      const parsed = new URL(normalizeEndpointUrl(profile.primary_url));
      const p = Number(parsed.port || (parsed.protocol === "http:" ? 8765 : 0));
      daemonPort = p > 0 ? p : null;
    } catch {
      daemonPort = null;
    }
  }
  const instLabel =
    state.instanceId && daemonPort
      ? `${state.instanceId} · daemon :${daemonPort}`
      : state.instanceId
        ? state.instanceId
        : daemonPort
          ? `daemon :${daemonPort}`
          : "--";
  $("overview-instance-text").textContent = instLabel;
  const overviewStatusEl = $("overview-status-text");
  overviewStatusEl.textContent = st === "MAINTENANCE_FTP" ? "MAINTENANCE FTP" : st;
  overviewStatusEl.className = `summary-status-value summary-status-${st.toLowerCase()}`;
  $("overview-data-dir").textContent = state.dataDir || "--";
  const overviewAutoRestartEl = $("overview-autorestart-text");
  overviewAutoRestartEl.textContent = state.autoRestartEnabled
    ? `Active (every ${minutesToClockHours(state.autoRestartIntervalMinutes)}h${state.autoRestartBackup ? " · backup" : ""})`
    : "Disabled";
  overviewAutoRestartEl.className = state.autoRestartEnabled
    ? "summary-val-active"
    : "summary-val-muted";

  // Announcement & World Controls availability (only ONLINE)
  const canSendLive = connected && !state.busyAction && st === "ONLINE";
  $<HTMLInputElement>("announce-input").disabled = !canSendLive;
  $<HTMLSelectElement>("announce-mode").disabled = !canSendLive;
  $<HTMLSelectElement>("announce-color").disabled = !canSendLive;
  $<HTMLButtonElement>("btn-announce").disabled = !canSendLive;
  document.querySelectorAll<HTMLButtonElement>("[data-world-cmd]").forEach((btn) => {
    btn.disabled = !canSendLive;
  });

  // Clean Server Banner (no Fabric JAR present)
  const cleanBanner = $("clean-server-banner");
  if (connected && !state.serverJarPresent) {
    cleanBanner.classList.remove("hidden");
    $("clean-server-dir").textContent = state.dataDir || "~/deneb/server";
  } else {
    cleanBanner.classList.add("hidden");
  }

  // FTP Maintenance Banner
  const ftpBanner = $("ftp-banner");
  if (st === "MAINTENANCE_FTP") {
    ftpBanner.classList.remove("hidden");
    $("ftp-host-val").textContent = state.connection?.host || "--";
    $("ftp-port-val").textContent = String(state.ftp.port || 21);
    $("ftp-user-val").textContent = profile?.ftp_user.trim() || state.ftp.user || "--";
    const dirEl = $("ftp-dir-val");
    dirEl.textContent = state.ftp.relative_dir || state.ftp.root_dir || state.dataDir || "--";
    dirEl.title = state.ftp.root_dir || state.dataDir || "";
  } else {
    ftpBanner.classList.add("hidden");
  }

  // Installed Server Software Info
  const info = state.installedFabric;
  const softwareCurrentCard = $("software-current-card");
  const softwareInstalledBadge = $("software-installed-badge");
  const overviewFabricEl = $("overview-fabric-text");
  const overviewJavaEl = $("overview-java-text");
  const engineLabel =
    info?.engine === "vanilla"
      ? "Vanilla"
      : info?.engine === "paper"
        ? "Paper"
        : info?.engine === "fabric"
          ? "Fabric"
          : info?.engine === "forge"
            ? "Forge"
            : info?.engine === "neoforge"
              ? "NeoForge"
              : null;

  if (info) {
    const isInstalled = Boolean(info.jar_name || info.args_file);
    const launchTarget =
      info.launch_mode === "args_file" && info.args_file
        ? `@${info.args_file}`
        : (info.jar_name ?? "Not detected");
    const mc = info.mc_version ? `MC ${info.mc_version}` : "No Software";
    const enginePrefix = engineLabel ? `${engineLabel} · ` : "";
    $("fabric-meta-pill").textContent = `${enginePrefix}${mc} · ${info.selected_java_label} · ${state.memory}`;

    const buildText =
      info.engine === "paper" && info.build
        ? `Build #${info.build}`
        : info.engine === "fabric" && info.loader_version
          ? `Loader ${info.loader_version}`
          : info.build || info.loader_version || "--";

    overviewFabricEl.textContent = isInstalled
      ? `${engineLabel ? `${engineLabel} ` : ""}${info.mc_version ?? ""}${buildText !== "--" ? ` · ${buildText}` : ""}`.trim()
      : "No server software installed";
    overviewFabricEl.className = isInstalled ? "summary-val-strong" : "summary-val-warn";
    overviewJavaEl.textContent = info.selected_java_label;
    overviewJavaEl.className = "summary-val-tech";
    $("software-cur-engine").textContent = engineLabel ?? "--";
    $("software-cur-mc").textContent = info.mc_version ?? "--";
    $("software-cur-build").textContent = buildText;
    $("software-cur-jar").textContent = launchTarget;
    $("software-cur-java").textContent = `${info.selected_java_label} (${info.selected_java_bin})`;
    softwareCurrentCard.classList.toggle("fabric-missing", !isInstalled);
    if (isInstalled) {
      softwareInstalledBadge.textContent = "Installed";
      softwareInstalledBadge.className = "badge fabric-installed-badge fabric-installed-ok";
    } else {
      softwareInstalledBadge.textContent = "Not Installed";
      softwareInstalledBadge.className = "badge fabric-installed-badge fabric-installed-missing";
    }
  } else {
    $("fabric-meta-pill").textContent = "Minecraft Server";
    overviewFabricEl.textContent = "--";
    overviewFabricEl.className = "summary-val-muted";
    overviewJavaEl.textContent = "--";
    overviewJavaEl.className = "summary-val-muted";
    $("software-cur-engine").textContent = "--";
    $("software-cur-mc").textContent = "--";
    $("software-cur-build").textContent = "--";
    $("software-cur-jar").textContent = "--";
    $("software-cur-java").textContent = "--";
    softwareCurrentCard.classList.add("fabric-missing");
    softwareInstalledBadge.textContent = "Not Installed";
    softwareInstalledBadge.className = "badge fabric-installed-badge fabric-installed-missing";
  }

  // Update overview player summary
  const maxPlayersProp = state.properties.find((p) => p.key === "max-players");
  const maxPlayers = Number(maxPlayersProp?.value) > 0 ? Number(maxPlayersProp!.value) : 0;
  const onlineCount = state.players.online.length;
  $("metric-players").textContent =
    maxPlayers > 0 ? `${onlineCount} / ${maxPlayers}` : String(onlineCount);
  $("metric-players-bar").style.width =
    maxPlayers > 0 ? `${Math.min(100, (onlineCount / maxPlayers) * 100).toFixed(0)}%` : "0%";
  $("metric-players-sub").textContent = `Whitelist: ${state.players.whitelist.length} · Ops: ${state.players.ops.length}`;

  if (state.latestMetrics) {
    renderMetrics(state.latestMetrics);
  }

  // Server software install / uninstall guard
  const warning = $("software-running-warning");
  const btnInstall = $<HTMLButtonElement>("btn-software-install");
  const btnUninstall = $<HTMLButtonElement>("btn-software-uninstall");
  if (st !== "OFFLINE") {
    warning.classList.remove("hidden");
    btnInstall.disabled = true;
    btnUninstall.disabled = true;
  } else {
    warning.classList.add("hidden");
    btnInstall.disabled = !connected || state.busyAction;
    btnUninstall.disabled = !connected || state.busyAction || !state.serverJarPresent;
  }

  renderAutoRestartBadge();
  updateAutoRestartScheduleSummary();
  renderAutoRestartTab();
  renderBackupsPanel();
}

export function wireOverviewAndPowerEvents(switchMainTab: (target: string) => void): void {
  // Instance header & Overview Copy Address
  $("btn-copy-address").addEventListener("click", () => {
    void copyServerAddress($("btn-copy-address"), $("btn-copy-address-label"));
  });
  $("btn-overview-copy-address").addEventListener("click", () => {
    void copyServerAddress($("btn-overview-copy-address"), $("btn-overview-copy-address-label"));
  });

  // World Controls (collapsible drawer on Overview)
  document.querySelectorAll<HTMLButtonElement>("[data-world-cmd]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cmd = btn.dataset.worldCmd;
      const label = btn.dataset.worldLabel || cmd || "World command";
      if (!cmd) return;
      void runApiAction(async (c) => {
        await c.sendCommand(cmd);
        recordHistory("console", "World control", `${label} (${cmd})`, "info");
        showToast(`Sent: ${label}`, "info");
      });
    });
  });

  // Server Controls (with guided clean-server / EULA check)
  $("btn-start").addEventListener("click", async () => {
    if (!state.serverJarPresent) {
      showToast("Install an engine from the Server Software tab first.", "warn");
      switchMainTab("software");
      return;
    }

    if (!state.eulaAccepted) {
      const ok = await askConfirm(
        "Accept Minecraft EULA",
        "Before starting the server for the first time, you must accept the Minecraft End User License Agreement (EULA) (https://aka.ms/MinecraftEULA).\n\nDeneb will write eula=true to eula.txt and start the server automatically.",
        "Accept EULA & Start",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        await c.acceptEula();
        state.eulaAccepted = true;
        await c.startServer();
        recordHistory(
          "power",
          "Accepted EULA & started",
          "eula=true written and server started",
          "success",
        );
        showToast("EULA accepted. Starting Minecraft server...", "success");
      });
      return;
    }

    await runApiAction(async (c) => {
      await c.startServer();
      recordHistory("power", "Start requested", "Manual server start", "success");
      showToast("Starting Minecraft server...", "success");
    });
  });

  $("btn-stop").addEventListener("click", async () => {
    const ok = await askConfirm(
      "Stop server",
      "Deneb will run save-all and stop to save the world cleanly before stopping Java (without creating a backup).",
      "Stop",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.stopServer();
      recordHistory("power", "Stop requested", "Clean shutdown (save-all → stop)", "info");
      showToast("Server stopped cleanly", "info");
    });
  });

  $("btn-restart").addEventListener("click", async () => {
    const ok = await askConfirm(
      "Restart server",
      "The world will be saved, Java will stop cleanly, and Minecraft will start again automatically (without creating a backup).",
      "Restart",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.restartServer();
      recordHistory("power", "Restart requested", "Clean restart without backup", "info");
      showToast("Restarting Minecraft server...", "info");
    });
  });

  const handleDisableMaintenance = async (): Promise<void> => {
    await runApiAction(async (c) => {
      await c.disableMaintenance();
      await refreshAuxiliaryTabs();
      recordHistory(
        "maintenance",
        "Closed Maintenance Mode (FTP)",
        "vsftpd stopped; server remains OFFLINE until manually started",
        "success",
      );
      showToast(
        "Maintenance Mode closed (vsftpd stopped). Server is OFFLINE — click Start when ready.",
        "success",
      );
    });
  };

  // Maintenance FTP Mode (toggle in control strip + button in FTP banner)
  $("btn-maintenance-enable").addEventListener("click", async () => {
    if (state.status === "MAINTENANCE_FTP") {
      await handleDisableMaintenance();
      return;
    }
    const profile = getActiveProfile();
    const activeHost = state.connection?.host || "the active host";
    const ftpPort = state.ftp.port || 21;
    const ftpUser = profile?.ftp_user.trim() || state.ftp.user || "the configured user";
    const folder = state.ftp.relative_dir || state.ftp.root_dir || "deneb/server";
    const ok = await askConfirm(
      "Enable Maintenance Mode (FTP)",
      `This mode will run:\n1. save-all and stop only on this Minecraft instance (without affecting other instances).\n2. sudo systemctl start vsftpd on the server.\n\nWhen you close Maintenance Mode later, vsftpd will stop and the server will remain OFFLINE until you click Start.\n\nYou can connect via FileZilla to:\n• Host: ${activeHost}\n• Port: ${ftpPort}\n• Username: ${ftpUser}\n• Folder: ${folder}`,
      "Enable FTP Mode",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      await c.enableMaintenance();
      recordHistory(
        "maintenance",
        "Enabled Maintenance Mode (FTP)",
        `vsftpd started on port ${ftpPort} (${folder})`,
        "warn",
      );
      showToast("FTP Maintenance Mode active (vsftpd started)", "warn");
    });
  });

  $("btn-maintenance-disable").addEventListener("click", () => {
    void handleDisableMaintenance();
  });

  // Copy FTP buttons
  document.querySelectorAll<HTMLButtonElement>(".btn-copy").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const targetId = btn.dataset.copyTarget!;
      const value = $(targetId).textContent ?? "";
      try {
        await navigator.clipboard.writeText(value);
        showToast(`Copied: ${value}`, "success");
      } catch {
        showToast("Could not access clipboard", "warn");
      }
    });
  });
}
