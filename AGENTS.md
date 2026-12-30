# AGENTS.md — Guía Técnica del Repositorio Deneb

Referencia técnica oficial de arquitectura, estructura real de archivos, contrato de red (REST + WebSocket), reglas técnicas y comandos de **Deneb**.

---

## 1. Visión General, Arquitectura y Roles de Agentes

### Arquitectura de Agentes del Proyecto
- **Orchestrator:** Planifica la arquitectura, descompone tareas por dominio (`deneb-daemon`, `deneb-ui`, `deploy/` y documentación), supervisa la consistencia del contrato REST/WebSocket y audita la verificación final (compilación, pruebas unitarias y ausencia de regresiones o referencias huérfanas).
- **Executor:** Implementa cambios concretos en el código fuente siguiendo las reglas técnicas e invariantes del proyecto (`deneb-daemon/` en Rust, `deneb-ui/` en TypeScript/Tauri v2 y `deploy/` en Bash/`systemd`).

### Arquitectura Cliente-Servidor

**Deneb** es un panel de control remoto nativo para servidores **Minecraft Java Edition (Fabric 1.14+)** en Linux, **sin Docker ni RCON**, con soporte **multi-servidor** y **multi-instancia**:

- **`deneb-daemon/` (Servidor Host — Rust + Linux `systemd`):**
  - Servicio ligero en **Rust** (`tokio`, `axum`, `sysinfo`, `reqwest` con `rustls`) ejecutado como unidad `systemd` de usuario.
  - Controla el servidor de Minecraft directamente como subproceso hijo (`nogui`) vía `stdin`, `stdout` y `stderr`, manteniendo un buffer circular de 500 líneas y apagado limpio (`save-all` → `stop`).
  - Soporta múltiples instancias aisladas en el mismo host mediante `--config <ruta>` (o `-c <ruta>`, con fallback a `$DENEB_CONFIG`, `./config.toml` si existe y por defecto `~/.config/deneb-daemon/config.toml`).
  - Convención automática de aislamiento en `deploy/`:
    - **Instancia 1 (principal):** `~/deneb/server`, `~/deneb/backups`, puerto `8765`, `~/.config/deneb-daemon/config.toml`, servicio `deneb-daemon.service`.
    - **Instancias adicionales (`--new-instance`):** `~/deneb_N/server`, `~/deneb_N/backups`, puerto `8765 + N - 1`, `~/.config/deneb-daemon/config_N.toml`, servicio `deneb-daemon-N.service`.
  - Expande `~` al `$HOME` del usuario, crea automáticamente `data_dir`, `data_dir/mods` y `backups_dir` al arrancar, y calcula RAM dinámica al **~70 % de la RAM física** (mínimo `2048M`) cuando `memory` es `"auto"` o vacío.
  - Detecta `vsftpd` y la regla `sudoers` (`NOPASSWD` mediante `sudo -n -l` sin efectos secundarios) exponiendo `ftp_available`; el Modo Mantenimiento detiene únicamente el subproceso Java de la instancia actual sin afectar a otras instancias en el mismo equipo.
- **`deneb-ui/` (Cliente de Escritorio — Tauri v2 + TypeScript/Vite, interfaz en inglés):**
  - Aplicación nativa de escritorio para Linux (`com.deneb.manager`) cuya interfaz visible está estandarizada en **inglés**.
  - Administra múltiples perfiles de servidor (`AppSettings { active_server_id, servers }`) en `settings.json` (`0600`, con migración automática desde configuraciones previas de un solo servidor) mediante una **navegación en dos niveles**: barra lateral global (lista de instancias, **Add Server** y **Settings**) + espacio de trabajo por instancia con cabecera (`Copy Address`), barra de energía/transferencia separada (**Start**, **Stop**, **Restart** | **Maintenance Mode (FTP)** / **Close Maintenance Mode (FTP)**) y **8 pestañas** (`Overview`, `Console`, `Players`, `Addons`, `Config`, `Server Software`, `Backup & Auto-Restart` y `History`). Cuando ya hay servidores configurados (`servers.length > 0`), **Add Server** permite crear automáticamente nuevas instancias aisladas en el mismo Server PC (**New Instance (Same Server PC)** → `POST /api/instances`, con valores por defecto seguros, opciones avanzadas plegables, guardado de perfil y conexión inmediata) o agregar un host distinto (**External Server PC**), conservando el flujo inicial directo en el primer arranque.
  - Normaliza endpoints automáticamente (`http://`, `:8765`, sin `/` finales), prueba conexiones con latencia/RAM/auth y realiza ping paralelo (timeout **800 ms**) entre endpoint principal y secundario.
  - Ofrece flujo guiado para servidores limpios (banner sin JAR con acceso directo a **Fabric Versions**, aceptación del EULA en un clic, degradación segura de **Maintenance Mode (FTP)** si `!ftp_available` y pestaña **Settings → Server (Daemon)** conectada a `/api/config`).

---

## 2. Estructura Real del Repositorio

