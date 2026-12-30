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
│   deneb-ui (Tauri v2 + TypeScript)  │      • Primary: LAN (192.168.1.20)            │   deneb-daemon (Rust / Axum)        │
│   • Server profile switcher         │      • Secondary: VPN (100.64.0.20)           │   • Native Java subprocess (nogui)  │
│   • Live console & telemetry        │                                               │   • On-demand Temurin 8/16/17/21/25 │
│   • Players, Mods & Properties      │                                               │   • Isolated instances (~/deneb…)   │
│   • Fabric updater & FTP Mode       │                                               │   • On-demand vsftpd                │
│   • FileZilla for file transfers    │                                               │                                     │
└─────────────────────────────────────┘                                               └─────────────────────────────────────┘
```

- **Server PC (Linux with `systemd`):** Runs `deneb-daemon` in the background as a user `systemd` service. It manages the Minecraft server directly as a child process (`stdin` / `stdout` / `stderr`), without requiring `sudo` for daily operation or colliding with other existing Minecraft folders. It performs clean shutdowns (`save-all` → `stop`) and keeps an in-memory circular history of 500 console lines.
  - **Automatic per-instance isolation:** Host anything from a single server to multiple independent instances on the same machine without mixing worlds, mods, or configurations:
    - **Instance 1 (primary):** `~/deneb/server`, `~/deneb/backups`, and port `8765`.
    - **Additional instances:** `~/deneb_2/server`, `~/deneb_2/backups` (port `8766`), `~/deneb_3/server`, `~/deneb_3/backups` (port `8767`), and so on.
- **Client PC (Linux Desktop):** Runs the native `deneb-ui` application (built with **Tauri v2** and a lightweight TypeScript/Vite frontend) using a two-level layout: a global sidebar for switching across servers and isolated instances, opening **Settings**, or clicking **Add Server** (**New Instance (Same Server PC)** with safe defaults and collapsible advanced options, or **External Server PC**), paired with per-instance tabs (`Overview`, `Console`, `Players`, `Addons`, `Config`, `Server Software`, `Backup & Auto-Restart`, and client-side `History`).

### Key Features

- **Multi-server and multi-instance support:** Manage multiple servers across separate machines or host several isolated instances on the same Server PC, switch between them instantly from the `deneb-ui` global sidebar, and provision extra isolated instances directly from **Add Server** in `deneb-ui` (or via `--new-instance` in `deploy.sh` / `setup-server.sh`).
- **Dynamic, auto-tuned RAM:** Launches Java with `-Xms2G -Xmx<limit>` (without `-XX:+AlwaysPreTouch` so unused memory is not pre-allocated while idle) and defaults to a safe limit equal to ~70% of the server's physical RAM.
- **On-demand Java 8 / 16 / 17 / 21 / 25 management (Minecraft `1.0` – `26.1+`):** Detects the Minecraft version from the installed Fabric JAR (including the new `26.1+` format without the `1.` prefix) and automatically selects **Eclipse Temurin 8** (`1.0` – `1.16.5`), **16** (`1.17` – `1.17.1`), **17** (`1.18` – `1.20.4`), **21** (`1.20.5` – `1.21.11`), or **25** (`26.1+`), filtering JVM flags per HotSpot release. Runtimes can be installed or removed on demand without `sudo` from **Settings → Server (Daemon) → Java Runtimes** (stored under `~/.local/share/deneb/java/`, prioritizing JRE with automatic JDK fallback and respecting any existing `/opt/temurin-*` paths).
- **Instance Overview, live console, and activity history:** One-click **Copy Address** (`host:port`), compact persistent network diagnostics (active route such as `LAN` / `Tailscale` and live RTT from endpoint probe, ticket exchange, and periodic WebSocket ping/pong, distinguishing network vs. daemon vs. auth errors), key metrics with compact progress bars (Java RAM vs. allocated, CPU, uptime, online players), storage indicators (active instance folder size with last scan freshness and Server PC disk usage with `>= 80%` amber / `>= 90%` critical alerts), and a collapsible **World Controls** drawer (time, weather, and common gamerules via console commands). The **Console** tab adds client-side `INFO` / `WARN` / `ERROR` level toggles, **Hide Console Noise**, text/regex (`/pattern/`) filtering, and a compact quick announcement bar (`say` / `tellraw`) reusing the existing command channel. The **History** tab provides a locally persisted, filterable client-side activity log with **JSON / CSV** export (daemon-side audit logging is not currently exposed).
- **Complete UI-driven management:** Dedicated **Server Software** tab to install, switch, or cleanly uninstall **Vanilla** (Mojang `version_manifest_v2.json`), **Paper** (PaperMC Fill v3 API with SHA-256 check), **Fabric** (`1.14+`, `meta.fabricmc.net`), **Forge** (classic JAR & modern `1.17+` `@unix_args.txt`), and **NeoForge** (`1.20.2+`, `@unix_args.txt`) with conditional engine selection per Minecraft version and live `--installServer` console streaming, a dedicated **Addons** tab with alphabetically sorted **Mods** (`mods/`), **Plugins** (`plugins/`), and **Datapacks** (`world/datapacks`) in safe **disable-only** mode (with enabling, uploading, and file removal handled via FTP Maintenance Mode), a dedicated **Config** tab with the `server.properties` editor (preserving comments) and **MOTD Builder & Preview**, and player management (`Online Players` with live search, `Whitelist`, `Operators`, `Kick`).
- **Power and backup controls (configurable `max_backups` retention, default `2`):** Clean control strip separating **Power** (**Start**, **Stop**, **Restart**) from **Transfer** (**Maintenance Mode (FTP)** / **Close Maintenance Mode (FTP)**), and a unified **Backup & Auto-Restart** tab with **Stop - Backup**, **Restart - Backup**, **Restore Backup**, the **Max backups** retention setting, and a read-only **Existing Backups** list. Every backup runs while the server is completely stopped (`OFFLINE`) using the format `Backup_<Day>_<EnglishMonth>_<Year>_<HH-MM>.tar.gz` (adding incremental suffixes `_2`, `_3`, … if multiple backups occur within the same minute) inside `~/deneb/backups`, writes an accompanying `.sha256` checksum sidecar (cleaned up automatically on retention pruning or deletion), archives only `mods/`, `plugins/`, `world/`, `usercache.json`, `ops.json`, `server.properties`, and `whitelist.json`, and keeps **at most `max_backups` archives** (default `2`, configurable from `1` to `50` in **Backup & Auto-Restart**; lowering the limit when surplus backups exist prompts for confirmation and prunes the oldest ones immediately). Restores verify the `.sha256` sidecar when present (legacy backups without a sidecar remain supported with a warning), run a full dry-run decompression check, extract first into a temporary staging directory inside `data_dir`, and swap with rollback only after full extraction succeeds, leaving the previous state untouched on failure. Before creating a backup, the UI warns if host disk usage is high or free space is lower than the instance size. After restoring a backup, further restores remain locked until the server is started and running again to prevent redundant restores without activity.
- **Automatic dual connection (LAN + VPN):** Lets you configure a primary endpoint (local network) and an optional secondary endpoint (VPN such as Tailscale or a domain). On startup, the app probes both in parallel with an **800 ms** timeout and connects to whichever responds first.
- **Per-instance scheduled auto-restart:** Built into the **Backup & Auto-Restart** tab with an **interactive analog clock (`1`–`12` hours)** to schedule periodic restarts (by clicking or dragging the dial). By default, it restarts without creating a backup; optionally, **"Create backup before each automatic restart"** can be enabled (after a mandatory 5-second countdown warning explaining the configured retention limit). It runs only while the server is `ONLINE`, shows a countdown indicator in the top bar, broadcasts progressive in-game chat warnings (`1 min`, `30s`, `15s`, and `5, 4, 3, 2, 1s`), runs `save-all`, and cleanly restarts Java without colliding with manual actions or Maintenance Mode.
- **Maintenance Mode (FTP):** Safely stops only the selected instance's Java process (`save-all` → `stop`), waits for a clean exit, and temporarily starts `vsftpd` so you can transfer full worlds, datapacks, or heavy modpacks with **FileZilla** (`deneb/server`, `deneb_2/server`, etc.); when finished, it stops FTP and leaves the server `OFFLINE` until you manually click **Start**.

### Screenshots

| Overview | Live Console |
| :---: | :---: |
| ![Deneb Overview](docs/screenshots/overview.png) | ![Deneb Live Console](docs/screenshots/console.png) |
| Global instance sidebar, separated **Power** / **Transfer** strip, telemetry cards, **Instance Summary**, and collapsible **World Controls**. | Live pure-black console with text/regex filtering, `INFO`/`WARN`/`ERROR` toggles, **Hide Console Noise**, **Autoscroll**, quick in-game announcements, and command input. |

| Backup & Auto-Restart | Activity History |
| :---: | :---: |
| ![Deneb Backup and Auto-Restart](docs/screenshots/backup-auto-restart.png) | ![Deneb Activity History](docs/screenshots/history.png) |
| Interactive `1`–`12h` analog auto-restart dial, backup actions, **Max backups** retention limit, and **Existing Backups** list. | Locally persisted client-side activity log with text/category filters, event counter, and **Export JSON** / **Export CSV**. |

---

## 2. Requirements

### 2.1. Network & Passwordless SSH Prerequisites (Read First)

Before installing anything, make sure you know your **Server PC's exact Local Area Network (LAN) IP address**. Ideally, configure a static LAN IP or DHCP reservation on your router so that the address never changes after a reboot.

On the **Server PC**, check your IPv4 address with either command:

```bash
hostname -I
# or
ip -4 addr show
```

- **Private Mesh VPN (Optional):** A VPN (such as **Tailscale**, **WireGuard**, or **ZeroTier**) is completely optional and only required if you want to manage or play on your server from outside your home/local network. If you only use Deneb on your LAN, you can leave the secondary VPN field empty.
- **Reference IP Addresses Used in This Guide:** Throughout the commands and examples below, we use:
  - **Server Local IP (LAN):** `192.168.1.20`
  - **Server Private VPN IP (Optional):** `100.64.0.20`

Replace `<server-user>`, `192.168.1.20`, and `100.64.0.20` with your own Linux username and IP addresses.

#### Enable SSH & Configure Passwordless SSH Keys

`deploy/deploy.sh` connects to the Server PC multiple times over SSH and SCP. Setting up key-based authentication avoids repeated password prompts and ensures reliable automated deployment:

1. **On the Server PC**, make sure the OpenSSH server daemon is installed and running:

   ```bash
   # Debian / Ubuntu / Linux Mint
   sudo systemctl enable --now ssh

   # Arch Linux / CachyOS / EndeavourOS / Fedora
   sudo systemctl enable --now sshd
   ```

2. **On the Client PC**, generate an `ed25519` SSH key pair (if you do not already have `~/.ssh/id_ed25519.pub`) and copy it to the Server PC:

   ```bash
   ssh-keygen -t ed25519 -C "deneb-client"
   ssh-copy-id <server-user>@192.168.1.20
   ```

3. **Test passwordless SSH login** from the Client PC:

   ```bash
   ssh <server-user>@192.168.1.20 "echo SSH OK"
   ```

   If `SSH OK` prints without asking for your account password, you are ready to deploy.

### 2.2. Server PC Requirements (`deneb-daemon`)

You do **not** need to manually install Java (`Eclipse Temurin 8/16/17/21/25`), download Fabric server JARs, or install Rust on the Server PC by default:

- Eclipse Temurin runtimes (`8`, `16`, `17`, `21`, `25`) are installed on demand without `sudo` directly from `deneb-ui` under **Settings → Server (Daemon) → Java Runtimes** (stored in `~/.local/share/deneb/java/temurin-<major>-jre`, respecting any existing `/opt/temurin-*` installation). If you prefer preinstalling all runtimes during deployment, pass `--install-java` to `deploy/deploy.sh` or `deploy/setup-server.sh`.
- By default, `deneb-daemon` is compiled on the Client PC and transferred to the Server PC over SCP. *(You only need Rust/`cargo` on the Server PC if you explicitly pass `--remote-build`—useful when your Client PC and Server PC run different distributions with incompatible `glibc` versions.)*
- Fabric server JARs are downloaded and updated directly from the `deneb-ui` **Fabric Versions** tab.

The Server PC (`x86_64` or `aarch64` Linux with `systemd` and `loginctl` user lingering support) only needs standard utilities plus `openssh`, `vsftpd` (for optional FTP Maintenance Mode), and `sudo`:

- **Debian / Ubuntu / Linux Mint:**

  ```bash
  sudo apt update && sudo apt install -y curl tar openssh-server vsftpd sudo systemd
  ```

- **Arch Linux / CachyOS / EndeavourOS:**

  ```bash
  sudo pacman -S --needed curl tar openssh vsftpd sudo systemd
  ```

- **Fedora / RHEL / AlmaLinux:**

  ```bash
  sudo dnf install -y curl tar openssh-server vsftpd sudo systemd
  ```

> **Note:** After installing `vsftpd`, keep it disabled at boot (`sudo systemctl disable --now vsftpd`). Deneb starts and stops `vsftpd` on demand only when Maintenance Mode is enabled.

### 2.3. Client PC Requirements (`deneb-ui` + Compilation Toolchain)

The Client PC (Linux Desktop on X11 or Wayland) builds `deneb-daemon` (unless using `--remote-build`) and compiles/runs the native Tauri v2 `deneb-ui` desktop app. Install the WebKitGTK 4.1 / Tauri system libraries, C build tools, `openssh`, optional `desktop-file-utils`, and optional **FileZilla** (for transferring worlds or modpacks during FTP Maintenance Mode):

- **Debian / Ubuntu / Linux Mint:**

  ```bash
  sudo apt update && sudo apt install -y \
    build-essential curl wget file pkg-config openssh-client \
    libwebkit2gtk-4.1-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev \
    desktop-file-utils filezilla
  ```

- **Arch Linux / CachyOS / EndeavourOS:**

  ```bash
  sudo pacman -S --needed \
    base-devel curl wget file pkgconf openssh \
    webkit2gtk-4.1 openssl libappindicator-gtk3 librsvg \
    desktop-file-utils filezilla
  ```

- **Fedora:**

  ```bash
  sudo dnf install -y \
    @development-tools curl wget file pkgconf-pkg-config openssh-clients \
    webkit2gtk4.1-devel openssl-devel libappindicator-gtk3-devel librsvg2-devel \
    desktop-file-utils filezilla
  ```

You also need **Rust (`rustup`)** and **Node.js (v20+) + `npm`** on the Client PC:

1. **Install Rust via `rustup`** (if not already installed):

   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   source "$HOME/.cargo/env"
   ```

