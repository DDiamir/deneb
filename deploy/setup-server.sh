#!/usr/bin/env bash
set -euo pipefail

# Instalación local de deneb-daemon directamente en el PC Servidor (Linux con systemd de usuario).
#
# Uso:
#   ./deploy/setup-server.sh                 # Instala o actualiza la instancia principal (deneb, puerto 8765)
#   ./deploy/setup-server.sh --new-instance  # Crea automáticamente la siguiente instancia aislada (deneb_2 :8766, deneb_3 :8767...)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
DAEMON_DIR="${ROOT_DIR}/deneb-daemon"

NEW_INSTANCE=false

print_usage() {
  cat <<'EOF'
Uso:
  ./deploy/setup-server.sh [--new-instance]

Opciones:
  --new-instance  Escanea instancias existentes y crea automáticamente la siguiente instancia
                  aislada (deneb_2 en :8766, deneb_3 en :8767, etc.) sin tocar las previas.
  -h, --help      Muestra esta ayuda.
EOF
}

for arg in "$@"; do
  case "$arg" in
    --new-instance) NEW_INSTANCE=true ;;
    -h|--help)
      print_usage
      exit 0
      ;;
    *)
      echo "Error: opción desconocida '$arg'" >&2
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

ensure_temurin_jres() {
  local arch ver target_dir url missing=()
  for ver in 8 17 21; do
    if [[ ! -x "/opt/temurin-${ver}-jre/bin/java" ]]; then
      missing+=("${ver}")
    fi
  done

  if (( ${#missing[@]} == 0 )); then
    echo "==> Eclipse Temurin JRE 8, 17 y 21 ya están instalados en /opt/; omitiendo descarga."
    return 0
  fi

  case "$(uname -m)" in
    x86_64|amd64) arch="x64" ;;
    aarch64|arm64) arch="aarch64" ;;
    *)
      echo "Error: arquitectura no soportada por Adoptium en este instalador: $(uname -m)" >&2
      return 1
      ;;
  esac

  echo "==> Instalando Eclipse Temurin JRE faltantes (${missing[*]}) en /opt/..."
  for ver in "${missing[@]}"; do
    target_dir="/opt/temurin-${ver}-jre"
    url="https://api.adoptium.net/v3/binary/latest/${ver}/ga/linux/${arch}/jre/hotspot/normal/eclipse"
    echo "    Descargando Eclipse Temurin ${ver} JRE (${arch}) en ${target_dir}..."
    sudo mkdir -p "${target_dir}"
    curl -fSL "${url}" | sudo tar -xz --strip-components=1 -C "${target_dir}"
    sudo chmod -R a+rX "${target_dir}"
  done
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
  if [[ "${NEW_INSTANCE}" == "true" ]] && [[ -f "${vsftpd_conf}" ]] && sudo grep -Eq "^[[:space:]]*local_root=${HOME}[[:space:]]*$" "${vsftpd_conf}"; then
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

ensure_temurin_jres

echo "==> Compilando deneb-daemon (--release)..."
cargo build --release --manifest-path "${DAEMON_DIR}/Cargo.toml"

mkdir -p "$HOME/deneb-daemon" "$HOME/.config/deneb-daemon" "$HOME/.config/systemd/user"

# Reemplazo atómico del binario para no interrumpir otras instancias activas
cp "${DAEMON_DIR}/target/release/deneb-daemon" "$HOME/deneb-daemon/deneb-daemon.new"
chmod 755 "$HOME/deneb-daemon/deneb-daemon.new"
mv -f "$HOME/deneb-daemon/deneb-daemon.new" "$HOME/deneb-daemon/deneb-daemon"

CFG_DIR="$HOME/.config/deneb-daemon"
UNIT_DIR="$HOME/.config/systemd/user"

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

echo "==> Preparando instancia '${INSTANCE_NAME}' (puerto ${PORT})..."
mkdir -p "${DATA_DIR}" "${DATA_DIR}/mods" "${BACKUPS_DIR}"

SERVER_DIR="${DATA_DIR}"
configure_vsftpd_and_sudoers "${SERVER_DIR}"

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
  echo "y asignar un server-port distinto en server.properties (ej. $((25565 + PORT - 8765)))."
fi
