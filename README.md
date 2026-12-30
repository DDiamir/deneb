<p align="center">
	<img src="icon.png" alt="Deneb" width="160" />
</p>

# Deneb

**Deneb** is a fast, lightweight, native Linux control panel for managing **Minecraft Java Edition** servers remotely over your **local network (LAN)** or **private VPN**.

---

## 1. Overview and Architecture (Two-Machine Model)

Deneb cleanly separates server execution from the graphical interface using a minimalist client-server design over **HTTP REST + WebSocket**:

![Deneb Architecture](docs/architecture.svg)

- **Server PC (Linux with `systemd`):** Runs `deneb-daemon` as a user `systemd` service, managing Minecraft directly as a native child process (`stdin`/`stdout`/`stderr`) with clean shutdowns (`save-all` → `stop`), a 500-line in-memory console buffer, and zero `sudo` needed for daily operation.
  - **Instance 1 (primary):** `~/deneb/server`, `~/deneb/backups` by default, or `~/<ServerName>-Deneb/{server,backups}` when deployed with `--name <ServerName>` (port `8765`).
  - **Additional instances:** `~/<ServerName>-Deneb/{server,backups}` when created from **Add Server** or with `--name <ServerName>` (or legacy `~/deneb_2/{server,backups}` on `:8766`, `~/deneb_3/{server,backups}` on `:8767`, etc. when omitted). Original letter casing is preserved while `Deneb` stays capitalized, unsafe characters collapse to `-`, and collisions append `-2`, `-3`, etc.
- **Client PC (Linux Desktop):** Runs `deneb-ui` (**Tauri v2** + TypeScript/Vite) with a global sidebar (**Add Server** and **Settings**) and 8 per-instance tabs: `Overview`, `Console`, `Players`, `Addons`, `Config`, `Server Software`, `Backup & Auto-Restart`, and local `History`.

### Key Features

#### Runtime & Engines
- **Multi-engine server software (`Server Software`):** Install, switch, or cleanly uninstall **Vanilla** (Mojang `version_manifest_v2.json`), **Paper** (PaperMC Fill v3 + SHA-256 verification), **Fabric** (`1.14+`, `meta.fabricmc.net`), **Forge** (classic JAR & modern `1.17+` `@unix_args.txt`), and **NeoForge** (`1.20.2+`, `@unix_args.txt`), with live `--installServer` console streaming and zero impact on worlds, addons, or configs on uninstall.
- **On-demand Java `8 / 16 / 17 / 21 / 25` (Minecraft `1.0` – `26.1+`):** Detects the Minecraft version from the installed server software (including `26.1+`), picks the right **Eclipse Temurin** runtime (`8` for `1.0–1.16.5`, `16` for `1.17–1.17.1`, `17` for `1.18–1.20.4`, `21` for `1.20.5–1.21.11`, `25` for `26.1+`), filters JVM flags per HotSpot release, and installs/removes runtimes without `sudo` under `~/.local/share/deneb/java/` (JRE first with automatic JDK fallback, respecting existing `/opt/temurin-*` paths).
- **Dynamic auto-tuned RAM:** Launches Java with `-Xms2G -Xmx<limit>` (no `-XX:+AlwaysPreTouch`) defaulting to ~70% of host physical RAM (minimum `2048M`).

#### Operations & Storage
- **Overview, Console, Config & History:** `Overview` with **Copy Address**, active route & live RTT diagnostics, RAM/CPU/uptime/player gauges, storage usage (`>= 80%` / `>= 90%` alerts), and collapsible **World Controls**; `Console` with `INFO`/`WARN`/`ERROR` filters, **Hide Console Noise**, text/regex (`/pattern/`) search, and quick `say`/`tellraw` announcements; `Config` with comment-preserving `server.properties` editor and **MOTD Builder & Preview**; local filterable `History` with **JSON / CSV** export.
- **Offline backups with integrity & retention (`Backup & Auto-Restart`):** Archives `mods/`, `plugins/`, `world/`, `usercache.json`, `ops.json`, `server.properties`, and `whitelist.json` into `Backup_<Day>_<EnglishMonth>_<Year>_<HH-MM>.tar.gz` with a `.sha256` sidecar, configurable `max_backups` retention (`1`–`50`, default `2`), low-disk warnings, dry-run + staged swap restore with rollback, and post-restore lock until the server runs again.
- **Scheduled auto-restart (`1`–`12h`):** Interactive analog dial running only while `ONLINE`, broadcasting progressive chat countdowns (`1 min` → `1s`), executing `save-all` before restarting, and supporting optional pre-restart backups guarded by a 5-second warning modal.

#### Networking & Addons
- **Multi-server & isolated multi-instance:** Manage multiple hosts or provision isolated instances on the same Server PC from **Add Server** (`POST /api/instances`) or `--new-instance`.
- **Dual LAN / VPN failover (`800 ms`):** Parallel startup probe across primary LAN and optional secondary VPN/domain endpoints, connecting to whichever responds first.
- **Addons, Players & FTP Maintenance Mode:** `Players` (`Online Players` search, `Whitelist`, `Operators`, `Kick`); `Addons` with alphabetically sorted **Mods** (`mods/`), **Plugins** (`plugins/`), and **Datapacks** (`world/datapacks`) in safe **disable-only** mode; **Maintenance Mode (FTP)** cleanly stops only the selected instance and toggles `vsftpd` on demand for FileZilla uploads, enabling, and removals.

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

