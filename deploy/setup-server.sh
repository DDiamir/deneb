#!/usr/bin/env bash
set -euo pipefail

# Instalación local de deneb-daemon directamente en el PC Servidor (Linux con systemd de usuario).
#
# Uso:
#   ./deploy/setup-server.sh                 # Instala o actualiza la instancia principal (deneb, puerto 8765)
#   ./deploy/setup-server.sh --name Zurvival # Instala en ~/Zurvival-Deneb/{server,backups} (puerto 8765)
#   ./deploy/setup-server.sh --new-instance  # Crea automáticamente la siguiente instancia aislada (deneb_2 :8766, deneb_3 :8767...)
#   ./deploy/setup-server.sh --install-java  # Preinstala runtimes Eclipse Temurin (8, 16, 17, 21, 25) sin sudo

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
DAEMON_DIR="${ROOT_DIR}/deneb-daemon"

NEW_INSTANCE=false
INSTALL_JAVA=false
SERVER_NAME=""
BASE_PORT="${DENEB_BASE_PORT:-8765}"

print_usage() {
  cat <<'EOF'
Uso:
  ./deploy/setup-server.sh [--name <nombre>] [--new-instance] [--install-java]

Opciones:
  --name <nombre> Nombre del servidor para la carpeta de instancia (~/<Nombre>-Deneb/{server,backups}),
                  preservando mayúsculas/minúsculas y sanitizando caracteres inseguros.
                  Si se omite, se usa ~/deneb (o ~/deneb_N con --new-instance).
  --new-instance  Escanea instancias existentes y crea automáticamente la siguiente instancia
                  aislada (en :8766, :8767, etc.) sin tocar las previas.
  --install-java  Preinstala sin sudo los runtimes Eclipse Temurin (8, 16, 17, 21, 25)
                  faltantes en ~/.local/share/deneb/java (por defecto se instalan bajo demanda desde deneb-ui).
  -h, --help      Muestra esta ayuda.
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --new-instance) NEW_INSTANCE=true; shift ;;
    --install-java) INSTALL_JAVA=true; shift ;;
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
    *)
      echo "Error: opción desconocida '$1'" >&2
      echo "" >&2
      print_usage >&2
      exit 1
      ;;
  esac
done

export PATH="$HOME/.cargo/bin:$PATH"

if ! command -v cargo >/dev/null 2>&1; then
  echo "Error: Rust (cargo) no está instalado en este equipo." >&2
  echo "Instálalo con: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
  exit 1
fi

port_in_use_in_configs() {
  local port="$1"
  local cfg_dir="$HOME/.config/deneb-daemon"
  grep -Eq "^[[:space:]]*port[[:space:]]*=[[:space:]]*${port}([[:space:]]|$)" "${cfg_dir}"/config*.toml 2>/dev/null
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

generate_token() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 24
  else
    head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n'
  fi
}

ensure_temurin_jres() {
  local arch ver base_dir opt_bin target_dir tmp_dir url kind installed
  case "$(uname -m)" in
    x86_64|amd64) arch="x64" ;;
    aarch64|arm64) arch="aarch64" ;;
    *)
      echo "Error: arquitectura no soportada por Adoptium en este instalador: $(uname -m)" >&2
      return 1
      ;;
  esac

  base_dir="$HOME/.local/share/deneb/java"
  mkdir -p "${base_dir}"
  echo "==> Preinstalando runtimes Eclipse Temurin (8, 16, 17, 21, 25) faltantes sin sudo en ${base_dir}..."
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
      url="https://api.adoptium.net/v3/binary/latest/${ver}/ga/linux/${arch}/${kind}/hotspot/normal/eclipse"
      tmp_dir="${base_dir}/.staging-temurin-${ver}-$$"
      rm -rf "${tmp_dir}" && mkdir -p "${tmp_dir}"
      echo "    Descargando Eclipse Temurin ${ver} ${kind^^} (${arch}) en ${target_dir}..."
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
      echo "Advertencia: no se pudo instalar Eclipse Temurin ${ver} (${arch})." >&2
    fi
  done
}

