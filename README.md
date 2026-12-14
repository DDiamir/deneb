<p align="center">
	<img src="icon.png" alt="Deneb" width="150" />
</p>

# Deneb

**Deneb** es un panel de control nativo, rápido y ligero para administrar servidores de **Minecraft Java Edition (Fabric 1.14+)** en Linux de forma remota.

---

## 1. Descripción General y Arquitectura (Modelo de Dos Equipos)

Deneb separa por completo la ejecución del servidor de la interfaz gráfica mediante un diseño cliente-servidor minimalista sobre **HTTP REST + WebSocket**:

```text
┌─────────────────────────────────────┐     HTTP REST + WebSocket (:8765, :8766…)     ┌─────────────────────────────────────┐
│   PC Cliente (Escritorio Linux)     │ ◄───────────────────────────────────────────► │   PC Servidor (Linux + systemd)     │
│                                     │      Conexión dual automática (800 ms)        │                                     │
│   deneb-ui (Tauri v2 + TypeScript)  │      • Principal: LAN (192.168.1.100)         │   deneb-daemon (Rust / Axum)        │
│   • Selector de perfiles            │      • Secundario: VPN (100.64.0.10)          │   • Subproceso Java nativo (nogui)  │
│   • Consola en vivo y telemetría    │                                               │   • Auto Temurin JRE 8 / 17 / 21    │
│   • Jugadores, Mods y Properties    │                                               │   • Instancias aisladas (~/deneb…)  │
│   • Instalador Fabric y Modo FTP    │                                               │   • vsftpd bajo demanda             │
│   • FileZilla para transferencias   │                                               │                                     │
└─────────────────────────────────────┘                                               └─────────────────────────────────────┘
```

- **PC Servidor (Linux con `systemd`):** Ejecuta `deneb-daemon` en segundo plano como servicio `systemd` de usuario. Controla el servidor de Minecraft directamente como un subproceso hijo (`stdin` / `stdout` / `stderr`), sin requerir `sudo` en la operación diaria ni colisionar con otras carpetas de Minecraft existentes. Mantiene apagados limpios (`save-all` → `stop`) y un historial circular de 500 líneas en memoria.
  - **Aislamiento automático por instancia:** Permite alojar desde un único servidor hasta múltiples instancias independientes en la misma máquina sin que se mezclen mundos, mods o configuraciones:
    - **Instancia 1 (principal):** `~/deneb/server`, `~/deneb/backups` y puerto `8765`.
    - **Instancias adicionales:** `~/deneb_2/server`, `~/deneb_2/backups` (puerto `8766`), `~/deneb_3/server`, `~/deneb_3/backups` (puerto `8767`), etc.
- **PC Cliente (Escritorio Linux):** Ejecuta la aplicación nativa `deneb-ui` (construida con **Tauri v2** y frontend ligero en TypeScript/Vite) para gestionar uno o múltiples servidores —tanto en distintas máquinas como múltiples instancias en el mismo PC Servidor— mediante un selector de perfiles en la barra superior, sin abrir terminales SSH.

### Características Principales

