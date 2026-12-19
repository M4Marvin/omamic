#!/usr/bin/env bash
set -euo pipefail

# omamic Linux uninstaller
# Cleanly stops & disables omamic.service as the real desktop user, removes binary
# and systemd unit (single sudo only when system files exist), and preserves
# paired keys/config unless --purge is explicitly requested.

readonly SERVICE_NAME="omamic.service"
readonly FIREWALL_QUIC_PORT="47165"
readonly FIREWALL_MDNS_PORT="5353"

MODE="auto"
PURGE=0
YES=0
DRY_RUN=0
NO_ANIM=0
QUIET=0
DO_FIREWALL=1

COLOR_ENABLED=0
USED_SUDO=0
C_RESET=""
C_BOLD=""
C_EMERALD_BRIGHT=""
C_BONE=""
C_STEEL=""
C_RED=""

cleanup() {
  if (( COLOR_ENABLED )); then
    printf '\033[0m'
  fi
}

trap cleanup EXIT INT TERM

usage() {
  cat <<'EOF'
Usage: uninstall.sh [OPTIONS]

Uninstall omamic from Linux. Preserves ~/.config/omamic and ~/.local/state/omamic
(paired device keys) unless --purge is passed.

Options:
  --user         Remove user-mode install (~/.local/bin, ~/.config/systemd/user)
  --system       Remove system-mode install (/usr/local/bin, /usr/local/lib/systemd/user)
  --purge        Also remove config & paired key state directories
  --yes          Skip confirmation prompts
  --dry-run      Preview actions without modifying the system
  --no-firewall  Skip firewall rule removal
  --no-anim      Disable ANSI colors
  --quiet        Minimal plain-text output
  -h, --help     Show this help message and exit
EOF
}

die() {
  if (( COLOR_ENABLED )); then
    printf '%sError:%s %s\n' "${C_RED}${C_BOLD}" "${C_RESET}" "$*" >&2
  else
    printf 'omamic: error: %s\n' "$*" >&2
  fi
  exit 1
}

init_theme() {
  if [[ -n "${NO_COLOR:-}" ]] ||
     [[ "${CI:-}" == "true" || "${CI:-}" == "1" ]] ||
     [[ "${TERM:-}" == "dumb" || -z "${TERM:-}" ]] ||
     (( NO_ANIM )) || (( QUIET )) || (( YES )) ||
     [[ ! -t 1 ]]; then
    COLOR_ENABLED=0
    return 0
  fi

  COLOR_ENABLED=1
  if [[ "${COLORTERM:-}" == "truecolor" || "${COLORTERM:-}" == "24bit" ]]; then
    C_RESET=$'\033[0m'
    C_BOLD=$'\033[1m'
    C_EMERALD_BRIGHT=$'\033[38;2;114;196;140m'
    C_BONE=$'\033[38;2;216;226;220m'
    C_STEEL=$'\033[38;2;92;111;101m'
    C_RED=$'\033[38;2;224;108;117m'
  else
    C_RESET=$'\033[0m'
    C_BOLD=$'\033[1m'
    C_EMERALD_BRIGHT=$'\033[92m'
    C_BONE=$'\033[37m'
    C_STEEL=$'\033[90m'
    C_RED=$'\033[31m'
  fi
}

log_ok() {
  (( QUIET )) && return 0
  if (( COLOR_ENABLED )); then
    printf '  %s✓%s %s%s%s\n' "${C_EMERALD_BRIGHT}" "${C_RESET}" "${C_BONE}" "$*" "${C_RESET}"
  else
    printf '[OK] %s\n' "$*"
  fi
}

log_info() {
  (( QUIET )) && return 0
  if (( COLOR_ENABLED )); then
    printf '  %s·%s %s%s%s\n' "${C_STEEL}" "${C_RESET}" "${C_STEEL}" "$*" "${C_RESET}"
  else
    printf '[--] %s\n' "$*"
  fi
}

