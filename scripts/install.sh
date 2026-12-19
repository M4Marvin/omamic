#!/usr/bin/env bash
set -euo pipefail

# omamic Linux installer
# Animated osaka-jade dual-channel hardware bridge UI with single-sudo architecture.

readonly REPO="M4Marvin/omamic"
readonly DEFAULT_VERSION="0.7.0"
readonly SERVICE_NAME="omamic.service"
readonly FIREWALL_QUIC_PORT="47165"
readonly FIREWALL_MDNS_PORT="5353"
readonly BOX_HEIGHT=9
readonly BOX_WIDTH=58

# Options
MODE="system"
REQUESTED_VERSION=""
LOCAL_BIN=""
LOCAL_TARBALL=""
LOCAL_SHA256SUMS=""
DO_FIREWALL=1
NO_ANIM=0
QUIET=0
YES=0
DRY_RUN=0
DO_UNINSTALL=0
PURGE=0

# Runtime state
WORK_DIR=""
CURSOR_HIDDEN=0
ANIM_ENABLED=0
COLOR_ENABLED=0
COLOR_DEPTH=0
UI_DRAWN=0
BG_PID=""
USED_SUDO=0
TOTAL_STEPS=5
LOG_PREFIX="[omamic]"

# Detected platform / state metadata
ARCH=""
DISTRO="Linux"
IS_NIXOS=0
PIPEWIRE_STATUS="unknown"
RESOLVED_VERSION="${DEFAULT_VERSION}"
TAG=""
SRC_BIN=""
SRC_UNIT=""
RENDERED_UNIT=""
BIN_DIR=""
BIN_PATH=""
UNIT_DIR=""
UNIT_PATH=""
FW_KIND="none"
FW_STATUS="not checked"
SVC_STATUS="pending"
DOCTOR_STATUS="skipped"
STEP_DETAIL=""
ACTIVE_FRAME=0
LAST_PROGRESS_LABEL=""
COMPLETED_STEPS=0
CURRENT_STEP_START_MS=0

# Palette escape codes (populated by init_theme)
C_RESET=""
C_BOLD=""
C_BG_CANVAS=""
C_EMERALD=""
C_EMERALD_BRIGHT=""
C_BONE=""
C_STEEL=""
C_RED=""
HLINE=""

cleanup() {
  if [[ -n "${BG_PID}" ]]; then
    kill "${BG_PID}" 2>/dev/null || true
    wait "${BG_PID}" 2>/dev/null || true
    BG_PID=""
  fi
  if (( CURSOR_HIDDEN )) || (( ANIM_ENABLED )); then
    printf '\033[?25h\033[0m'
    CURSOR_HIDDEN=0
    ANIM_ENABLED=0
  fi
  if [[ -n "${WORK_DIR}" && -d "${WORK_DIR}" ]]; then
    rm -rf "${WORK_DIR}"
    WORK_DIR=""
  fi
}

on_int() {
  cleanup
  printf '\n%s Interrupted.\n' "${LOG_PREFIX}" >&2
  exit 130
}

on_term() {
  cleanup
  printf '\n%s Terminated.\n' "${LOG_PREFIX}" >&2
  exit 143
}

trap cleanup EXIT
trap on_int INT
trap on_term TERM

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]

Install the omamic local-only wireless microphone & PC audio bridge on Linux.

Options:
  --user                   Install for current user only (zero sudo):
                             ~/.local/bin/omamic
                             ~/.config/systemd/user/omamic.service
  --system                 Install system-wide (default, single sudo):
                             /usr/local/bin/omamic
                             /usr/local/lib/systemd/user/omamic.service
  --version <tag>          Install a specific release tag (default: latest / 0.7.0)
  --local-bin <path>       Install a local omamic binary directly (offline/CI)
  --local-tarball <path>   Install from a local release tarball (requires --sha256sums)
  --sha256sums <path>      SHA256SUMS file used to verify --local-tarball
  --no-firewall            Skip firewall inspection and rule changes
  --no-anim                Disable terminal animation and ANSI colors
  --quiet                  Minimal plain-text output (implies --no-anim)
  --yes                    Non-interactive mode (implies --no-anim)
  --dry-run                Preview actions without downloading or modifying the system
  --uninstall              Delegate to uninstall.sh to remove omamic
  --purge                  With --uninstall, also remove config and paired keys
  -h, --help               Show this help message and exit
EOF
}

die() {
  if (( ANIM_ENABLED )) && (( UI_DRAWN )); then
    UI_DRAWN=0
    printf '\n'
  fi
  if (( COLOR_ENABLED )); then
    printf '%sError:%s %s\n' "${C_RED}${C_BOLD}" "${C_RESET}" "$*" >&2
  else
    printf 'omamic: error: %s\n' "$*" >&2
  fi
  exit 1
}

warn_msg() {
  if (( QUIET )); then
    return 0
  fi
  if (( COLOR_ENABLED )); then
    printf '  %s!%s %s\n' "${C_RED}" "${C_RESET}" "$*" >&2
  else
    printf '  ! %s\n' "$*" >&2
  fi
}

info_msg() {
  if (( QUIET )); then
    return 0
  fi
  if (( COLOR_ENABLED )); then
    printf '  %s·%s %s\n' "${C_STEEL}" "${C_RESET}" "$*"
  else
    printf '  - %s\n' "$*"
  fi
}