2. **Install Node.js 20+ and `npm`:**

   ```bash
   # Debian / Ubuntu (NodeSource 22 LTS) or use your distro/nvm package
   curl -fsSL https://deb.nodesource.com/setup_22.x | sudo -E bash - && sudo apt install -y nodejs

   # Arch Linux / CachyOS / EndeavourOS
   sudo pacman -S --needed nodejs npm

   # Fedora
   sudo dnf install -y nodejs npm
   ```

   Verify both toolchains are available:

   ```bash
   rustc --version && cargo --version && node --version && npm --version
   ```

---

## 3. Step-by-Step Installation & Deployment

### Step 1: Clone the Repository on Your Client PC

Clone Deneb onto your **Client PC** and enter the project directory:

```bash
git clone https://github.com/DDiamir/deneb.git
cd deneb
```

*(Or via SSH if you prefer: `git clone git@github.com:DDiamir/deneb.git && cd deneb`.)*

### Step 2: Deploy `deneb-daemon` to the Server PC

Run the remote deployment script from the repository root on your **Client PC**:

```bash
./deploy/deploy.sh <server-user>@192.168.1.20
```

> **Cross-distro `glibc` tip:** By default, `deploy.sh` compiles remotely if `cargo` exists on the Server PC, or builds locally on the Client PC and transfers the binary via SCP. If your Client PC has a newer `glibc` than your Server PC (for example, deploying from Arch/CachyOS/Fedora to Debian Stable/Ubuntu LTS) and the daemon fails to start due to `GLIBC_2.xx not found`, install Rust (`rustup`) on the Server PC or re-run with:
>
> ```bash
> ./deploy/deploy.sh <server-user>@192.168.1.20 --remote-build
> ```

