#!/usr/bin/env bash
set -euo pipefail

# Despliegue remoto de deneb-daemon en cualquier servidor Linux con systemd de usuario.
#
# Uso:
#   ./deploy/deploy.sh <usuario@host> [--name <nombre>] [--remote-build | --binary] [--new-instance] [--install-java]
#   TARGET=<usuario@host> ./deploy/deploy.sh [--name <nombre>] [--remote-build | --binary] [--new-instance] [--install-java]
#
# Ejemplos:
#   ./deploy/deploy.sh usuario@192.168.1.100
#   ./deploy/deploy.sh usuario@192.168.1.100 --name Zurvival
#   ./deploy/deploy.sh usuario@192.168.1.100 --new-instance --name "Modded SMP"
#   ./deploy/deploy.sh usuario@100.64.0.10 --remote-build
#   TARGET=usuario@mc.example.com ./deploy/deploy.sh --binary --new-instance --install-java

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
DAEMON_DIR="${ROOT_DIR}/deneb-daemon"

print_usage() {
  cat <<'EOF'
Uso:
  ./deploy/deploy.sh <usuario@host> [--name <nombre>] [--remote-build | --binary] [--new-instance] [--install-java]
  TARGET=<usuario@host> ./deploy/deploy.sh [--name <nombre>] [--remote-build | --binary] [--new-instance] [--install-java]

Opciones:
  --name <nombre> Nombre del servidor para la carpeta de instancia (~/<Nombre>-Deneb/{server,backups}),
                  preservando mayúsculas/minúsculas y sanitizando caracteres inseguros.
                  Si se omite, se usa ~/deneb (o ~/deneb_N con --new-instance).
  --remote-build  Transfiere el código fuente y compila nativamente en el servidor remoto.
  --binary        Compila localmente (--release) y transfiere el binario vía SCP.
  --new-instance  Crea automáticamente la siguiente instancia aislada (en :8766, :8767, etc.)
                  sin modificar ni detener las instancias existentes.
  --install-java  Preinstala sin sudo los runtimes Eclipse Temurin (8, 16, 17, 21, 25)
                  faltantes en ~/.local/share/deneb/java (por defecto se instalan bajo demanda desde deneb-ui).
  -h, --help      Muestra esta ayuda.

Por defecto (modo auto), compila en el servidor remoto si detecta cargo; en caso contrario,
compila localmente y transfiere el binario release.
EOF
}

sanitize_instance_dir_name() {
  local raw="$1"
  local cleaned prefix lower_tail stripped
  cleaned="$(printf '%s' "${raw}" | LC_ALL=C sed -E 's/[^A-Za-z0-9_]+/-/g; s/^-+//; s/-+$//')"
  prefix="${cleaned}"
  if [[ ${#prefix} -gt 6 ]]; then
    lower_tail="$(printf '%s' "${prefix: -6}" | tr '[:upper:]' '[:lower:]')"
    if [[ "${lower_tail}" == "-deneb" ]]; then
      stripped="$(printf '%s' "${prefix:0:${#prefix}-6}" | sed -E 's/-+$//')"
      if [[ "${stripped}" =~ [A-Za-z0-9] ]]; then
        prefix="${stripped}"
      fi
    fi
  fi
  if [[ ${#prefix} -gt 64 ]]; then
    prefix="$(printf '%s' "${prefix:0:64}" | sed -E 's/-+$//')"
  fi
  if ! [[ "${prefix}" =~ [A-Za-z0-9] ]]; then
    prefix="deneb"
  fi
  printf '%s-Deneb\n' "${prefix}"
}

REMOTE="${TARGET:-}"
BASE_PORT="${DENEB_BASE_PORT:-8765}"
MODE="auto"
NEW_INSTANCE="false"
INSTALL_JAVA="false"
SERVER_NAME=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --remote-build) MODE="remote"; shift ;;
    --binary) MODE="binary"; shift ;;
    --new-instance) NEW_INSTANCE="true"; shift ;;
    --install-java) INSTALL_JAVA="true"; shift ;;
    --name)
      if [[ $# -lt 2 || -z "$2" ]]; then
        echo "Error: --name requiere un valor no vacío." >&2
        exit 1
      fi
      SERVER_NAME="$2"
      shift 2
      ;;
    --name=*)
      SERVER_NAME="${1#--name=}"
      if [[ -z "${SERVER_NAME}" ]]; then
        echo "Error: --name requiere un valor no vacío." >&2
        exit 1
      fi
      shift
      ;;
    -h|--help)
      print_usage
      exit 0
      ;;
    -*)
      echo "Error: opción desconocida '$1'" >&2
      echo "" >&2
      print_usage >&2
      exit 1
      ;;
    *)
      if [[ -z "${REMOTE}" ]]; then
        REMOTE="$1"
      else
        echo "Error: argumento inesperado '$1'" >&2
        echo "" >&2
        print_usage >&2
        exit 1
      fi
      shift
      ;;
  esac
done

SANITIZED_DIR_BASE=""
if [[ -n "${SERVER_NAME}" ]]; then
  SANITIZED_DIR_BASE="$(sanitize_instance_dir_name "${SERVER_NAME}")"
fi

if [[ -z "${REMOTE}" ]]; then
  echo "Error: debes especificar el destino SSH (<usuario@host>) como argumento o mediante TARGET." >&2
  echo "" >&2
  print_usage >&2
  exit 1
fi

REMOTE_HOST="${REMOTE#*@}"

echo "==> Conectando con ${REMOTE}..."
ssh "${REMOTE}" 'mkdir -p "$HOME/deneb-daemon" "$HOME/.config/deneb-daemon" "$HOME/.config/systemd/user"'

if [[ "${INSTALL_JAVA}" == "true" ]]; then
  echo "==> Preinstalando runtimes Eclipse Temurin (8, 16, 17, 21, 25) faltantes sin sudo en ~/.local/share/deneb/java..."
  ssh "${REMOTE}" 'bash -s' <<'INSTALL_JAVA_EOF'
set -euo pipefail
case "$(uname -m)" in
  x86_64|amd64) ADOPTIUM_ARCH="x64" ;;
  aarch64|arm64) ADOPTIUM_ARCH="aarch64" ;;
  *) echo "Error: arquitectura no soportada: $(uname -m)" >&2; exit 1 ;;