init_theme() {
  ANIM_ENABLED=1
  COLOR_ENABLED=1

  if [[ -n "${NO_COLOR:-}" ]] ||
     [[ "${CI:-}" == "true" || "${CI:-}" == "1" ]] ||
     [[ "${TERM:-}" == "dumb" || -z "${TERM:-}" ]] ||
     (( NO_ANIM )) || (( QUIET )) || (( YES )) ||
     [[ ! -t 1 ]]; then
    ANIM_ENABLED=0
    COLOR_ENABLED=0
    return 0
  fi

  local ct
  ct="${COLORTERM:-}"
  if [[ "${ct}" == "truecolor" || "${ct}" == "24bit" ]]; then
    COLOR_DEPTH=24
  elif command -v tput >/dev/null 2>&1; then
    local cols
    cols=$(tput colors 2>/dev/null || echo 0)
    if [[ "${cols}" =~ ^[0-9]+$ ]] && (( cols >= 256 )); then
      COLOR_DEPTH=256
    elif [[ "${cols}" =~ ^[0-9]+$ ]] && (( cols >= 8 )); then
      COLOR_DEPTH=16
    else
      COLOR_DEPTH=0
    fi
  else
    COLOR_DEPTH=16
  fi

  if (( COLOR_DEPTH == 24 )); then
    C_RESET=$'\033[0m'
    C_BOLD=$'\033[1m'
    C_BG_CANVAS=$'\033[48;2;17;28;24m'      # #111c18
    C_EMERALD=$'\033[38;2;84;158;106m'     # #549e6a
    C_EMERALD_BRIGHT=$'\033[38;2;114;196;140m' # #72c48c
    C_BONE=$'\033[38;2;216;226;220m'       # #d8e2dc
    C_STEEL=$'\033[38;2;92;111;101m'       # #5c6f65
    C_RED=$'\033[38;2;224;108;117m'        # #e06c75
  elif (( COLOR_DEPTH == 256 )); then
    C_RESET=$'\033[0m'
    C_BOLD=$'\033[1m'
    C_BG_CANVAS=$'\033[48;5;234m'
    C_EMERALD=$'\033[38;5;71m'
    C_EMERALD_BRIGHT=$'\033[38;5;114m'
    C_BONE=$'\033[38;5;253m'
    C_STEEL=$'\033[38;5;242m'
    C_RED=$'\033[38;5;168m'
  elif (( COLOR_DEPTH == 16 )); then
    C_RESET=$'\033[0m'
    C_BOLD=$'\033[1m'
    C_BG_CANVAS=""
    C_EMERALD=$'\033[32m'
    C_EMERALD_BRIGHT=$'\033[92m'
    C_BONE=$'\033[37m'
    C_STEEL=$'\033[90m'
    C_RED=$'\033[31m'
  else
    ANIM_ENABLED=0
    COLOR_ENABLED=0
  fi

  local _i
  HLINE=""
  for (( _i = 0; _i < BOX_WIDTH; _i++ )); do
    HLINE="${HLINE}─"
  done
}

now_ms() {
  local ts
  ts=$(date +%s%3N 2>/dev/null || true)
  if [[ "${ts}" =~ ^[0-9]+$ ]]; then
    printf '%s' "${ts}"
  else
    printf '%s000' "$(date +%s)"
  fi
}

term_cols() {
  local cols="${COLUMNS:-}"
  if [[ -z "${cols}" ]] && command -v tput >/dev/null 2>&1; then
    cols=$(tput cols 2>/dev/null || true)
  fi
  if [[ ! "${cols}" =~ ^[0-9]+$ ]] || (( cols < 64 )); then
    cols=80
  fi
  printf '%s' "${cols}"
}

pad_left() {
  local total_width cols pad
  total_width=$((BOX_WIDTH + 2))
  cols=$(term_cols)
  if (( cols > total_width )); then
    pad=$(( (cols - total_width) / 2 ))
  else
    pad=0
  fi
  printf '%*s' "${pad}" ''
}

box_row() {
  local content="$1"
  local visible_len="$2"
  local pad_right
  pad_right=$((BOX_WIDTH - visible_len))
  if (( pad_right < 0 )); then
    pad_right=0
  fi
  local margin
  margin=$(pad_left)
  printf '%s%s%s│%s%s%*s%s%s│%s\033[K\n' \
    "${margin}" "${C_BG_CANVAS}" "${C_STEEL}" "${C_RESET}${C_BG_CANVAS}" \
    "${content}" "${pad_right}" '' "${C_BG_CANVAS}${C_STEEL}" "" "${C_RESET}"
}