You do **not** need to manually install Java (`Eclipse Temurin 8/16/17/21/25`), download Minecraft server JARs or installers, or install Rust on the Server PC by default:

- Eclipse Temurin runtimes (`8`, `16`, `17`, `21`, `25`) are installed on demand without `sudo` directly from `deneb-ui` under **Settings → Instance (Daemon) → Java Runtimes** (stored in `~/.local/share/deneb/java/temurin-<major>-jre`, prioritizing JRE with automatic JDK fallback when a JRE build is unavailable, and respecting any existing `/opt/temurin-*` installation). If you prefer preinstalling all runtimes during deployment, pass `--install-java` to `deploy/deploy.sh` or `deploy/setup-server.sh`.
- By default, `deneb-daemon` is compiled on the Client PC and transferred to the Server PC over SCP. *(You only need Rust/`cargo` on the Server PC if you explicitly pass `--remote-build`—useful when your Client PC and Server PC run different distributions with incompatible `glibc` versions.)*
- Server engines (**Vanilla**, **Paper**, **Fabric**, **Forge**, and **NeoForge**) are downloaded, installed, and updated directly from the `deneb-ui` **Server Software** tab.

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

1. **Java Runtimes (On-Demand):** Skips bulk Java downloads by default so deployment stays fast and `sudo`-free; install only the **Eclipse Temurin** versions you need (`8`, `16`, `17`, `21`, `25`) from **Settings → Instance (Daemon) → Java Runtimes** (JRE first with automatic JDK fallback when unavailable). Pass `--install-java` to preinstall all five runtimes into `~/.local/share/deneb/java/` during deployment; existing `/opt/temurin-*` installations are respected automatically.
2. **Daemon Binary:** Installs or atomically replaces `~/deneb-daemon/deneb-daemon` (mode `0755`) without stopping existing daemon instances.
3. **Configuration File (`0600`):** Creates `~/.config/deneb-daemon/config.toml` if it does not exist, binds to `0.0.0.0:8765`, generates a random 48-hex-character `auth_token`, sets `data_dir = "$HOME/deneb/server"` and `backups_dir = "$HOME/deneb/backups"`, and calculates a default JVM RAM limit (`memory`) equal to ~70% of physical RAM (minimum `2048M`).
4. **Directories:** Creates `~/deneb/server`, `~/deneb/server/mods`, and `~/deneb/backups`. For plugin-capable engines such as **Paper**, `~/deneb/server/plugins/` is also supported—both `mods/` and `plugins/` are listed in **Addons** (disable-only) and included in backups.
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
     'Comment=Remote control panel for Minecraft Java servers' \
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
   - **Server Name:** A display label for your Minecraft server profile (e.g., `Zurvival` — not the host machine name).
   - **Primary Endpoint (LAN / direct IP):** `http://192.168.1.20:8765` *(entering just `192.168.1.20` automatically normalizes to `http://192.168.1.20:8765`)*.
   - **Secondary Endpoint (VPN / Tailscale / Domain — optional):** `http://100.64.0.20:8765` (or leave empty if LAN-only).
   - **Authentication Token (`auth_token`):** Paste the token printed at the end of Step 2 (or found inside `~/.config/deneb-daemon/config.toml` on the Server PC).
   - **FTP Username (optional):** Leave empty to use the server's configured `ftp_user`, or specify `<server-user>`.
3. Click **Test Connection** to verify reachability, latency, host RAM, and token authentication, then click **Save & Connect**.
4. **Install Server Software:** Because the new `~/deneb/server` directory has no server software yet, Deneb displays an onboarding banner with a direct shortcut to **Server Software**. Open **Server Software**, pick a **Minecraft Version**, choose an available **Server Engine** (**Vanilla**, **Paper**, **Fabric** for `1.14+`, **Forge**, or **NeoForge** for `1.20.2+`), select any engine-specific build/loader option, and click **Install / Switch Software**. For **Forge** and **NeoForge**, Deneb runs the official `--installServer` installer automatically and streams live progress to **Console**. Uninstalling later cleanly removes engine files (JARs, `libraries/`, run scripts, manifest) without touching your worlds, addons, or configs.
5. **Accept the Minecraft EULA & Start:** Click **Start** in the top power bar. On first startup, Deneb prompts you to accept the official Minecraft EULA (`POST /api/eula/accept` writes `eula=true` to `eula.txt`) and then starts the server automatically. Watch live startup output in **Console** and adjust server settings, JVM memory, or scheduled backups in **Config**, **Backup & Auto-Restart**, and **Settings → Instance (Daemon)**.

### Step 5: Adding More Servers or Extra Isolated Instances on the Same Server PC

Deneb makes running multiple Minecraft servers effortless without manually editing config files or `systemd` units:

- **Option A — New Isolated Instance on an Already-Connected Server PC (Recommended):**
  1. Click **Add Server** in the `deneb-ui` top bar.
  2. Keep the **New Instance (Same Host)** tab selected.
  3. Choose the target host under **Target Host**, enter a **Server Name** (e.g., `Modded SMP`), and click **Create Server Instance**.
  4. `deneb-daemon` (`POST /api/instances`) automatically allocates the next free index (`N >= 2`), sanitizes the name while preserving letter casing (e.g., `Zurvival` → `Zurvival-Deneb`, appending `-2`, `-3`, … on collision), creates `~/<ServerName>-Deneb/server`, `~/<ServerName>-Deneb/server/mods`, and `~/<ServerName>-Deneb/backups`, generates a new `auth_token`, writes `~/.config/deneb-daemon/config_N.toml` (`0600`) on port `8765 + N - 1` (e.g., `:8766`), creates and starts `deneb-daemon-N.service`, verifies `/api/health`, saves the new profile in `deneb-ui`, and switches to it automatically.
- **Option B — External Host:**
  - Click **Add Server** → **External Host** and enter the LAN/VPN endpoints and `auth_token` of another machine running `deneb-daemon`.
- **Option C — CLI Multi-Instance Provisioning (`--new-instance` / `--name`):**
  - If you prefer terminal provisioning, run `./deploy/deploy.sh <server-user>@192.168.1.20 --new-instance --name Zurvival` from your Client PC (or `./deploy/setup-server.sh --new-instance --name Zurvival` on the Server PC) and add the printed URL/port and `auth_token` under **Add Server → External Host**. You can also pass `--name <name>` on the initial deploy (omitting `--name` keeps the default `~/deneb` folder).

> **Manual Migration of Existing Folders:** Deneb does not automatically move existing `~/deneb` or `~/deneb_N` folders on disk. To rename one manually:
> 1. Stop the Minecraft server and daemon (`systemctl --user stop deneb-daemon.service`, or `deneb-daemon-N.service`).
> 2. Move the folder: `mv ~/deneb ~/Zurvival-Deneb`
> 3. Update `data_dir` and `backups_dir` in `~/.config/deneb-daemon/config.toml` (or `config_N.toml`) to `~/Zurvival-Deneb/server` and `~/Zurvival-Deneb/backups`.
> 4. If single-instance `/etc/vsftpd.conf` had `local_root=/home/<server-user>/deneb/server`, update it to the new path (or `/home/<server-user>` for multi-instance).
> 5. Start the service again (`systemctl --user start deneb-daemon.service`).

> **Multi-Instance Firewall & Port Reminder:** When running multiple Minecraft servers simultaneously on the same Server PC, open each extra daemon port in your firewall (`8766/tcp`, `8767/tcp`, etc.) and assign a unique `server-port` in each instance's **Config → `server.properties`** (for example `25566` for the second server) along with its corresponding firewall port.

---

## 4. License

Deneb is free and open-source software licensed under the [MIT License](LICENSE) (`Copyright (c) 2026 DDiamir`).

### Third-Party Notices & Disclaimer

- **Not affiliated with Mojang, Microsoft, or engine projects:** Deneb is an independent open-source project and is not affiliated with, endorsed by, or associated with Mojang Studios, Microsoft Corporation, PaperMC, FabricMC, Minecraft Forge, or NeoForged.
- **Minecraft EULA:** Running a Minecraft server managed through Deneb requires accepting the official [Minecraft End User License Agreement (EULA)](https://aka.ms/MinecraftEULA).
- **External Runtimes & Libraries:** Deneb does not bundle proprietary game binaries in this repository. At user request, it downloads official runtimes and server engines directly from their upstream sources:
  - **Eclipse Temurin** (Adoptium): JRE builds with automatic **JDK fallback** when no JRE build is available for a given release/architecture (**GPLv2 with the Classpath Exception**).
  - **Vanilla** (`version_manifest_v2.json`): Official Mojang server JARs governed by the **Minecraft EULA**.
  - **Paper** (**PaperMC** Fill v3 API): **GPLv3**.
  - **Fabric** (**FabricMC** `meta.fabricmc.net`): **Apache License 2.0**.
  - **Forge** (**Minecraft Forge** `maven.minecraftforge.net`): **LGPL-2.1**.
  - **NeoForge** (**NeoForged** `maven.neoforged.net`): **LGPL-2.1**.
  - All Rust crates (`deneb-daemon`, `deneb-ui/src-tauri`) and npm packages (`deneb-ui`) remain under their respective open-source licenses.
- **Visual & Typography Assets:**
  - The first-run setup background image (`deneb-ui/public/space-bg.jpg`) is [*"Black hole galaxy illustration"*](https://unsplash.com/photos/black-hole-galaxy-illustration-Oze6U2m1oYU) by **Guillermo Ferla** on Unsplash, used under the **Unsplash License**.
  - The locally bundled UI and monospace fonts (**Space Grotesk** and **JetBrains Mono** in `deneb-ui/public/fonts/`) are licensed under the **SIL Open Font License 1.1**.