```text
Deneb/
├── .gitignore
├── AGENTS.md
├── README.md
├── icon.png
├── deneb-daemon/
│   ├── Cargo.lock
│   ├── Cargo.toml
│   ├── config.example.toml
│   └── src/
│       ├── api.rs
│       ├── backups.rs
│       ├── config.rs
│       ├── datapacks.rs
│       ├── fabric.rs
│       ├── ftp.rs
│       ├── instances.rs
│       ├── java_runtimes.rs
│       ├── main.rs
│       ├── minecraft/
│       │   ├── auto_restart.rs
│       │   ├── fabric_detect.rs
│       │   ├── lifecycle.rs
│       │   ├── mod.rs
│       │   └── parser.rs
│       ├── models.rs
│       ├── mods.rs
│       ├── monitor.rs
│       ├── players.rs
│       ├── plugins.rs
│       ├── properties.rs
│       └── software.rs
├── deneb-ui/
│   ├── index.html
│   ├── package-lock.json
│   ├── package.json
│   ├── tsconfig.json
│   ├── vite.config.ts
│   ├── public/
│   │   ├── icon.png
│   │   ├── space-bg.jpg
│   │   ├── fonts/*.woff2
│   │   └── icons/*.svg
│   ├── src/
│   │   ├── api.ts
│   │   ├── backups.ts
│   │   ├── console.ts
│   │   ├── software.ts
│   │   ├── history.ts
│   │   ├── icons.ts
│   │   ├── main.ts
│   │   ├── mods.ts
│   │   ├── motd.ts
│   │   ├── overview.ts
│   │   ├── players.ts
│   │   ├── settings.ts
│   │   ├── state.ts
│   │   ├── styles.css
│   │   ├── styles/
│   │   │   ├── backups.css
│   │   │   ├── base.css
│   │   │   ├── console.css
│   │   │   ├── controls.css
│   │   │   ├── layout.css
│   │   │   ├── modals.css
│   │   │   ├── overview-history.css
│   │   │   └── views.css
│   │   ├── types.ts
│   │   └── ui.ts
│   └── src-tauri/
│       ├── Cargo.lock
│       ├── Cargo.toml
│       ├── build.rs
│       ├── tauri.conf.json
│       ├── capabilities/
│       │   └── default.json
│       ├── icons/
│       │   ├── 32x32.png
│       │   ├── 128x128.png
│       │   ├── 128x128@2x.png
│       │   ├── icon.icns
│       │   ├── icon.ico
│       │   └── icon.png
│       └── src/
│           ├── lib.rs
│           └── main.rs
└── deploy/
    ├── deneb-daemon.service
    ├── deploy.sh
    └── setup-server.sh
```

> **Nota sobre directorios generados localmente:** `**/target/`, `**/node_modules/`, `**/dist/` y `deneb-ui/src-tauri/gen/` son artefactos locales generados automáticamente al instalar dependencias o compilar (`cargo`, `npm`, `tauri`). Están excluidos explícitamente en `.gitignore`, no se versionan en Git y pueden eliminarse (`cargo clean`) y regenerarse en cualquier momento.

### Responsabilidad de cada archivo

#### Raíz
- `icon.png`: Logotipo maestro de Deneb (`1254×1254`) usado en `README.md`, `deneb-ui/public/icon.png` y la generación de iconos nativos.
- `README.md`: Documentación de usuario final (arquitectura, requisitos Temurin 8/16/17/21/25 bajo demanda y `vsftpd`, instalación paso a paso, multi-instancia y solución de problemas).
- `AGENTS.md`: Esta guía técnica de referencia.
- `.gitignore`: Excluye `**/target/`, `**/node_modules/`, `**/dist/`, `deneb-ui/src-tauri/gen/`, `**/config.toml`, `**/config_*.toml`, `.env*`, `**/*.rs.bk`, `*.log` y `.DS_Store`.

