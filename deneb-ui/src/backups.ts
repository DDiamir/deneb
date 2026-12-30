import { recordHistory } from "./history";
import { createIcon } from "./icons";
import { state } from "./state";
import {
  $,
  askConfirm,
  formatBackupTimestamp,
  formatBytesBinary,
  formatCountdownShort,
  formatSize,
  minutesToClockHours,
  notifyStatusChanged,
  refreshAuxiliaryTabs,
  runApiAction,
  showToast,
} from "./ui";

function formatChecksumMeta(sha256?: string | null): string {
  return sha256 ? `SHA-256: ${sha256.slice(0, 8)}…` : "No checksum (legacy)";
}

function getBackupDiskWarning(): string | null {
  const m = state.latestMetrics;
  if (!m || !m.host_disk_total_bytes || m.host_disk_total_bytes <= 0) return null;
  const total = m.host_disk_total_bytes;
  const used = Math.min(total, Math.max(0, m.host_disk_used_bytes ?? 0));
  const free = Math.max(0, total - used);
  const usedPct = (used / total) * 100;
  const instBytes = Math.max(0, m.instance_disk_bytes ?? 0);

  if (instBytes > 0 && free < instBytes * 1.1) {
    return `\n\nWARNING: Low disk space (${formatBytesBinary(free)} free vs. ${formatBytesBinary(instBytes)} instance size). Backup creation may fail if the disk fills up.`;
  }
  if (usedPct >= 90) {
    return `\n\nWARNING: Server disk usage is critical (${usedPct.toFixed(1)}% used, ${formatBytesBinary(free)} free).`;
  }
  if (usedPct >= 80) {
    return `\n\nNotice: Server disk usage is high (${usedPct.toFixed(1)}% used, ${formatBytesBinary(free)} free).`;
  }
  return null;
}

export function renderAutoRestartBadge(): void {
  const badge = $("auto-restart-badge");
  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);

  if (
    !connected ||
    state.status !== "ONLINE" ||
    !state.autoRestartEnabled ||
    state.nextAutoRestartAt == null
  ) {
    badge.classList.add("hidden");
    return;
  }

  const nowSecs = Math.floor(Date.now() / 1000);
  const remaining = Math.max(0, state.nextAutoRestartAt - nowSecs);
  const targetDate = new Date(state.nextAutoRestartAt * 1000);
  const clock = targetDate.toLocaleTimeString([], {
    hour12: false,
    hour: "2-digit",
    minute: "2-digit",
  });

  $("auto-restart-badge-text").textContent =
    remaining > 0
      ? `Auto-Restart: in ${formatCountdownShort(remaining)} (${clock})`
      : `Auto-Restart: now (${clock})`;
  badge.title = `Automatic restart every ${state.autoRestartIntervalMinutes} min · Next: ${targetDate.toLocaleString()}`;
  badge.classList.remove("hidden");

  const nextDetail = document.getElementById("auto-restart-next-detail");
  if (nextDetail) {
    nextDetail.textContent =
      remaining > 0
        ? `Next scheduled restart in ${formatCountdownShort(remaining)} (${targetDate.toLocaleString()})`
        : `Scheduled restart running now (${clock})`;
  }
}

export function updateAutoRestartScheduleSummary(): void {
  const statusEl = document.getElementById("auto-restart-panel-status");
  const detailEl = document.getElementById("auto-restart-next-detail");
  if (!statusEl || !detailEl) return;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  if (!connected) {
    statusEl.className = "badge";
    statusEl.textContent = "Disconnected";
    detailEl.textContent = "Connect to a server to manage Auto-Restart.";
    return;
  }

  if (!state.autoRestartEnabled) {
    statusEl.className = "badge";
    statusEl.textContent = "Disabled";
    detailEl.textContent = "Auto-restart is currently disabled.";
    return;
  }

  statusEl.className = "badge badge-accent";
  statusEl.textContent = `Active (${minutesToClockHours(state.autoRestartIntervalMinutes)}h)`;

  if (state.status !== "ONLINE" || state.nextAutoRestartAt == null) {
    detailEl.textContent = `Enabled (every ${minutesToClockHours(state.autoRestartIntervalMinutes)}h) · Timer starts once server is ONLINE.`;
  } else {
    renderAutoRestartBadge();
  }
}