- **Soporte multi-servidor y multi-instancia:** Administra múltiples servidores (en distintas máquinas o varias instancias aisladas en el mismo PC Servidor) y cambia entre ellos al instante desde el selector de perfiles en la barra superior de `deneb-ui`.
- **RAM dinámica y autoajustada:** Arranca Java con `-Xms2G -Xmx<límite>` (sin `-XX:+AlwaysPreTouch` para no reservar toda la memoria en vacío) y calcula por defecto un límite seguro equivalente a ~70 % de la RAM física del servidor.
- **Selección automática de Java 8 / Java 17 / Java 21 (Minecraft Fabric 1.14+):** Detecta la versión de Minecraft del JAR de Fabric instalado y elige automáticamente **Eclipse Temurin 8** (`1.14` – `1.16.5`), **Eclipse Temurin 17** (`1.17` – `1.20.4`) o **Eclipse Temurin 21** (`1.20.5+`), ajustando los flags de la JVM para garantizar compatibilidad total en cada versión.
- **Consola y telemetría en tiempo real:** Streaming por WebSocket con colores por nivel (`INFO`, `WARN`, `ERROR`), historial de comandos (`↑`/`↓`) y métricas cada 2 segundos (CPU del host, RAM total/usada del host, RAM RSS exacta del proceso Java y uptime).
- **Gestión completa desde la interfaz:** Instalador y actualizador oficial de **Fabric** desde `meta.fabricmc.net`, gestión de mods `.jar` ordenada alfabéticamente (`Enable` / `Disable`, transfiriendo archivos de forma segura vía Modo Mantenimiento FTP), editor de `server.properties` (preservando comentarios) y control de jugadores (`Online Players` con búsqueda en vivo, `Whitelist`, `Operators`, `Kick`).
- **Controles de energía y copias de seguridad (retención configurable `max_backups`, por defecto `2`):** Barra superior limpia con los **3 botones de energía** del servidor (**Start**, **Stop**, **Restart**) más el acceso a **Maintenance Mode (FTP)**, y pestaña unificada **Backup & Auto-Restart** con **Stop - Backup**, **Restart - Backup**, **Restore Backup** y el ajuste de retención **Max backups**. Cada respaldo se ejecuta con el servidor completamente detenido (`OFFLINE`) en formato `Backup_<Día>_<MesInglés>_<Año>_<HH-MM>.tar.gz` dentro de `~/deneb/backups`, incluyendo únicamente `mods/`, `world/`, `usercache.json`, `ops.json`, `server.properties` y `whitelist.json`, y conservando **como máximo `max_backups` copias** (por defecto `2`, configurable de `1` a `50` desde **Backup & Auto-Restart**; si reduces el límite habiendo copias sobrantes, Deneb pide confirmación y elimina las más antiguas al instante). Al restaurar una copia, la restauración queda bloqueada hasta que el servidor vuelva a iniciarse y ejecutarse para evitar restauraciones redundantes sin actividad.
- **Conexión dual automática (LAN + VPN):** Permite configurar un endpoint principal (red local) y un endpoint secundario opcional (VPN como Tailscale o dominio). Al abrir la app, consulta ambos en paralelo con timeout de **800 ms** y conecta al primero que responda.
- **Reinicio automático programado (por instancia):** Integrado en la pestaña **Backup & Auto-Restart** mediante un **reloj analógico interactivo (`1`–`12` horas)** para programar reinicios periódicos (por clic o arrastre sobre el dial). Por defecto reinicia sin crear copia de seguridad; opcionalmente puede activarse **"Create backup before each automatic restart"** (previa advertencia con cuenta regresiva obligatoria de 5 segundos sobre el límite de retención configurado). Solo corre mientras el servidor está `ONLINE`, muestra un indicador con la cuenta regresiva en la barra superior, envía avisos progresivos por el chat del juego (`1 min`, `30s`, `15s` y `5, 4, 3, 2, 1s`), ejecuta `save-all` y reinicia Java limpiamente sin solaparse con acciones manuales ni con el Modo Mantenimiento.
- **Modo Mantenimiento (FTP):** Detiene únicamente el proceso Java de la instancia seleccionada de forma segura (`save-all` → `stop`), espera a que cierre limpio y enciende `vsftpd` temporalmente para transferir mundos completos, datapacks o modpacks pesados con **FileZilla** (`deneb/server`, `deneb_2/server`, etc.); al finalizar apaga FTP y vuelve a iniciar Minecraft automáticamente.

---

## 2. Requisitos Previos (Hardware y Software)

### En el PC Servidor (Linux x86_64 con `systemd`)