#### `deneb-daemon/`
- `Cargo.toml` / `Cargo.lock`: Manifiesto y dependencias fijadas del daemon Rust.
- `config.example.toml`: Plantilla genérica con `data_dir = "~/deneb/server"`, `backups_dir = "~/deneb/backups"`, rutas Eclipse Temurin gestionadas (`~/.local/share/deneb/java/temurin-{8,16,17,21,25}-jre/bin/java`), `memory = "auto"`, `max_backups = 2` y reinicio automático programado (`auto_restart_enabled = false`, `auto_restart_interval_minutes = 360`, `auto_restart_backup = false`).
- `src/main.rs`: Punto de entrada; parsea `--config` / `-c`, carga o genera la configuración, crea directorios iniciales, lanza el monitor cada 2 s y el planificador de reinicio automático, levanta Axum y gestiona apagado limpio (`Ctrl+C` / `SIGTERM`).
- `src/config.rs`: Esquema `AppConfig` (incluidos `java_8_bin`, `java_16_bin`, `java_17_bin`, `java_21_bin`, `java_25_bin` con alias `java{8,16,17,21,25}_path`, `auto_restart_enabled`, `auto_restart_interval_minutes`, `auto_restart_backup` y `max_backups` con `#[serde(default)]`, más resolución `resolve_java_bin` que respeta rutas `/opt/temurin-*-jre` existentes y runtimes gestionados en `~/.local/share/deneb/java`), expansión de `~` (`expand_tilde`, `relative_to_home`), cálculo dinámico de RAM al ~70 % (`calculate_auto_memory_mb`, `resolve_effective_memory`, `validate_memory_setting`), validación de reinicio automático (`validate_auto_restart`, mínimo `2` minutos cuando está activo; `compute_next_restart_timestamp`), validación de retención (`validate_max_backups`, rango `1..=50`, por defecto `2`), escritura atómica (`0600`) y comparación de token en tiempo constante (`verify_token`).
- `src/models.rs`: Modelos serializables REST y WebSocket (`ServerStatus`, `ConsoleLine`, `MetricsSnapshot`, `InstalledFabricInfo`, `FtpInfo`, `BackupItem`, `BackupsListResponse`, `StatusResponse`, `DaemonConfigResponse`, `UpdateDaemonConfigRequest`, `CreateInstanceResponse`, `JavaRuntimeInfo`, `JavaRuntimesResponse`, `PluginItem`, `WsEvent`).
- `src/api.rs`: Router Axum, middleware `X-Auth-Token`, handlers REST `/api/*` (incluidos `/api/health`, `/api/status`, `/api/config`, `/api/java*`, `/api/instances`, `/api/eula/accept`, `/api/server/{stop-backup,restart-backup}`, `/api/backups*`) y WebSocket `/ws`.
- `src/instances.rs`: Aprovisionamiento automático de nuevas instancias aisladas (`create_new_instance`): detecta el siguiente índice libre `N >= 2` escaneando `~/.config/deneb-daemon/config*.toml` y probando disponibilidad TCP del puerto `8765 + N - 1`, crea `~/deneb_N/{server,server/mods,backups}`, genera un `auth_token` aleatorio, escribe atómicamente (`0600`) `config_N.toml` heredando las 5 rutas Java y `ftp_user`, crea y habilita la unidad `systemd` de usuario `deneb-daemon-N.service` (con rollback si falla), y verifica `/api/health` en `127.0.0.1:<port>`.
- `src/java_runtimes.rs`: Gestor bajo demanda de runtimes **Eclipse Temurin** (`8`, `16`, `17`, `21`, `25`) sin `sudo`: consulta estado/versión/tamaño/uso (`list_java_runtimes`), descarga oficial vía API Adoptium (`x64`/`aarch64`, priorizando JRE con fallback a JDK), extracción segura en `~/.local/share/deneb/java/temurin-<major>-jre` con staging + swap atómico (rechazando path traversal y symlinks que escapen), respeto de rutas `/opt/temurin-*-jre` existentes y borrado seguro solo si el runtime es gestionado y no está en uso.
- `src/backups.rs`: Motor de copias de seguridad `.tar.gz` en `backups_dir`: formato `Backup_<Día>_<MesInglés>_<Año>_<HH-MM>.tar.gz` (sufijos incrementales `_2`, `_3`, … ante colisiones en el mismo minuto), sidecar `.sha256` (FIPS 180-4 en Rust puro, limpiado en retención y borrado), empaquetado exclusivo de `mods/`, `plugins/`, `world/`, `usercache.json`, `ops.json`, `server.properties`, `whitelist.json` (omitiendo ausentes), retención configurable mediante `max_backups` (`enforce_retention_limit`), listado ordenado del más reciente al más antiguo (`is_latest`, `sha256` opcional), restauración segura con verificación `SHA-256` (compatible con backups legacy sin sidecar), *dry-run* de descompresión completa, *staging* + *swap* con rollback dentro de `data_dir` y persistencia del bloqueo post-restauración (`.restore_lock`).
- `src/minecraft/`: Módulo dividido por responsabilidad manteniendo intacta la API interna: `mod.rs` (`ServerManager`, `RuntimeState`, tickets WS efímeros de un solo uso `issue_ws_ticket`/`consume_ws_ticket`, config/estado/`broadcast_status`), `lifecycle.rs` (`start`/`stop`/`restart`, backups, comandos y Modo Mantenimiento FTP), `auto_restart.rs` (`spawn_auto_restart_task`, cuenta regresiva por `say` y reinicio programado con backup opcional), `parser.rs` (buffer circular de 500 líneas, detección de nivel y parseo de jugadores) y `fabric_detect.rs` (detección JAR Fabric incluyendo `26.1+`, EULA, selección y filtrado JVM para Temurin 8/16/17/21/25).
- `src/ftp.rs`: `check_ftp_available` (verifica unidad/binario de `vsftpd` y permisos `sudo -n -l` sin efectos secundarios), `start_ftp` y `stop_ftp`.
- `src/monitor.rs`: Tarea `tokio` cada 2 s con `System::new_with_specifics(...)` y reutilización de `Disks` que recopila CPU % del host, RAM total/usada del host, RAM RSS del PID Java y uptime; ejecuta en segundo plano (cada 30 s, sin bloquear el tick de 2 s) el cálculo del tamaño de `data_dir` y el espacio ocupado/total del disco del host.
- `src/players.rs`: Lectura de `whitelist.json` y `ops.json`, validación estricta de nombres de jugador y ejecución de `kick`, `whitelist add/remove` y `op/deop`.
- `src/properties.rs`: Lectura (devolviendo `[]` si el archivo aún no existe), escritura atómica preservando comentarios/orden y restauración a defaults estándar de Minecraft (`reset_properties_to_defaults`, respaldando previamente `server.properties.bak`).
- `src/mods.rs`: Listado de mods en `mods/`, `disable_mod` (solo deshabilitación segura `.jar` → `.jar.disabled`, sin symlinks ni path traversal) y `toggle_mod` (compatibilidad). La gestión de archivos/habilitación se realiza vía Modo Mantenimiento FTP.
- `src/plugins.rs`: Listado de plugins en `plugins/` y `plugins_disabled/` (`.jar` y `.jar.disabled`) y deshabilitación segura exclusivamente (`disable_plugin`, sin endpoints de habilitar, subir ni borrar).
- `src/datapacks.rs`: Listado de datapacks del mundo activo (`<level-name>/datapacks` y `datapacks_disabled`, soportando `.zip` y carpetas con `pack.mcmeta`) y deshabilitación segura exclusivamente (mueve a `<world>/datapacks_disabled`, sin endpoints de habilitar, subir ni borrar).
- `src/fabric.rs`: Consulta a `meta.fabricmc.net/v2/versions/{game,loader,installer}`, descarga del JAR autocontenido y reemplazo seguro con escritura de `.deneb-engine.json` (solo en estado `OFFLINE`).
- `src/software.rs`: Abstracción multi-motor para **Vanilla** (Mojang `version_manifest_v2.json`), **Paper** (PaperMC Fill v3 API con verificación SHA-256), **Fabric** (`1.14+`, reutilizando `fabric.rs`), **Forge** (clásico `< 1.17` por JAR y moderno `1.17+` por `@unix_args.txt` vía `promotions_slim.json` + `maven.minecraftforge.net`) y **NeoForge** (`1.20.2+`, `maven.neoforged.net`, `@unix_args.txt`). Ejecuta `--installServer` transmitiendo `stdout`/`stderr` en vivo a la consola WebSocket, gestiona `.deneb-engine.json` (`launch_mode`: `jar` | `args_file`) y realiza desinstalación limpia (`OFFLINE`) incluyendo `libraries/`, `run.sh`, `run.bat`, `user_jvm_args.txt` e instaladores/logs sin tocar mundos, addons ni `server.properties`.