#### What `deploy.sh` Provisions Automatically on the Server PC

1. **Java Runtimes (On-Demand):** Skips bulk Java downloads by default so deployment stays fast and `sudo`-free; install only the Eclipse Temurin versions you need (`8`, `16`, `17`, `21`, `25`) from **Settings → Server (Daemon) → Java Runtimes** (or pass `--install-java` to preinstall them into `~/.local/share/deneb/java/`). Existing `/opt/temurin-*` installations are respected automatically.
2. **Daemon Binary:** Installs or atomically replaces `~/deneb-daemon/deneb-daemon` (mode `0755`) without stopping existing daemon instances.
3. **Configuration File (`0600`):** Creates `~/.config/deneb-daemon/config.toml` if it does not exist, binds to `0.0.0.0:8765`, generates a random 48-hex-character `auth_token`, sets `data_dir = "$HOME/deneb/server"` and `backups_dir = "$HOME/deneb/backups"`, and calculates a default JVM RAM limit (`memory`) equal to ~70% of physical RAM (minimum `2048M`).
4. **Directories:** Creates `~/deneb/server`, `~/deneb/server/mods`, and `~/deneb/backups`.
5. **User `systemd` Service & Linger:** Writes `~/.config/systemd/user/deneb-daemon.service`, runs `systemctl --user daemon-reload`, enables and restarts `deneb-daemon.service`, and runs `loginctl enable-linger "$USER"` so the service stays running after you log out of SSH.
6. **Health Verification & Credentials Output:** Polls `http://127.0.0.1:8765/api/health` and prints the daemon URL (`http://192.168.1.20:8765`) and your `auth_token`. **Copy this `auth_token` for Step 4.**