esac
base_dir="$HOME/.local/share/deneb/java"
mkdir -p "${base_dir}"
for ver in 8 16 17 21 25; do
  opt_bin="/opt/temurin-${ver}-jre/bin/java"
  target_dir="${base_dir}/temurin-${ver}-jre"
  if [[ -x "${opt_bin}" ]]; then
    echo "    Temurin ${ver} detectado en ${opt_bin}; omitiendo descarga."
    continue
  fi
  if [[ -x "${target_dir}/bin/java" ]]; then
    echo "    Temurin ${ver} ya instalado en ${target_dir}; omitiendo descarga."
    continue
  fi
  installed=false
  for kind in jre jdk; do
    url="https://api.adoptium.net/v3/binary/latest/${ver}/ga/linux/${ADOPTIUM_ARCH}/${kind}/hotspot/normal/eclipse"
    tmp_dir="${base_dir}/.staging-temurin-${ver}-$$"
    rm -rf "${tmp_dir}" && mkdir -p "${tmp_dir}"
    echo "    Descargando Eclipse Temurin ${ver} ${kind^^} (${ADOPTIUM_ARCH}) en ${target_dir}..."
    if curl -fsSL "${url}" | tar -xz --strip-components=1 -C "${tmp_dir}" && [[ -x "${tmp_dir}/bin/java" ]]; then
      rm -rf "${target_dir}"
      mv "${tmp_dir}" "${target_dir}"
      installed=true
      break
    else
      rm -rf "${tmp_dir}"
    fi
  done
  if [[ "${installed}" != "true" ]]; then
    echo "Advertencia: no se pudo instalar Eclipse Temurin ${ver} (${ADOPTIUM_ARCH})." >&2
  fi
