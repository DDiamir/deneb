<p align="center">
	<img src="icon.png" alt="Deneb" width="150" />
</p>

# Deneb

**Deneb** is a fast, lightweight, native Linux control panel for managing **Minecraft Java Edition (Fabric 1.14+)** servers remotely over your **local network (LAN)** or **private VPN**.

---

## 1. Overview and Architecture (Two-Machine Model)

Deneb cleanly separates server execution from the graphical interface using a minimalist client-server design over **HTTP REST + WebSocket**:

```text
┌─────────────────────────────────────┐     HTTP REST + WebSocket (:8765, :8766…)     ┌─────────────────────────────────────┐
│   Client PC (Linux Desktop)         │ ◄───────────────────────────────────────────► │   Server PC (Linux + systemd)       │
│                                     │      Automatic dual connection (800 ms)       │                                     │
│   deneb-ui (Tauri v2 + TypeScript)  │      • Primary: LAN (192.168.1.100)           │   deneb-daemon (Rust / Axum)        │
│   • Server profile switcher         │      • Secondary: VPN (100.64.0.10)           │   • Native Java subprocess (nogui)  │
│   • Live console & telemetry        │                                               │   • Auto Temurin JRE 8 / 17 / 21    │
│   • Players, Mods & Properties      │                                               │   • Isolated instances (~/deneb…)   │
│   • Fabric updater & FTP Mode       │                                               │   • On-demand vsftpd                │
│   • FileZilla for file transfers    │                                               │                                     │
└─────────────────────────────────────┘                                               └─────────────────────────────────────┘
```

- **Server PC (Linux with `systemd`):** Runs `deneb-daemon` in the background as a user `systemd` service. It manages the Minecraft server directly as a child process (`stdin` / `stdout` / `stderr`), without requiring `sudo` for daily operation or colliding with other existing Minecraft folders. It performs clean shutdowns (`save-all` → `stop`) and keeps an in-memory circular history of 500 console lines.
  - **Automatic per-instance isolation:** Host anything from a single server to multiple independent instances on the same machine without mixing worlds, mods, or configurations:
    - **Instance 1 (primary):** `~/deneb/server`, `~/deneb/backups`, and port `8765`.
    - **Additional instances:** `~/deneb_2/server`, `~/deneb_2/backups` (port `8766`), `~/deneb_3/server`, `~/deneb_3/backups` (port `8767`), and so on.
- **Client PC (Linux Desktop):** Runs the native `deneb-ui` application (built with **Tauri v2** and a lightweight TypeScript/Vite frontend) to manage one or multiple servers — both across separate machines and across multiple instances on the same Server PC — via a profile switcher in the top bar without opening SSH terminals.

### Key Features

- **Multi-server and multi-instance support:** Manage multiple servers (across different machines or several isolated instances on the same Server PC) and switch between them instantly from the profile selector in the `deneb-ui` top bar.
- **Dynamic, auto-tuned RAM:** Launches Java with `-Xms2G -Xmx<limit>` (without `-XX:+AlwaysPreTouch` so unused memory is not pre-allocated while idle) and defaults to a safe limit equal to ~70% of the server's physical RAM.
- **Automatic Java 8 / Java 17 / Java 21 selection (Minecraft Fabric 1.14+):** Detects the Minecraft version from the installed Fabric JAR and automatically picks **Eclipse Temurin 8** (`1.14` – `1.16.5`), **Eclipse Temurin 17** (`1.17` – `1.20.4`), or **Eclipse Temurin 21** (`1.20.5+`), adjusting JVM flags to guarantee full compatibility on every version.
- **Live console and telemetry:** WebSocket log streaming with level-based highlighting (`INFO`, `WARN`, `ERROR`), command history (`↑`/`↓`), and metrics every 2 seconds (host CPU, total/used host RAM, exact Java process RSS RAM, and uptime).
- **Complete UI-driven management:** Official **Fabric** installer and updater from `meta.fabricmc.net`, alphabetically sorted `.jar` mod management (`Enable` / `Disable`, with files transferred safely via FTP Maintenance Mode), `server.properties` editor (preserving comments), and player management (`Online Players` with live search, `Whitelist`, `Operators`, `Kick`).
- **Power and backup controls (configurable `max_backups` retention, default `2`):** Clean top bar with the **3 server power controls** (**Start**, **Stop**, **Restart**) plus **Maintenance Mode (FTP)** access, and a unified **Backup & Auto-Restart** tab with **Stop - Backup**, **Restart - Backup**, **Restore Backup**, and the **Max backups** retention setting. Every backup runs while the server is completely stopped (`OFFLINE`) using the format `Backup_<Day>_<EnglishMonth>_<Year>_<HH-MM>.tar.gz` inside `~/deneb/backups`, archiving only `mods/`, `world/`, `usercache.json`, `ops.json`, `server.properties`, and `whitelist.json`, and keeping **at most `max_backups` archives** (default `2`, configurable from `1` to `50` in **Backup & Auto-Restart**; lowering the limit when surplus backups exist prompts for confirmation and prunes the oldest ones immediately). After restoring a backup, further restores remain locked until the server is started and running again to prevent redundant restores without activity.
- **Automatic dual connection (LAN + VPN):** Lets you configure a primary endpoint (local network) and an optional secondary endpoint (VPN such as Tailscale or a domain). On startup, the app probes both in parallel with an **800 ms** timeout and connects to whichever responds first.
- **Per-instance scheduled auto-restart:** Built into the **Backup & Auto-Restart** tab with an **interactive analog clock (`1`–`12` hours)** to schedule periodic restarts (by clicking or dragging the dial). By default, it restarts without creating a backup; optionally, **"Create backup before each automatic restart"** can be enabled (after a mandatory 5-second countdown warning explaining the configured retention limit). It runs only while the server is `ONLINE`, shows a countdown indicator in the top bar, broadcasts progressive in-game chat warnings (`1 min`, `30s`, `15s`, and `5, 4, 3, 2, 1s`), runs `save-all`, and cleanly restarts Java without colliding with manual actions or Maintenance Mode.
- **Maintenance Mode (FTP):** Safely stops only the selected instance's Java process (`save-all` → `stop`), waits for a clean exit, and temporarily starts `vsftpd` so you can transfer full worlds, datapacks, or heavy modpacks with **FileZilla** (`deneb/server`, `deneb_2/server`, etc.); when finished, it stops FTP and starts Minecraft again automatically.