draw_bridge_frame() {
  local frame="$1"
  local step_num="$2"
  local step_label="$3"
  local elapsed_ms="$4"

  local margin
  margin=$(pad_left)

  # Spinner
  local spinners=('⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏')
  local sp_idx=$(( frame % 10 ))
  local sp="${spinners[${sp_idx}]}"

  # Animated dual-channel meters (8 slots)
  local pos=$(( frame % 8 ))
  local phone_bar=""
  local pc_bar=""
  local i
  for (( i = 0; i < 8; i++ )); do
    local d=$(( (i - pos + 8) % 8 ))
    if (( d < 5 )); then
      phone_bar="${phone_bar}█"
    else
      phone_bar="${phone_bar}░"
    fi
    local rp=$(( (7 - pos) ))
    local rd=$(( (i - rp + 8) % 8 ))
    if (( rd < 5 )); then
      pc_bar="${pc_bar}█"
    else
      pc_bar="${pc_bar}░"
    fi
  done

  # Progress bar (16 slots)
  local prog_slots=16
  local filled=$(( (COMPLETED_STEPS * prog_slots) / TOTAL_STEPS ))
  local prog_bar=""
  for (( i = 0; i < prog_slots; i++ )); do
    if (( i < filled )); then
      prog_bar="${prog_bar}▓"
    else
      prog_bar="${prog_bar}░"
    fi
  done
  local pct=$(( (COMPLETED_STEPS * 100) / TOTAL_STEPS ))

  # Pulse marker on channel arrows
  local pulse_a="───"
  local pulse_b="───"
  case $(( frame % 6 )) in
    0) pulse_a="━──"; pulse_b="───" ;;
    1) pulse_a="─━─"; pulse_b="───" ;;
    2) pulse_a="──━"; pulse_b="───" ;;
    3) pulse_a="───"; pulse_b="━──" ;;
    4) pulse_a="───"; pulse_b="─━─" ;;
    5) pulse_a="───"; pulse_b="──━" ;;
  esac

  if (( UI_DRAWN )); then
    printf '\033[%dA' "${BOX_HEIGHT}"
  fi

  # Line 1: top border
  printf '%s%s%s╭%s╮%s\033[K\n' "${margin}" "${C_BG_CANVAS}" "${C_EMERALD}" "${HLINE}" "${C_RESET}"

  # Line 2: header
  local title_plain="  omamic v${RESOLVED_VERSION}  "
  local badge_plain="LOCAL-ONLY AUDIO BRIDGE  "
  local hdr_gap=$(( BOX_WIDTH - ${#title_plain} - ${#badge_plain} ))
  if (( hdr_gap < 1 )); then hdr_gap=1; fi
  local hdr_vis=$(( ${#title_plain} + hdr_gap + ${#badge_plain} ))
  local hdr_content
  hdr_content=$(printf '%s%s  omamic v%s  %s%*s%sLOCAL-ONLY AUDIO BRIDGE  %s' \
    "${C_BOLD}" "${C_EMERALD_BRIGHT}" "${RESOLVED_VERSION}" "${C_RESET}${C_BG_CANVAS}" \
    "${hdr_gap}" '' "${C_STEEL}" "${C_RESET}${C_BG_CANVAS}")
  box_row "${hdr_content}" "${hdr_vis}"

  # Line 3: divider
  printf '%s%s%s├%s┤%s\033[K\n' "${margin}" "${C_BG_CANVAS}" "${C_STEEL}" "${HLINE}" "${C_RESET}"

  # Line 4: phone -> PC channel
  # "  PHONE [████████] ─── QUIC 48kHz ───▶ [████████] PC      "
  local ch1_plain="  PHONE [12345678] --- QUIC 48kHz ---> [12345678] PC"
  local ch1_content
  ch1_content=$(printf '  %sPHONE%s %s[%s%s%s%s]%s %s%s%s %sQUIC 48kHz%s %s%s▶%s %s[%s%s%s%s]%s %sPC%s' \
    "${C_BONE}${C_BOLD}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_STEEL}" "${C_EMERALD_BRIGHT}" "${phone_bar}" "${C_RESET}${C_BG_CANVAS}" "${C_STEEL}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_EMERALD}" "${pulse_a}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_BONE}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_EMERALD}" "${pulse_b}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_STEEL}" "${C_EMERALD}" "${pc_bar}" "${C_RESET}${C_BG_CANVAS}" "${C_STEEL}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_BONE}${C_BOLD}" "${C_RESET}${C_BG_CANVAS}")
  box_row "${ch1_content}" "${#ch1_plain}"

  # Line 5: mic TX / PC audio RX / loopback labels
  local ch2_plain="         MIC TX ↑ ◀── PC AUDIO RX ── LOOPBACK ↓"
  local ch2_arrow_l="◀──"
  local ch2_arrow_r="──"
  if (( (frame / 3) % 2 == 0 )); then
    ch2_arrow_l="◀─━"
    ch2_arrow_r="━─"
  else
    ch2_arrow_l="◀━─"
    ch2_arrow_r="─━"
  fi
  local ch2_content
  ch2_content=$(printf '         %sMIC TX ↑%s %s%s%s %sPC AUDIO RX%s %s%s%s %sLOOPBACK ↓%s' \
    "${C_EMERALD_BRIGHT}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_EMERALD}" "${ch2_arrow_l}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_STEEL}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_EMERALD}" "${ch2_arrow_r}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_EMERALD_BRIGHT}" "${C_RESET}${C_BG_CANVAS}")
  box_row "${ch2_content}" "${#ch2_plain}"

  # Line 6: divider
  printf '%s%s%s├%s┤%s\033[K\n' "${margin}" "${C_BG_CANVAS}" "${C_STEEL}" "${HLINE}" "${C_RESET}"

  # Line 7: progress summary
  local prog_suffix
  prog_suffix=$(printf ' %d/%d  %3d%%' "${COMPLETED_STEPS}" "${TOTAL_STEPS}" "${pct}")
  local prog_note="${LAST_PROGRESS_LABEL}"
  local max_note=$(( BOX_WIDTH - 4 - prog_slots - ${#prog_suffix} - 3 ))
  if (( ${#prog_note} > max_note )) && (( max_note > 3 )); then
    prog_note="${prog_note:0:$((max_note - 1))}…"
  fi
  local prog_plain="  [${prog_bar}]${prog_suffix}"
  local prog_extra=""
  if [[ -n "${prog_note}" ]]; then
    prog_plain="${prog_plain} · ${prog_note}"
    prog_extra=$(printf ' %s· %s%s' "${C_STEEL}" "${prog_note}" "${C_RESET}${C_BG_CANVAS}")
  fi
  local prog_content
  prog_content=$(printf '  %s[%s%s%s%s]%s%s%s%s' \
    "${C_STEEL}" "${C_EMERALD_BRIGHT}" "${prog_bar}" "${C_RESET}${C_BG_CANVAS}" "${C_STEEL}" \
    "${C_RESET}${C_BG_CANVAS}" "${C_BONE}" "${prog_suffix}" "${prog_extra}")
  box_row "${prog_content}" "${#prog_plain}"

  # Line 8: active step + elapsed ms
  local ms_txt="${elapsed_ms}ms"
  local prefix_plain="  ${sp} [${step_num}/${TOTAL_STEPS}] "
  local avail=$(( BOX_WIDTH - ${#prefix_plain} - ${#ms_txt} - 3 ))
  local lbl="${step_label}"
  if (( ${#lbl} > avail )) && (( avail > 3 )); then
    lbl="${lbl:0:$((avail - 1))}…"
  fi
  local gap=$(( avail - ${#lbl} + 1 ))
  if (( gap < 1 )); then gap=1; fi
  local step_vis=$(( ${#prefix_plain} + ${#lbl} + gap + ${#ms_txt} + 2 ))
  local step_content
  step_content=$(printf '  %s%s%s %s[%d/%d]%s %s%s%s%*s%s%s%s  ' \
    "${C_EMERALD_BRIGHT}" "${sp}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_STEEL}" "${step_num}" "${TOTAL_STEPS}" "${C_RESET}${C_BG_CANVAS}" \
    "${C_BONE}" "${lbl}" "${C_RESET}${C_BG_CANVAS}" \
    "${gap}" '' "${C_STEEL}" "${ms_txt}" "${C_RESET}${C_BG_CANVAS}")
  box_row "${step_content}" "${step_vis}"

  # Line 9: bottom border
  printf '%s%s%s╰%s╯%s\033[K\n' "${margin}" "${C_BG_CANVAS}" "${C_EMERALD}" "${HLINE}" "${C_RESET}"

  UI_DRAWN=1
}

lock_step_line() {
  local ok="$1"
  local step_num="$2"
  local label="$3"
  local elapsed_ms="$4"
  local detail="${5:-}"

  if (( QUIET )) && (( ok )); then
    return 0
  fi

  local margin=""
  if (( ANIM_ENABLED )); then
    margin=$(pad_left)
    if (( UI_DRAWN )); then
      printf '\033[%dA' "${BOX_HEIGHT}"
      UI_DRAWN=0
    fi
    if (( ok )); then
      printf '%s%s✓%s %s[%d/%d]%s %s%s%s' \
        "${margin}" "${C_EMERALD_BRIGHT}" "${C_RESET}" \
        "${C_STEEL}" "${step_num}" "${TOTAL_STEPS}" "${C_RESET}" \
        "${C_BONE}" "${label}" "${C_RESET}"
    else
      printf '%s%s✗%s %s[%d/%d]%s %s%s%s' \
        "${margin}" "${C_RED}" "${C_RESET}" \
        "${C_STEEL}" "${step_num}" "${TOTAL_STEPS}" "${C_RESET}" \
        "${C_RED}" "${label}" "${C_RESET}"
    fi
    if [[ -n "${detail}" ]]; then
      printf ' %s(%s)%s' "${C_STEEL}" "${detail}" "${C_RESET}"
    fi
    printf ' %s%sms%s\033[K\n' "${C_STEEL}" "${elapsed_ms}" "${C_RESET}"
  else
    local status="OK"
    if (( ! ok )); then
      status="FAIL"
    fi
    if [[ -n "${detail}" ]]; then
      printf '[%d/%d] %s... %s (%s)\n' "${step_num}" "${TOTAL_STEPS}" "${label}" "${status}" "${detail}"
    else
      printf '[%d/%d] %s... %s\n' "${step_num}" "${TOTAL_STEPS}" "${label}" "${status}"
    fi
  fi
}

run_step_bg() {
  local step_num="$1"
  local label="$2"
  local fn_name="$3"
  local log_file="${WORK_DIR}/step-${step_num}.log"
  local meta_file="${WORK_DIR}/step-${step_num}.env"
  : > "${log_file}"
  : > "${meta_file}"

  STEP_DETAIL=""
  CURRENT_STEP_START_MS=$(now_ms)

  if (( ANIM_ENABLED )); then
    if (( ! CURSOR_HIDDEN )); then
      printf '\033[?25l'
      CURSOR_HIDDEN=1
    fi

    (
      set -euo pipefail
      "${fn_name}" "${meta_file}" >"${log_file}" 2>&1
    ) &
    BG_PID=$!

    local rc=0
    while kill -0 "${BG_PID}" 2>/dev/null; do
      local cur_ms elapsed
      cur_ms=$(now_ms)
      elapsed=$(( cur_ms - CURRENT_STEP_START_MS ))
      draw_bridge_frame "${ACTIVE_FRAME}" "${step_num}" "${label}" "${elapsed}"
      ACTIVE_FRAME=$(( ACTIVE_FRAME + 1 ))
      sleep 0.06
    done

    wait "${BG_PID}" || rc=$?
    BG_PID=""

    local end_ms elapsed
    end_ms=$(now_ms)
    elapsed=$(( end_ms - CURRENT_STEP_START_MS ))

    if (( rc == 0 )); then
      # shellcheck source=/dev/null
      [[ -s "${meta_file}" ]] && source "${meta_file}"
      COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 ))
      lock_step_line 1 "${step_num}" "${label}" "${elapsed}" "${STEP_DETAIL}"
    else
      lock_step_line 0 "${step_num}" "${label}" "${elapsed}" "exit ${rc}"
      printf '\033[?25h\033[0m'
      CURSOR_HIDDEN=0
      if [[ -s "${log_file}" ]]; then
        cat "${log_file}" >&2
      fi
      exit "${rc}"
    fi
  else
    local rc=0
    set +e
    (
      set -euo pipefail
      "${fn_name}" "${meta_file}" >"${log_file}" 2>&1
    )
    rc=$?
    set -e
    local end_ms elapsed
    end_ms=$(now_ms)
    elapsed=$(( end_ms - CURRENT_STEP_START_MS ))
    if (( rc == 0 )); then
      # shellcheck source=/dev/null
      [[ -s "${meta_file}" ]] && source "${meta_file}"
      COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 ))
      lock_step_line 1 "${step_num}" "${label}" "${elapsed}" "${STEP_DETAIL}"
    else
      lock_step_line 0 "${step_num}" "${label}" "${elapsed}" "exit ${rc}"
      if [[ -s "${log_file}" ]]; then
        cat "${log_file}" >&2
      fi
      exit "${rc}"
    fi
  fi
}

meta_set() {
  local meta_file="$1"
  local key="$2"
  local val="$3"
  printf '%s=%q\n' "${key}" "${val}" >> "${meta_file}"
}

pause_anim() {
  if (( ANIM_ENABLED )); then
    if (( UI_DRAWN )); then
      printf '\033[%dA\033[J' "${BOX_HEIGHT}"
      UI_DRAWN=0
    fi
    if (( CURSOR_HIDDEN )); then
      printf '\033[?25h\033[0m'
      CURSOR_HIDDEN=0
    fi
  fi
}

# --- Platform & Preflight helpers ---

detect_platform_step() {
  local meta="$1"

  local os_name
  os_name=$(uname -s)
  [[ "${os_name}" == "Linux" ]] || {
    printf 'omamic installer supports Linux only (detected: %s)\n' "${os_name}" >&2
    return 1
  }

  local raw_arch
  raw_arch=$(uname -m)
  case "${raw_arch}" in
    x86_64|amd64) arch_val="x86_64" ;;
    aarch64|arm64) arch_val="aarch64" ;;
    *)
      printf 'Unsupported CPU architecture: %s (supported: x86_64, aarch64)\n' "${raw_arch}" >&2
      return 1
      ;;
  esac

  local distro_val="Linux"
  local nixos_val=0
  if [[ -e /etc/NIXOS ]]; then
    distro_val="NixOS"
    nixos_val=1
  elif [[ -r /etc/os-release ]]; then
    local os_id="" os_id_like="" os_pretty=""
    # Parse safely without executing arbitrary lines
    while IFS='=' read -r k v; do
      v="${v#\"}"
      v="${v%\"}"
      case "${k}" in
        ID) os_id="${v}" ;;
        ID_LIKE) os_id_like="${v}" ;;
        PRETTY_NAME) os_pretty="${v}" ;;
      esac
    done < /etc/os-release

    if [[ -d /etc/omarchy || "${os_id}" == "omarchy" ]]; then
      distro_val="Arch/Omarchy"
    elif [[ "${os_id}" == "arch" || "${os_id_like}" == *"arch"* ]]; then
      if [[ -d "${HOME}/.config/omarchy" || -d /usr/share/omarchy ]]; then
        distro_val="Arch/Omarchy"
      else
        distro_val="Arch Linux"
      fi
    elif [[ "${os_id}" == "fedora" || "${os_id_like}" == *"fedora"* ]]; then
      distro_val="Fedora"
    elif [[ "${os_id}" == "ubuntu" || "${os_id}" == "debian" || "${os_id_like}" == *"debian"* || "${os_id_like}" == *"ubuntu"* ]]; then
      distro_val="Debian/Ubuntu"
    elif [[ -n "${os_pretty}" ]]; then
      distro_val="${os_pretty}"
    fi
  fi

  local pw_val="missing"
  if command -v pipewire >/dev/null 2>&1 && command -v wireplumber >/dev/null 2>&1; then
    pw_val="PipeWire + WirePlumber"
  elif command -v pipewire >/dev/null 2>&1; then
    pw_val="PipeWire (WirePlumber missing)"
  elif command -v pw-cli >/dev/null 2>&1; then
    pw_val="PipeWire CLI"
  fi

  # Required tools check
  local tool
  if [[ -z "${LOCAL_BIN}" ]]; then
    for tool in tar sha256sum; do
      command -v "${tool}" >/dev/null 2>&1 || {
        printf 'Required tool missing: %s\n' "${tool}" >&2
        return 1
      }
    done
    if [[ -z "${LOCAL_TARBALL}" ]] && (( ! DRY_RUN )); then
      command -v curl >/dev/null 2>&1 || {
        printf 'Required tool missing: curl\n' >&2
        return 1
      }
    fi
  fi

  meta_set "${meta}" "ARCH" "${arch_val}"
  meta_set "${meta}" "DISTRO" "${distro_val}"
  meta_set "${meta}" "IS_NIXOS" "${nixos_val}"
  meta_set "${meta}" "PIPEWIRE_STATUS" "${pw_val}"
  meta_set "${meta}" "LAST_PROGRESS_LABEL" "${distro_val} ${arch_val}"
  meta_set "${meta}" "STEP_DETAIL" "${distro_val} ${arch_val}, ${pw_val}"
}

verify_sha256_strict() {
  local archive_path="$1"
  local sums_path="$2"
  local archive_name
  archive_name=$(basename "${archive_path}")

  if [[ ! -f "${archive_path}" ]]; then
    printf 'Artifact not found: %s\n' "${archive_path}" >&2
    return 1
  fi
  if [[ ! -f "${sums_path}" ]]; then
    printf 'SHA256SUMS file not found: %s\n' "${sums_path}" >&2
    return 1
  fi

  # Extract the exact checksum entry matching archive_name (supports text "  " and binary " *")
  local expected_hash
  expected_hash=$(awk -v target="${archive_name}" '
    NF >= 2 {
      name = $2
      sub(/^\*/, "", name)
      sub(/^\.\//, "", name)
      if (name == target) {
        print tolower($1)
        exit
      }
    }
  ' "${sums_path}")

  if [[ -z "${expected_hash}" ]]; then
    printf 'No checksum entry found for %s in %s\n' "${archive_name}" "${sums_path}" >&2
    return 1
  fi
  if [[ ! "${expected_hash}" =~ ^[0-9a-f]{64}$ ]]; then
    printf 'Invalid SHA-256 hash format for %s in %s\n' "${archive_name}" "${sums_path}" >&2
    return 1
  fi

  local actual_hash
  actual_hash=$(sha256sum "${archive_path}" | awk '{print tolower($1)}')
  if [[ "${actual_hash}" != "${expected_hash}" ]]; then
    printf 'SHA-256 checksum mismatch for %s!\n' "${archive_name}" >&2
    printf '  expected: %s\n' "${expected_hash}" >&2
    printf '  actual:   %s\n' "${actual_hash}" >&2
    printf 'Aborting before extraction or installation.\n' >&2
    return 1
  fi
}

render_systemd_unit() {
  local target_bin="$1"
  local src_unit="$2"
  local out_unit="$3"

  if [[ -n "${src_unit}" && -f "${src_unit}" ]]; then
    sed "s|^ExecStart=.*|ExecStart=${target_bin} daemon|" "${src_unit}" > "${out_unit}"
  else
    cat > "${out_unit}" <<EOF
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
ExecStart=${target_bin} daemon
Restart=on-failure
RestartSec=2
TimeoutStopSec=5
Environment=RUST_LOG=info
NoNewPrivileges=yes
PrivateTmp=yes

[Install]
WantedBy=graphical-session.target default.target
EOF
  fi
}

extract_and_locate() {
  local tarball="$1"
  local extract_dir="${WORK_DIR}/extract"
  mkdir -p "${extract_dir}"
  tar -C "${extract_dir}" -xzf "${tarball}"

  local found_bin=""
  local found_unit=""
  found_bin=$(find "${extract_dir}" -maxdepth 4 -type f -path '*/bin/omamic' | head -n 1 || true)
  if [[ -z "${found_bin}" ]]; then
    found_bin=$(find "${extract_dir}" -maxdepth 3 -type f -name 'omamic' | head -n 1 || true)
  fi
  if [[ -z "${found_bin}" ]]; then
    printf 'Could not locate omamic binary inside %s\n' "${tarball}" >&2
    return 1
  fi

  found_unit=$(find "${extract_dir}" -maxdepth 5 -type f -path '*/systemd/user/omamic.service' | head -n 1 || true)
  SRC_BIN="${found_bin}"
  SRC_UNIT="${found_unit}"
}

resolve_release_tag() {
  if [[ -n "${REQUESTED_VERSION}" ]]; then
    local clean="${REQUESTED_VERSION#v}"
    printf 'v%s' "${clean}"
    return 0
  fi

  if (( DRY_RUN )); then
    printf 'v%s' "${DEFAULT_VERSION}"
    return 0
  fi

  local eff=""
  eff=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" 2>/dev/null || true)
  local candidate="${eff##*/}"
  if [[ "${candidate}" =~ ^v[0-9] ]]; then
    printf '%s' "${candidate}"
  else
    printf 'v%s' "${DEFAULT_VERSION}"
  fi
}

fetch_and_verify_step() {
  local meta="$1"
  local local_tag=""
  local local_ver="${DEFAULT_VERSION}"
  local local_src_bin=""
  local local_src_unit=""
  local detail=""

  if [[ -n "${LOCAL_BIN}" ]]; then
    [[ -f "${LOCAL_BIN}" && -r "${LOCAL_BIN}" ]] || {
      printf 'Local binary not found or unreadable: %s\n' "${LOCAL_BIN}" >&2
      return 1
    }
    if [[ -n "${REQUESTED_VERSION}" ]]; then
      local_ver="${REQUESTED_VERSION#v}"
    fi
    local_tag="v${local_ver}"
    local_src_bin="${LOCAL_BIN}"
    local_src_unit=""
    local sum_short
    sum_short=$(sha256sum "${LOCAL_BIN}" | awk '{print substr($1,1,12)}')
    detail="local binary sha256:${sum_short}…"
  elif [[ -n "${LOCAL_TARBALL}" ]]; then
    [[ -n "${LOCAL_SHA256SUMS}" ]] || {
      printf '--local-tarball requires --sha256sums for strict verification\n' >&2
      return 1
    }
    verify_sha256_strict "${LOCAL_TARBALL}" "${LOCAL_SHA256SUMS}" || return 1
    if [[ -n "${REQUESTED_VERSION}" ]]; then
      local_ver="${REQUESTED_VERSION#v}"
    else
      local tb_base
      tb_base=$(basename "${LOCAL_TARBALL}")
      if [[ "${tb_base}" =~ omamic-([0-9]+\.[0-9]+\.[0-9][^/]*)-linux- ]]; then
        local_ver="${BASH_REMATCH[1]}"
      fi
    fi
    local_tag="v${local_ver}"
    extract_and_locate "${LOCAL_TARBALL}" || return 1
    local_src_bin="${SRC_BIN}"
    local_src_unit="${SRC_UNIT}"
    detail="local tarball SHA-256 verified"
  elif (( DRY_RUN )); then
    local_tag=$(resolve_release_tag)
    local_ver="${local_tag#v}"
    detail="dry-run: would fetch ${local_tag} (linux-${ARCH})"
  else
    local_tag=$(resolve_release_tag)
    local_ver="${local_tag#v}"
    local name="omamic-${local_ver}-linux-${ARCH}"
    local url="https://github.com/${REPO}/releases/download/${local_tag}"
    local archive="${WORK_DIR}/${name}.tar.gz"
    local sums="${WORK_DIR}/SHA256SUMS"

    curl -fsSL --retry 3 -o "${archive}" "${url}/${name}.tar.gz" || return 1
    curl -fsSL --retry 3 -o "${sums}" "${url}/SHA256SUMS" || return 1
    verify_sha256_strict "${archive}" "${sums}" || return 1
    extract_and_locate "${archive}" || return 1
    local_src_bin="${SRC_BIN}"
    local_src_unit="${SRC_UNIT}"
    detail="${local_tag} SHA-256 verified"
  fi

  meta_set "${meta}" "TAG" "${local_tag}"
  meta_set "${meta}" "RESOLVED_VERSION" "${local_ver}"
  meta_set "${meta}" "SRC_BIN" "${local_src_bin}"
  meta_set "${meta}" "SRC_UNIT" "${local_src_unit}"
  meta_set "${meta}" "LAST_PROGRESS_LABEL" "v${local_ver} ready"
  meta_set "${meta}" "STEP_DETAIL" "${detail}"
}

inspect_firewall_step() {
  local meta="$1"
  local fw_kind="none"
  local fw_status="none active"

  if (( ! DO_FIREWALL )); then
    fw_kind="none"
    fw_status="skipped (--no-firewall)"
  elif command -v ufw >/dev/null 2>&1 && {
       [[ -r /etc/ufw/ufw.conf ]] && grep -q '^ENABLED=yes' /etc/ufw/ufw.conf 2>/dev/null;
     }; then
    fw_kind="ufw"
    if [[ "${MODE}" == "user" ]]; then
      fw_status="ufw active (manual rule needed)"
    else
      fw_status="ufw active (UDP ${FIREWALL_QUIC_PORT}, ${FIREWALL_MDNS_PORT})"
    fi
  elif command -v firewall-cmd >/dev/null 2>&1 &&
       command -v systemctl >/dev/null 2>&1 &&
       systemctl is-active --quiet firewalld 2>/dev/null; then
    fw_kind="firewalld"
    if [[ "${MODE}" == "user" ]]; then
      fw_status="firewalld active (manual rule needed)"
    else
      fw_status="firewalld active (UDP ${FIREWALL_QUIC_PORT}, ${FIREWALL_MDNS_PORT})"
    fi
  elif command -v ufw >/dev/null 2>&1 &&
       command -v systemctl >/dev/null 2>&1 &&
       systemctl is-active --quiet ufw 2>/dev/null; then
    fw_kind="ufw"
    if [[ "${MODE}" == "user" ]]; then
      fw_status="ufw active (manual rule needed)"
    else
      fw_status="ufw active (UDP ${FIREWALL_QUIC_PORT}, ${FIREWALL_MDNS_PORT})"
    fi
  fi

  meta_set "${meta}" "FW_KIND" "${fw_kind}"
  meta_set "${meta}" "FW_STATUS" "${fw_status}"
  meta_set "${meta}" "LAST_PROGRESS_LABEL" "${fw_status}"
  meta_set "${meta}" "STEP_DETAIL" "${fw_status}"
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

install_user_step() {
  local meta="$1"
  if has_user_bus; then
    systemctl --user stop "${SERVICE_NAME}" 2>/dev/null || true
  fi
  mkdir -p "${BIN_DIR}" "${UNIT_DIR}"
  install -m 0755 "${SRC_BIN}" "${BIN_PATH}"
  install -m 0644 "${RENDERED_UNIT}" "${UNIT_PATH}"
  meta_set "${meta}" "LAST_PROGRESS_LABEL" "installed (user)"
  meta_set "${meta}" "STEP_DETAIL" "${BIN_PATH}"
}

install_system_privileged() {
  local priv_script
  priv_script='
set -eu
src_bin="$1"
bin_path="$2"
src_unit="$3"
unit_path="$4"
fw_kind="$5"
quic_port="$6"
mdns_port="$7"

install -d -m 0755 "$(dirname "$bin_path")" "$(dirname "$unit_path")"
install -m 0755 "$src_bin" "$bin_path"
install -m 0644 "$src_unit" "$unit_path"

case "$fw_kind" in
  ufw)
    if command -v ufw >/dev/null 2>&1; then
      ufw_out=$(ufw status 2>/dev/null || true)
      if printf "%s\n" "$ufw_out" | grep -qi "^Status: active"; then
        if ! printf "%s\n" "$ufw_out" | grep -qE "(^|[[:space:]])${quic_port}/udp([[:space:]]|$)"; then
          ufw allow "${quic_port}/udp" comment "omamic QUIC" >/dev/null
        fi
        if ! printf "%s\n" "$ufw_out" | grep -qE "(^|[[:space:]])${mdns_port}/udp([[:space:]]|$)"; then
          ufw allow "${mdns_port}/udp" comment "omamic mDNS" >/dev/null
        fi
      fi
    fi
    ;;
  firewalld)
    if command -v firewall-cmd >/dev/null 2>&1; then
      changed=0
      if ! firewall-cmd --query-port="${quic_port}/udp" >/dev/null 2>&1; then
        firewall-cmd --permanent --add-port="${quic_port}/udp" >/dev/null
        changed=1
      fi
      if ! firewall-cmd --query-port="${mdns_port}/udp" >/dev/null 2>&1; then
        firewall-cmd --permanent --add-port="${mdns_port}/udp" >/dev/null
        changed=1
      fi
      if [ "$changed" -eq 1 ]; then
        firewall-cmd --reload >/dev/null
      fi
    fi
    ;;
esac
'

  if has_user_bus; then
    systemctl --user stop "${SERVICE_NAME}" 2>/dev/null || true
  fi

  local t0 t1 elapsed
  t0=$(now_ms)
  if [[ "$(id -u)" -eq 0 ]]; then
    sh -eu -c "${priv_script}" _ \
      "${SRC_BIN}" "${BIN_PATH}" "${RENDERED_UNIT}" "${UNIT_PATH}" \
      "${FW_KIND}" "${FIREWALL_QUIC_PORT}" "${FIREWALL_MDNS_PORT}"
  else
    pause_anim
    info_msg "Privileged commands (single sudo session):"
    info_msg "  1. install ${BIN_PATH} (0755) and ${UNIT_PATH} (0644)"
    if [[ "${FW_KIND}" == "ufw" || "${FW_KIND}" == "firewalld" ]]; then
      info_msg "  2. allow UDP ${FIREWALL_QUIC_PORT} & ${FIREWALL_MDNS_PORT} via ${FW_KIND}"
    fi
    sudo -v
    USED_SUDO=1
    sudo sh -eu -c "${priv_script}" _ \
      "${SRC_BIN}" "${BIN_PATH}" "${RENDERED_UNIT}" "${UNIT_PATH}" \
      "${FW_KIND}" "${FIREWALL_QUIC_PORT}" "${FIREWALL_MDNS_PORT}"
    sudo -k 2>/dev/null || true
  fi
  t1=$(now_ms)
  elapsed=$(( t1 - t0 ))
  COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 ))
  LAST_PROGRESS_LABEL="installed (system)"
  lock_step_line 1 4 "Install binary, unit & firewall" "${elapsed}" "${BIN_PATH}"
}

enable_and_verify_step() {
  local meta="$1"
  local svc_val="skipped (no user D-Bus session)"
  local doc_val="skipped"

  if (( DRY_RUN )); then
    svc_val="dry-run (would run systemctl --user enable --now ${SERVICE_NAME})"
    doc_val="dry-run"
  else
    if [[ "$(id -u)" -eq 0 ]]; then
      svc_val="skipped (run systemctl --user enable --now ${SERVICE_NAME} as desktop user)"
    elif has_user_bus; then
      if systemctl --user daemon-reload && systemctl --user enable --now "${SERVICE_NAME}"; then
        svc_val="enabled & active"
      else
        svc_val="enable/start failed (check systemctl --user status ${SERVICE_NAME})"
      fi
    fi

    if [[ -x "${BIN_PATH}" ]]; then
      if "${BIN_PATH}" doctor >/dev/null 2>&1; then
        doc_val="OK"
      else
        doc_val="warnings (run 'omamic doctor')"
      fi
    fi
  fi

  meta_set "${meta}" "SVC_STATUS" "${svc_val}"
  meta_set "${meta}" "DOCTOR_STATUS" "${doc_val}"
  meta_set "${meta}" "LAST_PROGRESS_LABEL" "${svc_val}"
  meta_set "${meta}" "STEP_DETAIL" "service: ${svc_val}; doctor: ${doc_val}"
}

print_summary() {
  if (( QUIET )); then
    return 0
  fi

  local ver_display="${TAG:-v${RESOLVED_VERSION}}"
  printf '\n'
  if (( COLOR_ENABLED )); then
    printf '%s%s  omamic %s installed%s\n' "${C_BOLD}" "${C_EMERALD_BRIGHT}" "${ver_display}" "${C_RESET}"
    printf '  %sPlatform:%s %s (%s)\n' "${C_STEEL}" "${C_RESET}" "${DISTRO}" "${ARCH}"
    printf '  %sBinary:%s   %s\n' "${C_STEEL}" "${C_RESET}" "${BIN_PATH}"
    printf '  %sUnit:%s     %s\n' "${C_STEEL}" "${C_RESET}" "${UNIT_PATH}"
    printf '  %sService:%s  %s\n' "${C_STEEL}" "${C_RESET}" "${SVC_STATUS}"
    printf '  %sFirewall:%s %s\n' "${C_STEEL}" "${C_RESET}" "${FW_STATUS}"
    printf '  %sAudio:%s    %s\n' "${C_STEEL}" "${C_RESET}" "${PIPEWIRE_STATUS}"
    printf '  %sDoctor:%s   %s\n' "${C_STEEL}" "${C_RESET}" "${DOCTOR_STATUS}"
    printf '\n  %sNext step:%s run '\''%somamic pair%s'\'' and scan with the omamic Android app\n' \
      "${C_EMERALD_BRIGHT}${C_BOLD}" "${C_RESET}" "${C_BONE}${C_BOLD}" "${C_RESET}"
  else
    printf 'omamic %s summary (%s mode%s):\n' \
      "${ver_display}" "${MODE}" "$( (( DRY_RUN )) && printf ', dry-run' || true )"
    printf '  Platform: %s (%s)\n' "${DISTRO}" "${ARCH}"
    printf '  Binary:   %s\n' "${BIN_PATH}"
    printf '  Unit:     %s\n' "${UNIT_PATH}"
    printf '  Service:  %s\n' "${SVC_STATUS}"
    printf '  Firewall: %s\n' "${FW_STATUS}"
    printf '  Audio:    %s\n' "${PIPEWIRE_STATUS}"
    printf '  Doctor:   %s\n' "${DOCTOR_STATUS}"
    printf "Next step: run 'omamic pair' and scan with the omamic Android app\n"
  fi

  if [[ "${MODE}" == "user" && ( "${FW_KIND}" == "ufw" || "${FW_KIND}" == "firewalld" ) ]]; then
    if [[ "${FW_KIND}" == "ufw" ]]; then
      info_msg "To open firewall manually: sudo ufw allow ${FIREWALL_QUIC_PORT}/udp && sudo ufw allow ${FIREWALL_MDNS_PORT}/udp"
    else
      info_msg "To open firewall manually: sudo firewall-cmd --permanent --add-port=${FIREWALL_QUIC_PORT}/udp --add-port=${FIREWALL_MDNS_PORT}/udp && sudo firewall-cmd --reload"
    fi
  fi

  case ":${PATH:-}:" in
    *":${BIN_DIR}:"*) ;;
    *)
      info_msg "Add ${BIN_DIR} to PATH: export PATH=\"${BIN_DIR}:\$PATH\""
      ;;
  esac

  if (( USED_SUDO )); then
    info_msg "Single sudo session completed and dropped."
  fi
}

inline_uninstall() {
  local script_dir sibling
  script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
  sibling="${script_dir}/uninstall.sh"
  local args=("--${MODE}")
  (( PURGE )) && args+=("--purge")
  (( YES )) && args+=("--yes")
  (( DRY_RUN )) && args+=("--dry-run")
  (( NO_ANIM )) && args+=("--no-anim")
  (( QUIET )) && args+=("--quiet")
  (( ! DO_FIREWALL )) && args+=("--no-firewall")

  if [[ -x "${sibling}" ]]; then
    exec "${sibling}" "${args[@]}"
  fi
  die "uninstall.sh not found alongside install.sh; run uninstall.sh directly."
}

parse_args() {
  while (( $# > 0 )); do
    case "$1" in
      --user) MODE="user" ;;
      --system) MODE="system" ;;
      --version)
        (( $# >= 2 )) || die "--version requires a value"
        REQUESTED_VERSION="$2"
        shift
        ;;
      --version=*) REQUESTED_VERSION="${1#*=}" ;;
      --local-bin)
        (( $# >= 2 )) || die "--local-bin requires a path"
        LOCAL_BIN="$2"
        shift
        ;;
      --local-bin=*) LOCAL_BIN="${1#*=}" ;;
      --local-tarball)
        (( $# >= 2 )) || die "--local-tarball requires a path"
        LOCAL_TARBALL="$2"
        shift
        ;;
      --local-tarball=*) LOCAL_TARBALL="${1#*=}" ;;
      --sha256sums)
        (( $# >= 2 )) || die "--sha256sums requires a path"
        LOCAL_SHA256SUMS="$2"
        shift
        ;;
      --sha256sums=*) LOCAL_SHA256SUMS="${1#*=}" ;;
      --no-firewall) DO_FIREWALL=0 ;;
      --no-anim) NO_ANIM=1 ;;
      --quiet) QUIET=1; NO_ANIM=1 ;;
      --yes|-y) YES=1; NO_ANIM=1 ;;
      --dry-run) DRY_RUN=1 ;;
      --uninstall) DO_UNINSTALL=1 ;;
      --purge) PURGE=1 ;;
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

  if (( DO_UNINSTALL )); then
    inline_uninstall
  fi

  if [[ -n "${LOCAL_BIN}" && -n "${LOCAL_TARBALL}" ]]; then
    die "Cannot combine --local-bin and --local-tarball"
  fi
  if [[ -n "${LOCAL_TARBALL}" && -z "${LOCAL_SHA256SUMS}" ]]; then
    die "--local-tarball requires --sha256sums <path> for strict SHA-256 verification"
  fi
  if [[ -n "${REQUESTED_VERSION}" ]]; then
    RESOLVED_VERSION="${REQUESTED_VERSION#v}"
  fi
}

main() {
  parse_args "$@"
  init_theme

  WORK_DIR=$(mktemp -d "${TMPDIR:-/tmp}/omamic-install.XXXXXX")

  if [[ "${MODE}" == "user" ]]; then
    BIN_DIR="${HOME}/.local/bin"
    BIN_PATH="${BIN_DIR}/omamic"
    UNIT_DIR="${HOME}/.config/systemd/user"
    UNIT_PATH="${UNIT_DIR}/${SERVICE_NAME}"
  else
    BIN_DIR="/usr/local/bin"
    BIN_PATH="/usr/local/bin/omamic"
    UNIT_DIR="/usr/local/lib/systemd/user"
    UNIT_PATH="${UNIT_DIR}/${SERVICE_NAME}"
  fi

  if (( ! ANIM_ENABLED )) && (( ! QUIET )); then
    printf 'omamic installer (%s mode%s)\n' \
      "${MODE}" "$( (( DRY_RUN )) && printf ', dry-run' || true )"
  fi

  # Step 1: Unprivileged platform & audio detection
  run_step_bg 1 "Detect platform & audio stack" detect_platform_step

  # Non-destructive NixOS guard when not --user
  if (( IS_NIXOS )) && [[ "${MODE}" != "user" ]]; then
    pause_anim
    printf '\n'
    printf 'NixOS detected (/etc/NIXOS). System-wide /usr/local/bin installs are not recommended on NixOS.\n'
    printf 'To install declaratively, add the omamic flake to your NixOS/Home Manager configuration.\n'
    printf 'Or re-run in unprivileged user mode:\n'
    printf '  ./scripts/install.sh --user\n'
    exit 0
  fi

  # Step 2: Unprivileged fetch & strict SHA-256 verification
  run_step_bg 2 "Fetch & verify release artifact" fetch_and_verify_step

  # Step 3: Unprivileged read-only firewall inspection
  run_step_bg 3 "Inspect firewall configuration" inspect_firewall_step

  # Prepare systemd unit file inside unprivileged temp dir
  RENDERED_UNIT="${WORK_DIR}/${SERVICE_NAME}"
  render_systemd_unit "${BIN_PATH}" "${SRC_UNIT}" "${RENDERED_UNIT}"

  # Step 4: Install binary, systemd unit & optional firewall rule
  if (( DRY_RUN )); then
    local t0 t1
    t0=$(now_ms)
    COMPLETED_STEPS=$(( COMPLETED_STEPS + 1 ))
    LAST_PROGRESS_LABEL="dry-run complete"
    t1=$(now_ms)
    lock_step_line 1 4 "Install binary, unit & firewall" "$(( t1 - t0 ))" "dry-run: no changes made"
  elif [[ "${MODE}" == "user" ]]; then
    run_step_bg 4 "Install binary & user unit" install_user_step
  else
    install_system_privileged
  fi

  # Step 5: Non-root systemd enable/start + omamic doctor verification
  run_step_bg 5 "Enable service & run doctor" enable_and_verify_step

  pause_anim
  print_summary
}

main "$@"