done
INSTALL_JAVA_EOF
else
  echo "==> Omitiendo descarga masiva de runtimes Java (instalación bajo demanda desde Settings -> Server (Daemon) en deneb-ui; usa --install-java para preinstalar)."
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
  ssh "${REMOTE}" 'rm -rf "$HOME/deneb-daemon/src-build" && mkdir -p "$HOME/deneb-daemon/src-build"'
  tar -C "${DAEMON_DIR}" --exclude='target' -czf - . | ssh "${REMOTE}" 'tar -C "$HOME/deneb-daemon/src-build" -xzf -'

  echo "==> Compilando deneb-daemon --release en ${REMOTE}, verificando hash/tamaño y limpiando staging..."
  ssh "${REMOTE}" '
    set -euo pipefail
    export PATH="$HOME/.cargo/bin:$PATH"
    BUILD_DIR="$HOME/deneb-daemon/src-build"
    BIN_SRC="${BUILD_DIR}/target/release/deneb-daemon"
    BIN_NEW="$HOME/deneb-daemon/deneb-daemon.new"
    cleanup_build() {
      rm -rf "${BUILD_DIR}"
    }
    trap cleanup_build EXIT

    hash_file() {
      if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk "{print \$1}"
      else
        shasum -a 256 "$1" | awk "{print \$1}"
      fi
    }

    cd "${BUILD_DIR}"
    cargo build --release
    cp "${BIN_SRC}" "${BIN_NEW}"
    chmod 755 "${BIN_NEW}"

    SRC_SIZE="$(wc -c < "${BIN_SRC}" | tr -d " ")"
    NEW_SIZE="$(wc -c < "${BIN_NEW}" | tr -d " ")"
    SRC_HASH="$(hash_file "${BIN_SRC}")"
    NEW_HASH="$(hash_file "${BIN_NEW}")"

    if [[ "${SRC_SIZE}" != "${NEW_SIZE}" || "${SRC_HASH}" != "${NEW_HASH}" ]]; then
      rm -f "${BIN_NEW}"
      echo "Error: el binario copiado no coincide en tamaño o SHA-256." >&2
      exit 1
    fi

    echo "    Verificación OK: ${NEW_SIZE} bytes · SHA-256 ${NEW_HASH}"
    mv -f "${BIN_NEW}" "$HOME/deneb-daemon/deneb-daemon"
  '
else
  echo "==> Compilando deneb-daemon --release localmente..."
  (cd "${DAEMON_DIR}" && cargo build --release)

  LOCAL_BIN="${DAEMON_DIR}/target/release/deneb-daemon"
  LOCAL_SIZE="$(wc -c < "${LOCAL_BIN}" | tr -d ' ')"
  if command -v sha256sum >/dev/null 2>&1; then
    LOCAL_HASH="$(sha256sum "${LOCAL_BIN}" | awk '{print $1}')"
  else
    LOCAL_HASH="$(shasum -a 256 "${LOCAL_BIN}" | awk '{print $1}')"
  fi

  echo "==> Transfiriendo binario release vía SCP (verificación SHA-256/tamaño y reemplazo atómico)..."
  scp "${LOCAL_BIN}" "${REMOTE}:deneb-daemon/deneb-daemon.new"
  ssh "${REMOTE}" "bash -s -- '${LOCAL_SIZE}' '${LOCAL_HASH}'" <<'VERIFY_BIN'
set -euo pipefail
EXPECTED_SIZE="$1"
EXPECTED_HASH="$2"
BIN_NEW="$HOME/deneb-daemon/deneb-daemon.new"

hash_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

ACTUAL_SIZE="$(wc -c < "${BIN_NEW}" | tr -d ' ')"
ACTUAL_HASH="$(hash_file "${BIN_NEW}")"

if [[ "${ACTUAL_SIZE}" != "${EXPECTED_SIZE}" || "${ACTUAL_HASH}" != "${EXPECTED_HASH}" ]]; then
  rm -f "${BIN_NEW}"
  echo "Error: verificación fallida del binario remoto (${ACTUAL_SIZE} vs ${EXPECTED_SIZE} bytes, hash ${ACTUAL_HASH} vs ${EXPECTED_HASH})." >&2
  exit 1
fi

chmod 755 "${BIN_NEW}"
mv -f "${BIN_NEW}" "$HOME/deneb-daemon/deneb-daemon"
echo "    Verificación OK: ${ACTUAL_SIZE} bytes · SHA-256 ${ACTUAL_HASH}"
VERIFY_BIN
fi

echo "==> Provisionando instancia y servicio systemd en ${REMOTE}..."
ssh "${REMOTE}" "bash -s -- '${NEW_INSTANCE}' '${REMOTE_HOST}' '${BASE_PORT}' '${SANITIZED_DIR_BASE}'" <<'REMOTE_SCRIPT'
set -euo pipefail

NEW_INSTANCE="$1"
DISPLAY_HOST="$2"
BASE_PORT="$3"
SANITIZED_DIR_BASE="${4:-}"

resolve_unique_dir_name() {
  local base="$1"
  local candidate="${base}"
  local suffix=2
  while [[ -e "${HOME}/${candidate}" ]]; do
    candidate="${base}-${suffix}"
    suffix=$((suffix + 1))
  done
  printf '%s\n' "${candidate}"
}