has_user_bus() {
  command -v systemctl >/dev/null 2>&1 || return 1
  [[ "$(id -u)" -ne 0 ]] || return 1
  if [[ -n "${XDG_RUNTIME_DIR:-}" && -S "${XDG_RUNTIME_DIR}/bus" ]]; then
    systemctl --user show-environment >/dev/null 2>&1 && return 0
  fi
  if [[ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    systemctl --user show-environment >/dev/null 2>&1 && return 0
  fi
  return 1
}

parse_args() {
  while (( $# > 0 )); do
    case "$1" in
      --user) MODE="user" ;;
      --system) MODE="system" ;;
      --purge) PURGE=1 ;;
      --yes|-y) YES=1 ;;
      --dry-run) DRY_RUN=1 ;;
      --no-firewall) DO_FIREWALL=0 ;;
      --no-anim) NO_ANIM=1 ;;
      --quiet) QUIET=1; NO_ANIM=1 ;;
      -h|--help)
        usage
        exit 0
        ;;
      *)
        die "Unknown option: $1 (try --help)"
        ;;
    esac
    shift
  done
}

main() {
  parse_args "$@"
  init_theme

  local user_bin="${HOME}/.local/bin/omamic"
  local user_unit="${HOME}/.config/systemd/user/${SERVICE_NAME}"
  local sys_bin="/usr/local/bin/omamic"
  local sys_unit="/usr/local/lib/systemd/user/${SERVICE_NAME}"
  local config_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/omamic"
  local state_dir="${XDG_STATE_HOME:-${HOME}/.local/state}/omamic"

  local remove_user=0
  local remove_system=0

  case "${MODE}" in
    user)
      remove_user=1
      ;;
    system)
      remove_system=1
      ;;
    auto)
      if [[ -e "${user_bin}" || -L "${user_bin}" || -e "${user_unit}" || -L "${user_unit}" ]]; then
        remove_user=1
      fi
      if [[ -e "${sys_bin}" || -L "${sys_bin}" || -e "${sys_unit}" || -L "${sys_unit}" ]]; then
        remove_system=1
      fi
      ;;
  esac

  if (( ! QUIET )); then
    printf 'omamic uninstall (%s mode%s)\n' "${MODE}" "$( (( DRY_RUN )) && printf ', dry-run' || true )"
  fi

  # 1. Stop & disable user systemd service as real desktop user (never as root)
  if (( DRY_RUN )); then
    log_info "Would run: systemctl --user disable --now ${SERVICE_NAME} || true"
  elif [[ "$(id -u)" -eq 0 ]]; then
    log_info "Running as root; skipping systemctl --user (run as desktop user if active)"
  elif has_user_bus; then
    systemctl --user disable --now "${SERVICE_NAME}" 2>/dev/null || true
    log_ok "Stopped and disabled ${SERVICE_NAME}"
  else
    log_info "No active user D-Bus session; skipped systemctl --user stop/disable"
  fi

  # 2. Remove user-mode files (zero sudo)
  if (( remove_user )); then
    local user_removed=0
    if [[ -e "${user_bin}" || -L "${user_bin}" ]]; then
      if (( DRY_RUN )); then
        log_info "Would remove ${user_bin}"
      else
        rm -f "${user_bin}"
        log_ok "Removed ${user_bin}"
      fi
      user_removed=1
    fi
    if [[ -e "${user_unit}" || -L "${user_unit}" ]]; then
      if (( DRY_RUN )); then
        log_info "Would remove ${user_unit}"
      else
        rm -f "${user_unit}"
        log_ok "Removed ${user_unit}"
      fi
      user_removed=1
    fi
    if (( ! user_removed )); then
      log_info "No user-mode files found under ~/.local/bin or ~/.config/systemd/user"
    fi
  fi

  # 3. Remove system-mode files + optional firewall rules (single sudo only if present)
  if (( remove_system )); then
    local has_sys_files=0
    if [[ -e "${sys_bin}" || -L "${sys_bin}" || -e "${sys_unit}" || -L "${sys_unit}" ]]; then
      has_sys_files=1
    fi

    if (( ! has_sys_files )); then
      log_info "No system-mode files found at ${sys_bin} or ${sys_unit}"
    elif (( DRY_RUN )); then
      log_info "Would remove ${sys_bin} and ${sys_unit} (single sudo)"
      if (( DO_FIREWALL )); then
        log_info "Would remove omamic UDP ${FIREWALL_QUIC_PORT} & ${FIREWALL_MDNS_PORT} firewall rules if present"
      fi
    else
      local priv_script
      priv_script='