> **Local Server-Side Setup (`setup-server.sh`):** If you cloned the repository directly onto the **Server PC** itself (requires Rust/`cargo` installed locally), you can run `./deploy/setup-server.sh` instead. It compiles `deneb-daemon` locally, configures `/etc/vsftpd.conf` and `/etc/sudoers.d/deneb-ftp`, and starts the `systemd` user service (pass `--install-java` if you want to preinstall Temurin `8/16/17/21/25` without `sudo`).

#### Firewall & Optional `vsftpd` / `sudoers` Configuration for Maintenance Mode (FTP)

- **Firewall:** Allow incoming TCP traffic on port `8765` (plus Minecraft game port `25565/tcp` and FTP port `21/tcp` if using Maintenance Mode) on the Server PC—for example with `ufw`:

  ```bash
  sudo ufw allow 8765/tcp
  sudo ufw allow 25565/tcp
  sudo ufw allow 21/tcp   # only needed for FTP Maintenance Mode
  ```

- **Passwordless `vsftpd` control (`/etc/sudoers.d/deneb-ftp`):** `deploy.sh` checks whether `vsftpd` is installed and automatically offers to create `/etc/sudoers.d/deneb-ftp` (`0440`) if missing. To configure `vsftpd` (`local_root=/home/<server-user>`) and the minimal `sudoers` rule manually on the **Server PC** (works cleanly across `bash`, `zsh`, and `fish`):

  ```bash
  # 1. Configure /etc/vsftpd.conf (use /etc/vsftpd/vsftpd.conf on Fedora)
  printf '%s\n' \
    'listen=YES' \
    'listen_ipv6=NO' \
    'anonymous_enable=NO' \
    'local_enable=YES' \
    'write_enable=YES' \
    'local_umask=022' \
    'chroot_local_user=YES' \
    'allow_writeable_chroot=YES' \
    "local_root=/home/<server-user>" \
    | sudo tee /etc/vsftpd.conf >/dev/null

  sudo systemctl disable --now vsftpd

  # 2. Add minimal NOPASSWD rule restricted solely to start/stop vsftpd
  printf '%s\n' \
    '<server-user> ALL=(root) NOPASSWD: /usr/bin/systemctl start vsftpd, /usr/bin/systemctl stop vsftpd' \
    | sudo tee /etc/sudoers.d/deneb-ftp >/dev/null
  sudo chmod 0440 /etc/sudoers.d/deneb-ftp
  sudo visudo -cf /etc/sudoers.d/deneb-ftp
  ```

  Setting `local_root=/home/<server-user>` lets FileZilla browse all instances (`deneb/server`, `deneb_2/server`, etc.) cleanly without editing `vsftpd.conf` whenever you add another server instance.

