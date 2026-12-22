#!/bin/sh
set -eu

# omamic Linux installer (strict POSIX sh)
# Animated osaka-jade dual-channel hardware bridge UI, strict SHA-256 verification
# before extraction or sudo, single-sudo system installs, and self-contained --uninstall.

REPO="M4Marvin/omamic"
DEFAULT_VERSION="0.7.0"
SERVICE_NAME="omamic.service"
FIREWALL_QUIC_PORT="47165"
FIREWALL_MDNS_PORT="5353"
BOX_HEIGHT=9
BOX_WIDTH=58

# Options & runtime state
MODE="user"; MODE_EXPLICIT=0; REQUESTED_VERSION=""; LOCAL_BIN=""
LOCAL_TARBALL=""; LOCAL_SHA256SUMS=""; DO_FIREWALL=1; NO_ANIM=0
QUIET=0; YES=0; DRY_RUN=0; DO_UNINSTALL=0; PURGE=0
WORK_DIR=""; CURSOR_HIDDEN=0; ANIM_ENABLED=0; COLOR_ENABLED=0; COLOR_DEPTH=0
UI_DRAWN=0; BG_PID=""; USED_SUDO=0; TOTAL_STEPS=5; ACTIVE_FRAME=0
COMPLETED_STEPS=0; CURRENT_STEP_START_MS=0; LAST_PROGRESS_LABEL=""
ARCH=""; DISTRO="Linux"; IS_NIXOS=0; PIPEWIRE_STATUS="unknown"
RESOLVED_VERSION="$DEFAULT_VERSION"; TAG=""; SRC_BIN=""; SRC_UNIT=""; SRC_MODEL=""; SRC_LICENSES=""
RENDERED_UNIT=""; BIN_DIR=""; BIN_PATH=""; UNIT_DIR=""; UNIT_PATH=""; DATA_DIR=""
FW_KIND="none"; FW_STATUS="not checked"; SVC_STATUS="pending"
DOCTOR_STATUS="skipped"; STEP_DETAIL=""
C_RESET=""; C_BOLD=""; C_BG_CANVAS=""; C_EMERALD=""
C_EMERALD_BRIGHT=""; C_BONE=""; C_STEEL=""; C_RED=""; HLINE=""

cleanup() {
  if [ -n "$BG_PID" ]; then kill "$BG_PID" 2>/dev/null || true; wait "$BG_PID" 2>/dev/null || true; BG_PID=""; fi
  if [ "$CURSOR_HIDDEN" -eq 1 ] || [ "$ANIM_ENABLED" -eq 1 ] || [ "$COLOR_ENABLED" -eq 1 ]; then
    printf '\033[?25h\033[0m'; CURSOR_HIDDEN=0; ANIM_ENABLED=0; COLOR_ENABLED=0
  fi
  if [ -n "$WORK_DIR" ] && [ -d "$WORK_DIR" ]; then rm -rf "$WORK_DIR"; WORK_DIR=""; fi
}
on_int() { cleanup; printf '\n[omamic] Interrupted.\n' >&2; exit 130; }
on_term() { cleanup; printf '\n[omamic] Terminated.\n' >&2; exit 143; }
trap cleanup EXIT
trap on_int INT
trap on_term TERM

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]
Install the omamic local-only wireless microphone & PC audio bridge on Linux.

Options:
  --user                   Install for current user only (zero sudo):
                             ~/.local/bin/omamic, ~/.config/systemd/user/omamic.service
  --system                 Install system-wide (single sudo):
                             /usr/local/bin/omamic, /usr/local/lib/systemd/user/omamic.service
                             (default: --user, zero sudo, matching README)
  --version <tag>          Install a specific release tag (default: latest / 0.7.0)
  --local-bin <path>       Install a local omamic binary directly (offline/CI)
  --local-tarball <path>   Install from a local release tarball (requires --sha256sums)
  --sha256sums <path>      SHA256SUMS file used to verify --local-tarball
  --no-firewall            Skip firewall inspection and rule changes
  --no-anim                Disable terminal animation and ANSI colors
  --quiet                  Minimal plain-text output (implies --no-anim)
  --yes, -y                Non-interactive mode (implies --no-anim)
  --dry-run                Preview actions without downloading or modifying the system
  --uninstall              Remove omamic (self-contained; works when piped)
  --purge                  With --uninstall, also remove config and paired keys
  -h, --help               Show this help message and exit
EOF
}

die() {
  if [ "$ANIM_ENABLED" -eq 1 ] && [ "$UI_DRAWN" -eq 1 ]; then UI_DRAWN=0; printf '\n'; fi
  if [ "$COLOR_ENABLED" -eq 1 ]; then
    printf '%sError:%s %s\n' "${C_RED}${C_BOLD}" "$C_RESET" "$*" >&2
  else
    printf 'omamic: error: %s\n' "$*" >&2
  fi
  exit 1
}

info_msg() {
  [ "$QUIET" -eq 1 ] && return 0
  if [ "$COLOR_ENABLED" -eq 1 ]; then
    printf '  %s·%s %s\n' "$C_STEEL" "$C_RESET" "$*"
  else
    printf '  - %s\n' "$*"
  fi
}

is_uint() { case "$1" in ''|*[!0-9]*) return 1 ;; *) return 0 ;; esac; }
validate_version() {
  _nl=$(printf '\nx'); _nl=${_nl%x}
  _cr=$(printf '\r')
  case "$1" in *"$_nl"*|*"$_cr"*) die "Invalid --version value (must be a semantic version tag)" ;; esac
  printf '%s' "$1" | grep -Eq '^v?[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$' ||
    die "Invalid --version value '$1' (expected semantic version like 0.7.0 or v0.7.0)"
}

shell_quote() { printf "'"; printf '%s' "$1" | sed "s/'/'\\\\''/g"; printf "'"; }
meta_set() { printf '%s=%s\n' "$2" "$(shell_quote "$3")" >> "$1"; }