- Cualquier distribución Linux moderna con `systemd` (Debian, Ubuntu, Arch/CachyOS, Fedora, etc.), `curl`, `tar` y acceso SSH (`openssh-server`).
- **Eclipse Temurin JRE 8, JRE 17 y JRE 21** instalados en `/opt/temurin-8-jre`, `/opt/temurin-17-jre` y `/opt/temurin-21-jre` *(instalados automáticamente de forma idempotente por `deploy/deploy.sh` y `deploy/setup-server.sh` si faltan)*.
- **`vsftpd` instalado y configurado** con regla mínima `sudoers` para habilitar el **Modo Mantenimiento (FTP)**.
- **Rust (`cargo`)** si vas a compilar `deneb-daemon` directamente en el servidor *(opcional si despliegas un binario compilado desde el PC Cliente con `--binary`)*.

#### A. Instalar Eclipse Temurin JRE 8, JRE 17 y JRE 21 en `/opt/` (manual opcional)

Los scripts `./deploy/deploy.sh` y `./deploy/setup-server.sh` detectan la arquitectura del servidor (`x64` / `aarch64`) e instalan automáticamente en `/opt/` cualquier runtime faltante (omitiendo la descarga si ya existe). Si prefieres instalarlos manualmente en el **PC Servidor** (Linux `x86_64`), ejecuta:

```bash
# Crear directorios de destino
sudo mkdir -p /opt/temurin-8-jre /opt/temurin-17-jre /opt/temurin-21-jre

# Descargar y extraer Eclipse Temurin JRE 8 (para Minecraft 1.14 – 1.16.5)
curl -fSL "https://api.adoptium.net/v3/binary/latest/8/ga/linux/x64/jre/hotspot/normal/eclipse" \
  | sudo tar -xz --strip-components=1 -C /opt/temurin-8-jre

# Descargar y extraer Eclipse Temurin JRE 17 (para Minecraft 1.17 – 1.20.4)
curl -fSL "https://api.adoptium.net/v3/binary/latest/17/ga/linux/x64/jre/hotspot/normal/eclipse" \
  | sudo tar -xz --strip-components=1 -C /opt/temurin-17-jre

# Descargar y extraer Eclipse Temurin JRE 21 (para Minecraft >= 1.20.5)
curl -fSL "https://api.adoptium.net/v3/binary/latest/21/ga/linux/x64/jre/hotspot/normal/eclipse" \
  | sudo tar -xz --strip-components=1 -C /opt/temurin-21-jre

# Verificar que los tres runtimes funcionan
/opt/temurin-8-jre/bin/java -version
/opt/temurin-17-jre/bin/java -version
/opt/temurin-21-jre/bin/java -version
```

#### B. Instalar y configurar `vsftpd` para el Modo Mantenimiento (FTP)

1. **Instalar `vsftpd` y desactivarlo del arranque automático** (Deneb lo enciende únicamente cuando activas el Modo Mantenimiento):

   ```bash
   # Debian / Ubuntu
   sudo apt update && sudo apt install -y vsftpd

   # Arch Linux / CachyOS
   # sudo pacman -S --needed vsftpd

   # Fedora
   # sudo dnf install -y vsftpd

   # Mantenerlo apagado por defecto
   sudo systemctl disable --now vsftpd
   ```

2. **Configurar `/etc/vsftpd.conf`** (o `/etc/vsftpd/vsftpd.conf` en Fedora) habilitando escritura local y apuntando `local_root` a tu carpeta personal (`/home/usuario`, reemplazando `usuario` por tu usuario Linux real). De esta forma, al conectarte con **FileZilla** en Modo Mantenimiento verás de forma ordenada todas tus carpetas (`deneb/server`, `deneb_2/server`, etc.) sin tener que reconfigurar `vsftpd` cada vez que crees un servidor nuevo:

   ```ini
   listen=YES
   listen_ipv6=NO
   anonymous_enable=NO
   local_enable=YES
   write_enable=YES
   local_umask=022
   chroot_local_user=YES
   allow_writeable_chroot=YES
   local_root=/home/usuario
   ```