resolve_java_path() {
  local ver="$1"
  if [[ -x "/opt/temurin-${ver}-jre/bin/java" ]]; then
    echo "/opt/temurin-${ver}-jre/bin/java"
  else
    echo "$HOME/.local/share/deneb/java/temurin-${ver}-jre/bin/java"
  fi
}

set_vsftpd_option() {
  local conf_file="$1"
  local key="$2"
  local val="$3"
  if sudo grep -Eq "^[[:space:]]*${key}=" "${conf_file}"; then
    sudo sed -i -E "s|^[[:space:]]*${key}=.*|${key}=${val}|" "${conf_file}"
  else
    printf '%s=%s\n' "${key}" "${val}" | sudo tee -a "${conf_file}" >/dev/null
  fi
}

configure_vsftpd_and_sudoers() {
  local server_dir="$1"
  local ftp_user="${USER:-$(id -un)}"
  local vsftpd_conf="/etc/vsftpd.conf"
  local sudoers_file="/etc/sudoers.d/deneb-ftp"
  local tmp_sudoers=""

  echo "==> Configurando Modo Mantenimiento (vsftpd y sudoers)..."

  if ! command -v vsftpd >/dev/null 2>&1 && [[ ! -x /usr/sbin/vsftpd ]] && [[ ! -x /usr/bin/vsftpd ]]; then
    echo "    vsftpd no detectado; intentando instalación automática..."
    if command -v apt-get >/dev/null 2>&1; then
      sudo apt-get update && sudo apt-get install -y vsftpd
    elif command -v pacman >/dev/null 2>&1; then
      sudo pacman -S --needed --noconfirm vsftpd
    elif command -v dnf >/dev/null 2>&1; then
      sudo dnf install -y vsftpd
    else
      echo "Advertencia: no se pudo instalar vsftpd automáticamente. Instálalo manualmente para usar Modo Mantenimiento (FTP)." >&2
      return 0
    fi
    sudo systemctl disable --now vsftpd 2>/dev/null || true
  fi

  if [[ ! -f "${vsftpd_conf}" ]] && [[ -f /etc/vsftpd/vsftpd.conf ]]; then
    vsftpd_conf="/etc/vsftpd/vsftpd.conf"
  fi

  local desired_root="${server_dir}"
  local has_extra_instances=false
  if compgen -G "${HOME}/.config/deneb-daemon/config_*.toml" >/dev/null 2>&1; then
    has_extra_instances=true
  fi
  if [[ "${NEW_INSTANCE}" == "true" ]] || [[ "${has_extra_instances}" == "true" ]]; then
    desired_root="${HOME}"
  elif [[ -f "${vsftpd_conf}" ]] && sudo grep -Eq "^[[:space:]]*local_root=${HOME}[[:space:]]*$" "${vsftpd_conf}"; then
    desired_root="${HOME}"
  fi

  if [[ ! -f "${vsftpd_conf}" ]]; then
    printf '%s\n' \
      'listen=YES' \
      'listen_ipv6=NO' \
      'anonymous_enable=NO' \
      'local_enable=YES' \
      'write_enable=YES' \
      'local_umask=022' \
      'chroot_local_user=YES' \
      'allow_writeable_chroot=YES' \
      "local_root=${desired_root}" \
      | sudo tee "${vsftpd_conf}" >/dev/null
  else
    set_vsftpd_option "${vsftpd_conf}" "listen" "YES"
    set_vsftpd_option "${vsftpd_conf}" "listen_ipv6" "NO"
    set_vsftpd_option "${vsftpd_conf}" "anonymous_enable" "NO"
    set_vsftpd_option "${vsftpd_conf}" "local_enable" "YES"
    set_vsftpd_option "${vsftpd_conf}" "write_enable" "YES"
    set_vsftpd_option "${vsftpd_conf}" "local_umask" "022"
    set_vsftpd_option "${vsftpd_conf}" "chroot_local_user" "YES"
    set_vsftpd_option "${vsftpd_conf}" "allow_writeable_chroot" "YES"
    set_vsftpd_option "${vsftpd_conf}" "local_root" "${desired_root}"
  fi

  echo "    ${vsftpd_conf} actualizado (local_root=${desired_root})."

  if sudo systemctl is-active --quiet vsftpd 2>/dev/null; then
    echo "    vsftpd estaba activo; reiniciando para aplicar la configuración..."
    sudo systemctl restart vsftpd
  fi

  tmp_sudoers="$(mktemp)"
  printf '%s\n' \
    "${ftp_user} ALL=(root) NOPASSWD: /usr/bin/systemctl start vsftpd, /usr/bin/systemctl stop vsftpd" \
    > "${tmp_sudoers}"
  chmod 0440 "${tmp_sudoers}"
  if sudo visudo -cf "${tmp_sudoers}" >/dev/null; then
    sudo install -m 0440 -o root -g root "${tmp_sudoers}" "${sudoers_file}"
    rm -f "${tmp_sudoers}"
    sudo visudo -cf "${sudoers_file}"
    echo "    Regla sudoers verificada en ${sudoers_file} (0440)."
  else
    rm -f "${tmp_sudoers}"
    echo "Error: falló la validación de sintaxis con visudo para ${sudoers_file}." >&2
    return 1
  fi
}