init_theme() {
  if [ -n "${NO_COLOR:-}" ] || [ "${CI:-}" = "true" ] || [ "${CI:-}" = "1" ] ||
     [ "${TERM:-}" = "dumb" ] || [ -z "${TERM:-}" ] ||
     [ "$NO_ANIM" -eq 1 ] || [ "$QUIET" -eq 1 ] || [ "$YES" -eq 1 ] || [ ! -t 1 ]; then
    ANIM_ENABLED=0; COLOR_ENABLED=0; return 0
  fi
  case "${COLORTERM:-}" in
    truecolor|24bit) COLOR_DEPTH=24 ;;
    *)
      if command -v tput >/dev/null 2>&1; then
        _cols=$(tput colors 2>/dev/null || printf '0')
        if is_uint "$_cols" && [ "$_cols" -ge 256 ]; then COLOR_DEPTH=256
        elif is_uint "$_cols" && [ "$_cols" -ge 8 ]; then COLOR_DEPTH=16
        else COLOR_DEPTH=0; fi
      else COLOR_DEPTH=16; fi ;;
  esac
  _esc=$(printf '\033'); C_RESET="${_esc}[0m"; C_BOLD="${_esc}[1m"
  case "$COLOR_DEPTH" in
    24)
      C_BG_CANVAS="${_esc}[48;2;17;28;24m"; C_EMERALD="${_esc}[38;2;84;158;106m"
      C_EMERALD_BRIGHT="${_esc}[38;2;114;196;140m"; C_BONE="${_esc}[38;2;216;226;220m"
      C_STEEL="${_esc}[38;2;92;111;101m"; C_RED="${_esc}[38;2;224;108;117m" ;;
    256)
      C_BG_CANVAS="${_esc}[48;5;234m"; C_EMERALD="${_esc}[38;5;71m"
      C_EMERALD_BRIGHT="${_esc}[38;5;114m"; C_BONE="${_esc}[38;5;253m"
      C_STEEL="${_esc}[38;5;242m"; C_RED="${_esc}[38;5;168m" ;;
    16)
      C_BG_CANVAS=""; C_EMERALD="${_esc}[32m"; C_EMERALD_BRIGHT="${_esc}[92m"
      C_BONE="${_esc}[37m"; C_STEEL="${_esc}[90m"; C_RED="${_esc}[31m" ;;
    *) ANIM_ENABLED=0; COLOR_ENABLED=0; return 0 ;;
  esac
  ANIM_ENABLED=1; COLOR_ENABLED=1; HLINE=""; _i=0
  while [ "$_i" -lt "$BOX_WIDTH" ]; do HLINE="${HLINE}─"; _i=$(( _i + 1 )); done
}

now_ms() {
  _ts=$(date +%s%3N 2>/dev/null || true)
  if is_uint "$_ts"; then printf '%s' "$_ts"; else printf '%s000' "$(date +%s)"; fi
}

pad_left() {
  _tc="${COLUMNS:-}"
  if [ -z "$_tc" ] && command -v tput >/dev/null 2>&1; then _tc=$(tput cols 2>/dev/null || true); fi
  if ! is_uint "$_tc" || [ "$_tc" -lt 64 ]; then _tc=80; fi
  _pad=0; _tw=$(( BOX_WIDTH + 2 ))
  if [ "$_tc" -gt "$_tw" ]; then _pad=$(( (_tc - _tw) / 2 )); fi
  printf '%*s' "$_pad" ''
}

box_row() {
  _pr=$(( BOX_WIDTH - $2 )); if [ "$_pr" -lt 0 ]; then _pr=0; fi
  printf '%s%s%s│%s%s%*s%s%s│%s\033[K\n' "$(pad_left)" "$C_BG_CANVAS" "$C_STEEL" \
    "${C_RESET}${C_BG_CANVAS}" "$1" "$_pr" '' "${C_BG_CANVAS}${C_STEEL}" "" "$C_RESET"
}

truncate_str() {
  if [ "${#1}" -gt "$2" ] && [ "$2" -gt 3 ]; then
    printf '%s…' "$(printf '%s' "$1" | cut -c1-"$(( $2 - 1 ))")"
  else
    printf '%s' "$1"
  fi
}