3. **Configurar la regla mínima de `sudoers`** (`NOPASSWD` exclusivamente para iniciar y detener `vsftpd`), reemplazando `usuario` por el usuario Linux que ejecuta `deneb-daemon`:

   ```bash
   echo "usuario ALL=(root) NOPASSWD: /usr/bin/systemctl start vsftpd, /usr/bin/systemctl stop vsftpd" \
     | sudo tee /etc/sudoers.d/deneb-ftp > /dev/null
   sudo chmod 0440 /etc/sudoers.d/deneb-ftp
   sudo visudo -cf /etc/sudoers.d/deneb-ftp
   ```

   Comprueba que la regla funciona sin pedir contraseña:

   ```bash
   sudo -n /usr/bin/systemctl start vsftpd && sudo -n /usr/bin/systemctl stop vsftpd
   ```

> **Aislamiento en multi-instancia:** Activar el **Modo Mantenimiento** en una instancia detiene únicamente el proceso Java de esa instancia específica, sin afectar a otras instancias de Deneb que estén corriendo en el mismo servidor.
>
> **Degradación segura:** Si `vsftpd` no está instalado o la regla de `sudoers` no está configurada correctamente en el servidor, `deneb-daemon` lo detecta al arrancar y `deneb-ui` deshabilita el botón de **Modo Mantenimiento** mostrando un aviso claro indicando que falta configurar `vsftpd`, sin bloquear el resto de funciones (consola, arranque/apagado, jugadores, mods, `server.properties` o instalador de Fabric).

### En el PC Cliente (Escritorio Linux)

- **Dependencias de compilación de Tauri v2**, **Node.js (`npm`)** y **Rust (`cargo`)**:
  - **Debian / Ubuntu:**
    ```bash
    sudo apt update && sudo apt install -y \
      build-essential curl pkg-config libssl-dev \
      libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev \
      nodejs npm
    ```
  - **Arch Linux / CachyOS:**
    ```bash
    sudo pacman -S --needed base-devel curl pkgconf openssl \
      webkit2gtk-4.1 gtk3 libappindicator-gtk3 librsvg \
      nodejs npm
    ```
  - **Fedora:**
    ```bash
    sudo dnf install -y gcc gcc-c++ make curl pkgconf-pkg-config openssl-devel \
      webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel librsvg2-devel \
      nodejs npm
    ```
- **Cliente FTP (recomendado: FileZilla):** Para conectarte durante el **Modo Mantenimiento (FTP)** y subir o respaldar mundos completos, datapacks o modpacks pesados en `deneb/server` (o en la carpeta de cualquier instancia adicional como `deneb_2/server`).

Si aún no tienes **Rust (`cargo`)**, instálalo con `rustup` (en el cliente y, si vas a compilar de forma remota, también en el servidor):

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

---

## 3. Guía de Instalación Paso a Paso (Desde Cero)

### Paso 1 — Clonar el repositorio en el PC Cliente

```bash
# Por HTTPS
git clone https://github.com/DDiamir/Deneb.git
cd Deneb

# O por SSH
git clone git@github.com:DDiamir/Deneb.git
cd Deneb
```

### Paso 2 — Instalar y arrancar `deneb-daemon` en el PC Servidor

Tienes dos formas de instalar o actualizar la instancia principal (`deneb`, en el puerto `8765`):

#### Opción A — Despliegue remoto automatizado desde el PC Cliente (recomendado)

Desde la raíz del repositorio en tu **PC Cliente**, ejecuta:

```bash
./deploy/deploy.sh usuario@192.168.1.100
```

> Puedes forzar compilación nativa en el servidor con `--remote-build` o subir un binario compilado localmente con `--binary`. También admite la variable de entorno `TARGET=usuario@192.168.1.100 ./deploy/deploy.sh`.