#### `deneb-ui/`
- `package.json` / `package-lock.json` / `tsconfig.json` / `vite.config.ts`: Configuración y scripts de Vite, TypeScript y Tauri CLI.
- `public/icon.png`: Logotipo servido como favicon y en la cabecera/modal de la interfaz.
- `public/space-bg.jpg`: Fondo espacial opaco mostrado detrás del modal inicial de configuración del primer servidor (`#settings-modal.modal-backdrop-first-run`) cuando aún no hay perfiles guardados.
- `public/fonts/*.woff2`: Fuentes locales empaquetadas para uso 100 % offline: **Space Grotesk** variable (`space-grotesk-variable.woff2`, pesos `300..700`) para la interfaz general y **JetBrains Mono** (`jetbrains-mono-{400,500,600,700}.woff2`) para consola y datos técnicos.
- `public/icons/*.svg`: Conjunto exacto de 18 iconos SVG personalizados (`server-start`, `server-stop`, `server-restart`, `stop-backup`, `restart-backup`, `restore-backup`, `server-add`, `connection-refresh`, `settings-gear`, `maintenance-wrench`, `auto-restart-clock`, `tab-console`, `tab-players`, `tab-mods`, `tab-fabric`, `backup-delete`, `modal-close`, `warning`).
- `index.html`: Maquetación en **inglés** con navegación en dos niveles: barra lateral global (marca Deneb, lista de instancias, `Add Server` y `Settings`) + workspace por instancia con cabecera (`Copy Address`, estado, conexión), barra de control separada (**Power**: `Start`, `Stop`, `Restart` | **Transfer**: `Maintenance Mode (FTP)` / `Close Maintenance Mode (FTP)`), banner de servidor vacío, banner FTP dinámico, **8 pestañas** (`Overview` con 4 métricas con barras finas, resumen de instancia y `World Controls` colapsables por defecto; `Console` con filtros `INFO`/`WARN`/`ERROR`, `Hide Console Noise`, búsqueda con regex `/.../`, barra compacta de anuncios `say`/`tellraw` y consola `#000000` con placeholder `Enter a command...`; `Players` con filtro en vivo y sin nombres de archivo internos; `Addons` con `Mods`, `Plugins` y `Datapacks` en modo solo deshabilitación y barra de aviso FTP unificada; `Config` con `server.properties` y `MOTD Builder & Preview`; `Fabric Versions`; `Backup & Auto-Restart` en 2 columnas equilibradas; y `History` local con filtros por texto/categoría y exportación JSON/CSV), modal `#backups-modal`, modal de advertencia de 5 s y modal `Settings` / `Add Server` (con valores por defecto y opciones avanzadas plegables).
- `src/types.ts`: Interfaces TypeScript espejo de los modelos JSON del daemon y de Tauri (`ServerProfile`, `AppSettings`, `EndpointProbeResult`, `BackupItem`, `BackupsListResponse`, `StatusResponse`, `DaemonConfigResponse`, `CreateInstanceResponse`, `WsEvent`, etc.) más los tipos locales de auditoría en cliente (`HistoryCategory`, `HistoryOutcome`, `HistoryEntry`).
- `src/api.ts`: `normalizeEndpointUrl`, `extractEndpointHost`, `replaceEndpointPort`, carga/guardado y migración v1→v2 de `AppSettings`, `detectBestEndpoint` y `DaemonClient` para todos los endpoints REST (incluidos `/api/ws-ticket`, `/api/instances`, `stop-backup`, `restart-backup` y `/api/backups*`) más `getWsUrl(ticket)`.
- `src/icons.ts`: Cargador tipado con caché (`IconName`, `hydrateIcons`, `createIcon`) que inyecta los 18 SVG de `public/icons/*.svg` como `<svg>` inline heredando `currentColor` y opacidad de `:disabled`.
- `src/state.ts` / `src/ui.ts`: Estado global compartido (`AppState`, `state`, constantes, `getActiveProfile`) y utilidades DOM/formato/modales/callbacks (`$`, `showToast`, formateadores, `askConfirm`, `runApiAction`, `registerStatusRenderer`, `registerRefreshAll`).
- `src/overview.ts` / `src/console.ts` / `src/players.ts` / `src/mods.ts` / `src/fabric.ts` / `src/backups.ts` / `src/history.ts` / `src/settings.ts`: Módulos por vista y responsabilidad (resumen + energía/FTP/World Controls, consola con filtros/regex/anuncios, jugadores + whitelist/ops, mods alfabéticos + `server.properties`, actualizador Fabric, reloj analógico `1`–`12h` + backups/advertencia 5 s, historial local JSON/CSV, y selector/modal de configuración y creación de instancias).
- `src/main.ts`: Orquestador ligero (cambio de pestañas, reconexión con backoff exponencial y `connectSeq`, handshake WebSocket con ticket efímero vía `POST /api/ws-ticket`, sincronización de eventos y `bootstrap`).
- `src/styles.css` + `src/styles/*.css`: Tema oscuro minimalista de geometría recta dividido en 8 hojas modulares importadas en orden estricto (`base`, `layout`, `controls`, `console`, `views`, `modals`, `backups`, `overview-history`).
- `src-tauri/Cargo.toml` / `Cargo.lock` / `build.rs` / `capabilities/default.json` / `tauri.conf.json`: Configuración del contenedor nativo Tauri v2 (`com.deneb.manager`, ventana `Deneb` e iconos de escritorio).
- `src-tauri/src/lib.rs`: Comandos Tauri `get_settings` (con migración automática legacy), `save_settings` (`0600`) y `detect_best_endpoint` (normalización + ping paralelo 800 ms devolviendo capacidades y RAM del host).
- `src-tauri/src/main.rs`: Punto de entrada del binario nativo que delega en `deneb_ui_lib::run()`.

#### `deploy/`
- `deneb-daemon.service`: Plantilla de referencia de unidad `systemd` de usuario (`ExecStart=%h/deneb-daemon/deneb-daemon --config %h/.config/deneb-daemon/config.toml`).
- `setup-server.sh`: Instalador local directamente en el PC Servidor; no descarga JREs por defecto (se gestionan bajo demanda desde `deneb-ui`; `--install-java` permite preinstalar Temurin 8/16/17/21/25 sin `sudo` en `~/.local/share/deneb/java`), compila release, reemplaza el binario atómicamente, soporta `--new-instance` (`deneb_2` :8766, `deneb_3` :8767…, elevando `local_root` de `vsftpd` a `$HOME` en multi-instancia), crea `config*.toml` (`0600` con `umask 077`) con `auth_token` y `memory = "auto"`, habilita `linger`, arranca la unidad dedicada, valida `/api/health` e imprime URL y `auth_token`.
- `deploy.sh`: Despliegue remoto SSH/SCP desde el PC Cliente; no descarga JREs por defecto (soporta `--install-java` para preinstalar Temurin 8/16/17/21/25 sin `sudo` en `~/.local/share/deneb/java`), admite `<usuario@host>` o `TARGET`, `[--remote-build | --binary]` y `[--new-instance]` sin interrumpir instancias previas.