if [[ "${INSTALL_JAVA}" == "true" ]]; then
  ensure_temurin_jres
else
  echo "==> Omitiendo descarga masiva de runtimes Java (instalación bajo demanda desde Settings -> Server (Daemon) en deneb-ui; usa --install-java para preinstalar)."
fi

echo "==> Compilando deneb-daemon (--release)..."
cargo build --release --manifest-path "${DAEMON_DIR}/Cargo.toml"

mkdir -p "$HOME/deneb-daemon" "$HOME/.config/deneb-daemon" "$HOME/.config/systemd/user"

hash_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

BIN_SRC="${DAEMON_DIR}/target/release/deneb-daemon"
BIN_NEW="$HOME/deneb-daemon/deneb-daemon.new"

# Reemplazo atómico con verificación de tamaño y SHA-256 sin interrumpir otras instancias
cp "${BIN_SRC}" "${BIN_NEW}"
chmod 755 "${BIN_NEW}"

SRC_SIZE="$(wc -c < "${BIN_SRC}" | tr -d ' ')"
NEW_SIZE="$(wc -c < "${BIN_NEW}" | tr -d ' ')"
SRC_HASH="$(hash_file "${BIN_SRC}")"
NEW_HASH="$(hash_file "${BIN_NEW}")"

if [[ "${SRC_SIZE}" != "${NEW_SIZE}" || "${SRC_HASH}" != "${NEW_HASH}" ]]; then
  rm -f "${BIN_NEW}"
  echo "Error: el binario copiado no coincide en tamaño o SHA-256." >&2
  exit 1
fi

echo "    Verificación OK: ${NEW_SIZE} bytes · SHA-256 ${NEW_HASH}"
mv -f "${BIN_NEW}" "$HOME/deneb-daemon/deneb-daemon"

echo "==> Limpiando artefactos temporales de compilación..."
cargo clean --manifest-path "${DAEMON_DIR}/Cargo.toml" >/dev/null 2>&1 || true

CFG_DIR="$HOME/.config/deneb-daemon"
UNIT_DIR="$HOME/.config/systemd/user"