### Step 3: Build and Install `deneb-ui` on the Client PC

On your **Client PC**, install frontend dependencies, compile the native Tauri v2 release binary, install the binary, icon, and `.desktop` launcher into `~/.local/`, and clean up temporary build artifacts:

1. **Build the native release binary:**

   ```bash
   cd deneb-ui
   npm install
   npm run tauri build -- --no-bundle
   ```

   - `npm install` downloads the frontend dependencies into `deneb-ui/node_modules/`.
   - `npm run tauri build -- --no-bundle` compiles the frontend and Rust backend while skipping `.deb`, `.rpm`, and `.AppImage` installer packaging, producing only the standalone Linux binary at `src-tauri/target/release/deneb-ui`.

2. **Install the binary, application icon, and desktop entry (`bash`, `zsh`, and `fish` compatible):**

   ```bash
   mkdir -p ~/.local/bin ~/.local/share/icons/hicolor/128x128/apps ~/.local/share/applications

   install -m 755 src-tauri/target/release/deneb-ui ~/.local/bin/deneb-ui
   install -m 644 src-tauri/icons/128x128.png ~/.local/share/icons/hicolor/128x128/apps/deneb.png

   printf '%s\n' \
     '[Desktop Entry]' \
     'Type=Application' \
     'Name=Deneb' \
     'Comment=Remote control panel for Minecraft Fabric servers' \
     "Exec=$HOME/.local/bin/deneb-ui" \
     "Icon=$HOME/.local/share/icons/hicolor/128x128/apps/deneb.png" \
     'Terminal=false' \
     'Categories=Utility;Network;Game;' \
     'StartupWMClass=deneb-ui' \
     > ~/.local/share/applications/deneb.desktop

   update-desktop-database ~/.local/share/applications 2>/dev/null || true
   ```

   - `mkdir -p ...` ensures the target user directories under `~/.local/` exist.
   - `install -m 755` copies the compiled executable to `~/.local/bin/deneb-ui` with execute permissions (`0755`).
   - `install -m 644` copies the application icon to `~/.local/share/icons/hicolor/128x128/apps/deneb.png`.
   - The `printf` block creates the desktop launcher at `~/.local/share/applications/deneb.desktop` without relying on shell-specific heredocs (keeping it compatible with `bash`, `zsh`, and `fish`).
   - `update-desktop-database` refreshes your desktop environment's application menu cache (ignored gracefully if `desktop-file-utils` is not installed).

   *(Make sure `~/.local/bin` is in your `$PATH` if you want to launch `deneb-ui` directly from a terminal.)*