expand_tilde_value() {
  local val="$1"
  if [[ "${val}" == "~" ]]; then
    printf '%s\n' "${HOME}"
  elif [[ "${val}" == "~/"* ]]; then
    printf '%s/%s\n' "${HOME}" "${val#~/}"
  else
    printf '%s\n' "${val}"
  fi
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
  while [[ -f "${CFG_DIR}/config_${N}.toml" ]] || port_in_use_in_configs "$((BASE_PORT + N - 1))"; do
    N=$((N + 1))
  done
  PORT=$((BASE_PORT + N - 1))
  if [[ -n "${SANITIZED_DIR_BASE}" ]]; then
    DIR_NAME="$(resolve_unique_dir_name "${SANITIZED_DIR_BASE}")"
  else
    DIR_NAME="deneb_${N}"
  fi
  INSTANCE_NAME="${DIR_NAME}"
  DATA_DIR="$HOME/${DIR_NAME}/server"
  BACKUPS_DIR="$HOME/${DIR_NAME}/backups"
  CONFIG_FILE="${CFG_DIR}/config_${N}.toml"
  SERVICE_NAME="deneb-daemon-${N}.service"
  SERVICE_DESC="Deneb Minecraft Fabric Remote Management Daemon (Instance ${INSTANCE_NAME})"
else
  PORT="${BASE_PORT}"
  CONFIG_FILE="${CFG_DIR}/config.toml"
  SERVICE_NAME="deneb-daemon.service"
  SERVICE_DESC="Deneb Minecraft Fabric Remote Management Daemon"
  if [[ -n "${SANITIZED_DIR_BASE}" ]]; then
    if [[ ! -f "${CONFIG_FILE}" ]]; then
      DIR_NAME="$(resolve_unique_dir_name "${SANITIZED_DIR_BASE}")"
      INSTANCE_NAME="${DIR_NAME}"
      DATA_DIR="$HOME/${DIR_NAME}/server"
      BACKUPS_DIR="$HOME/${DIR_NAME}/backups"
    else
      EXISTING_DATA_DIR="$(awk -F= '/^[[:space:]]*data_dir[[:space:]]*=/ {sub(/^[[:space:]]*"/, "", $2); sub(/"[[:space:]]*$/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"
      EXISTING_BACKUPS_DIR="$(awk -F= '/^[[:space:]]*backups_dir[[:space:]]*=/ {sub(/^[[:space:]]*"/, "", $2); sub(/"[[:space:]]*$/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"
      DATA_DIR="$(expand_tilde_value "${EXISTING_DATA_DIR:-$HOME/${SANITIZED_DIR_BASE}/server}")"
      BACKUPS_DIR="$(expand_tilde_value "${EXISTING_BACKUPS_DIR:-$HOME/${SANITIZED_DIR_BASE}/backups}")"
      INSTANCE_NAME="${SANITIZED_DIR_BASE}"
    fi
  else
    INSTANCE_NAME="deneb"
    DATA_DIR="$HOME/deneb/server"
    BACKUPS_DIR="$HOME/deneb/backups"
  fi
fi

mkdir -p "${DATA_DIR}" "${DATA_DIR}/mods" "${BACKUPS_DIR}"

resolve_java_path() {
  local ver="$1"
  if [[ -x "/opt/temurin-${ver}-jre/bin/java" ]]; then
    echo "/opt/temurin-${ver}-jre/bin/java"
  else
    echo "$HOME/.local/share/deneb/java/temurin-${ver}-jre/bin/java"
  fi
}

CONFIG_CREATED=false
if [[ ! -f "${CONFIG_FILE}" ]]; then
  GENERATED_TOKEN="$(generate_token)"
  FTP_USER="${USER:-minecraft}"
  JAVA_8_BIN="$(resolve_java_path 8)"
  JAVA_16_BIN="$(resolve_java_path 16)"
  JAVA_17_BIN="$(resolve_java_path 17)"
  JAVA_21_BIN="$(resolve_java_path 21)"
  JAVA_25_BIN="$(resolve_java_path 25)"

  (
    umask 077
    cat > "${CONFIG_FILE}" <<EOF
# Configuración de deneb-daemon (${INSTANCE_NAME})

[server]
bind_host = "0.0.0.0"
port = ${PORT}
auth_token = "${GENERATED_TOKEN}"

[minecraft]
data_dir = "${DATA_DIR}"
backups_dir = "${BACKUPS_DIR}"
java_8_bin = "${JAVA_8_BIN}"
java_16_bin = "${JAVA_16_BIN}"
java_17_bin = "${JAVA_17_BIN}"
java_21_bin = "${JAVA_21_BIN}"
java_25_bin = "${JAVA_25_BIN}"
memory = "auto"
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
  )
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
  echo "y asignar un server-port distinto en server.properties (ej. $((25565 + PORT - BASE_PORT)))."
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