draw_bridge_frame() {
  _fr="$1"; _snum="$2"; _slabel="$3"; _ems="$4"; _m=$(pad_left)
  case $(( _fr % 10 )) in
    0) _sp='⠋';; 1) _sp='⠙';; 2) _sp='⠹';; 3) _sp='⠸';; 4) _sp='⠼';;
    5) _sp='⠴';; 6) _sp='⠦';; 7) _sp='⠧';; 8) _sp='⠇';; *) _sp='⠏';;
  esac
  _pos=$(( _fr % 8 )); _rp=$(( 7 - _pos )); _phb=""; _pcb=""; _i=0
  while [ "$_i" -lt 8 ]; do
    if [ $(( (_i - _pos + 8) % 8 )) -lt 5 ]; then _phb="${_phb}█"; else _phb="${_phb}░"; fi
    if [ $(( (_i - _rp + 8) % 8 )) -lt 5 ]; then _pcb="${_pcb}█"; else _pcb="${_pcb}░"; fi
    _i=$(( _i + 1 ))
  done
  _ps=16; _fl=$(( (COMPLETED_STEPS * _ps) / TOTAL_STEPS )); _pb=""; _i=0
  while [ "$_i" -lt "$_ps" ]; do
    if [ "$_i" -lt "$_fl" ]; then _pb="${_pb}▓"; else _pb="${_pb}░"; fi
    _i=$(( _i + 1 ))
  done
  _pct=$(( (COMPLETED_STEPS * 100) / TOTAL_STEPS ))
  _pa="───"; _pba="───"
  case $(( _fr % 6 )) in
    0) _pa="━──";; 1) _pa="─━─";; 2) _pa="──━";;
    3) _pba="━──";; 4) _pba="─━─";; 5) _pba="──━";;
  esac
  if [ $(( (_fr / 3) % 2 )) -eq 0 ]; then _al="◀─━"; _ar="━─"; else _al="◀━─"; _ar="─━"; fi
  _R="${C_RESET}${C_BG_CANVAS}"
  if [ "$UI_DRAWN" -eq 1 ]; then printf '\033[%dA' "$BOX_HEIGHT"; fi
  printf '%s%s%s╭%s╮%s\033[K\n' "$_m" "$C_BG_CANVAS" "$C_EMERALD" "$HLINE" "$C_RESET"
  _tp="  omamic v${RESOLVED_VERSION}  "; _bp="LOCAL-ONLY AUDIO BRIDGE  "
  _hg=$(( BOX_WIDTH - ${#_tp} - ${#_bp} )); if [ "$_hg" -lt 1 ]; then _hg=1; fi
  box_row "$(printf '%s%s%s%s%*s%s%s%s' "$C_BOLD" "$C_EMERALD_BRIGHT" "$_tp" "$_R" "$_hg" '' "$C_STEEL" "$_bp" "$_R")" "$(( ${#_tp} + _hg + ${#_bp} ))"
  printf '%s%s%s├%s┤%s\033[K\n' "$_m" "$C_BG_CANVAS" "$C_STEEL" "$HLINE" "$C_RESET"
  _c1p="  PHONE [12345678] --- QUIC 48kHz ---> [12345678] PC"
  box_row "$(printf '  %sPHONE%s %s[%s%s%s%s]%s %s%s%s %sQUIC 48kHz%s %s%s▶%s %s[%s%s%s%s]%s %sPC%s' \
    "${C_BONE}${C_BOLD}" "$_R" "$C_STEEL" "$C_EMERALD_BRIGHT" "$_phb" "$_R" "$C_STEEL" "$_R" \
    "$C_EMERALD" "$_pa" "$_R" "$C_BONE" "$_R" "$C_EMERALD" "$_pba" "$_R" \
    "$C_STEEL" "$C_EMERALD" "$_pcb" "$_R" "$C_STEEL" "$_R" "${C_BONE}${C_BOLD}" "$_R")" "${#_c1p}"
  _c2p="         MIC TX ↑ ◀── PC AUDIO RX ── LOOPBACK ↓"
  box_row "$(printf '         %sMIC TX ↑%s %s%s%s %sPC AUDIO RX%s %s%s%s %sLOOPBACK ↓%s' \
    "$C_EMERALD_BRIGHT" "$_R" "$C_EMERALD" "$_al" "$_R" "$C_STEEL" "$_R" "$C_EMERALD" "$_ar" "$_R" "$C_EMERALD_BRIGHT" "$_R")" "${#_c2p}"
  printf '%s%s%s├%s┤%s\033[K\n' "$_m" "$C_BG_CANVAS" "$C_STEEL" "$HLINE" "$C_RESET"
  _psuf=$(printf ' %d/%d  %3d%%' "$COMPLETED_STEPS" "$TOTAL_STEPS" "$_pct")
  _pnote=$(truncate_str "$LAST_PROGRESS_LABEL" "$(( BOX_WIDTH - 4 - _ps - ${#_psuf} - 3 ))")
  _pp="  [${_pb}]${_psuf}"; _pe=""
  if [ -n "$_pnote" ]; then _pp="${_pp} · ${_pnote}"; _pe=$(printf ' %s· %s%s' "$C_STEEL" "$_pnote" "$_R"); fi
  box_row "$(printf '  %s[%s%s%s%s]%s%s%s%s' "$C_STEEL" "$C_EMERALD_BRIGHT" "$_pb" "$_R" "$C_STEEL" "$_R" "$C_BONE" "$_psuf" "$_pe")" "${#_pp}"
  _mt="${_ems}ms"; _pre="  ${_sp} [${_snum}/${TOTAL_STEPS}] "; _av=$(( BOX_WIDTH - ${#_pre} - ${#_mt} - 3 ))
  _lb=$(truncate_str "$_slabel" "$_av"); _sg=$(( _av - ${#_lb} + 1 )); if [ "$_sg" -lt 1 ]; then _sg=1; fi
  box_row "$(printf '  %s%s%s %s[%d/%d]%s %s%s%s%*s%s%s%s  ' \
    "$C_EMERALD_BRIGHT" "$_sp" "$_R" "$C_STEEL" "$_snum" "$TOTAL_STEPS" "$_R" "$C_BONE" "$_lb" "$_R" "$_sg" '' "$C_STEEL" "$_mt" "$_R")" \
    "$(( ${#_pre} + ${#_lb} + _sg + ${#_mt} + 2 ))"
  printf '%s%s%s╰%s╯%s\033[K\n' "$_m" "$C_BG_CANVAS" "$C_EMERALD" "$HLINE" "$C_RESET"
  UI_DRAWN=1
}

lock_step_line() {
  _ok="$1"; _snum="$2"; _label="$3"; _ems="$4"; _detail="${5:-}"
  if [ "$QUIET" -eq 1 ] && [ "$_ok" -eq 1 ]; then return 0; fi
  if [ "$ANIM_ENABLED" -eq 1 ]; then
    if [ "$UI_DRAWN" -eq 1 ]; then printf '\033[%dA' "$BOX_HEIGHT"; UI_DRAWN=0; fi
    _sym="✓"; _sc="$C_EMERALD_BRIGHT"; _tc="$C_BONE"
    if [ "$_ok" -ne 1 ]; then _sym="✗"; _sc="$C_RED"; _tc="$C_RED"; fi
    printf '%s%s%s%s %s[%d/%d]%s %s%s%s' "$(pad_left)" "$_sc" "$_sym" "$C_RESET" "$C_STEEL" "$_snum" "$TOTAL_STEPS" "$C_RESET" "$_tc" "$_label" "$C_RESET"
    if [ -n "$_detail" ]; then printf ' %s(%s)%s' "$C_STEEL" "$_detail" "$C_RESET"; fi
    printf ' %s%sms%s\033[K\n' "$C_STEEL" "$_ems" "$C_RESET"
  else
    _st="OK"; if [ "$_ok" -ne 1 ]; then _st="FAIL"; fi
    if [ -n "$_detail" ]; then printf '[%d/%d] %s... %s (%s)\n' "$_snum" "$TOTAL_STEPS" "$_label" "$_st" "$_detail"
    else printf '[%d/%d] %s... %s\n' "$_snum" "$TOTAL_STEPS" "$_label" "$_st"; fi
  fi
}

pause_anim() {
  [ "$ANIM_ENABLED" -eq 1 ] || return 0
  if [ "$UI_DRAWN" -eq 1 ]; then printf '\033[%dA\033[J' "$BOX_HEIGHT"; UI_DRAWN=0; fi
  if [ "$CURSOR_HIDDEN" -eq 1 ]; then printf '\033[?25h\033[0m'; CURSOR_HIDDEN=0; fi
}

run_step_bg() {
  _snum="$1"; _label="$2"; _fn="$3"
  _log="${WORK_DIR}/step-${_snum}.log"; _meta="${WORK_DIR}/step-${_snum}.env"
  : > "$_log"; : > "$_meta"
  STEP_DETAIL=""; CURRENT_STEP_START_MS=$(now_ms); _rc=0
  if [ "$ANIM_ENABLED" -eq 1 ]; then
    if [ "$CURSOR_HIDDEN" -eq 0 ]; then printf '\033[?25l'; CURSOR_HIDDEN=1; fi
    ( set -eu; "$_fn" "$_meta" >"$_log" 2>&1 ) &
    BG_PID=$!
    while kill -0 "$BG_PID" 2>/dev/null; do
      draw_bridge_frame "$ACTIVE_FRAME" "$_snum" "$_label" "$(( $(now_ms) - CURRENT_STEP_START_MS ))"
      ACTIVE_FRAME=$(( ACTIVE_FRAME + 1 ))
      sleep 0.06
    done
    wait "$BG_PID" || _rc=$?; BG_PID=""
  else
    set +e; ( set -eu; "$_fn" "$_meta" >"$_log" 2>&1 ); _rc=$?; set -e
  fi
  _elapsed=$(( $(now_ms) - CURRENT_STEP_START_MS ))
  if [ "$_rc" -eq 0 ]; then
    # shellcheck disable=SC1090
    if [ -s "$_meta" ]; then . "$_meta"; fi
    COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 ))
    lock_step_line 1 "$_snum" "$_label" "$_elapsed" "$STEP_DETAIL"
  else
    lock_step_line 0 "$_snum" "$_label" "$_elapsed" "exit ${_rc}"
    if [ "$ANIM_ENABLED" -eq 1 ]; then printf '\033[?25h\033[0m'; CURSOR_HIDDEN=0; fi
    if [ -s "$_log" ]; then cat "$_log" >&2; fi
    exit "$_rc"
  fi
}

# --- Platform, verification & firewall helpers ---

has_user_bus() {
  command -v systemctl >/dev/null 2>&1 && [ "$(id -u)" -ne 0 ] || return 1
  if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -S "${XDG_RUNTIME_DIR}/bus" ]; then
    systemctl --user show-environment >/dev/null 2>&1 && return 0
  fi
  [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ] && systemctl --user show-environment >/dev/null 2>&1
}

ufw_is_active() {
  command -v ufw >/dev/null 2>&1 || return 1
  if [ -r /etc/ufw/ufw.conf ] && grep -q '^ENABLED=yes' /etc/ufw/ufw.conf 2>/dev/null; then return 0; fi
  command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet ufw 2>/dev/null
}

firewalld_is_active() {
  command -v firewall-cmd >/dev/null 2>&1 && command -v systemctl >/dev/null 2>&1 &&
    systemctl is-active --quiet firewalld 2>/dev/null
}

detect_platform_step() {
  _meta="$1"; _os=$(uname -s)
  if [ "$_os" != "Linux" ]; then printf 'omamic installer supports Linux only (detected: %s)\n' "$_os" >&2; return 1; fi
  _raw=$(uname -m)
  case "$_raw" in
    x86_64|amd64) _arch="x86_64" ;;
    aarch64|arm64) _arch="aarch64" ;;
    *) printf 'Unsupported CPU architecture: %s (supported: x86_64, aarch64)\n' "$_raw" >&2; return 1 ;;
  esac
  _distro="Linux"; _nixos=0
  if [ -e /etc/NIXOS ]; then
    _distro="NixOS"; _nixos=1
  elif [ -r /etc/os-release ]; then
    _id=""; _like=""; _pretty=""
    while IFS='=' read -r _k _v; do
      _v=${_v#\"}; _v=${_v%\"}
      case "$_k" in ID) _id="$_v" ;; ID_LIKE) _like="$_v" ;; PRETTY_NAME) _pretty="$_v" ;; esac
    done < /etc/os-release
    if [ -d /etc/omarchy ] || [ "$_id" = "omarchy" ]; then _distro="Arch/Omarchy"
    elif [ "$_id" = "arch" ] || case "$_like" in *arch*) true ;; *) false ;; esac; then
      if [ -d "${HOME}/.config/omarchy" ] || [ -d /usr/share/omarchy ]; then _distro="Arch/Omarchy"; else _distro="Arch Linux"; fi
    elif [ "$_id" = "fedora" ] || case "$_like" in *fedora*) true ;; *) false ;; esac; then _distro="Fedora"
    elif [ "$_id" = "ubuntu" ] || [ "$_id" = "debian" ] || case "$_like" in *debian*|*ubuntu*) true ;; *) false ;; esac; then _distro="Debian/Ubuntu"
    elif [ -n "$_pretty" ]; then _distro="$_pretty"; fi
  fi
  _pw="missing"
  if command -v pipewire >/dev/null 2>&1 && command -v wireplumber >/dev/null 2>&1; then _pw="PipeWire + WirePlumber"
  elif command -v pipewire >/dev/null 2>&1; then _pw="PipeWire (WirePlumber missing)"
  elif command -v pw-cli >/dev/null 2>&1; then _pw="PipeWire CLI"; fi
  if [ -z "$LOCAL_BIN" ]; then
    for _t in tar sha256sum; do
      if ! command -v "$_t" >/dev/null 2>&1; then printf 'Required tool missing: %s\n' "$_t" >&2; return 1; fi
    done
    if [ -z "$LOCAL_TARBALL" ] && [ "$DRY_RUN" -eq 0 ] && ! command -v curl >/dev/null 2>&1; then
      printf 'Required tool missing: curl\n' >&2; return 1
    fi
  fi
  meta_set "$_meta" ARCH "$_arch"; meta_set "$_meta" DISTRO "$_distro"
  meta_set "$_meta" IS_NIXOS "$_nixos"; meta_set "$_meta" PIPEWIRE_STATUS "$_pw"
  meta_set "$_meta" LAST_PROGRESS_LABEL "${_distro} ${_arch}"
  meta_set "$_meta" STEP_DETAIL "${_distro} ${_arch}, ${_pw}"
}