3. **Clean up temporary frontend/Rust build directories** inside `deneb-ui/`:

   ```bash
   rm -rf dist src-tauri/target src-tauri/gen node_modules
   cd ..
   ```

   Once the binary, icon, and `.desktop` entry have been copied into `~/.local/`, the temporary `dist`, `src-tauri/target`, `src-tauri/gen`, and `node_modules` directories are no longer needed to run the application. Removing them keeps the repository clean and leaves **`~/.local/bin/deneb-ui`** as the **only** remaining copy of the `deneb-ui` executable.

### Step 4: Connect `deneb-ui` and Launch Your First Server

1. **Launch `deneb-ui`** from your desktop application launcher (search for **Deneb**) or run `~/.local/bin/deneb-ui`.
2. On first launch (when no server profiles are saved yet), Deneb opens the **Connection Setup (First Server)** window over an opaque space backdrop. Fill in:
   - **Server Name:** A label for your server (e.g., `Main Survival`).
   - **Primary Endpoint (LAN / direct IP):** `http://192.168.1.20:8765` *(entering just `192.168.1.20` automatically normalizes to `http://192.168.1.20:8765`)*.
   - **Secondary Endpoint (VPN / Tailscale / Domain — optional):** `http://100.64.0.20:8765` (or leave empty if LAN-only).
   - **Authentication Token (`auth_token`):** Paste the token printed at the end of Step 2 (or found inside `~/.config/deneb-daemon/config.toml` on the Server PC).
   - **FTP Username (optional):** Leave empty to use the server's configured `ftp_user`, or specify `<server-user>`.
