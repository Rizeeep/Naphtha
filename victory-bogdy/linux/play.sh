#!/usr/bin/env bash
# VIctory Bogdy on Linux: starts victory-amd.exe under Proton (umu-launcher) with the environment of
# scripts/PLAY_AMD.ps1 / PREPARE_AMD.ps1 (env_amd.sh). See linux/README.md.
set -euo pipefail
here=$(dirname -- "${BASH_SOURCE[0]}")
# VICTORY-SCRIPT-SET: 2.8.0
# V2.8 (issue #208, as scripts/PLAY_AMD.ps1): play.sh, common.sh and env_amd.sh must be of one version; a folder with
# two versions stops here, said plainly (code 32). VICTORY_MIXED_SCRIPTS_OK=1 skips it (tests only).
if [[ "${VICTORY_MIXED_SCRIPTS_OK:-}" != 1 ]]; then
    mixed=''
    for name in common.sh env_amd.sh; do
        # Tested first: under set -e a failing sed (missing file) would end the script before the message.
        if [[ -f "$here/$name" ]]; then
            set_of=$(sed -n 's/^# VICTORY-SCRIPT-SET: \([^ ]*\) *$/\1/p' "$here/$name" 2>/dev/null | head -n 1 || true)
        else
            set_of=missing
        fi
        [[ "$set_of" == 2.8.0 ]] || mixed+=" $name (${set_of:-older than 2.8.0})"
    done
    if [[ -n "$mixed" ]]; then
        printf 'VIctory Bogdy: mixed install: play.sh is 2.8.0, different:%s. Reinstall this version (extract the whole archive into an empty folder).\n' "$mixed" >&2
        exit 32
    fi
fi
# shellcheck source=linux/common.sh
source "$here/common.sh"
# shellcheck source=linux/env_amd.sh
source "$here/env_amd.sh"

usage() {
    cat <<'TEXT'
Usage: bash linux/play.sh [options] [GAME_FOLDER]
  --prepare                    make the shaders and pipelines, without the game
  --print-env                  show the environment and command; start and write nothing
  --console series-x|series-s  (default series-x; the F10 menu's picture mode wins)
  --intro                      keep the title's intro
GAME_FOLDER holds game_scarlett_master.exe. It is remembered; VICTORY_GAME_DIR also names it.
TEXT
}

mode=play print_env=0 intro=0 console=series-x game=''
while (($#)); do
    case $1 in
        --prepare) mode=prepare ;;
        --print-env) print_env=1 ;;
        --intro) intro=1 ;;
        --console) shift; console=${1-}; [[ $console == series-x || $console == series-s ]] || die '--console: series-x or series-s' ;;
        -h|--help) usage; exit 0 ;;
        -*) die "Unknown option $1 (see --help)" ;;
        *) [[ -z $game ]] || die 'Give one game folder.'; game=$1 ;;
    esac
    shift
done

# --print-env reports what is missing and goes on.
missing() { if ((print_env)); then printf 'Missing: %s\n' "$*" >&2; else die "$@"; fi; }

layout
[[ $(uname -m) == x86_64 ]] || die 'x86-64 Linux is needed.'
for file in "$exe" "$bin/fsr/amd_fidelityfx_loader_dx12.dll" "$bin/SDL3.dll" "$root/scripts/engine-switches.txt"; do
    [[ -f $file ]] || missing "$file (extract the whole release ZIP and keep linux/ and scripts/ in it)"
done
# V2.7 (common.sh, as scripts/START_CHECKS_AMD.ps1): a processor without x86-64-v3, said plainly (code 30).
cpu_block=$(cpu_block_text "$exe")
if [[ -n $cpu_block ]]; then
    if ((print_env)); then printf 'Missing: %s\n' "$cpu_block" >&2; else printf 'VIctory Bogdy: %s\n' "$cpu_block" >&2; exit 30; fi
fi
[[ -d $bin/shader-replace-amd && -d $bin/shader-replace ]] || missing "shader-replace folders beside $exe"