verify_sha256_strict() {
  _arc="$1"; _sums="$2"; _name=$(basename "$_arc")
  [ -f "$_arc" ] || { printf 'Artifact not found: %s\n' "$_arc" >&2; return 1; }
  [ -f "$_sums" ] || { printf 'SHA256SUMS file not found: %s\n' "$_sums" >&2; return 1; }
  _exp=$(awk -v t="$_name" 'NF>=2 { n=$2; sub(/^\*/,"",n); sub(/^\.\//,"",n); if (n==t) { print tolower($1); exit } }' "$_sums")
  [ -n "$_exp" ] || { printf 'No checksum entry found for %s in %s\n' "$_name" "$_sums" >&2; return 1; }
  awk -v h="$_exp" 'BEGIN { exit !(length(h)==64 && h~/^[0-9a-f]+$/) }' || {
    printf 'Invalid SHA-256 hash format for %s in %s\n' "$_name" "$_sums" >&2; return 1
  }
  _act=$(sha256sum "$_arc" | awk '{print tolower($1)}')
  if [ "$_act" != "$_exp" ]; then
    printf 'SHA-256 checksum mismatch for %s!\n  expected: %s\n  actual:   %s\nAborting before extraction or installation.\n' \
      "$_name" "$_exp" "$_act" >&2
    return 1
  fi
}