#### Opción B — Instalación local directamente en el PC Servidor

Si clonaste el repositorio directamente en el **PC Servidor**, ejecuta:

```bash
./deploy/setup-server.sh
```

#### Crear instancias adicionales en el mismo PC Servidor (opcional)

Ejecutar `./deploy/deploy.sh usuario@192.168.1.100` o `./deploy/setup-server.sh` sin flags instala o actualiza la instancia principal (`deneb`). Si deseas alojar otro servidor independiente en la misma máquina, añade el parámetro `--new-instance`:

```bash
# Desde el PC Cliente (despliegue remoto)
./deploy/deploy.sh usuario@192.168.1.100 --new-instance

# O directamente en el PC Servidor (instalación local)
./deploy/setup-server.sh --new-instance
```

Cada ejecución con `--new-instance` crea automáticamente la siguiente instancia aislada (`deneb_2` en el puerto `8766`, `deneb_3` en el puerto `8767`, etc.) con sus propias carpetas (`~/deneb_2/server` y `~/deneb_2/backups`), su propio servicio `systemd` de usuario y su propio `auth_token`, sin modificar las instancias ya existentes.

#### ¿Qué hace el instalador automáticamente?

1. Crea los directorios de trabajo propios del usuario (`~/deneb/server` y `~/deneb/backups` para la instancia principal, o `~/deneb_N/server` y `~/deneb_N/backups` con `--new-instance`, sin requerir `sudo`) y compila o instala de forma atómica el binario optimizado `deneb-daemon` en `~/deneb-daemon/deneb-daemon` sin detener instancias previas.
2. Instala y habilita la unidad `systemd` de usuario correspondiente (`~/.config/systemd/user/deneb-daemon.service` para la principal, o `deneb-daemon-2.service`, `deneb-daemon-3.service`, etc. para instancias adicionales, iniciadas con `--config`) y activa `loginctl enable-linger` para que el daemon arranque automáticamente con el sistema aunque no haya una sesión SSH abierta.
3. Si la configuración de la instancia no existe (`~/.config/deneb-daemon/config.toml` para la principal, o `config_2.toml`, `config_3.toml`, etc.), la crea con permisos `0600`, genera un **`auth_token`** aleatorio seguro, asigna el puerto y las rutas `data_dir` / `backups_dir` aisladas y calcula automáticamente el límite de RAM (`memory`) al **~70 % de la RAM física** del servidor.
4. Arranca el servicio, valida `/api/health` e imprime en pantalla la **URL del daemon** (con su puerto) y el **`auth_token`** listos para pegar en la interfaz gráfica.

### Paso 3 — Compilar e instalar `deneb-ui` en el PC Cliente

En tu **PC Cliente**, compila la aplicación nativa de Tauri v2 e instálala en tu entorno de escritorio:

```bash
cd deneb-ui
npm install
npm run tauri build
```

Copia el binario compilado y el icono a tus directorios de usuario y crea el lanzador `.desktop` (compatible con `bash`, `zsh` y `fish`):

```bash
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/128x128/apps

cp src-tauri/target/release/deneb-ui ~/.local/bin/deneb-ui
chmod +x ~/.local/bin/deneb-ui

cp src-tauri/icons/128x128.png ~/.local/share/icons/hicolor/128x128/apps/deneb.png

printf '%s\n' \
  '[Desktop Entry]' \
  'Name=Deneb' \
  'Comment=Panel de control remoto para servidores Minecraft Fabric' \
  "Exec=$HOME/.local/bin/deneb-ui" \
  'Icon=deneb' \
  'Terminal=false' \
  'Type=Application' \
  'Categories=Game;Utility;System;' \
  'StartupWMClass=deneb-ui' \
  > ~/.local/share/applications/deneb.desktop

update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

> Asegúrate de que `~/.local/bin` forme parte de tu `$PATH` si deseas lanzar `deneb-ui` desde la terminal; desde tu menú de aplicaciones aparecerá directamente como **Deneb**.

### Paso 4 — Configuración inicial desde la interfaz (Servidor limpio)

1. **Conectar con el primer servidor:**
   - Al abrir **Deneb** por primera vez se mostrará el asistente de **Connection Setup**, que crea automáticamente tu primer perfil de servidor.
   - En **Primary Endpoint**, puedes introducir simplemente la IP del servidor (por ejemplo `192.168.1.100`, la app completará automáticamente `http://192.168.1.100:8765`) o una URL completa con puerto.
   - *(Opcional)* En **Secondary Endpoint**, añade la IP de tu VPN (por ejemplo `100.64.0.10`) o un dominio para administrar el servidor fuera de tu red local.
   - Pega el **`auth_token`** generado en el Paso 2 y pulsa **Test Connection** para verificar latencia y autenticación antes de hacer clic en **Save & Connect**.