if [[ -z $game ]]; then game=${VICTORY_GAME_DIR:-}; fi
if [[ -z $game && -f $folder_file ]]; then IFS= read -r game < "$folder_file" || true; fi
if [[ -z $game && -t 0 ]]; then
    read -r -p 'Folder that contains game_scarlett_master.exe: ' game || true
    game=${game#[\'\"]} game=${game%[\'\"]}
    game=${game/#\~/$HOME}
fi
[[ -n $game ]] || die 'Give the game folder.'
if [[ -f $game && ${game##*/} == game_scarlett_master.exe ]]; then game=$(dirname -- "$game"); fi
game=$(linux_path "$game")
[[ -f $game/game_scarlett_master.exe ]] || die "game_scarlett_master.exe is not in $game"

PROTONPATH_found=''
if command -v umu-run >/dev/null 2>&1; then
    PROTONPATH_found=$(find_proton) || { ((print_env)) || exit 1; PROTONPATH_found=''; }
else
    missing 'umu-run (install umu-launcher)'
fi
have_compiler || missing 'the Microsoft shader compiler: run  bash linux/setup.sh --install-compiler'
if ((!print_env)) && command -v pgrep >/dev/null 2>&1 && pgrep -f 'victory-amd\.exe' >/dev/null; then
    die 'The game is already running.'
fi

gpu_list=$(detect_gpus)
warn_mixed_gpus
if ((print_env)); then victory_dry_run=1; else
    mkdir -p -- "$data" "$logs" "$cache" "$prefix" "$(dirname -- "$folder_file")"
    printf '%s\n' "$game" > "$folder_file"
fi

# The same default as the double-click start of the ZIP (scripts/START_PACKAGE.cmd): no launcher switches
# (V2.6: Linux no longer forces REVERB_BYPASS=1 either; the Windows scripts stopped in V2.5. It is the probable cause of the
# low volume in calls, issue 6. Set VICTORY_LAUNCHER_SWITCHES=REVERB_BYPASS=1 to ask for it.)
export VICTORY_LAUNCHER_SWITCHES=${VICTORY_LAUNCHER_SWITCHES-}
bogdy_engine_environment "$root" "$cache" "$data" "$game"
if [[ $mode == play ]]; then
    bogdy_play_settings "$data" "$console"
    bogdy_play_args "$(engine_path "$game/game_scarlett_master.exe")" "$intro" "$data"
    # V2.6 safety net (AMD only; env_amd.sh): after a GPU hang with BOGDY_COPY_SLAB_REUSE on, 3 starts with it at 0.
    bogdy_slab_fallback_use "$logs" "${BOGDY_CARD_VENDOR_IS-}"
else
    PLAY_ARGS=(prepare)
fi

log=$logs/$(date +%Y%m%d-%H%M%S)-$([[ $mode == play ]] && echo runtime || echo prepare).log
# Proton can lose the program's stderr: the engine writes this file itself.
export BOGDY_LOG_FILE
BOGDY_LOG_FILE=$(engine_path "$log")

# Mesa (AMD, Intel) keeps compiled shaders in ~/.cache/mesa_shader_cache and drops old ones above its limit
# (about 1 GiB by default). The game makes tens of thousands of pipelines, so a larger limit stops them from
# being recompiled on later starts. 10G is only an upper bound on disk use; set your own value to change it.
# Not set for NVIDIA's proprietary driver (it does not read this variable).
if [[ ${BOGDY_CARD_VENDOR_IS-} != NVIDIA ]]; then export MESA_SHADER_CACHE_MAX_SIZE=${MESA_SHADER_CACHE_MAX_SIZE:-10G}; fi

export WINEPREFIX=$prefix GAMEID=${GAMEID:-umu-default}
if [[ -n $PROTONPATH_found ]]; then export PROTONPATH=$PROTONPATH_found; fi
export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:+$WINEDLLOVERRIDES;}d3dcompiler_47=n"
export STEAM_COMPAT_INSTALL_PATH=${STEAM_COMPAT_INSTALL_PATH:-$bin}
expose_paths "$bin" "$root" "$game" "$data" "$logs" "$cache" "$prefix"

run=(umu-run "$(engine_path "$exe")" "${PLAY_ARGS[@]}")
if ((print_env)); then
    for name in $(compgen -e | LC_ALL=C sort); do
        case $name in
            BOGDY_*|VICTORY_*|WINEPREFIX|WINEDLLOVERRIDES|PROTONPATH|GAMEID|PRESSURE_VESSEL_*) printf '%s=%s\n' "$name" "${!name}" ;;
        esac
    done
    printf '%q ' "${run[@]}"; printf '\n'
    exit 0
fi

# Reports Windows 11 to this program alone, once per prefix (Mhyster/vodka-linux-amd: AMD's FSR frame
# generation needs it). VICTORY_LINUX_WIN11=0 leaves the prefix alone.
if [[ $BOGDY_CARD_VENDOR_IS == AMD && ${VICTORY_LINUX_WIN11:-1} != 0 && ! -e $prefix/victory-win11 ]]; then
    if umu-run reg add 'HKCU\Software\Wine\AppDefaults\victory-amd.exe' /v Version /t REG_SZ /d win11 /f >/dev/null 2>&1; then
        : > "$prefix/victory-win11"
    else
        printf 'Windows 11 could not be set for victory-amd.exe (FSR frame generation may stay off).\n' >&2
    fi
fi

if [[ $mode == play && ${BOGDY_CARD_VENDOR_IS-} == AMD ]]; then warn_other_vram || true; fi
printf 'VIctory Bogdy (Linux, experimental): %s\nLog: %s\n' "$mode" "$log"
if [[ $mode == prepare ]]; then printf 'Preparing shaders and pipelines into %s (log: %s)\n' "$cache" "$log"; fi
printf 'The first start makes every pipeline before the game takes input: wait for the count at the top to finish.\n'
cd -- "$root"
code=0
if [[ $mode == prepare ]]; then
    "${run[@]}" 2>&1 | tee "$log.stdout.log" || code=$?
else
    "${run[@]}" > "$log.stdout.log" 2>&1 || code=$?
fi
printf '{ "ExitCode": %d, "Ended": "%s" }\n' "$code" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$log.exit.json"
printf 'exit %d\n' "$code"
# V2.6 safety net (env_amd.sh): its own starts say so at the end of their log; a GPU hang with the reuse on arms it.
slab_forced=0
if [[ -n $bogdy_slab_note ]]; then slab_forced=1; bogdy_log_note "$log" "$bogdy_slab_note"; fi
if [[ $mode == play ]] && ((code != 0)); then
    bogdy_slab_after "$logs" "$log" "${BOGDY_CARD_VENDOR_IS-}" "$slab_forced" "${BOGDY_COPY_SLAB_REUSE-}" || true
fi
# V2.7 (common.sh, as PLAY_AMD.ps1): the run's notices, and what the engine's exit code means (V2.8: 25 = no AMD
# card, said in Spanish and English).
if [[ $mode == play ]]; then bogdy_run_report "$log" "$code" "$log.stdout.log" || true; fi
if ((code != 0)); then printf 'The logs: %s and %s.stdout.log\n' "$log" "$log"; fi
exit "$code"