extract_and_locate() {
  _edir="${WORK_DIR}/extract"; mkdir -p "$_edir"; tar -C "$_edir" -xzf "$1"
  SRC_BIN=$(find "$_edir" -maxdepth 4 -type f -path '*/bin/omamic' | head -n 1 || true)
  if [ -z "$SRC_BIN" ]; then SRC_BIN=$(find "$_edir" -maxdepth 3 -type f -name 'omamic' | head -n 1 || true); fi
  [ -n "$SRC_BIN" ] || { printf 'Could not locate omamic binary inside %s\n' "$1" >&2; return 1; }
  SRC_UNIT=$(find "$_edir" -maxdepth 5 -type f -path '*/systemd/user/omamic.service' | head -n 1 || true)
  SRC_MODEL=$(find "$_edir" -maxdepth 5 -type f -path '*/share/omamic/DeepFilterNet3_onnx.tar.gz' | head -n 1 || true)
  SRC_LICENSES=$(find "$_edir" -maxdepth 5 -type d -path '*/share/licenses/omamic' | head -n 1 || true)
}

resolve_release_tag() {
  if [ -n "$REQUESTED_VERSION" ]; then printf 'v%s' "${REQUESTED_VERSION#v}"; return 0; fi
  if [ "$DRY_RUN" -eq 1 ]; then printf 'v%s' "$DEFAULT_VERSION"; return 0; fi
  _eff=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)
  case "${_eff##*/}" in v[0-9]*) printf '%s' "${_eff##*/}" ;; *) printf 'v%s' "$DEFAULT_VERSION" ;; esac
}

fetch_and_verify_step() {
  _meta="$1"; _lver="$DEFAULT_VERSION"; _lbin=""; _lunit=""
  if [ -n "$LOCAL_BIN" ]; then
    [ -f "$LOCAL_BIN" ] && [ -r "$LOCAL_BIN" ] || { printf 'Local binary not found or unreadable: %s\n' "$LOCAL_BIN" >&2; return 1; }
    if [ -n "$REQUESTED_VERSION" ]; then _lver="${REQUESTED_VERSION#v}"; fi
    _ltag="v${_lver}"; _lbin="$LOCAL_BIN"
    _detail="local binary sha256:$(sha256sum "$LOCAL_BIN" | awk '{print substr($1,1,12)}')…"
  elif [ -n "$LOCAL_TARBALL" ]; then
    [ -n "$LOCAL_SHA256SUMS" ] || { printf '%s\n' '--local-tarball requires --sha256sums for strict verification' >&2; return 1; }
    verify_sha256_strict "$LOCAL_TARBALL" "$LOCAL_SHA256SUMS" || return 1
    if [ -n "$REQUESTED_VERSION" ]; then _lver="${REQUESTED_VERSION#v}"
    else
      _p=$(basename "$LOCAL_TARBALL" | sed -n 's/.*omamic-\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*[^/]*\)-linux-.*/\1/p')
      if [ -n "$_p" ]; then _lver="$_p"; fi
    fi
    _ltag="v${_lver}"; extract_and_locate "$LOCAL_TARBALL" || return 1
    _lbin="$SRC_BIN"; _lunit="$SRC_UNIT"; _detail="local tarball SHA-256 verified"
  elif [ "$DRY_RUN" -eq 1 ]; then
    _ltag=$(resolve_release_tag); _lver="${_ltag#v}"
    _detail="dry-run: would fetch ${_ltag} (linux-${ARCH})"
  else
    _ltag=$(resolve_release_tag); _lver="${_ltag#v}"
    _name="omamic-${_lver}-linux-${ARCH}"; _url="https://github.com/${REPO}/releases/download/${_ltag}"
    _arc="${WORK_DIR}/${_name}.tar.gz"; _sums="${WORK_DIR}/SHA256SUMS"
    curl -fsSL --retry 3 -o "$_arc" "${_url}/${_name}.tar.gz" || return 1
    curl -fsSL --retry 3 -o "$_sums" "${_url}/SHA256SUMS" || return 1
    verify_sha256_strict "$_arc" "$_sums" || return 1
    extract_and_locate "$_arc" || return 1
    _lbin="$SRC_BIN"; _lunit="$SRC_UNIT"; _detail="${_ltag} SHA-256 verified"
  fi
  meta_set "$_meta" TAG "$_ltag"; meta_set "$_meta" RESOLVED_VERSION "$_lver"
  meta_set "$_meta" SRC_BIN "$_lbin"; meta_set "$_meta" SRC_UNIT "$_lunit"
  meta_set "$_meta" SRC_MODEL "$SRC_MODEL"; meta_set "$_meta" SRC_LICENSES "$SRC_LICENSES"
  meta_set "$_meta" LAST_PROGRESS_LABEL "v${_lver} ready"; meta_set "$_meta" STEP_DETAIL "$_detail"
}

systemd_exec_start() {
  _escaped=$(printf '%s' "$1" | sed -e 's/%/%%/g' -e 's/\\/\\\\/g' -e 's/"/\\"/g')
  printf '"%s" daemon' "$_escaped"
}

render_systemd_unit() {
  _exec_line="ExecStart=$(systemd_exec_start "$1")"
  if [ -n "$2" ] && [ -f "$2" ]; then
    OMAMIC_EXEC_LINE="$_exec_line" awk '/^ExecStart=/{ print ENVIRON["OMAMIC_EXEC_LINE"]; next } { print }' "$2" > "$3"
    return 0
  fi
  cat > "$3" <<EOF
[Unit]
Description=omamic local-only wireless microphone & PC audio daemon
Documentation=https://github.com/${REPO}
After=pipewire.service pipewire-pulse.service wireplumber.service network-online.target
Wants=pipewire.service wireplumber.service
PartOf=graphical-session.target
StartLimitIntervalSec=30
StartLimitBurst=5

[Service]
Type=notify
NotifyAccess=main
${_exec_line}
Restart=on-failure
RestartSec=2
TimeoutStopSec=5
Environment=RUST_LOG=info
NoNewPrivileges=yes
PrivateTmp=yes

[Install]
WantedBy=graphical-session.target default.target
EOF
}

inspect_firewall_step() {
  _meta="$1"; _fw="none"; _fs="none active"
  if [ "$DO_FIREWALL" -eq 0 ]; then _fs="skipped (--no-firewall)"
  elif ufw_is_active; then _fw="ufw"
  elif firewalld_is_active; then _fw="firewalld"; fi
  if [ "$_fw" != "none" ]; then
    if [ "$MODE" = "user" ]; then _fs="${_fw} active (manual rule needed)"
    else _fs="${_fw} active (UDP ${FIREWALL_QUIC_PORT}, ${FIREWALL_MDNS_PORT})"; fi
  fi
  meta_set "$_meta" FW_KIND "$_fw"; meta_set "$_meta" FW_STATUS "$_fs"
  meta_set "$_meta" LAST_PROGRESS_LABEL "$_fs"; meta_set "$_meta" STEP_DETAIL "$_fs"
}