2. **Preparar un servidor vacío 100 % desde la interfaz (sin terminal):**
   - **Instalar Minecraft + Fabric:** Abre la pestaña **Fabric Versions**, elige la versión de Minecraft (desde **1.14** en adelante) y de Fabric Loader que prefieras y pulsa **Install / Update Fabric**. Deneb descargará el JAR autocontenido oficial en `~/deneb/server` (o en el directorio de la instancia seleccionada) y elegirá Java 8, Java 17 o Java 21 de forma automática.
   - **Aceptar el EULA con un clic:** Pulsa **Start**. Si el directorio es nuevo y todavía no existe `eula=true` en `eula.txt`, Deneb te mostrará un diálogo para aceptar el EULA de Minecraft con un clic y continuar el arranque automáticamente.
   - **Copias de seguridad y reinicios automáticos (`Backup & Auto-Restart`):** Abre la pestaña **Backup & Auto-Restart**. En la columna **Backups** puedes consultar la lista de solo lectura **Existing Backups** (ordenada de más reciente a más antigua con fecha, tamaño y etiqueta **Latest**), usar **Stop - Backup** o **Restart - Backup** para detener limpiamente el servidor y generar un archivo `.tar.gz` con tus mundos, mods y configuración (`mods/`, `world/`, `usercache.json`, `ops.json`, `server.properties`, `whitelist.json`), pulsar **Restore Backup** cuando el servidor esté apagado (`OFFLINE`) para restaurar (`Restore`) o eliminar (`Delete`) copias desde el diálogo dedicado, o ajustar **Max backups** (`1`–`50`, con limpieza inmediata previa confirmación si sobran copias). En la columna **Auto-Restart** puedes activar **Scheduled Auto-Restart** y elegir el intervalo (`1`–`12h`) mediante el reloj analógico interactivo. Tras restaurar una copia, deberás volver a iniciar el servidor antes de poder restaurar otra.
   - **Transferir un mundo o modpack existente (Modo Mantenimiento FTP):** Si deseas subir un mundo previo o varios archivos pesados, pulsa **Maintenance Mode (FTP)**, copia el host activo, puerto (`21`) y usuario que muestra la barra, conéctate desde **FileZilla** y entra en la carpeta de la instancia correspondiente (`deneb/server`, `deneb_2/server`, etc.). Al terminar, pulsa **Close FTP & Start Minecraft**.
   - **Ajustar RAM, rutas o ejecutables Java:** Las rutas por defecto (`~/deneb/server` y `~/deneb/backups`) pertenecen a tu usuario y no requieren `sudo`, pero puedes personalizar el límite de RAM (`-Xmx`), mover los datos a otro disco o ajustar las rutas de Java en cualquier momento desde **Settings → Server (Daemon)**.