export function layoutAutoRestartClockNumbers(): void {
  const dial = document.getElementById("auto-restart-clock-dial");
  if (!dial) return;
  const radiusPct = 38.5;
  dial.querySelectorAll<HTMLButtonElement>(".clock-number").forEach((btn) => {
    const hour = Number(btn.dataset.hour);
    if (!Number.isInteger(hour) || hour < 1 || hour > 12) return;
    const rad = (((hour % 12) * 30 - 90) * Math.PI) / 180;
    btn.style.left = `${50 + radiusPct * Math.cos(rad)}%`;
    btn.style.top = `${50 + radiusPct * Math.sin(rad)}%`;
  });
}

export function renderAutoRestartClock(): void {
  const clock = document.getElementById("auto-restart-clock");
  const hand = document.getElementById("auto-restart-clock-hand");
  const label = document.getElementById("auto-restart-hours-label");
  const badge = document.getElementById("auto-restart-hours-badge");
  if (!clock || !hand || !label || !badge) return;

  const hours = Math.min(12, Math.max(1, Math.round(state.autoRestartDraftHours || 6)));
  const deg = (hours % 12) * 30;
  hand.style.transform = `rotate(${deg}deg)`;
  clock.setAttribute("aria-valuenow", String(hours));

  clock.querySelectorAll<HTMLButtonElement>(".clock-number").forEach((btn) => {
    const active = Number(btn.dataset.hour) === hours;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-pressed", String(active));
  });

  label.textContent = hours === 1 ? "Every 1 hour" : `Every ${hours} hours`;
  badge.textContent = `${hours}h`;
}

export function setAutoRestartDraftHours(hours: number): void {
  const clamped = Math.min(12, Math.max(1, Math.round(hours)));
  if (clamped !== state.autoRestartDraftHours) {
    state.autoRestartDraftHours = clamped;
    state.autoRestartDirty = true;
    renderAutoRestartTab();
  }
}

export function renderAutoRestartTab(): void {
  const disconnectedBox = document.getElementById("auto-restart-disconnected");
  const enabledCb = document.getElementById("auto-restart-enabled") as HTMLInputElement | null;
  const backupCb = document.getElementById("auto-restart-backup") as HTMLInputElement | null;
  const saveBtn = document.getElementById("btn-save-auto-restart") as HTMLButtonElement | null;
  const clock = document.getElementById("auto-restart-clock");
  const dirtyHint = document.getElementById("auto-restart-dirty-hint");
  if (!disconnectedBox || !enabledCb || !backupCb || !saveBtn || !clock || !dirtyHint) return;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  disconnectedBox.classList.toggle("hidden", connected);

  enabledCb.checked = state.autoRestartDraftEnabled;
  backupCb.checked = state.autoRestartDraftBackup;

  const controlsDisabled = !connected || state.busyAction;
  enabledCb.disabled = controlsDisabled;
  backupCb.disabled = controlsDisabled;
  saveBtn.disabled = controlsDisabled;
  clock.classList.toggle("disabled", controlsDisabled);

  dirtyHint.textContent = state.autoRestartDirty ? "Unsaved changes" : "";
  renderAutoRestartClock();
  updateAutoRestartScheduleSummary();
}