set -eu
sys_bin="$1"
sys_unit="$2"
do_fw="$3"
quic_port="$4"
mdns_port="$5"

rm -f "$sys_bin" "$sys_unit"

if [ "$do_fw" -eq 1 ]; then
  if command -v ufw >/dev/null 2>&1; then
    ufw_out=$(ufw status 2>/dev/null || true)
    if printf "%s\n" "$ufw_out" | grep -qi "^Status: active"; then
      if printf "%s\n" "$ufw_out" | grep -qE "(^|[[:space:]])${quic_port}/udp([[:space:]]|$)"; then
        ufw delete allow "${quic_port}/udp" >/dev/null 2>&1 || true
      fi
      if printf "%s\n" "$ufw_out" | grep -qE "(^|[[:space:]])${mdns_port}/udp([[:space:]]|$)"; then
        ufw delete allow "${mdns_port}/udp" >/dev/null 2>&1 || true
      fi
    fi
  fi
  if command -v firewall-cmd >/dev/null 2>&1 &&
     command -v systemctl >/dev/null 2>&1 &&
     systemctl is-active --quiet firewalld 2>/dev/null; then
    changed=0
    if firewall-cmd --query-port="${quic_port}/udp" >/dev/null 2>&1; then
      firewall-cmd --permanent --remove-port="${quic_port}/udp" >/dev/null 2>&1 || true
      changed=1
    fi
    if firewall-cmd --query-port="${mdns_port}/udp" >/dev/null 2>&1; then
      firewall-cmd --permanent --remove-port="${mdns_port}/udp" >/dev/null 2>&1 || true
      changed=1
    fi
    if [ "$changed" -eq 1 ]; then
      firewall-cmd --reload >/dev/null 2>&1 || true
    fi
  fi
fi
'
      if [[ "$(id -u)" -eq 0 ]]; then
        sh -eu -c "${priv_script}" _ \
          "${sys_bin}" "${sys_unit}" "${DO_FIREWALL}" "${FIREWALL_QUIC_PORT}" "${FIREWALL_MDNS_PORT}"
      else
        log_info "Privileged removal (single sudo): ${sys_bin}, ${sys_unit}"
        sudo -v
        USED_SUDO=1
        sudo sh -eu -c "${priv_script}" _ \
          "${sys_bin}" "${sys_unit}" "${DO_FIREWALL}" "${FIREWALL_QUIC_PORT}" "${FIREWALL_MDNS_PORT}"
        sudo -k 2>/dev/null || true
      fi
      log_ok "Removed system binary and systemd unit"
    fi
  fi

  # 4. Reload systemd user daemon as desktop user
  if (( ! DRY_RUN )) && [[ "$(id -u)" -ne 0 ]] && has_user_bus; then
    systemctl --user daemon-reload 2>/dev/null || true
    log_ok "Reloaded systemd user daemon"
  fi

  # 5. Preserve paired keys/config unless --purge is passed
  if (( PURGE )); then
    local confirmed=1
    if [[ -t 0 ]] && (( ! YES )) && (( ! DRY_RUN )); then
      printf 'Delete %s and %s (including paired keys)? [y/N] ' "${config_dir}" "${state_dir}"
      local reply=""
      read -r reply || true
      case "${reply}" in
        y|Y|yes|YES) confirmed=1 ;;
        *) confirmed=0 ;;
      esac
    fi

    if (( confirmed )); then
      if (( DRY_RUN )); then
        log_info "Would purge ${config_dir} and ${state_dir}"
      else
        rm -rf "${config_dir}" "${state_dir}"
        log_ok "Purged config and paired key state (${config_dir}, ${state_dir})"
      fi
    else
      log_info "Skipped purge; kept ${config_dir} and ${state_dir}"
    fi
  else
    log_info "Preserved config and paired keys: ${config_dir} and ${state_dir} (use --purge to delete)"
  fi

  if (( USED_SUDO )); then
    log_info "Single sudo session completed and dropped."
  fi

  if (( ! QUIET )); then
    printf 'omamic uninstall complete.\n'
  fi
}

main "$@"