3. **Añadir y alternar entre varios servidores o instancias (opcional):**
   - Una vez configurado tu primer servidor, puedes usar el **selector de perfiles en la barra superior** y pulsar **Add Server** para registrar servidores en otras máquinas o instancias adicionales creadas en el mismo PC Servidor indicando su puerto correspondiente (`8765`, `8766`, `8767`, etc., por ejemplo `http://192.168.1.100:8766`) junto con su propio `auth_token`.
   - Desde ese mismo selector podrás cambiar entre servidores al instante sin volver a escribir credenciales.

---

## 4. Solución de Problemas Frecuentes

### La app no logra conectar con el servidor (timeout de 800 ms)

Comprueba que los puertos TCP **`8765`** (Deneb), **`25565`** (Minecraft) y **`21`** (FTP en Modo Mantenimiento) estén abiertos en el firewall del **PC Servidor**:

- **UFW (Debian / Ubuntu):**
  ```bash
  sudo ufw allow 8765/tcp
  sudo ufw allow 25565/tcp
  sudo ufw allow 21/tcp
  ```
- **firewalld (Fedora / RHEL / Arch):**
  ```bash
  sudo firewall-cmd --permanent --add-port=8765/tcp
  sudo firewall-cmd --permanent --add-port=25565/tcp
  sudo firewall-cmd --permanent --add-port=21/tcp
  sudo firewall-cmd --reload
  ```

> **Múltiples instancias simultáneas en el mismo PC Servidor:** Si ejecutas varias instancias a la vez, recuerda abrir en el firewall el puerto correspondiente de cada daemon adicional (`8766/tcp`, `8767/tcp`, etc.) y el de Minecraft de cada instancia, además de asignar un `server-port` distinto en `server.properties` (por ejemplo `25566`) para cada servidor de Minecraft.

### Comprobar si `deneb-daemon` está activo y ver sus logs

En el **PC Servidor**:

```bash
# Estado de la unidad systemd de usuario (o deneb-daemon-2.service para la instancia 2)
systemctl --user status deneb-daemon.service

# Logs en tiempo real
journalctl --user -u deneb-daemon.service -f

# Prueba rápida local del endpoint de salud
curl -s http://127.0.0.1:8765/api/health
```

Si el servicio se detiene al cerrar tu sesión SSH, habilita `linger` para tu usuario:

```bash
sudo loginctl enable-linger "$USER"
```

### El botón de Modo Mantenimiento (FTP) aparece deshabilitado

Deneb deshabilita el Modo Mantenimiento cuando `vsftpd` no está instalado o el usuario no tiene permiso `NOPASSWD` para controlarlo. En el **PC Servidor**, comprueba:

```bash
# Verificar que vsftpd está instalado
which vsftpd

# Verificar sintaxis de sudoers y permisos sin contraseña
sudo visudo -cf /etc/sudoers.d/deneb-ftp
sudo -n /usr/bin/systemctl start vsftpd && sudo -n /usr/bin/systemctl stop vsftpd
```

Si cambiaste `data_dir` desde **Ajustes → Servidor (Daemon)** a una ruta fuera de `/home/usuario`, recuerda actualizar también `local_root` en `/etc/vsftpd.conf` para que incluya ese directorio.

### Error al iniciar Minecraft por Java no encontrado o permisos de carpeta

1. Verifica que los runtimes de Eclipse Temurin existen y son ejecutables:
   ```bash
   /opt/temurin-8-jre/bin/java -version
   /opt/temurin-17-jre/bin/java -version
   /opt/temurin-21-jre/bin/java -version
   ```
2. Comprueba que las rutas en `~/.config/deneb-daemon/config.toml` (`java_8_bin`, `java_17_bin`, `java_21_bin`, `data_dir`, `backups_dir`) coinciden con tu sistema y que tu usuario tiene permisos de lectura y escritura sobre `~/deneb/server` y `~/deneb/backups`:
   ```bash
   ls -ld ~/deneb/server ~/deneb/backups
   # Si los directorios fueron creados con otro propietario:
   sudo chown -R "$USER:$USER" ~/deneb/server ~/deneb/backups
   ```