export function renderBackupsPanel(): void {
  const usageBadge = document.getElementById("backups-panel-usage-badge");
  const lockHint = document.getElementById("backups-panel-lock-hint");
  const maxInp = document.getElementById("backup-max-backups") as HTMLInputElement | null;
  const saveBtn = document.getElementById("btn-save-max-backups") as HTMLButtonElement | null;
  const dirtyHint = document.getElementById("backup-retention-dirty-hint");
  if (!usageBadge || !lockHint || !maxInp || !saveBtn || !dirtyHint) return;

  const connected = Boolean(state.client && state.connection?.connected && state.connection.auth_ok);
  const count = state.backups.length;
  const max = state.maxBackups > 0 ? state.maxBackups : 2;
  usageBadge.textContent = `${count} of ${max} ${max === 1 ? "backup" : "backups"} used`;

  lockHint.classList.toggle("hidden", !(connected && state.restoreLocked));

  if (!state.maxBackupsDirty) {
    maxInp.value = String(max);
  }
  const controlsDisabled = !connected || state.busyAction;
  maxInp.disabled = controlsDisabled;
  saveBtn.disabled = controlsDisabled;
  dirtyHint.textContent = state.maxBackupsDirty ? "Unsaved changes" : "";

  const listEl = document.getElementById("backups-panel-list");
  if (!listEl) return;

  listEl.innerHTML = "";
  if (!connected) {
    listEl.innerHTML = `<div class="empty-state">Connect to server to view backups.</div>`;
    return;
  }

  if (state.backups.length === 0) {
    listEl.innerHTML = `<div class="empty-state">No backups found.</div>`;
    return;
  }

  const ordered = [...state.backups].sort(
    (a, b) => new Date(b.created_at).getTime() - new Date(a.created_at).getTime(),
  );

  ordered.forEach((item, idx) => {
    const isLatest = idx === 0 || item.is_latest;
    const row = document.createElement("div");
    row.className = `backup-readonly-row${isLatest ? " backup-row-latest" : ""}`;

    const titleLine = document.createElement("div");
    titleLine.className = "backup-title-line";

    const nameEl = document.createElement("span");
    nameEl.className = "backup-filename";
    nameEl.textContent = item.filename;
    titleLine.appendChild(nameEl);

    if (isLatest) {
      const latestBadge = document.createElement("span");
      latestBadge.className = "backup-latest-badge";
      latestBadge.textContent = "Latest";
      titleLine.appendChild(latestBadge);
    }

    const meta = document.createElement("div");
    meta.className = "backup-meta";
    meta.textContent = `Date: ${formatBackupTimestamp(item.created_at)} · Size: ${formatSize(item.size_bytes)} · ${formatChecksumMeta(item.sha256)}`;
    if (item.sha256) meta.title = `SHA-256: ${item.sha256}`;

    row.append(titleLine, meta);
    listEl.appendChild(row);
  });
}

let autoRestartBackupCountdownTimer: number | null = null;
let autoRestartBackupResolver: ((confirmed: boolean) => void) | null = null;

export function closeAutoRestartBackupWarning(confirmed: boolean): void {
  if (autoRestartBackupCountdownTimer !== null) {
    window.clearInterval(autoRestartBackupCountdownTimer);
    autoRestartBackupCountdownTimer = null;
  }
  $("auto-restart-backup-modal").classList.add("hidden");
  if (autoRestartBackupResolver) {
    const resolve = autoRestartBackupResolver;
    autoRestartBackupResolver = null;
    resolve(confirmed);
  }
}

function getCurrentBackupLimitForWarning(): number {
  return state.maxBackups > 0 ? state.maxBackups : 2;
}

export function askAutoRestartBackupConfirmation(): Promise<boolean> {
  if (autoRestartBackupCountdownTimer !== null) {
    window.clearInterval(autoRestartBackupCountdownTimer);
    autoRestartBackupCountdownTimer = null;
  }

  const limit = getCurrentBackupLimitForWarning();
  const warnBody = $("auto-backup-warn-body");
  warnBody.textContent = "";
  const lead = document.createTextNode("Deneb keeps at most ");
  const strong = document.createElement("strong");
  strong.textContent = limit === 1 ? "1 backup" : `${limit} backups`;
  const tail = document.createTextNode(
    limit === 1
      ? " at any time. Enabling this option causes frequent automatic restarts to periodically create new backups, automatically overwriting or deleting the only available backup."
      : ` at any time. Enabling this option causes frequent automatic restarts to periodically create new backups, automatically overwriting or deleting the ${limit} existing backups.`,
  );
  warnBody.append(lead, strong, tail);

  let remaining = 5;
  const confirmBtn = $<HTMLButtonElement>("btn-auto-backup-confirm");
  confirmBtn.disabled = true;
  confirmBtn.textContent = `Confirm (${remaining}s)`;
  $("auto-restart-backup-modal").classList.remove("hidden");

  autoRestartBackupCountdownTimer = window.setInterval(() => {
    remaining -= 1;
    if (remaining <= 0) {
      if (autoRestartBackupCountdownTimer !== null) {
        window.clearInterval(autoRestartBackupCountdownTimer);
        autoRestartBackupCountdownTimer = null;
      }
      confirmBtn.disabled = false;
      confirmBtn.textContent = "Confirm (0s)";
    } else {
      confirmBtn.textContent = `Confirm (${remaining}s)`;
    }
  }, 1000);

  return new Promise((resolve) => {
    autoRestartBackupResolver = resolve;
  });
}