---

## 3. Contrato de Red (REST + WebSocket)

### Autenticación
- **HTTP REST:** Todos los endpoints bajo `/api/*` (salvo `/api/health`) exigen el header `X-Auth-Token: <auth_token>`; si falta o no coincide, devuelven `401 Unauthorized`.
- **`GET /api/health`:** Público para descubrimiento rápido; sin token válido devuelve únicamente `ok`, `service` y `auth_ok: false`. Cuando `auth_ok` es `true`, añade `version`, `status`, `total_ram_mb`, `server_jar_present`, `eula_accepted`, `ftp_available` y `data_dir`.
- **WebSocket (`/ws`):** Handshake mediante ticket efímero de un solo uso `?ticket=<ticket>` emitido por `POST /api/ws-ticket` (TTL 25 s; también admite header `X-Auth-Token` para clientes no navegador).

### Endpoints REST (`deneb-daemon/src/api.rs`)

| Método | Ruta | Propósito / Payload |
| --- | --- | --- |
| `GET` | `/api/health` | Health check rápido (ping principal/secundario), validación de token (`auth_ok`), RAM total y capacidades. |
| `GET` | `/api/status` | Estado completo (`status`, `installed_fabric`, `metrics`, `online_players`, `ftp`, `memory`, `total_ram_mb`, `server_jar_present`, `eula_accepted`, `ftp_available`, `data_dir`, `auto_restart_enabled`, `auto_restart_interval_minutes`, `auto_restart_backup`, `max_backups`, `next_auto_restart_at`, `restore_locked`). |
| `POST` | `/api/ws-ticket` | Emite un ticket aleatorio efímero de un solo uso (`{ "ticket", "expires_in_secs": 25 }`) para abrir `/ws?ticket=<ticket>` sin exponer `auth_token` en la URL. |
| `GET` | `/api/config` | Lee configuración editable (`memory`, `effective_memory`, `total_ram_mb`, `data_dir`, `backups_dir`, `java_8_bin`, `java_16_bin`, `java_17_bin`, `java_21_bin`, `java_25_bin`, `ftp_user`, `auto_restart_enabled`, `auto_restart_interval_minutes`, `auto_restart_backup`, `max_backups`) sin exponer `auth_token`. |
| `PUT` | `/api/config` | Valida y persiste atómicamente (`0600`) los campos anteriores en el `config*.toml` activo sin tocar `auth_token` ni el puerto; reprograma al instante el reinicio automático y aplica limpieza inmediata de backups antiguos si se redujo `max_backups`. |
| `GET` | `/api/java` | Lista los 5 runtimes Eclipse Temurin (`8`, `16`, `17`, `21`, `25`) con `{major, installed, managed, path, version, size_bytes, in_use}`. |
| `POST` | `/api/java/{major}/install` | Descarga y extrae bajo demanda Eclipse Temurin desde Adoptium (`x64`/`aarch64`, JRE con fallback a JDK) en `~/.local/share/deneb/java/temurin-<major>-jre` sin `sudo` (respeta rutas `/opt/temurin-*-jre` existentes). |
| `DELETE` | `/api/java/{major}` | Elimina un runtime gestionado si no está en uso por un servidor `ONLINE`/`STARTING`/`STOPPING` (rechaza borrar runtimes externos en `/opt`). |
| `POST` | `/api/instances` | Crea automáticamente la siguiente instancia aislada (`N >= 2`, puerto `8765 + N - 1`, `~/deneb_N/{server,backups}`, `config_N.toml` `0600` y unidad `systemd` de usuario `deneb-daemon-N.service`), verifica `/api/health` y devuelve `{instance_number, port, auth_token, data_dir, backups_dir}`. |
| `POST` | `/api/eula/accept` | Escribe `eula=true` en `data_dir/eula.txt` y emite actualización de estado. |
| `POST` | `/api/server/start` | Detecta JAR, valida existencia del JRE adecuado y lanza Minecraft Fabric (`nogui`). |
| `POST` | `/api/server/stop` | Apagado limpio (`save-all` → `stop` con timeout) sin crear copia de seguridad. |
| `POST` | `/api/server/restart` | Detiene limpiamente y vuelve a arrancar Minecraft sin crear copia de seguridad. |
| `POST` | `/api/server/stop-backup` | Detiene limpiamente (`save-all` → `stop`) y, una vez `OFFLINE`, crea copia de seguridad `.tar.gz` (retención según `max_backups`). |
| `POST` | `/api/server/restart-backup` | Detiene limpiamente, crea copia de seguridad `.tar.gz` en `OFFLINE` y vuelve a iniciar Minecraft automáticamente. |
| `POST` | `/api/server/command` | Envía comando a `stdin` de Java. Body: `{"command": "..."}`. |
| `GET` | `/api/backups` | Lista backups `Backup_*.tar.gz` ordenados del más reciente al más antiguo (`is_latest`), más `restore_locked` y `max_backups`. |
| `POST` | `/api/backups/restore` | Exige `OFFLINE` y `!restore_locked`; valida entradas del `.tar.gz`, reemplaza los elementos respaldados en `data_dir` y bloquea restauraciones hasta el próximo `ONLINE`. Body: `{"filename": "..."}`. |
| `DELETE` | `/api/backups/{filename}` | Elimina manualmente una copia de seguridad `Backup_*.tar.gz` específica. |
| `POST` | `/api/maintenance/enable` | Comprueba `ftp_available`, detiene únicamente el Java de esta instancia e inicia `vsftpd` (`sudo -n systemctl start`) → `MAINTENANCE_FTP`. |
| `POST` | `/api/maintenance/disable` | Detiene `vsftpd` (`sudo -n systemctl stop`) y deja la instancia en `OFFLINE` sin iniciar Minecraft automáticamente. |
| `GET` | `/api/players` | Devuelve `{online, whitelist, ops}`. |
| `POST` | `/api/players/refresh` | Envía `list` a Minecraft (si está encendido) y devuelve `{online, whitelist, ops}`. |
| `POST` | `/api/players/kick` | Expulsa un jugador. Body: `{"player": "...", "reason": "...?"}`. |
| `POST` | `/api/players/whitelist` | Gestiona whitelist. Body: `{"action": "add"\|"remove", "player": "..."}`. |
| `POST` | `/api/players/op` | Gestiona operadores. Body: `{"action": "op"\|"deop", "player": "..."}`. |
| `GET` | `/api/properties` | Lee `server.properties` (devuelve `entries: []` si no existe). |
| `PUT` | `/api/properties` | Guarda `server.properties` preservando comentarios. Body: `{"entries": [...]}`. |
| `POST` | `/api/properties/reset` | Respalda `server.properties` en `server.properties.bak` (si existe) y restaura los valores por defecto estándar de Minecraft. |
| `GET` | `/api/mods` | Lista `.jar` y `.jar.disabled` en `mods/` → `{"mods": [...]}`. |
| `POST` | `/api/mods/toggle` | Compatibilidad: renombra `.jar` ↔ `.jar.disabled`. Body: `{"filename": "..."}`. |
| `POST` | `/api/mods/disable` | Deshabilita exclusivamente un mod activo (`.jar` → `.jar.disabled`, rechaza symlinks y colisiones). Body: `{"filename": "..."}`. |
| `GET` | `/api/plugins` | Lista `.jar` y `.jar.disabled` en `plugins/` y `plugins_disabled/` → `{"plugins": [...]}`. |
| `POST` | `/api/plugins/disable` | Deshabilita exclusivamente un plugin activo (`.jar` → `.jar.disabled`, rechaza symlinks y colisiones). Body: `{"filename": "..."}`. |
| `GET` | `/api/datapacks` | Lista datapacks del mundo activo (`<level-name>/datapacks` y `datapacks_disabled`) → `{"world_name", "datapacks": [...]}`. |
| `POST` | `/api/datapacks/disable` | Deshabilita exclusivamente un datapack moviéndolo a `<world>/datapacks_disabled`. Body: `{"name": "..."}`. |
| `GET` | `/api/fabric/versions` | Compatibilidad: consulta `meta.fabricmc.net` y devuelve `{installed, game, loader, installer}`. |
| `POST` | `/api/fabric/update` | Compatibilidad: requiere `OFFLINE`; descarga y reemplaza el JAR Fabric desde `meta.fabricmc.net` y actualiza `.deneb-engine.json`. |
| `GET` | `/api/software/versions` | Devuelve el motor instalado actual (`.deneb-engine.json` o fallback legacy) y el catálogo unificado con motores disponibles por versión (`vanilla`, `paper`, `fabric` solo `1.14+`, `forge`, `neoforge` solo `1.20.2+`). |
| `GET` | `/api/software/paper/{mc_version}/builds` | Lista builds disponibles en PaperMC Fill v3 para una versión de Minecraft. |
| `GET` | `/api/software/forge/{mc_version}/builds` | Lista builds disponibles de Minecraft Forge (`promotions_slim.json` + Maven metadata). |
| `GET` | `/api/software/neoforge/{mc_version}/builds` | Lista builds disponibles de NeoForge (`1.20.2+`, `maven.neoforged.net`). |
| `POST` | `/api/software/install` | Requiere `OFFLINE`; instala/cambia a `vanilla`, `paper`, `fabric` (`1.14+`), `forge` o `neoforge` (`1.20.2+`). Para Forge/NeoForge ejecuta `--installServer` con streaming a consola en vivo; actualiza `.deneb-engine.json` (`launch_mode` / `args_file`) y limpia artefactos previos. |
| `DELETE` | `/api/software` | Requiere `OFFLINE`; elimina JARs del motor/instalador, logs, `libraries/`, `run.sh`, `run.bat`, `user_jvm_args.txt` y `.deneb-engine.json`, preservando mundos, `mods/`, `plugins/`, `server.properties` y backups. |

