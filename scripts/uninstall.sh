#!/bin/sh
set -eu

# omamic Linux uninstaller (strict POSIX sh)
# Stops/disables omamic.service as the desktop user (never as root), removes
# binary and unit (single sudo only for system files), and preserves paired
# keys/config unless --purge is explicitly requested.

SERVICE_NAME="omamic.service"
FIREWALL_QUIC_PORT="47165"
FIREWALL_MDNS_PORT="5353"

MODE="auto"; PURGE=0; YES=0; DRY_RUN=0; NO_ANIM=0; QUIET=0; DO_FIREWALL=1
COLOR_ENABLED=0; USED_SUDO=0
C_RESET=""; C_BOLD=""; C_EMERALD_BRIGHT=""; C_BONE=""; C_STEEL=""; C_RED=""

cleanup() {
  if [ "$COLOR_ENABLED" -eq 1 ]; then printf '\033[0m'; COLOR_ENABLED=0; fi
}
on_int() { cleanup; printf '
[omamic] Interrupted.
' >&2; exit 130; }
on_term() { cleanup; printf '
[omamic] Terminated.
' >&2; exit 143; }
trap cleanup EXIT
trap on_int INT
trap on_term TERM

usage() {
  cat <<'EOF'
Usage: uninstall.sh [OPTIONS]
Uninstall omamic from Linux. Preserves ~/.config/omamic and ~/.local/state/omamic unless --purge is passed.

Options:
  --user         Remove user-mode install (~/.local/bin, ~/.config/systemd/user)
  --system       Remove system-mode install (/usr/local/bin, /usr/local/lib/systemd/user)
  --purge        Also remove config & paired key state directories
  --yes, -y      Skip confirmation prompts
  --dry-run      Preview actions without modifying the system
  --no-firewall  Skip firewall rule removal
  --no-anim      Disable ANSI colors
  --quiet        Minimal plain-text output
  -h, --help     Show this help message and exit
EOF
}

die() {
  if [ "$COLOR_ENABLED" -eq 1 ]; then
    printf '%sError:%s %s\n' "${C_RED}${C_BOLD}" "$C_RESET" "$*" >&2
  else
    printf 'omamic: error: %s\n' "$*" >&2
  fi
  exit 1
}

init_theme() {
  if [ -n "${NO_COLOR:-}" ] || [ "${CI:-}" = "true" ] || [ "${CI:-}" = "1" ] ||
     [ "${TERM:-}" = "dumb" ] || [ -z "${TERM:-}" ] ||
     [ "$NO_ANIM" -eq 1 ] || [ "$QUIET" -eq 1 ] || [ "$YES" -eq 1 ] || [ ! -t 1 ]; then
    return 0
  fi
  esc=$(printf '\033')
  COLOR_ENABLED=1; C_RESET="${esc}[0m"; C_BOLD="${esc}[1m"
  case "${COLORTERM:-}" in
    truecolor|24bit)
      C_EMERALD_BRIGHT="${esc}[38;2;114;196;140m"; C_BONE="${esc}[38;2;216;226;220m"
      C_STEEL="${esc}[38;2;92;111;101m"; C_RED="${esc}[38;2;224;108;117m" ;;
    *)
      C_EMERALD_BRIGHT="${esc}[92m"; C_BONE="${esc}[37m"
      C_STEEL="${esc}[90m"; C_RED="${esc}[31m" ;;
  esac
}

log_ok() {
  [ "$QUIET" -eq 1 ] && return 0
  if [ "$COLOR_ENABLED" -eq 1 ]; then
    printf '  %s✓%s %s%s%s\n' "$C_EMERALD_BRIGHT" "$C_RESET" "$C_BONE" "$*" "$C_RESET"
  else
    printf '[OK] %s\n' "$*"
  fi
}

log_info() {
  [ "$QUIET" -eq 1 ] && return 0
  if [ "$COLOR_ENABLED" -eq 1 ]; then
    printf '  %s·%s %s%s%s\n' "$C_STEEL" "$C_RESET" "$C_STEEL" "$*" "$C_RESET"
  else
    printf '[--] %s\n' "$*"
  fi
}

has_user_bus() {
  command -v systemctl >/dev/null 2>&1 || return 1
  [ "$(id -u)" -ne 0 ] || return 1
  if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -S "${XDG_RUNTIME_DIR}/bus" ]; then
    systemctl --user show-environment >/dev/null 2>&1 && return 0
  fi
  if [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
    systemctl --user show-environment >/dev/null 2>&1 && return 0
  fi
  return 1
}

