#!/usr/bin/env bash
set -euo pipefail

# Despliegue remoto de deneb-daemon en cualquier servidor Linux con systemd de usuario.
#
# Uso:
#   ./deploy/deploy.sh <usuario@host> [--remote-build | --binary] [--new-instance]
#   TARGET=<usuario@host> ./deploy/deploy.sh [--remote-build | --binary] [--new-instance]
#
# Ejemplos:
#   ./deploy/deploy.sh usuario@192.168.1.100
#   ./deploy/deploy.sh usuario@192.168.1.100 --new-instance
#   ./deploy/deploy.sh usuario@100.64.0.10 --remote-build
#   TARGET=usuario@mc.example.com ./deploy/deploy.sh --binary --new-instance

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
DAEMON_DIR="${ROOT_DIR}/deneb-daemon"

print_usage() {
  cat <<'EOF'
Uso:
  ./deploy/deploy.sh <usuario@host> [--remote-build | --binary] [--new-instance]
  TARGET=<usuario@host> ./deploy/deploy.sh [--remote-build | --binary] [--new-instance]

Opciones:
  --remote-build  Transfiere el código fuente y compila nativamente en el servidor remoto.
  --binary        Compila localmente (--release) y transfiere el binario vía SCP.
  --new-instance  Crea automáticamente la siguiente instancia aislada (deneb_2 :8766,
                  deneb_3 :8767, etc.) sin modificar ni detener las instancias existentes.
  -h, --help      Muestra esta ayuda.

Por defecto (modo auto), compila en el servidor remoto si detecta cargo; en caso contrario,
compila localmente y transfiere el binario release.
EOF
}

REMOTE="${TARGET:-}"
MODE="auto"
NEW_INSTANCE="false"

for arg in "$@"; do
  case "$arg" in
    --remote-build) MODE="remote" ;;
    --binary) MODE="binary" ;;
    --new-instance) NEW_INSTANCE="true" ;;
    -h|--help)
      print_usage
      exit 0
      ;;
    -*)
      echo "Error: opción desconocida '$arg'" >&2
      echo "" >&2
      print_usage >&2
      exit 1
      ;;
    *)
      if [[ -z "${REMOTE}" ]]; then
        REMOTE="$arg"
      else
        echo "Error: argumento inesperado '$arg'" >&2
        echo "" >&2
        print_usage >&2
        exit 1
      fi
      ;;
  esac
done

if [[ -z "${REMOTE}" ]]; then
  echo "Error: debes especificar el destino SSH (<usuario@host>) como argumento o mediante TARGET." >&2
  echo "" >&2
  print_usage >&2
  exit 1
fi

REMOTE_HOST="${REMOTE#*@}"

echo "==> Conectando con ${REMOTE}..."
ssh "${REMOTE}" 'mkdir -p "$HOME/deneb-daemon" "$HOME/.config/deneb-daemon" "$HOME/.config/systemd/user"'

echo "==> Verificando runtimes Eclipse Temurin JRE (8, 17, 21) en ${REMOTE}..."
MISSING_JRES="$(ssh "${REMOTE}" '
  missing=""
  for ver in 8 17 21; do
    if [ ! -x "/opt/temurin-${ver}-jre/bin/java" ]; then
      missing="${missing} ${ver}"
    fi
  done
  echo "${missing# }"
')"

if [[ -n "${MISSING_JRES}" ]]; then
  echo "==> Instalando Eclipse Temurin JRE faltantes (${MISSING_JRES}) en /opt/..."
  JRE_CMD='set -euo pipefail
case "$(uname -m)" in
  x86_64|amd64) ADOPTIUM_ARCH="x64" ;;
  aarch64|arm64) ADOPTIUM_ARCH="aarch64" ;;
  *) echo "Error: arquitectura no soportada: $(uname -m)" >&2; exit 1 ;;
esac
for ver in '"${MISSING_JRES}"'; do
  target_dir="/opt/temurin-${ver}-jre"
  if [ -x "${target_dir}/bin/java" ]; then
    echo "    Temurin ${ver} JRE ya existe en ${target_dir}; omitiendo descarga."
    continue
  fi
  url="https://api.adoptium.net/v3/binary/latest/${ver}/ga/linux/${ADOPTIUM_ARCH}/jre/hotspot/normal/eclipse"
  echo "    Descargando Eclipse Temurin ${ver} JRE (${ADOPTIUM_ARCH}) en ${target_dir}..."
  sudo mkdir -p "${target_dir}"
  curl -fSL "${url}" | sudo tar -xz --strip-components=1 -C "${target_dir}"
  sudo chmod -R a+rX "${target_dir}"