### Protocolo WebSocket (`/ws?ticket=...`)
- **Estados (`ServerStatus`):** `"OFFLINE"` | `"STARTING"` | `"ONLINE"` | `"STOPPING"` | `"MAINTENANCE_FTP"`.
- **Eventos Servidor → Cliente (`WsEvent`, campo `"type"`):**
  - `init`: estado inicial completo (`status`, `installed_fabric`, `metrics`, `online_players`, `ftp`, `memory`, `total_ram_mb`, `server_jar_present`, `eula_accepted`, `ftp_available`, `data_dir`, `auto_restart_enabled`, `auto_restart_interval_minutes`, `auto_restart_backup`, `max_backups`, `next_auto_restart_at`, `restore_locked`, `console_history` de hasta 500 líneas).
  - `console_line`: `{ "type": "console_line", "line": { "id", "timestamp", "level", "stream", "text" } }`
  - `status_changed`: `{ "type": "status_changed", "status", "installed_fabric", "ftp", "memory", "server_jar_present", "eula_accepted", "ftp_available", "data_dir", "auto_restart_enabled", "auto_restart_interval_minutes", "auto_restart_backup", "max_backups", "next_auto_restart_at", "restore_locked" }`
  - `metrics` *(cada 2 s)*: `{ "type": "metrics", "metrics": { "timestamp", "host_cpu_percent", "host_ram_total_bytes", "host_ram_used_bytes", "java_pid", "java_rss_bytes", "mc_uptime_secs", "host_uptime_secs", "instance_disk_bytes", "host_disk_total_bytes", "host_disk_used_bytes", "storage_updated_at" } }`
  - `players_updated`: `{ "type": "players_updated", "online_players": ["..."] }`
  - `pong`: `{ "type": "pong" }` *(respuesta unicast solo al remitente)*
- **Mensajes Cliente → Servidor (`WsClientMsg`):**
  - `{ "type": "ping" }`

---

## 4. Reglas Técnicas Inquebrantables

