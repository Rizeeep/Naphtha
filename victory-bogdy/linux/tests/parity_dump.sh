#!/usr/bin/env bash
# For scripts/CHECK_LINUX_PARITY.ps1: runs env_amd.sh with simulated hardware (PARITY_*) and prints the
# environment and the engine arguments it gives. Usage: parity_dump.sh play|prepare ROOT CACHE DATA GAME [LOGS]
# LOGS: play.sh's logs folder, for the safety net after a GPU hang (bogdy_slab_fallback_use); without it, not run.
set -euo pipefail
source "$(dirname -- "${BASH_SOURCE[0]}")/../env_amd.sh"

hw_gpus() { local IFS=';' g; for g in $PARITY_GPUS; do printf '%s\n' "$g"; done; }
hw_vram_bytes() { printf '%s' "$PARITY_VRAM"; }
hw_ram_bytes() { printf '%s' "$PARITY_RAM"; }
hw_cpus() { printf '%s' "$PARITY_CPUS"; }
hw_screen_height() { printf '%s' "$PARITY_HEIGHT"; }
engine_path() { printf '%s' "$1"; }
# PARITY_UNREADABLE=1: settings.ini is there and no program can read it.
if [[ ${PARITY_UNREADABLE-} == 1 ]]; then
    refuse_settings() { local a; for a; do if [[ $a == */settings.ini ]]; then printf '%s: Permission denied\n' "$a" >&2; return 1; fi; done; }
    head() { refuse_settings "$@" && command head "$@"; }
    sed() { refuse_settings "$@" && command sed "$@"; }
    grep() { refuse_settings "$@" && command grep "$@"; }
    cp() { refuse_settings "$@" && command cp "$@"; }
fi

bogdy_engine_environment "$2" "$3" "$4" "$5" >/dev/null
if [[ $1 == play ]]; then
    bogdy_play_settings "$4" series-x
    bogdy_play_args "$5/game_scarlett_master.exe" 0 "$4"
    if [[ -n ${6-} ]]; then bogdy_slab_fallback_use "$6" "$BOGDY_CARD_VENDOR_IS"; fi
else
    PLAY_ARGS=(prepare)
fi
for name in $(compgen -e); do
    case $name in BOGDY_*|VICTORY_*) printf '@E %s=%s\n' "$name" "${!name}" ;; esac
done
for a in "${PLAY_ARGS[@]}"; do printf '@A %s\n' "$a"; done