done'
  ssh -t "${REMOTE}" "bash -c $(printf '%q' "${JRE_CMD}")"
else
  echo "    Eclipse Temurin JRE 8, 17 y 21 ya están instalados en /opt/; omitiendo descarga."
fi

if [[ "${MODE}" == "auto" ]]; then
  if ssh "${REMOTE}" 'command -v cargo >/dev/null 2>&1 || [ -x "$HOME/.cargo/bin/cargo" ]'; then
    echo "==> Rust detectado en el servidor remoto: usando compilación remota nativa."
    MODE="remote"
  else
    echo "==> Rust no detectado en el servidor remoto: compilando binario release localmente."
    MODE="binary"
  fi
fi

if [[ "${MODE}" == "remote" ]]; then
  echo "==> Transfiriendo código fuente de deneb-daemon a ${REMOTE}..."
  ssh "${REMOTE}" 'mkdir -p "$HOME/deneb-daemon/src-build"'
  tar -C "${DAEMON_DIR}" --exclude='target' -czf - . | ssh "${REMOTE}" 'tar -C "$HOME/deneb-daemon/src-build" -xzf -'

  echo "==> Compilando deneb-daemon --release en ${REMOTE}..."
  ssh "${REMOTE}" '
    set -euo pipefail
    export PATH="$HOME/.cargo/bin:$PATH"
    cd "$HOME/deneb-daemon/src-build"
    cargo build --release
    cp "$HOME/deneb-daemon/src-build/target/release/deneb-daemon" "$HOME/deneb-daemon/deneb-daemon.new"
    chmod 755 "$HOME/deneb-daemon/deneb-daemon.new"
    mv -f "$HOME/deneb-daemon/deneb-daemon.new" "$HOME/deneb-daemon/deneb-daemon"
  '
else
  echo "==> Compilando deneb-daemon --release localmente..."
  (cd "${DAEMON_DIR}" && cargo build --release)

  echo "==> Transfiriendo binario release vía SCP (reemplazo atómico sin detener otras instancias)..."
  scp "${DAEMON_DIR}/target/release/deneb-daemon" "${REMOTE}:deneb-daemon/deneb-daemon.new"
  ssh "${REMOTE}" 'chmod 755 "$HOME/deneb-daemon/deneb-daemon.new" && mv -f "$HOME/deneb-daemon/deneb-daemon.new" "$HOME/deneb-daemon/deneb-daemon"'
fi

echo "==> Provisionando instancia y servicio systemd en ${REMOTE}..."
ssh "${REMOTE}" "bash -s -- '${NEW_INSTANCE}' '${REMOTE_HOST}'" <<'REMOTE_SCRIPT'
set -euo pipefail

NEW_INSTANCE="$1"
DISPLAY_HOST="$2"

calc_70pct_ram() {
  local mem_kb total_mb seventy rounded
  mem_kb="$(awk '/^MemTotal:/ {print $2; exit}' /proc/meminfo 2>/dev/null || echo 4194304)"
  total_mb=$(( mem_kb / 1024 ))
  seventy=$(( (total_mb * 70) / 100 ))
  if (( seventy >= 2048 )); then
    rounded=$(( (seventy / 256) * 256 ))
  else
    rounded=2048
  fi
  if (( rounded < 2048 )); then
    rounded=2048
  fi
  echo "${rounded}M"
}

port_in_use_in_configs() {
  local port="$1"
  local cfg_dir="$HOME/.config/deneb-daemon"
  grep -Eq "^[[:space:]]*port[[:space:]]*=[[:space:]]*${port}([[:space:]]|$)" "${cfg_dir}"/config*.toml 2>/dev/null
}

generate_token() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 24
  else
    head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n'
  fi
}

CFG_DIR="$HOME/.config/deneb-daemon"
UNIT_DIR="$HOME/.config/systemd/user"
mkdir -p "${CFG_DIR}" "${UNIT_DIR}"

if [[ "${NEW_INSTANCE}" == "true" ]]; then
  N=2
  while [[ -f "${CFG_DIR}/config_${N}.toml" ]] || port_in_use_in_configs "$((8765 + N - 1))"; do
    N=$((N + 1))
  done
  INSTANCE_NAME="deneb_${N}"
  PORT=$((8765 + N - 1))
  DATA_DIR="$HOME/deneb_${N}/server"
  BACKUPS_DIR="$HOME/deneb_${N}/backups"
  CONFIG_FILE="${CFG_DIR}/config_${N}.toml"
  SERVICE_NAME="deneb-daemon-${N}.service"
  SERVICE_DESC="Deneb Minecraft Fabric Remote Management Daemon (Instancia ${INSTANCE_NAME})"