remove_file_if_present() {
  [ -e "$1" ] || [ -L "$1" ] || return 1
  if [ "$DRY_RUN" -eq 1 ]; then log_info "Would remove $1"; else rm -f "$1"; log_ok "Removed $1"; fi
}

parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --user) MODE="user" ;;
      --system) MODE="system" ;;
      --purge) PURGE=1 ;;
      --yes|-y) YES=1 ;;
      --dry-run) DRY_RUN=1 ;;
      --no-firewall) DO_FIREWALL=0 ;;
      --no-anim) NO_ANIM=1 ;;
      --quiet) QUIET=1; NO_ANIM=1 ;;
      -h|--help) usage; exit 0 ;;
      *) die "Unknown option: $1 (try --help)" ;;
    esac
    shift
  done
}

run_system_uninstall() {
  _priv='
set -eu
sb="$1"; su="$2"; dd="$3"; do_fw="$4"; qp="$5"; mp="$6"
rm -f "$sb" "$su"
rm -f "$dd/DeepFilterNet3_onnx.tar.gz"
rm -rf "$dd/licenses"
rmdir "$dd" 2>/dev/null || true
rmdir "$(dirname "$dd")" 2>/dev/null || true
[ "$do_fw" -eq 1 ] || exit 0
if command -v ufw >/dev/null 2>&1; then
  ufw status numbered 2>/dev/null | grep -E "#[[:space:]]+omamic([[:space:]]|$)" | sed -n "s/^\[[[:space:]]*\([0-9][0-9]*\)\].*/\1/p" | sort -rn | while read -r _n; do
    [ -n "$_n" ] && ufw --force delete "$_n" >/dev/null 2>&1 || true
  done
fi
if command -v firewall-cmd >/dev/null 2>&1 && command -v systemctl >/dev/null 2>&1 &&
   systemctl is-active --quiet firewalld 2>/dev/null; then
  changed=0
  for port in "$qp" "$mp"; do
    if firewall-cmd --query-port="${port}/udp" >/dev/null 2>&1; then
      firewall-cmd --permanent --remove-port="${port}/udp" >/dev/null 2>&1 || true
      changed=1
    fi
  done
  if [ "$changed" -eq 1 ]; then firewall-cmd --reload >/dev/null 2>&1 || true; fi
fi
'
  if [ "$(id -u)" -eq 0 ]; then
    sh -eu -c "$_priv" _ "$1" "$2" "$3" "$DO_FIREWALL" "$FIREWALL_QUIC_PORT" "$FIREWALL_MDNS_PORT"
  else
    log_info "Privileged removal (single sudo): $1, $2, $3"
    sudo -v; USED_SUDO=1
    sudo sh -eu -c "$_priv" _ "$1" "$2" "$3" "$DO_FIREWALL" "$FIREWALL_QUIC_PORT" "$FIREWALL_MDNS_PORT"
    sudo -k 2>/dev/null || true
  fi
  log_ok "Removed system binary, unit, model/licenses, and omamic-owned firewall rules"
}