1. **Sin Docker ni RCON:** Minecraft Fabric corre siempre como subproceso hijo directo (`tokio::process::Command` con `nogui`) controlado vía `stdin`/`stdout`/`stderr`, con apagado limpio (`save-all` → `stop`) y buffer circular de 500 líneas.
2. **Multi-instancia, Rutas y RAM Dinámica:**
   - Soportar `--config <ruta>` para ejecutar instancias aisladas (`~/deneb/{server,backups}` en `:8765`, `~/deneb_2/{server,backups}` en `:8766`, etc.).
   - Expandir `~` al `$HOME` real y crear directorios automáticamente al iniciar.
   - Si `memory` es `"auto"` o vacío, calcular ~70 % de la RAM física (mínimo `2048M`) y lanzar Java con `-Xms2G -Xmx<límite>` **sin `-XX:+AlwaysPreTouch`**.
3. **Selección y Gestión Bajo Demanda de Java 8 / 16 / 17 / 21 / 25 (Minecraft `1.0` – `26.1+`):**
   - MC `1.0` – `1.16.5` → `minecraft.java_8_bin` (alias `java8_path`).
   - MC `1.17` – `1.17.1` → `minecraft.java_16_bin` (alias `java16_path`).
   - MC `1.18` – `1.20.4` → `minecraft.java_17_bin` (alias `java17_path`).
   - MC `1.20.5` – `1.21.11` → `minecraft.java_21_bin` (alias `java21_path`).
   - MC `26.1+` → `minecraft.java_25_bin` (alias `java25_path`).
   - Por defecto los runtimes se gestionan bajo demanda desde **Settings → Server (Daemon) → Java Runtimes** en `~/.local/share/deneb/java/temurin-<major>-jre` sin `sudo` (priorizando JRE con fallback a JDK), respetando cualquier ruta válida ya configurada en `/opt/temurin-<major>-jre/bin/java`.
   - `filter_jvm_args_for_java` filtra flags incompatibles para Java 8, 16, 17, 21 y 25, y asegura `-XX:+UnlockExperimentalVMOptions` antes de opciones experimentales de G1GC.
   - Validar existencia del binario en disco antes de arrancar y devolver un error claro indicando qué versión de Eclipse Temurin falta.
4. **Compatibilidad WebKitGTK en Linux (`deneb-ui`):**
   - Mantener `color-scheme: dark;` en `:root` y `html`.
   - Mantener en todos los `<select>` (incluido el selector de perfiles): `appearance: none; -webkit-appearance: none;`, fondo oscuro sólido (`#0f172a`), borde `#334155`, texto `#f1f5f9`, flecha SVG vía `background-image` (sin shorthand `background:`) y `select option, select optgroup { background-color: #0f172a; color: #f1f5f9; }`.
5. **Invariantes del Sistema de Copias de Seguridad (`deneb-daemon/src/backups.rs` + `deneb-ui`):**
   - **Retención configurable (`max_backups`, por defecto `2`, rango `1..=50`):** En `backups_dir` solo pueden existir como máximo `max_backups` archivos `Backup_*.tar.gz` en todo momento. Este límite se configura en la pestaña **Backup & Auto-Restart** (`Max backups`, `default = 2`, mínimo `1`, máximo `50`). Al crear una nueva copia, cualquier excedente más antiguo se elimina automáticamente; al reducir `max_backups` vía `PUT /api/config`, el daemon aplica `enforce_retention_limit` inmediatamente (previa confirmación en `deneb-ui` indicando cuántas copias se eliminarán si existen sobrantes).
   - **Formato exacto de nombre:** `Backup_<Día>_<MesInglés>_<Año>_<HH-MM>.tar.gz` (ejemplo `Backup_14_December_2026_00-36.tar.gz`, mes en inglés capitalizado `January`–`December` independiente del locale y hora 24h `HH-MM`).
   - **Whitelist exacta de respaldo:** Solo respalda y restaura desde `data_dir` las carpetas `mods/`, `plugins/` y `world/`, y los archivos `usercache.json`, `ops.json`, `server.properties` y `whitelist.json` (omitiendo sin error los opcionales que no existan).
   - **Ejecución exclusiva con servidor detenido (`OFFLINE` / `Stopped`):** Tanto la compresión (`Stop - Backup`, `Restart - Backup`, `auto_restart_backup`) como la restauración se ejecutan exclusivamente cuando el subproceso Java está completamente detenido (`ServerStatus::Offline`).
   - **Bloqueo post-restauración:** Tras completar una restauración, el daemon persiste `.restore_lock` y `restore_locked = true` (deshabilitando **Restore Backup** en la UI aunque el servidor siga apagado) hasta que el servidor vuelva a iniciar y ejecutarse (`ServerStatus::Online`).
   - **Indicador de uso y confirmación con contador de 5 segundos en Auto-Restart:** Tanto la tarjeta **Backups** de **Backup & Auto-Restart** (`X of Y backups used`) como el modal `#backups-modal` (`X of Y backups allowed`) muestran las copias actuales respecto al límite. Además, `auto_restart_backup` es `false` por defecto; activarlo en `deneb-ui` exige abrir un diálogo de advertencia dinámico (reflejando el `max_backups` vigente) sobre sobrescritura/eliminación de copias y completar una cuenta regresiva obligatoria de **5 segundos** (`5s` → `0s`) antes de habilitar el botón de confirmación (`Confirm (5s)` → `Confirm (0s)`). Desactivarlo no requiere espera.
6. **Privacidad y Seguridad (Prohibido Datos Personales en Git):**
   - Nunca incluir IPs privadas reales, hostnames personales, usuarios reales, rutas `/home/<usuario-real>/...`, tokens reales (`auth_token`) ni claves en archivos rastreados por Git.
   - `GET/PUT /api/config` nunca debe exponer ni sobrescribir `auth_token`.
   - Mantener validación contra path traversal en `mods.rs`, validación estricta de nombres/versiones y `sudo -n` restringido exclusivamente a `start`/`stop` del servicio FTP.