else
  INSTANCE_NAME="deneb"
  PORT=8765
  DATA_DIR="$HOME/deneb/server"
  BACKUPS_DIR="$HOME/deneb/backups"
  CONFIG_FILE="${CFG_DIR}/config.toml"
  SERVICE_NAME="deneb-daemon.service"
  SERVICE_DESC="Deneb Minecraft Fabric Remote Management Daemon"
fi

mkdir -p "${DATA_DIR}" "${DATA_DIR}/mods" "${BACKUPS_DIR}"

CONFIG_CREATED=false
if [[ ! -f "${CONFIG_FILE}" ]]; then
  GENERATED_TOKEN="$(generate_token)"
  AUTO_MEM="$(calc_70pct_ram)"
  FTP_USER="${USER:-minecraft}"

  cat > "${CONFIG_FILE}" <<EOF
# Configuración de deneb-daemon (${INSTANCE_NAME})

[server]
bind_host = "0.0.0.0"
port = ${PORT}
auth_token = "${GENERATED_TOKEN}"

[minecraft]
data_dir = "${DATA_DIR}"
backups_dir = "${BACKUPS_DIR}"
java_8_bin = "/opt/temurin-8-jre/bin/java"
java_17_bin = "/opt/temurin-17-jre/bin/java"
java_21_bin = "/opt/temurin-21-jre/bin/java"
memory = "${AUTO_MEM}"
stop_timeout_secs = 45
auto_restart_enabled = false
auto_restart_interval_minutes = 360
auto_restart_backup = false
max_backups = 2
jvm_args = [
  "-XX:+UseG1GC",
  "-XX:+ParallelRefProcEnabled",
  "-XX:MaxGCPauseMillis=200",
  "-XX:+UnlockExperimentalVMOptions",
  "-XX:+DisableExplicitGC",
  "-XX:G1NewSizePercent=30",
  "-XX:G1MaxNewSizePercent=40",
  "-XX:G1HeapRegionSize=8M",
  "-XX:G1ReservePercent=20",
  "-XX:G1HeapWastePercent=5",
  "-XX:G1MixedGCCountTarget=4",
  "-XX:InitiatingHeapOccupancyPercent=15",
  "-XX:G1MixedGCLiveThresholdPercent=90",
  "-XX:G1RSetUpdatingPauseTimePercent=5",
  "-XX:SurvivorRatio=32",
  "-XX:+PerfDisableSharedMem",
  "-XX:MaxTenuringThreshold=1",
]

[ftp]
service_name = "vsftpd"
systemctl_bin = "/usr/bin/systemctl"
ftp_port = 21
ftp_user = "${FTP_USER}"
EOF
  chmod 600 "${CONFIG_FILE}"
  CONFIG_CREATED=true
else
  EXISTING_PORT="$(awk -F= '/^[[:space:]]*port[[:space:]]*=/ {gsub(/[[:space:]]/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"
  if [[ -n "${EXISTING_PORT}" ]]; then
    PORT="${EXISTING_PORT}"
  fi
fi

cat > "${UNIT_DIR}/${SERVICE_NAME}" <<EOF
[Unit]
Description=${SERVICE_DESC}
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=%h/deneb-daemon
Environment=DENEB_CONFIG=${CONFIG_FILE}
Environment=RUST_LOG=deneb_daemon=info,tower_http=warn
ExecStart=%h/deneb-daemon/deneb-daemon --config ${CONFIG_FILE}
Restart=on-failure
RestartSec=5
TimeoutStopSec=60
KillMode=mixed

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload
systemctl --user enable "${SERVICE_NAME}"
systemctl --user restart "${SERVICE_NAME}"
loginctl enable-linger "$USER" 2>/dev/null || true

HEALTH_OK=false
for _ in $(seq 1 12); do
  if HEALTH_OUT="$(curl -fsS --max-time 2 "http://127.0.0.1:${PORT}/api/health" 2>/dev/null)"; then
    echo "==> Salud local OK: ${HEALTH_OUT}"
    HEALTH_OK=true
    break
  fi
  sleep 0.5
done

if [[ "${HEALTH_OK}" != "true" ]]; then
  echo "Advertencia: /api/health no respondió en el puerto ${PORT}." >&2
  systemctl --user --no-pager status "${SERVICE_NAME}" || true