export function renderBackupsList(): void {
  const container = $("backups-list");
  const lockNote = $("backups-modal-lock-note");
  lockNote.classList.toggle("hidden", !state.restoreLocked);

  const usageBadge = $("backups-usage-badge");
  const count = state.backups.length;
  const max = state.maxBackups > 0 ? state.maxBackups : 2;
  usageBadge.textContent = `${count} of ${max} ${max === 1 ? "backup" : "backups"} allowed`;
  renderBackupsPanel();

  container.innerHTML = "";
  if (state.backups.length === 0) {
    container.innerHTML = `<div class="empty-state">No backups available on this server.</div>`;
    return;
  }

  for (const item of state.backups) {
    const row = document.createElement("div");
    row.className = `backup-row${item.is_latest ? " backup-row-latest" : ""}`;

    const info = document.createElement("div");
    info.className = "backup-info";

    const titleLine = document.createElement("div");
    titleLine.className = "backup-title-line";

    const nameEl = document.createElement("span");
    nameEl.className = "backup-filename";
    nameEl.textContent = item.filename;
    titleLine.appendChild(nameEl);

    if (item.is_latest) {
      const latestBadge = document.createElement("span");
      latestBadge.className = "backup-latest-badge";
      latestBadge.textContent = "Latest";
      titleLine.appendChild(latestBadge);
    }

    const meta = document.createElement("div");
    meta.className = "backup-meta";
    meta.textContent = `Date: ${formatBackupTimestamp(item.created_at)} · Size: ${formatSize(item.size_bytes)} · ${formatChecksumMeta(item.sha256)}`;
    if (item.sha256) meta.title = `SHA-256: ${item.sha256}`;

    info.append(titleLine, meta);

    const actions = document.createElement("div");
    actions.className = "backup-actions";

    const btnRestore = document.createElement("button");
    btnRestore.type = "button";
    btnRestore.className = "btn btn-primary btn-sm";
    btnRestore.textContent = "Restore";
    btnRestore.disabled =
      state.busyAction || state.status !== "OFFLINE" || state.restoreLocked;
    btnRestore.onclick = async () => {
      const ok = await askConfirm(
        "Restore backup",
        `This will replace the backed-up items on the server (mods/, plugins/, world/, usercache.json, ops.json, server.properties, whitelist.json) with:\n\n${item.filename}\n\nAfter restoring, the "Restore Backup" button will remain locked until the server is started again.`,
        "Restore now",
        "warning",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        showToast(`Restoring ${item.filename}...`, "info");
        await c.restoreBackup(item.filename);
        state.restoreLocked = true;
        closeBackupsModal();
        await refreshAuxiliaryTabs();
        showToast(
          `Restored backup ${item.filename}. Start the server before restoring again.`,
          "success",
        );
        recordHistory("backup", "Restored backup", item.filename, "warn");
      });
    };

    const btnDelete = document.createElement("button");
    btnDelete.type = "button";
    btnDelete.className = "btn btn-danger btn-sm";
    btnDelete.append(createIcon("backup-delete", "ui-icon-sm"), "Delete");
    btnDelete.disabled = state.busyAction;
    btnDelete.onclick = async () => {
      const ok = await askConfirm(
        "Delete backup",
        `Are you sure you want to permanently delete "${item.filename}"?`,
        "Delete",
        "warning",
      );
      if (!ok) return;

      await runApiAction(async (c) => {
        await c.deleteBackup(item.filename);
        await loadBackupsModalData();
        showToast(`Deleted backup: ${item.filename}`, "info");
        recordHistory("backup", "Deleted backup", item.filename, "warn");
      });
    };

    actions.append(btnRestore, btnDelete);
    row.append(info, actions);
    container.appendChild(row);
  }
}