7. **Idioma, Pestañas, Iconos y Barra de Control (`deneb-ui`):**
   - **Idioma estándar en inglés:** Todos los textos visibles de la interfaz `deneb-ui` (`index.html`, `src/*.ts`, errores devueltos por `src-tauri/src/lib.rs`) deben mantenerse en **inglés**, con `#console-input` usando un placeholder limpio (`Enter a command...`) y `#console-output` sobre fondo negro puro (`#000000`).
   - **Navegación en dos niveles (barra lateral global + 8 pestañas de instancia) y addons en modo solo deshabilitación:** Barra lateral global (instancias, **Add Server**, **Settings**) + pestañas `Overview` (`Copy Address`, métricas clave con barras finas, almacenamiento de la instancia y uso/capacidad del disco del servidor, y `World Controls` colapsables), `Console` (filtros `INFO`/`WARN`/`ERROR`, `Hide Console Noise`, búsqueda regex `/.../` y anuncios rápidos `say`/`tellraw`), `Players` (sin exponer nombres de archivos internos en títulos, con filtro en `Online Players` e inputs uniformes), `Addons` (`Mods`, `Plugins` y `Datapacks` ordenados alfabéticamente únicamente con `Disable` y barra de aviso FTP unificada), `Config` (`server.properties` con `Reload`/`Reset Defaults`/`Save server.properties`/filtro + `MOTD Builder & Preview`), `Server Software` (Vanilla, Paper, Fabric `1.14+`, Forge y NeoForge `1.20.2+`, selector condicional, streaming de `--installServer` y desinstalación limpia), `Backup & Auto-Restart` (2 columnas equilibradas: **Auto-Restart** con reloj analógico interactivo `1`–`12` horas y advertencia de 5 s, y **Backups** con `Stop - Backup`, `Restart - Backup`, `Restore Backup`, `Max backups` y la lista de solo lectura `Existing Backups`) y `History` (registro local en cliente persistido en `localStorage`, filtrable y exportable a JSON/CSV).
   - **Disciplina de color:** Usar color semántico persistente (sin depender de `:hover`) en controles de ciclo de vida/energía (`Start`, `Stop`, `Restart`), `Maintenance Mode (FTP)` (abrir/cerrar), acciones de `Backup & Auto-Restart` (`Stop - Backup`, `Restart - Backup`, `Restore Backup`), estado en `Overview → Instance Summary`, tarjeta `Fabric Versions → Current Server Installation` y acciones en `History`, manteniendo neutros los controles secundarios rutinarios.
   - **Iconos adaptativos:** Utilizar exclusivamente los 18 iconos SVG en `deneb-ui/public/icons/*.svg` cargados vía `deneb-ui/src/icons.ts` (`.ui-icon` con `currentColor` para heredar estado normal/`:disabled`), manteniendo el prompt `>` de la consola en tipografía y la flecha de los `<select>` en CSS (`background-image`).
   - **Geometría estrictamente recta (`border-radius: 0`):** Todo elemento visual rectangular de `deneb-ui` (contenedores, tarjetas, botones, pestañas, inputs, selects, checkboxes, modales, toasts, badges y scrollbars) debe usar `border-radius: 0` (`--radius: 0; --radius-sm: 0;`), manteniendo `border-radius: 50%` únicamente en el dial circular del reloj analógico de `Auto-Restart` y en los puntos circulares indicadores de estado (`.conn-badge::before`, `.ftp-pulse`).
   - **Tipografía local 100 % offline (`Space Grotesk` + `JetBrains Mono`):** Cargar todas las fuentes exclusivamente mediante `@font-face` desde `/fonts/*.woff2` en `deneb-ui/public/fonts/` (`font-display: swap;`), sin `<link>` ni CDNs externos. Usar `--font-sans` (`Space Grotesk`) para la interfaz general y `--font-mono` (`JetBrains Mono` con `tabular-nums` en métricas, tiempos y contadores) para consola, IPs/puertos/tokens, reloj `Auto-Restart`, backups, mods, `server.properties` y versiones Fabric.
   - **Fondo espacial opaco en configuración inicial:** Cuando no existen perfiles guardados (`servers.length === 0`), `#settings-modal` aplica `.modal-backdrop-first-run` con `deneb-ui/public/space-bg.jpg` sobre un fondo sólido (`#05070d` + gradiente de oscurecimiento) para ocultar por completo el panel principal detrás, conservando el backdrop modal habitual cuando ya hay servidores guardados.
   - **Barra de control superior:** Contener los 3 botones de energía (**Power**: `Start`, `Stop`, `Restart`) visualmente separados de **Transfer** (`Maintenance Mode (FTP)` / `Close Maintenance Mode (FTP)`), junto al indicador de `Auto-Restart`.

---

## 5. Comandos de Compilación, Verificación y Despliegue

### `deneb-daemon` (Rust)
```bash
# Verificación rápida y pruebas unitarias
cargo check --manifest-path deneb-daemon/Cargo.toml
cargo test --manifest-path deneb-daemon/Cargo.toml

# Compilación de producción y limpieza de cachés locales
cargo build --release --manifest-path deneb-daemon/Cargo.toml
cargo clean --manifest-path deneb-daemon/Cargo.toml
```

### `deneb-ui` (Tauri v2 + Vite/TypeScript)
```bash
# Compilar frontend (TypeScript + Vite)
npm run build --prefix deneb-ui

# Verificar backend Rust de Tauri
cargo check --manifest-path deneb-ui/src-tauri/Cargo.toml

# Ejecutar en desarrollo o compilar paquete nativo de producción
cd deneb-ui && npm run tauri dev
cd deneb-ui && npm run tauri build
```

### Despliegue en Servidor Linux (`systemd` de usuario)
```bash
# Despliegue remoto SSH/SCP desde el PC Cliente
./deploy/deploy.sh usuario@192.168.1.100
./deploy/deploy.sh usuario@192.168.1.100 --new-instance
./deploy/deploy.sh usuario@192.168.1.100 --remote-build
./deploy/deploy.sh usuario@192.168.1.100 --binary
TARGET=usuario@mc.example.com ./deploy/deploy.sh

# Instalación local directamente en el PC Servidor
./deploy/setup-server.sh
./deploy/setup-server.sh --new-instance
```