fi

TOKEN_VALUE="$(awk -F= '/^[[:space:]]*auth_token[[:space:]]*=/ {gsub(/^[[:space:]]*"|"[[:space:]]*$/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"

echo ""
echo "================================================================="
echo "  Despliegue completado (${INSTANCE_NAME})"
echo "  Servicio systemd : ${SERVICE_NAME}"
echo "  Configuración    : ${CONFIG_FILE}"
echo "  Datos Minecraft  : ${DATA_DIR}"
echo "  Backups          : ${BACKUPS_DIR}"
echo "  URL del daemon   : http://${DISPLAY_HOST}:${PORT}"
if [[ "${CONFIG_CREATED}" == "true" ]]; then
  echo "  auth_token (nuevo): ${TOKEN_VALUE}"
else
  echo "  auth_token       : ${TOKEN_VALUE}"
fi
echo "================================================================="
if [[ "${NEW_INSTANCE}" == "true" ]]; then
  echo "Nota multi-instancia: recuerda abrir el puerto ${PORT}/tcp en el firewall"
  echo "y asignar un server-port distinto en server.properties (ej. $((25565 + PORT - 8765)))."
fi
REMOTE_SCRIPT

echo ""
echo "==> Verificando requisitos de Modo Mantenimiento (vsftpd y /etc/sudoers.d/deneb-ftp) en ${REMOTE}..."
FTP_STATUS="$(ssh "${REMOTE}" '
  has_vsftpd=0
  if command -v vsftpd >/dev/null 2>&1 || [ -x /usr/sbin/vsftpd ] || [ -x /usr/bin/vsftpd ]; then
    has_vsftpd=1
  fi
  has_sudoers=0
  if [ -f /etc/sudoers.d/deneb-ftp ] || sudo -n test -f /etc/sudoers.d/deneb-ftp 2>/dev/null || \
     (sudo -n -l /usr/bin/systemctl start vsftpd >/dev/null 2>&1 && sudo -n -l /usr/bin/systemctl stop vsftpd >/dev/null 2>&1); then
    has_sudoers=1
  fi
  echo "${has_vsftpd}:${has_sudoers}"
')"

if [[ "${FTP_STATUS}" == "1:1" ]]; then
  echo "    Modo Mantenimiento (FTP) listo: vsftpd y /etc/sudoers.d/deneb-ftp detectados."
elif [[ "${FTP_STATUS}" == "1:0" ]]; then
  echo "    vsftpd está instalado, pero falta /etc/sudoers.d/deneb-ftp. Creando regla sudoers (0440)..."
  SUDOERS_CMD='set -euo pipefail
FTP_USER="${USER:-$(id -un)}"
TMP_FILE="$(mktemp)"
printf "%s\n" "${FTP_USER} ALL=(root) NOPASSWD: /usr/bin/systemctl start vsftpd, /usr/bin/systemctl stop vsftpd" > "${TMP_FILE}"
chmod 0440 "${TMP_FILE}"
sudo visudo -cf "${TMP_FILE}" >/dev/null
sudo install -m 0440 -o root -g root "${TMP_FILE}" /etc/sudoers.d/deneb-ftp
rm -f "${TMP_FILE}"
sudo visudo -cf /etc/sudoers.d/deneb-ftp'
  if ssh -t "${REMOTE}" "bash -c $(printf '%q' "${SUDOERS_CMD}")"; then
    echo "    Regla /etc/sudoers.d/deneb-ftp creada y validada correctamente."
    echo "    Nota: si cambiaste la ruta del servidor o vsftpd tenía otra configuración, ejecuta ./deploy/setup-server.sh en el servidor para asegurar local_root."
  else
    echo "AVISO: no se pudo crear /etc/sudoers.d/deneb-ftp automáticamente." >&2
    echo "       Para habilitar el Modo Mantenimiento (FTP), ejecuta ./deploy/setup-server.sh en el servidor." >&2
  fi
else
  echo "AVISO: vsftpd no está instalado en ${REMOTE} (y/o falta /etc/sudoers.d/deneb-ftp)." >&2
  echo "       El daemon y Minecraft funcionarán con normalidad, pero el Modo Mantenimiento (FTP)" >&2
  echo "       aparecerá deshabilitado hasta ejecutar ./deploy/setup-server.sh en el servidor" >&2
  echo "       (o instalar vsftpd y configurar /etc/sudoers.d/deneb-ftp según el README)." >&2
fi