install_user_step() {
  if has_user_bus; then systemctl --user stop "$SERVICE_NAME" 2>/dev/null || true; fi
  mkdir -p "$BIN_DIR" "$UNIT_DIR" "$DATA_DIR/licenses"
  install -m 0755 "$SRC_BIN" "$BIN_PATH"
  install -m 0644 "$RENDERED_UNIT" "$UNIT_PATH"
  if [ -n "$SRC_MODEL" ] && [ -f "$SRC_MODEL" ]; then
    install -m 0644 "$SRC_MODEL" "$DATA_DIR/DeepFilterNet3_onnx.tar.gz"
  fi
  if [ -n "$SRC_LICENSES" ] && [ -d "$SRC_LICENSES" ]; then
    for _lf in "$SRC_LICENSES"/*; do
      [ -f "$_lf" ] || continue
      install -m 0644 "$_lf" "$DATA_DIR/licenses/$(basename "$_lf")"
    done
  fi
  meta_set "$1" LAST_PROGRESS_LABEL "installed (user)"; meta_set "$1" STEP_DETAIL "$BIN_PATH"
}

run_priv_system() {
  _act="$1"; _fw="$2"; _sb="${3:-}"; _su="${4:-}"; _sm="${5:-}"; _sl="${6:-}"
  _priv='
set -eu
act="$1"; bp="$2"; up="$3"; fw="$4"; qp="$5"; mp="$6"; sb="$7"; su="$8"; dd="$9"; shift 9; sm="$1"; sl="${2:-}"
remove_payload() {
  rm -f "$dd/DeepFilterNet3_onnx.tar.gz"
  rm -rf "$dd/licenses"
  rmdir "$dd" 2>/dev/null || true
  rmdir "$(dirname "$dd")" 2>/dev/null || true
}
remove_omamic_ufw_rules() {
  command -v ufw >/dev/null 2>&1 || return 0
  ufw status numbered 2>/dev/null | grep -E "#[[:space:]]+omamic([[:space:]]|$)" | sed -n "s/^\[[[:space:]]*\([0-9][0-9]*\)\].*/\1/p" | sort -rn | while read -r _n; do
    [ -n "$_n" ] && ufw --force delete "$_n" >/dev/null 2>&1 || true
  done
}
if [ "$act" = "install" ]; then
  install -d -m 0755 "$(dirname "$bp")" "$(dirname "$up")" "$dd" "$dd/licenses"
  install -m 0755 "$sb" "$bp"; install -m 0644 "$su" "$up"
  if [ -n "$sm" ] && [ -f "$sm" ]; then install -m 0644 "$sm" "$dd/DeepFilterNet3_onnx.tar.gz"; fi
  if [ -n "$sl" ] && [ -d "$sl" ]; then
    for _lf in "$sl"/*; do
      [ -f "$_lf" ] || continue
      install -m 0644 "$_lf" "$dd/licenses/$(basename "$_lf")"
    done
  fi
  case "$fw" in
    ufw)
      if command -v ufw >/dev/null 2>&1; then
        uo=$(ufw status 2>/dev/null || true)
        if printf "%s\n" "$uo" | grep -qi "^Status: active"; then
          for p in "$qp" "$mp"; do
            if ! printf "%s\n" "$uo" | grep -qE "(^|[[:space:]])${p}/udp([[:space:]]|$)"; then
              ufw allow "${p}/udp" comment "omamic" >/dev/null
            fi
          done
        fi
      fi ;;
    firewalld)
      if command -v firewall-cmd >/dev/null 2>&1; then
        ch=0
        for p in "$qp" "$mp"; do
          if ! firewall-cmd --query-port="${p}/udp" >/dev/null 2>&1; then
            firewall-cmd --permanent --add-port="${p}/udp" >/dev/null; ch=1
          fi
        done
        if [ "$ch" -eq 1 ]; then firewall-cmd --reload >/dev/null; fi
      fi ;;
  esac
else
  rm -f "$bp" "$up"
  remove_payload
  [ "$fw" = "1" ] || exit 0
  remove_omamic_ufw_rules
  if command -v firewall-cmd >/dev/null 2>&1 && command -v systemctl >/dev/null 2>&1 &&
     systemctl is-active --quiet firewalld 2>/dev/null; then
    ch=0
    for p in "$qp" "$mp"; do
      if firewall-cmd --query-port="${p}/udp" >/dev/null 2>&1; then
        firewall-cmd --permanent --remove-port="${p}/udp" >/dev/null 2>&1 || true; ch=1
      fi
    done
    if [ "$ch" -eq 1 ]; then firewall-cmd --reload >/dev/null 2>&1 || true; fi
  fi
fi
'
  if [ "$(id -u)" -eq 0 ]; then
    sh -eu -c "$_priv" _ "$_act" "$BIN_PATH" "$UNIT_PATH" "$_fw" "$FIREWALL_QUIC_PORT" "$FIREWALL_MDNS_PORT" "$_sb" "$_su" "$DATA_DIR" "$_sm" "$_sl"
  else
    pause_anim
    info_msg "Privileged ${_act} (single sudo session):"
    info_msg "  ${BIN_PATH} and ${UNIT_PATH}"
    if [ "$_act" = "install" ]; then info_msg "  ${DATA_DIR} (DeepFilterNet model + licenses)"; fi
    if [ "$_act" = "install" ] && { [ "$_fw" = "ufw" ] || [ "$_fw" = "firewalld" ]; }; then
      info_msg "  allow UDP ${FIREWALL_QUIC_PORT} & ${FIREWALL_MDNS_PORT} via ${_fw}"
    fi
    sudo -v; USED_SUDO=1
    sudo sh -eu -c "$_priv" _ "$_act" "$BIN_PATH" "$UNIT_PATH" "$_fw" "$FIREWALL_QUIC_PORT" "$FIREWALL_MDNS_PORT" "$_sb" "$_su" "$DATA_DIR" "$_sm" "$_sl"
    sudo -k 2>/dev/null || true
  fi
}

enable_and_verify_step() {
  _meta="$1"; _svc="skipped (no user D-Bus session)"; _doc="skipped"
  if [ "$DRY_RUN" -eq 1 ]; then
    _svc="dry-run (would run systemctl --user enable --now ${SERVICE_NAME})"; _doc="dry-run"
  else
    if [ "$(id -u)" -eq 0 ]; then _svc="skipped (run systemctl --user enable --now ${SERVICE_NAME} as desktop user)"
    elif has_user_bus; then
      if systemctl --user daemon-reload && systemctl --user enable --now "$SERVICE_NAME"; then _svc="enabled & active"
      else _svc="enable/start failed (check systemctl --user status ${SERVICE_NAME})"; fi
    fi
    if [ -x "$BIN_PATH" ]; then
      if "$BIN_PATH" doctor >/dev/null 2>&1; then _doc="OK"; else _doc="warnings (run 'omamic doctor')"; fi
    fi
  fi
  meta_set "$_meta" SVC_STATUS "$_svc"; meta_set "$_meta" DOCTOR_STATUS "$_doc"
  meta_set "$_meta" LAST_PROGRESS_LABEL "$_svc"; meta_set "$_meta" STEP_DETAIL "service: ${_svc}; doctor: ${_doc}"
}

print_summary() {
  [ "$QUIET" -eq 1 ] && return 0
  _ver="${TAG:-v${RESOLVED_VERSION}}"; _ds=""
  if [ "$DRY_RUN" -eq 1 ]; then _ds=", dry-run"; fi
  printf '\n%s%somamic %s summary (%s mode%s):%s\n' "$C_BOLD" "$C_EMERALD_BRIGHT" "$_ver" "$MODE" "$_ds" "$C_RESET"
  printf '  %sPlatform:%s %s (%s)\n' "$C_STEEL" "$C_RESET" "$DISTRO" "$ARCH"
  printf '  %sBinary:%s   %s\n' "$C_STEEL" "$C_RESET" "$BIN_PATH"
  printf '  %sUnit:%s     %s\n' "$C_STEEL" "$C_RESET" "$UNIT_PATH"
  printf '  %sData:%s     %s\n' "$C_STEEL" "$C_RESET" "$DATA_DIR"
  printf '  %sService:%s  %s\n' "$C_STEEL" "$C_RESET" "$SVC_STATUS"
  printf '  %sFirewall:%s %s\n' "$C_STEEL" "$C_RESET" "$FW_STATUS"
  printf '  %sAudio:%s    %s\n' "$C_STEEL" "$C_RESET" "$PIPEWIRE_STATUS"
  printf '  %sDoctor:%s   %s\n' "$C_STEEL" "$C_RESET" "$DOCTOR_STATUS"
  printf "%sNext step:%s run '%somamic pair%s' and scan with the omamic Android app\n" \
    "${C_EMERALD_BRIGHT}${C_BOLD}" "$C_RESET" "${C_BONE}${C_BOLD}" "$C_RESET"
  if [ "$MODE" = "user" ]; then
    if [ "$FW_KIND" = "ufw" ]; then
      info_msg "To open firewall manually: sudo ufw allow ${FIREWALL_QUIC_PORT}/udp && sudo ufw allow ${FIREWALL_MDNS_PORT}/udp"
    elif [ "$FW_KIND" = "firewalld" ]; then
      info_msg "To open firewall manually: sudo firewall-cmd --permanent --add-port=${FIREWALL_QUIC_PORT}/udp --add-port=${FIREWALL_MDNS_PORT}/udp && sudo firewall-cmd --reload"
    fi
  fi
  case ":${PATH:-}:" in *":${BIN_DIR}:"*) ;; *) info_msg "Add ${BIN_DIR} to PATH: export PATH=\"${BIN_DIR}:\$PATH\"" ;; esac
  if [ "$USED_SUDO" -eq 1 ]; then info_msg "Single sudo session completed and dropped."; fi
}

# Self-contained POSIX uninstall so `curl ... | sh -s -- --uninstall` needs no sibling file.
run_uninstall() {
  _umode="auto"; if [ "$MODE_EXPLICIT" -eq 1 ]; then _umode="$MODE"; fi
  _ubin="${HOME}/.local/bin/omamic"; _uunit="${HOME}/.config/systemd/user/${SERVICE_NAME}"
  _udata="${XDG_DATA_HOME:-${HOME}/.local/share}/omamic"
  BIN_PATH="/usr/local/bin/omamic"; UNIT_PATH="/usr/local/lib/systemd/user/${SERVICE_NAME}"; DATA_DIR="/usr/local/share/omamic"
  _cfg="${XDG_CONFIG_HOME:-${HOME}/.config}/omamic"; _state="${XDG_STATE_HOME:-${HOME}/.local/state}/omamic"
  _rm_u=0; _rm_s=0
  case "$_umode" in
    user) _rm_u=1 ;;
    system) _rm_s=1 ;;
    auto)
      if [ -e "$_ubin" ] || [ -L "$_ubin" ] || [ -e "$_uunit" ] || [ -L "$_uunit" ] || [ -e "$_udata" ]; then _rm_u=1; fi
      if [ -e "$BIN_PATH" ] || [ -L "$BIN_PATH" ] || [ -e "$UNIT_PATH" ] || [ -L "$UNIT_PATH" ] || [ -e "$DATA_DIR" ]; then _rm_s=1; fi ;;
  esac
  if [ "$QUIET" -eq 0 ]; then
    _ds=""; if [ "$DRY_RUN" -eq 1 ]; then _ds=", dry-run"; fi
    printf 'omamic uninstall (%s mode%s)\n' "$_umode" "$_ds"
  fi
  if [ "$DRY_RUN" -eq 1 ]; then info_msg "Would run: systemctl --user disable --now ${SERVICE_NAME} || true"
  elif [ "$(id -u)" -eq 0 ]; then info_msg "Running as root; skipping systemctl --user"
  elif has_user_bus; then systemctl --user disable --now "$SERVICE_NAME" 2>/dev/null || true; info_msg "Stopped and disabled ${SERVICE_NAME}"; fi
  if [ "$_rm_u" -eq 1 ]; then
    for _p in "$_ubin" "$_uunit"; do
      if [ -e "$_p" ] || [ -L "$_p" ]; then
        if [ "$DRY_RUN" -eq 1 ]; then info_msg "Would remove ${_p}"; else rm -f "$_p"; info_msg "Removed ${_p}"; fi
      fi
    done
    if [ -e "$_udata/DeepFilterNet3_onnx.tar.gz" ] || [ -e "$_udata/licenses" ]; then
      if [ "$DRY_RUN" -eq 1 ]; then info_msg "Would remove ${_udata}/DeepFilterNet3_onnx.tar.gz and ${_udata}/licenses"
      else rm -f "$_udata/DeepFilterNet3_onnx.tar.gz"; rm -rf "$_udata/licenses"; rmdir "$_udata" 2>/dev/null || true; info_msg "Removed model and license payload from ${_udata}"; fi
    fi
  fi
  if [ "$_rm_s" -eq 1 ]; then
    if [ "$DRY_RUN" -eq 1 ]; then info_msg "Would remove ${BIN_PATH}, ${UNIT_PATH}, and ${DATA_DIR} payload (single sudo)"
    else run_priv_system uninstall "$DO_FIREWALL" "" "" "" ""; info_msg "Removed ${BIN_PATH}, ${UNIT_PATH}, and ${DATA_DIR} payload"; fi
  fi
  if [ "$DRY_RUN" -eq 0 ] && [ "$(id -u)" -ne 0 ] && has_user_bus; then systemctl --user daemon-reload 2>/dev/null || true; fi
  if [ "$PURGE" -eq 1 ]; then
    _ok=1
    if [ "$DRY_RUN" -eq 0 ] && [ "$YES" -eq 0 ]; then
      if [ -t 0 ]; then
        printf 'Delete %s and %s (including paired keys)? [y/N] ' "$_cfg" "$_state"
        _reply=""; read -r _reply || true
        case "$_reply" in y|Y|yes|YES) _ok=1 ;; *) _ok=0 ;; esac
      else
        die "Pass --yes with --purge in non-interactive mode"
      fi
    fi
    if [ "$_ok" -eq 1 ]; then
      if [ "$DRY_RUN" -eq 1 ]; then info_msg "Would purge ${_cfg} and ${_state}"
      else rm -rf "$_cfg" "$_state"; info_msg "Purged ${_cfg} and ${_state}"; fi
    fi
  else
    info_msg "Preserved config and paired keys: ${_cfg} and ${_state} (use --purge to delete)"
  fi
  if [ "$QUIET" -eq 0 ]; then printf 'omamic uninstall complete.\n'; fi
}

parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --user) MODE="user"; MODE_EXPLICIT=1 ;;
      --system) MODE="system"; MODE_EXPLICIT=1 ;;
      --version) [ $# -ge 2 ] || die "--version requires a value"; REQUESTED_VERSION="$2"; shift ;;
      --version=*) REQUESTED_VERSION="${1#*=}" ;;
      --local-bin) [ $# -ge 2 ] || die "--local-bin requires a path"; LOCAL_BIN="$2"; shift ;;
      --local-bin=*) LOCAL_BIN="${1#*=}" ;;
      --local-tarball) [ $# -ge 2 ] || die "--local-tarball requires a path"; LOCAL_TARBALL="$2"; shift ;;
      --local-tarball=*) LOCAL_TARBALL="${1#*=}" ;;
      --sha256sums) [ $# -ge 2 ] || die "--sha256sums requires a path"; LOCAL_SHA256SUMS="$2"; shift ;;
      --sha256sums=*) LOCAL_SHA256SUMS="${1#*=}" ;;
      --no-firewall) DO_FIREWALL=0 ;;
      --no-anim) NO_ANIM=1 ;;
      --quiet) QUIET=1; NO_ANIM=1 ;;
      --yes|-y) YES=1; NO_ANIM=1 ;;
      --dry-run) DRY_RUN=1 ;;
      --uninstall) DO_UNINSTALL=1 ;;
      --purge) PURGE=1 ;;
      -h|--help) usage; exit 0 ;;
      *) die "Unknown option: $1 (try --help)" ;;
    esac
    shift
  done
}

main() {
  parse_args "$@"; init_theme
  if [ "$DO_UNINSTALL" -eq 1 ]; then run_uninstall; exit 0; fi
  if [ -n "$LOCAL_BIN" ] && [ -n "$LOCAL_TARBALL" ]; then die "Cannot combine --local-bin and --local-tarball"; fi
  if [ -n "$LOCAL_TARBALL" ] && [ -z "$LOCAL_SHA256SUMS" ]; then die "--local-tarball requires --sha256sums <path> for strict SHA-256 verification"; fi
  if [ -n "$REQUESTED_VERSION" ]; then validate_version "$REQUESTED_VERSION"; RESOLVED_VERSION="${REQUESTED_VERSION#v}"; fi

  WORK_DIR=$(mktemp -d "${TMPDIR:-/tmp}/omamic-install.XXXXXX")
  if [ "$MODE" = "user" ]; then
    BIN_DIR="${HOME}/.local/bin"; UNIT_DIR="${HOME}/.config/systemd/user"
    DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/omamic"
  else
    BIN_DIR="/usr/local/bin"; UNIT_DIR="/usr/local/lib/systemd/user"
    DATA_DIR="/usr/local/share/omamic"
  fi
  BIN_PATH="${BIN_DIR}/omamic"; UNIT_PATH="${UNIT_DIR}/${SERVICE_NAME}"
  if [ "$ANIM_ENABLED" -eq 0 ] && [ "$QUIET" -eq 0 ]; then
    _ds=""; if [ "$DRY_RUN" -eq 1 ]; then _ds=", dry-run"; fi
    printf 'omamic installer (%s mode%s)\n' "$MODE" "$_ds"
  fi

  run_step_bg 1 "Detect platform & audio stack" detect_platform_step
  if [ "$IS_NIXOS" -eq 1 ] && [ "$MODE" != "user" ]; then
    pause_anim
    printf '\nNixOS detected (/etc/NIXOS). System-wide /usr/local/bin installs are not recommended on NixOS.\n'
    printf 'To install declaratively, add the omamic flake to your NixOS/Home Manager configuration.\n'
    printf 'Or re-run in unprivileged user mode:\n  ./scripts/install.sh --user\n'
    exit 0
  fi

  run_step_bg 2 "Fetch & verify release artifact" fetch_and_verify_step
  run_step_bg 3 "Inspect firewall configuration" inspect_firewall_step
  RENDERED_UNIT="${WORK_DIR}/${SERVICE_NAME}"
  render_systemd_unit "$BIN_PATH" "$SRC_UNIT" "$RENDERED_UNIT"

  if [ "$DRY_RUN" -eq 1 ]; then
    _t0=$(now_ms); COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 )); LAST_PROGRESS_LABEL="dry-run complete"
    lock_step_line 1 4 "Install binary, unit & firewall" "$(( $(now_ms) - _t0 ))" "dry-run: no changes made"
  elif [ "$MODE" = "user" ]; then
    run_step_bg 4 "Install binary & user unit" install_user_step
  else
    if has_user_bus; then systemctl --user stop "$SERVICE_NAME" 2>/dev/null || true; fi
    _t0=$(now_ms); run_priv_system install "$FW_KIND" "$SRC_BIN" "$RENDERED_UNIT" "$SRC_MODEL" "$SRC_LICENSES"
    COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 )); LAST_PROGRESS_LABEL="installed (system)"
    lock_step_line 1 4 "Install binary, unit & firewall" "$(( $(now_ms) - _t0 ))" "$BIN_PATH"
  fi

  run_step_bg 5 "Enable service & run doctor" enable_and_verify_step
  pause_anim
  print_summary
}

main "$@"