3. Click **Test Connection** to verify reachability, latency, host RAM, and token authentication, then click **Save & Connect**.
4. **Install Server Software:** Because the new `~/deneb/server` directory has no server software yet, Deneb displays an onboarding banner with a direct shortcut to **Server Software**. Open **Server Software**, pick a **Minecraft Version**, choose an available **Server Engine** (**Vanilla**, **Paper**, **Fabric** for `1.14+`, **Forge**, or **NeoForge** for `1.20.2+`), select any engine-specific build/loader option, and click **Install / Switch Software**. For **Forge** and **NeoForge**, Deneb runs the official `--installServer` installer automatically and streams live progress to **Console**. Uninstalling later cleanly removes engine files (JARs, `libraries/`, run scripts, manifest) without touching your worlds, addons, or configs.
5. **Accept the Minecraft EULA & Start:** Click **Start** in the top power bar. On first startup, Deneb prompts you to accept the official Minecraft EULA (`POST /api/eula/accept` writes `eula=true` to `eula.txt`) and then starts the server automatically. Watch live startup output in **Console** and adjust server settings, JVM memory, or scheduled backups in **Config**, **Backup & Auto-Restart**, and **Settings → Server (Daemon)**.

### Step 5: Adding More Servers or Extra Isolated Instances on the Same Server PC

Deneb makes running multiple Minecraft servers effortless without manually editing config files or `systemd` units:

- **Option A — New Isolated Instance on an Already-Connected Server PC (Recommended):**
  1. Click **Add Server** in the `deneb-ui` top bar.
  2. Keep the **New Instance (Same Server PC)** tab selected.
  3. Choose the target Server PC under **Target Server PC**, enter a **Server Name** (e.g., `Modded SMP`), and click **Create Server Instance**.
  4. `deneb-daemon` (`POST /api/instances`) automatically allocates the next free index (`N >= 2`), creates `~/deneb_N/server`, `~/deneb_N/server/mods`, and `~/deneb_N/backups`, generates a new `auth_token`, writes `~/.config/deneb-daemon/config_N.toml` (`0600`) on port `8765 + N - 1` (e.g., `:8766`), creates and starts `deneb-daemon-N.service`, verifies `/api/health`, saves the new profile in `deneb-ui`, and switches to it automatically.
- **Option B — External Server PC:**
  - Click **Add Server** → **External Server PC** and enter the LAN/VPN endpoints and `auth_token` of another machine running `deneb-daemon`.
- **Option C — CLI Multi-Instance Provisioning (`--new-instance`):**
  - If you prefer terminal provisioning, run `./deploy/deploy.sh <server-user>@192.168.1.20 --new-instance` from your Client PC (or `./deploy/setup-server.sh --new-instance` on the Server PC) and add the printed URL/port and `auth_token` under **Add Server → External Server PC**.

> **Multi-Instance Firewall & Port Reminder:** When running multiple Minecraft servers simultaneously on the same Server PC, open each extra daemon port in your firewall (`8766/tcp`, `8767/tcp`, etc.) and assign a unique `server-port` in each instance's **Config → `server.properties`** (for example `25566` for the second server) along with its corresponding firewall port.

---

## 4. License

Deneb is free and open-source software licensed under the [MIT License](LICENSE) (`Copyright (c) 2026 DDiamir`).

### Third-Party Notices & Disclaimer

- **Not affiliated with Mojang or Microsoft:** Deneb is an independent open-source project and is not affiliated with, endorsed by, or associated with Mojang Studios, Microsoft Corporation, or the FabricMC project.
- **Minecraft EULA:** Running a Minecraft server managed through Deneb requires accepting the official [Minecraft End User License Agreement (EULA)](https://aka.ms/MinecraftEULA).
- **External Runtimes & Libraries:** Deneb does not bundle proprietary game binaries in this repository. During deployment or server setup, it downloads official **Eclipse Temurin** JRE builds (licensed under **GPLv2 with the Classpath Exception**) directly from Adoptium and **Fabric** server launchers (licensed under **Apache License 2.0**) directly from `meta.fabricmc.net`. All Rust crates (`deneb-daemon`, `deneb-ui/src-tauri`) and npm packages (`deneb-ui`) remain under their respective open-source licenses.
- **Visual & Typography Assets:**
  - The first-run setup background image (`deneb-ui/public/space-bg.jpg`) is [*"Black hole galaxy illustration"*](https://unsplash.com/photos/black-hole-galaxy-illustration-Oze6U2m1oYU) by **Guillermo Ferla** on Unsplash, used under the **Unsplash License**.
  - The locally bundled UI and monospace fonts (**Space Grotesk** and **JetBrains Mono** in `deneb-ui/public/fonts/`) are licensed under the **SIL Open Font License 1.1**.