main() {
  parse_args "$@"; init_theme
  user_bin="${HOME}/.local/bin/omamic"
  user_unit="${HOME}/.config/systemd/user/${SERVICE_NAME}"
  sys_bin="/usr/local/bin/omamic"
  sys_unit="/usr/local/lib/systemd/user/${SERVICE_NAME}"
  user_data="${XDG_DATA_HOME:-${HOME}/.local/share}/omamic"
  sys_data="/usr/local/share/omamic"
  config_dir="${XDG_CONFIG_HOME:-${HOME}/.config}/omamic"
  state_dir="${XDG_STATE_HOME:-${HOME}/.local/state}/omamic"
  remove_user=0; remove_system=0
  case "$MODE" in
    user) remove_user=1 ;;
    system) remove_system=1 ;;
    auto)
      if [ -e "$user_bin" ] || [ -L "$user_bin" ] || [ -e "$user_unit" ] || [ -L "$user_unit" ] || [ -e "$user_data" ]; then remove_user=1; fi
      if [ -e "$sys_bin" ] || [ -L "$sys_bin" ] || [ -e "$sys_unit" ] || [ -L "$sys_unit" ] || [ -e "$sys_data" ]; then remove_system=1; fi
      ;;
  esac
  if [ "$QUIET" -eq 0 ]; then
    suffix=""; if [ "$DRY_RUN" -eq 1 ]; then suffix=", dry-run"; fi
    printf 'omamic uninstall (%s mode%s)\n' "$MODE" "$suffix"
  fi
  if [ "$DRY_RUN" -eq 1 ]; then
    log_info "Would run: systemctl --user disable --now ${SERVICE_NAME} || true"
  elif [ "$(id -u)" -eq 0 ]; then
    log_info "Running as root; skipping systemctl --user (run as desktop user if active)"
  elif has_user_bus; then
    systemctl --user disable --now "$SERVICE_NAME" 2>/dev/null || true
    log_ok "Stopped and disabled ${SERVICE_NAME}"
  else
    log_info "No active user D-Bus session; skipped systemctl --user stop/disable"
  fi
  if [ "$remove_user" -eq 1 ]; then
    ur=0
    if remove_file_if_present "$user_bin"; then ur=1; fi
    if remove_file_if_present "$user_unit"; then ur=1; fi
    if remove_file_if_present "$user_data/DeepFilterNet3_onnx.tar.gz"; then ur=1; fi
    if [ -d "$user_data/licenses" ]; then
      if [ "$DRY_RUN" -eq 1 ]; then log_info "Would remove $user_data/licenses"; else rm -rf "$user_data/licenses"; log_ok "Removed $user_data/licenses"; fi
      ur=1
    fi
    if [ "$DRY_RUN" -eq 0 ]; then rmdir "$user_data" 2>/dev/null || true; fi
    if [ "$ur" -eq 0 ]; then log_info "No user-mode files found under ~/.local/bin, ~/.config/systemd/user, or ~/.local/share/omamic"; fi
  fi
  if [ "$remove_system" -eq 1 ]; then
    if [ ! -e "$sys_bin" ] && [ ! -L "$sys_bin" ] && [ ! -e "$sys_unit" ] && [ ! -L "$sys_unit" ] && [ ! -e "$sys_data" ]; then
      log_info "No system-mode files found at ${sys_bin}, ${sys_unit}, or ${sys_data}"
    elif [ "$DRY_RUN" -eq 1 ]; then
      log_info "Would remove ${sys_bin}, ${sys_unit}, and ${sys_data} payload (single sudo)"
      if [ "$DO_FIREWALL" -eq 1 ]; then log_info "Would remove only omamic-owned UFW rules (comment 'omamic') / firewalld UDP ${FIREWALL_QUIC_PORT} & ${FIREWALL_MDNS_PORT}"; fi
    else
      run_system_uninstall "$sys_bin" "$sys_unit" "$sys_data"
    fi
  fi
  if [ "$DRY_RUN" -eq 0 ] && [ "$(id -u)" -ne 0 ] && has_user_bus; then
    systemctl --user daemon-reload 2>/dev/null || true
    log_ok "Reloaded systemd user daemon"
  fi
  if [ "$PURGE" -eq 1 ]; then
    confirmed=1
    if [ "$YES" -eq 0 ] && [ "$DRY_RUN" -eq 0 ]; then
      if [ -t 0 ]; then
        printf 'Delete %s and %s (including paired keys)? [y/N] ' "$config_dir" "$state_dir"
        reply=""; read -r reply || true
        case "$reply" in y|Y|yes|YES) confirmed=1 ;; *) confirmed=0 ;; esac
      else
        die "Pass --yes with --purge in non-interactive mode"
      fi
    fi
    if [ "$confirmed" -eq 1 ]; then
      if [ "$DRY_RUN" -eq 1 ]; then
        log_info "Would purge ${config_dir} and ${state_dir}"
      else
        rm -rf "$config_dir" "$state_dir"
        log_ok "Purged config and paired key state (${config_dir}, ${state_dir})"
      fi
    else
      log_info "Skipped purge; kept ${config_dir} and ${state_dir}"
    fi
  else
    log_info "Preserved config and paired keys: ${config_dir} and ${state_dir} (use --purge to delete)"
  fi
  if [ "$USED_SUDO" -eq 1 ]; then log_info "Single sudo session completed and dropped."; fi
  if [ "$QUIET" -eq 0 ]; then printf 'omamic uninstall complete.\n'; fi
}

main "$@"