export async function loadBackupsModalData(): Promise<void> {
  if (!state.client) return;
  try {
    const res = await state.client.listBackups();
    state.backups = res.backups;
    state.restoreLocked = res.restore_locked;
    state.maxBackups = res.max_backups;
    notifyStatusChanged();
    renderBackupsList();
  } catch (e) {
    showToast(`Failed to load backups: ${(e as Error).message}`, "error");
  }
}

export async function openBackupsModal(): Promise<void> {
  if (!state.client) return;
  $("backups-modal").classList.remove("hidden");
  $("backups-list").innerHTML = `<div class="empty-state">Loading backups...</div>`;
  await loadBackupsModalData();
}

export function closeBackupsModal(): void {
  $("backups-modal").classList.add("hidden");
}

export function wireBackupsAndAutoRestartEvents(): void {
  layoutAutoRestartClockNumbers();
  const clock = $("auto-restart-clock");
  let draggingClock = false;

  const updateHourFromPointer = (clientX: number, clientY: number): void => {
    const rect = clock.getBoundingClientRect();
    const dx = clientX - (rect.left + rect.width / 2);
    const dy = clientY - (rect.top + rect.height / 2);
    let angleDeg = (Math.atan2(dx, -dy) * 180) / Math.PI;
    if (angleDeg < 0) angleDeg += 360;
    let hour = Math.round(angleDeg / 30);
    if (hour === 0 || hour > 12) hour = 12;
    setAutoRestartDraftHours(hour);
  };

  clock.addEventListener("pointerdown", (e: PointerEvent) => {
    if (e.button !== 0 || clock.classList.contains("disabled")) return;
    draggingClock = true;
    clock.classList.add("dragging");
    clock.setPointerCapture(e.pointerId);

    const numBtn = (e.target as HTMLElement).closest<HTMLButtonElement>(".clock-number");
    if (numBtn && numBtn.dataset.hour) {
      setAutoRestartDraftHours(Number(numBtn.dataset.hour));
    } else {
      updateHourFromPointer(e.clientX, e.clientY);
    }
  });

  clock.addEventListener("pointermove", (e: PointerEvent) => {
    if (!draggingClock) return;
    updateHourFromPointer(e.clientX, e.clientY);
  });

  const endClockDrag = (e: PointerEvent): void => {
    if (!draggingClock) return;
    draggingClock = false;
    clock.classList.remove("dragging");
    if (clock.hasPointerCapture(e.pointerId)) {
      clock.releasePointerCapture(e.pointerId);
    }
  };
  clock.addEventListener("pointerup", endClockDrag);
  clock.addEventListener("pointercancel", endClockDrag);

  clock.addEventListener("keydown", (e: KeyboardEvent) => {
    if (clock.classList.contains("disabled")) return;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") {
      e.preventDefault();
      setAutoRestartDraftHours((state.autoRestartDraftHours % 12) + 1);
    } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
      e.preventDefault();
      setAutoRestartDraftHours(
        state.autoRestartDraftHours <= 1 ? 12 : state.autoRestartDraftHours - 1,
      );
    }
  });

  $<HTMLInputElement>("auto-restart-enabled").addEventListener("change", (e) => {
    state.autoRestartDraftEnabled = (e.target as HTMLInputElement).checked;
    state.autoRestartDirty = true;
    renderAutoRestartTab();
  });

  const autoBackupCheckbox = $<HTMLInputElement>("auto-restart-backup");
  autoBackupCheckbox.addEventListener("change", async () => {
    if (!autoBackupCheckbox.checked) {
      state.autoRestartDraftBackup = false;
      state.autoRestartDirty = true;
      renderAutoRestartTab();
      return;
    }
    // Revert immediately until user finishes the mandatory 5s warning confirmation
    autoBackupCheckbox.checked = false;
    const confirmed = await askAutoRestartBackupConfirmation();
    if (confirmed) {
      autoBackupCheckbox.checked = true;
      state.autoRestartDraftBackup = true;
      state.autoRestartDirty = true;
      renderAutoRestartTab();
    }
  });

  $("btn-auto-backup-cancel").addEventListener("click", () =>
    closeAutoRestartBackupWarning(false),
  );
  $("btn-auto-backup-confirm").addEventListener("click", () =>
    closeAutoRestartBackupWarning(true),
  );

  $("btn-save-auto-restart").addEventListener("click", async () => {
    await runApiAction(async (c) => {
      const base = state.daemonConfig ?? (await c.getDaemonConfig());
      const intervalMinutes = state.autoRestartDraftHours * 60;
      const updated = await c.saveDaemonConfig({
        memory: base.memory,
        data_dir: base.data_dir,
        backups_dir: base.backups_dir,
        java_8_bin: base.java_8_bin,
        java_16_bin: base.java_16_bin,
        java_17_bin: base.java_17_bin,
        java_21_bin: base.java_21_bin,
        java_25_bin: base.java_25_bin,
        ftp_user: base.ftp_user,
        max_backups: base.max_backups,
        auto_restart_enabled: state.autoRestartDraftEnabled,
        auto_restart_interval_minutes: intervalMinutes,
        auto_restart_backup: state.autoRestartDraftBackup,
      });
      state.daemonConfig = updated;
      state.autoRestartEnabled = updated.auto_restart_enabled;
      state.autoRestartIntervalMinutes = updated.auto_restart_interval_minutes;
      state.autoRestartBackup = updated.auto_restart_backup;
      state.autoRestartDraftEnabled = updated.auto_restart_enabled;
      state.autoRestartDraftHours = minutesToClockHours(updated.auto_restart_interval_minutes);
      state.autoRestartDraftBackup = updated.auto_restart_backup;
      state.autoRestartDirty = false;
      const status = await c.getStatus();
      state.nextAutoRestartAt = status.next_auto_restart_at;
      notifyStatusChanged();
      showToast(
        updated.auto_restart_enabled
          ? `Auto-Restart saved (every ${minutesToClockHours(updated.auto_restart_interval_minutes)}h)`
          : "Auto-Restart saved (disabled)",
        "success",
      );
      recordHistory(
        "config",
        "Updated Auto-Restart",
        updated.auto_restart_enabled
          ? `Enabled every ${minutesToClockHours(updated.auto_restart_interval_minutes)}h (backup: ${updated.auto_restart_backup ? "yes" : "no"})`
          : "Disabled",
        "success",
      );
    });
  });

  // Backup Retention Limit Form
  $<HTMLInputElement>("backup-max-backups").addEventListener("input", () => {
    state.maxBackupsDirty = true;
    renderBackupsPanel();
  });

  $("backup-retention-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    if (!state.client) {
      showToast("Not connected to deneb-daemon", "error");
      return;
    }

    const maxBackupsRaw = Number($<HTMLInputElement>("backup-max-backups").value);
    if (!Number.isInteger(maxBackupsRaw) || maxBackupsRaw < 1 || maxBackupsRaw > 50) {
      showToast("Max backups must be an integer between 1 and 50.", "error");
      return;
    }

    let surplus = 0;
    try {
      const currentBackups = await state.client.listBackups();
      state.backups = currentBackups.backups;
      state.maxBackups = currentBackups.max_backups;
      surplus = currentBackups.backups.length - maxBackupsRaw;
    } catch (err) {
      showToast(`Failed to check existing backups: ${(err as Error).message}`, "error");
      return;
    }

    if (surplus > 0) {
      const ok = await askConfirm(
        "Reduce backup retention limit",
        `There are currently ${state.backups.length} stored backups and you are lowering the limit to ${maxBackupsRaw}.\n\nSaving will immediately and permanently delete the ${surplus} oldest ${surplus === 1 ? "backup" : "backups"}. Do you want to continue?`,
        `Delete ${surplus} and save`,
        "warning",
      );
      if (!ok) return;
    }

    await runApiAction(async (c) => {
      const base = state.daemonConfig ?? (await c.getDaemonConfig());
      const updated = await c.saveDaemonConfig({
        memory: base.memory,
        data_dir: base.data_dir,
        backups_dir: base.backups_dir,
        java_8_bin: base.java_8_bin,
        java_16_bin: base.java_16_bin,
        java_17_bin: base.java_17_bin,
        java_21_bin: base.java_21_bin,
        java_25_bin: base.java_25_bin,
        ftp_user: base.ftp_user,
        max_backups: maxBackupsRaw,
      });
      state.daemonConfig = updated;
      state.maxBackups = updated.max_backups;
      state.maxBackupsDirty = false;
      const refreshed = await c.listBackups();
      state.backups = refreshed.backups;
      state.restoreLocked = refreshed.restore_locked;
      renderBackupsList();
      notifyStatusChanged();
      showToast(
        surplus > 0
          ? `Max backups saved (${updated.max_backups}) and deleted ${surplus} surplus ${surplus === 1 ? "backup" : "backups"}.`
          : `Max backups saved (${updated.max_backups})`,
        "success",
      );
      recordHistory(
        "backup",
        "Updated backup retention",
        surplus > 0
          ? `max_backups = ${updated.max_backups} (deleted ${surplus} oldest)`
          : `max_backups = ${updated.max_backups}`,
        "info",
      );
    });
  });

  // Backup action buttons
  $("btn-stop-backup").addEventListener("click", async () => {
    const max = state.maxBackups > 0 ? state.maxBackups : 2;
    const retainText =
      max === 1
        ? "at most 1 backup will be kept"
        : `at most the ${max} most recent backups will be kept`;
    const diskWarn = getBackupDiskWarning();
    const baseMsg =
      state.status === "OFFLINE"
        ? `A .tar.gz backup will be created while the server is stopped (${retainText}).`
        : `Deneb will run save-all and stop, and once Java stops completely, it will create a .tar.gz backup (${retainText}).`;
    const ok = await askConfirm(
      "Stop - Backup",
      diskWarn ? `${baseMsg}${diskWarn}` : baseMsg,
      "Stop & Backup",
      diskWarn ? "warning" : "default",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      showToast("Stopping server and creating backup...", "info");
      const res = await c.stopServerWithBackup();
      const refreshed = await c.listBackups();
      state.backups = refreshed.backups;
      state.restoreLocked = refreshed.restore_locked;
      renderBackupsPanel();
      recordHistory("backup", "Stop - Backup", `Created ${res.backup.filename}`, "success");
      showToast(`Backup created: ${res.backup.filename}`, "success");
    });
  });

  $("btn-restart-backup").addEventListener("click", async () => {
    const max = state.maxBackups > 0 ? state.maxBackups : 2;
    const retainText =
      max === 1 ? "keeping at most 1 backup" : `keeping at most ${max} backups`;
    const diskWarn = getBackupDiskWarning();
    const baseMsg = `The server will stop cleanly, create a .tar.gz backup (${retainText}), and automatically start Minecraft again when finished.`;
    const ok = await askConfirm(
      "Restart - Backup",
      diskWarn ? `${baseMsg}${diskWarn}` : baseMsg,
      "Restart with Backup",
      diskWarn ? "warning" : "default",
    );
    if (!ok) return;
    await runApiAction(async (c) => {
      showToast("Stopping, backing up, and restarting server...", "info");
      const res = await c.restartServerWithBackup();
      const refreshed = await c.listBackups();
      state.backups = refreshed.backups;
      state.restoreLocked = refreshed.restore_locked;
      renderBackupsPanel();
      recordHistory("backup", "Restart - Backup", `Created ${res.backup.filename}`, "success");
      showToast(`Backup ${res.backup.filename} ready. Starting server...`, "success");
    });
  });

  $("btn-restore-backup").addEventListener("click", () => void openBackupsModal());
  $("btn-close-backups").addEventListener("click", closeBackupsModal);
  $("btn-cancel-backups").addEventListener("click", closeBackupsModal);
  $("btn-refresh-backups").addEventListener("click", () => void loadBackupsModalData());
}