if [[ "${NEW_INSTANCE}" == "true" ]]; then
  N=2
  while [[ -f "${CFG_DIR}/config_${N}.toml" ]] || port_in_use_in_configs "$((BASE_PORT + N - 1))"; do
    N=$((N + 1))
  done
  PORT=$((BASE_PORT + N - 1))
  if [[ -n "${SERVER_NAME}" ]]; then
    DIR_NAME="$(resolve_unique_dir_name "$(sanitize_instance_dir_name "${SERVER_NAME}")")"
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
  if [[ -n "${SERVER_NAME}" ]]; then
    BASE_DIR_NAME="$(sanitize_instance_dir_name "${SERVER_NAME}")"
    if [[ ! -f "${CONFIG_FILE}" ]]; then
      DIR_NAME="$(resolve_unique_dir_name "${BASE_DIR_NAME}")"
      INSTANCE_NAME="${DIR_NAME}"
      DATA_DIR="$HOME/${DIR_NAME}/server"
      BACKUPS_DIR="$HOME/${DIR_NAME}/backups"
    else
      EXISTING_DATA_DIR="$(awk -F= '/^[[:space:]]*data_dir[[:space:]]*=/ {sub(/^[[:space:]]*"/, "", $2); sub(/"[[:space:]]*$/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"
      EXISTING_BACKUPS_DIR="$(awk -F= '/^[[:space:]]*backups_dir[[:space:]]*=/ {sub(/^[[:space:]]*"/, "", $2); sub(/"[[:space:]]*$/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"
      DATA_DIR="$(expand_tilde_value "${EXISTING_DATA_DIR:-$HOME/${BASE_DIR_NAME}/server}")"
      BACKUPS_DIR="$(expand_tilde_value "${EXISTING_BACKUPS_DIR:-$HOME/${BASE_DIR_NAME}/backups}")"
      INSTANCE_NAME="${BASE_DIR_NAME}"
    fi
  else
    INSTANCE_NAME="deneb"
    DATA_DIR="$HOME/deneb/server"
    BACKUPS_DIR="$HOME/deneb/backups"
  fi
fi

echo "==> Preparando instancia '${INSTANCE_NAME}' (puerto ${PORT})..."
mkdir -p "${DATA_DIR}" "${DATA_DIR}/mods" "${BACKUPS_DIR}"

SERVER_DIR="${DATA_DIR}"
configure_vsftpd_and_sudoers "${SERVER_DIR}"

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
  # Leer el puerto real configurado si ya existía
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

echo "==> Habilitando y arrancando ${SERVICE_NAME}..."
systemctl --user daemon-reload
systemctl --user enable "${SERVICE_NAME}"
systemctl --user restart "${SERVICE_NAME}"
loginctl enable-linger "$USER" 2>/dev/null || true

echo "==> Verificando salud HTTP en http://127.0.0.1:${PORT}/api/health ..."
HEALTH_OK=false
for _ in $(seq 1 12); do
  if HEALTH_OUT="$(curl -fsS --max-time 2 "http://127.0.0.1:${PORT}/api/health" 2>/dev/null)"; then
    echo "    ${HEALTH_OUT}"
    HEALTH_OK=true
    break
  fi
  sleep 0.5
done

if [[ "${HEALTH_OK}" != "true" ]]; then
  echo "Advertencia: no se recibió respuesta de /api/health en el puerto ${PORT}. Revisa los logs con:" >&2
  echo "  journalctl --user -u ${SERVICE_NAME} -n 50 --no-pager" >&2
fi

TOKEN_VALUE="$(awk -F= '/^[[:space:]]*auth_token[[:space:]]*=/ {gsub(/^[[:space:]]*"|"[[:space:]]*$/, "", $2); print $2; exit}' "${CONFIG_FILE}" || true)"
HOST_IP="$(hostname -I 2>/dev/null | awk '{print $1}')"
HOST_IP="${HOST_IP:-127.0.0.1}"

echo ""
echo "================================================================="
echo "  Deneb instalado y activo (${INSTANCE_NAME})"
echo "  Servicio systemd : ${SERVICE_NAME}"
echo "  Configuración    : ${CONFIG_FILE}"
echo "  Datos Minecraft  : ${DATA_DIR}"
echo "  Backups          : ${BACKUPS_DIR}"
echo "  URL del daemon   : http://${HOST_IP}:${PORT}"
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
