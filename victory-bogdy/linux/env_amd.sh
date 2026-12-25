# shellcheck shell=bash
# VICTORY-SCRIPT-SET: 2.8.0
# VIctory Bogdy on Linux: the same engine environment as scripts/ENV_AMD.ps1 and the parts of PLAY_AMD.ps1
# that set it. A line-for-line port: change both, or scripts/CHECK_LINUX_PARITY.ps1 fails. Sourced, not run.
#
# The caller provides:
#   hw_gpus               one "vendorid|name" line for each display adapter (1002, 10de, ...)
#   hw_vram_bytes         the largest adapter's own memory, 0: unknown
#   hw_ram_bytes          physical memory
#   hw_cpus               logical processors
#   hw_screen_height      the tallest screen, 0: unknown
#   engine_path PATH      PATH as the engine (a Windows program under Wine) reads it
# victory_dry_run=1 (play.sh --print-env): nothing is written.
# (play.sh takes them from hw.sh and common.sh; the parity test simulates them.)

bogdy_say() { printf '%s\n' "$*" >&2; }
bogdy_blank() { [[ ! ${1-} =~ [^[:space:]] ]]; }
# Case-insensitive, as PowerShell's -match: the pattern is written in lower case.
bogdy_match() { local s=${1-}; [[ ${s,,} =~ $2 ]]; }
# Sets NAME only when it is blank: a value the caller set wins.
bogdy_default() { if bogdy_blank "${!1-}"; then export "$1=$2"; fi; }

# The newest DATA/*/settings.ini (the F10 menu's file); nothing when there is none.
bogdy_newest_ini() {
    local f best=
    for f in "$1"/*/settings.ini; do
        [[ -f $f ]] || continue
        if [[ -z $best || $f -nt $best ]]; then best=$f; fi
    done
    printf '%s' "$best"
}

# Read-BogdySettingText: whether INI can be read; said once for each file when it cannot, and the start goes on as if it
# had no rows. (Called from subshells too: bogdy_engine_environment asks first, in the shell itself.)
declare -A BOGDY_UNREAD=()
bogdy_readable() { # INI
    [[ -z ${BOGDY_UNREAD[$1]+x} ]] || return 1
    if { head -c 1 -- "$1" > /dev/null; } 2> /dev/null; then return 0; fi
    BOGDY_UNREAD[$1]=1
    bogdy_say 'settings.ini could not be read; the start goes on without the scripts looking at it. Close the program that holds it, or give yourself the right to read it.'
    return 1
}

bogdy_saved_setting() { # DATA KEY
    local ini
    ini=$(bogdy_newest_ini "$1")
    [[ -n $ini ]] && bogdy_readable "$ini" || return 0
    LC_ALL=C sed '1s/^\xEF\xBB\xBF//' "$ini" |
        sed -n -E "s/^[[:space:]]*$2[[:space:]]*=[[:space:]]*([^;#[:space:]]+).*/\1/Ip" | tail -n 1
}

# Sets MODE_CONSOLE and MODE_RESOLUTION; false for 'default' (custom) or an unknown name.
bogdy_picture_mode() {
    local name=${1-}
    name=${name#"${name%%[![:space:]]*}"}; name=${name%"${name##*[![:space:]]}"}
    MODE_CONSOLE= MODE_RESOLUTION=
    case ${name,,} in
        series-s-fsr|series-s) MODE_CONSOLE=series-s ;;
        1080p-to-1440p|1080p-fsr|native-1440p) MODE_CONSOLE=series-x MODE_RESOLUTION=2560x1440 ;;
        series-x) MODE_CONSOLE=series-x ;;
        *) return 1 ;;
    esac
}

bogdy_older_radeon() {
    local newer='rx[[:space:]]*(6|7|9)[0-9]{3}'
    local older='rx[[:space:]]*(5[0-9]{3}|[45][0-9]{2})($|[^0-9])|rx vega|radeon[[:space:]]*(\(tm\))?[[:space:]]*(pro[[:space:]]+)?(rx[[:space:]]+)?(vii|vega)|r[79] [0-9]{3}|radeon hd'
    bogdy_match "$1" "$newer" && return 1
    bogdy_match "$1" "$older"
}

bogdy_card_names() { hw_gpus | cut -d '|' -f 2- | tr '\n' ' '; }

# V2.7 first install, AMD cards: THE ONE SWITCH for frame generation ($script:BogdyFirstInstallFrameGeneration in
# ENV_AMD.ps1; keep the two equal). What a first install's settings.ini gets as frame_generation on the tiers of 10 GB and
# up. Values: off, 2x, 3x, 4x, default. 2x is what every release up to V2.6.0 seeded.
bogdy_first_install_frame_generation=2x

# Get-BogdyCardClass: sets CLASS_INTEGRATED (0|1) and CLASS_EVIDENCE. Integrated graphics by name (a processor's graphics
# with no Radeon card of its own beside it) or, for a name that says neither, by an own memory under 3.5 GiB.
bogdy_card_class() { # VRAM_BYTES
    local id name own=0 processor=0 by_name=0 by_memory=0 vram=${1:-0} names
    local card='radeon[[:space:]]*(\(tm\))?[[:space:]]+(rx|pro|vii)' vega='vega [0-9]+ graphics'
    local graphics='radeon[[:space:]]*(\(tm\))?[[:space:]]+([0-9]{3,4}[ms]($|[^a-z0-9_])|graphics($|[^a-z0-9_]))|vega [0-9]+ graphics'
    while IFS='|' read -r id name; do
        bogdy_blank "$name" && continue
        if bogdy_match "$name" "$card" && ! bogdy_match "$name" "$vega"; then own=1; fi
        if bogdy_match "$name" "$graphics"; then processor=1; fi
    done < <(hw_gpus)
    CLASS_INTEGRATED=0 CLASS_EVIDENCE=
    names=$(bogdy_card_names)
    if bogdy_older_radeon "$names"; then CLASS_EVIDENCE='older than RDNA 2 by its name'; fi
    if ((processor && !own)); then by_name=1; CLASS_EVIDENCE="${CLASS_EVIDENCE:+$CLASS_EVIDENCE; }a processor's graphics by its name"; fi
    if ((!own && vram > 0 && vram < 3 * 1073741824 + 536870912)); then
        by_memory=1; CLASS_EVIDENCE="${CLASS_EVIDENCE:+$CLASS_EVIDENCE; }own memory of the size of a BIOS reserve (shared memory, UMA)"
    fi
    if ((by_name || by_memory)); then CLASS_INTEGRATED=1; fi
}

# Test-BogdyPlayed: whether the game ran with this data folder before (effective.json, the title's saves).
bogdy_played() { [[ -e $1/effective.json || -e $1/saves ]]; } # TITLE_DATA

# Get-BogdyFirstInstallPlan: the values a FIRST install's settings.ini gets on an AMD card, by its own memory. Sets
# PLAN_TIER, PLAN_RT, PLAN_TEX, PLAN_DETAIL, PLAN_FG and (3.1.1) PLAN_PRESET, PLAN_MODE, PLAN_SHADOWS, PLAN_REFLECT, PLAN_BLUR. Every tier under 16 GB is an estimate, not tried on hardware.
bogdy_first_install_plan() { # VRAM_BYTES INTEGRATED(0|1) OLDER(0|1)
    local vram=${1:-0} gib=1073741824 half=536870912
    PLAN_RT=full PLAN_TEX=1.5 PLAN_DETAIL=default PLAN_FG=$bogdy_first_install_frame_generation
    PLAN_PRESET=default PLAN_MODE='ultra quality' PLAN_SHADOWS=default PLAN_REFLECT=medium PLAN_BLUR=default
    if ((${2:-0})) || ((vram > 0 && vram <= 4 * gib + half)); then
        if ((${2:-0})); then PLAN_TIER='integrated graphics'; else PLAN_TIER='4 GB or less'; fi
        PLAN_RT=off PLAN_TEX=default PLAN_DETAIL='1 level down' PLAN_FG=off
    elif ((vram <= 0)); then PLAN_TIER=unknown
    elif ((vram <= 6 * gib + half)); then PLAN_TIER='6 GB' PLAN_RT=off PLAN_TEX=default PLAN_FG=off
    elif ((vram <= 8 * gib + half)); then PLAN_TIER='8 GB' PLAN_RT=lite PLAN_TEX=default PLAN_FG=off
    elif ((vram < 11 * gib)); then PLAN_TIER='10 GB' PLAN_TEX=default
    elif ((vram < 15 * gib)); then PLAN_TIER='12 GB'
    else PLAN_TIER='16 GB or more'; fi
    # Up to 8.5 GiB, integrated, before RDNA 2 or unknown: the picture V3.1.0 gave (no higher, no lower).
    if ((${2:-0} || ${3:-0} || vram <= 8 * gib + half)); then PLAN_MODE=quality PLAN_SHADOWS=medium PLAN_REFLECT=medium PLAN_BLUR=off; fi
}

# AMD, NVIDIA, INTEL (experimental) or OTHER, as the engine decides it (Get-BogdyGpuVendor).
bogdy_gpu_vendor() { # REQUESTED
    local id name amd=0 nvidia=0 intel=0 seen=0
    # V2.6: software adapters (Basic Render, a VM's) are no card.
    while IFS='|' read -r id name; do
        bogdy_blank "$id" && continue
        bogdy_match "$name" 'basic (render|display)|remote display|hyper-v|virtual display' && continue
        seen=1
        case $id in
            1002) amd=1 ;;
            10de) nvidia=1 ;;
            8086) intel=1 ;;
        esac
    done < <(hw_gpus)
    # No adapter to go by (no tool could list one, or only software ones): the request is all there is (as in V2.5).
    if ((!seen)) && bogdy_match "${1-}" '^(amd|nvidia)$'; then printf '%s' "${1^^}"; return; fi
    # V2.8: the engine's rule (vendor.rs amd_verdict, the launcher's amd_adapter): one AMD adapter anywhere is the card the
    # game runs on, a hybrid laptop's Ryzen graphics beside a GeForce or an Intel Arc too.
    if ((amd)); then printf AMD; elif ((nvidia)); then printf NVIDIA; elif ((intel)); then printf INTEL; else printf OTHER; fi
}

# V2.3, once: 'default' anisotropy and texture distance get the tested values (Update-BogdyTestedSetting).
bogdy_update_tested_setting() { # TITLE_DATA CARD_MB
    local ini=$1/settings.ini marker=$1/victory-tested-settings-v23
    local text new key value seen=0 count=1 changed=() keys=(anisotropy) values=(16x) i cr=$'\r'
    [[ ${victory_dry_run-} == 1 ]] && return 0
    [[ ${VICTORY_KEEP_SETTINGS-} =~ ^[[:space:]]*1[[:space:]]*$ || -e $marker || ! -f $ini ]] && return 0
    bogdy_readable "$ini" || return 0
    # The x keeps the trailing newlines through the command substitution.
    text=$(LC_ALL=C sed -b '1s/^\xEF\xBB\xBF//' "$ini"; printf x)
    text=${text%x}
    [[ -n $text ]] || return 0
    if (($2 >= 11264)); then keys+=(tex_lod_scale_global) values+=(1.5) count=2; fi
    for i in "${!keys[@]}"; do
        key=${keys[$i]} value=${values[$i]}
        if printf '%s' "$text" | grep -qiE "^[[:blank:]]*$key[[:blank:]]*="; then seen=$((seen + 1)); fi
        if printf '%s' "$text" | grep -qiE "^[[:blank:]]*$key[[:blank:]]*=[[:blank:]]*default[[:blank:]]*$cr?\$"; then
            new=$(printf '%s' "$text" | sed -b -E "s/^([[:blank:]]*$key[[:blank:]]*=[[:blank:]]*)default([[:blank:]]*\r?)\$/\1$value\2/I"; printf x)
            text=${new%x}
            changed+=("$key = $value")
        fi
    done
    if ((${#changed[@]})); then
        # A file that cannot be written must not stop the start: no marker, so it is tried again next time.
        if ! { { printf '%s' "$text" > "$ini.new"; } 2> /dev/null && bogdy_put_setting "$ini" "$ini.bak-v23"; }; then
            rm -f -- "$ini.new" || true
            bogdy_say 'settings.ini: the tested settings could not be filled in; the start goes on with the file as it is.'
            return 0
        fi
        bogdy_say "Tested settings filled in where 'default' was: ${changed[*]} (before: settings.ini.bak-v23; F10 changes them)"
    fi
    if ((seen == count)); then { : > "$marker"; } 2> /dev/null || true; fi
}

# Get-BogdySettingsRow: the rows of the settings text on stdin, as the engine reads them. Sets ROW_KEYS (in order),
# ROW_VALUE and ROW_SECTION; the last line of a key counts, a line with no value does not.
bogdy_settings_rows() {
    local LC_ALL=C line key value section=
    declare -ga ROW_KEYS=(); declare -gA ROW_VALUE=() ROW_SECTION=()
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line#"${line%%[![:space:]]*}"}; line=${line%"${line##*[![:space:]]}"}
        if [[ $line == \[*\] ]]; then section=$line; continue; fi
        [[ $line == [\;\#\[]* || $line != *=* ]] && continue
        key=${line%%=*} value=${line#*=}
        value=${value%%[;#]*}
        key=${key%"${key##*[![:space:]]}"}
        value=${value#"${value%%[![:space:]]*}"}; value=${value%"${value##*[![:space:]]}"}
        [[ $key =~ ^[A-Za-z0-9_]+$ && -n $value ]] || continue
        [[ -n ${ROW_VALUE[$key]+x} ]] || ROW_KEYS+=("$key")
        ROW_VALUE[$key]=$value ROW_SECTION[$key]=$section
    done
}

# Test-BogdyPartialSetting: true when settings.ini holds only a few rows (what a launcher wrote) and never got the tested settings.
bogdy_partial_setting() { # TITLE_DATA TEMPLATE_FILE
    local ini=$1/settings.ini key missing=0 known=0
    local -a own
    [[ ${VICTORY_KEEP_SETTINGS-} =~ ^[[:space:]]*1[[:space:]]*$ || ! -f $ini || -e $1/victory-tested-settings-v23 ]] && return 1
    bogdy_readable "$ini" || return 1
    bogdy_settings_rows < <(LC_ALL=C sed -b '1s/^\xEF\xBB\xBF//' "$ini")
    for key in resolution anisotropy tex_lod_scale_global; do [[ -n ${ROW_VALUE[$key]+x} ]] || missing=1; done
    ((missing)) || return 1
    own=("${ROW_KEYS[@]}")
    bogdy_settings_rows < <(LC_ALL=C sed -b '1s/^\xEF\xBB\xBF//' "$2")
    for key in "${own[@]}"; do if [[ -n ${ROW_VALUE[$key]+x} ]]; then known=$((known + 1)); fi; done
    ((2 * known < ${#ROW_KEYS[@]}))
}

# Merge-BogdySetting: the template on stdin with the rows of ROW_* (bogdy_settings_rows) laid over it, to stdout.
bogdy_merge_setting() {
    local LC_ALL=C raw end nl key newline=$'\n' last= section=$'\n' cr=$'\r'
    local -A used=()
    while true; do
        nl=$'\n'
        IFS= read -r raw || { nl=; [[ -n $raw ]] || break; }
        end=
        if [[ $raw == *"$cr" ]]; then end=$cr newline=$'\r\n'; fi
        if [[ $raw =~ ^([a-z][a-z0-9_]*)\ =\  && -n ${ROW_VALUE[${BASH_REMATCH[1]}]+x} ]]; then
            key=${BASH_REMATCH[1]}; used[$key]=1
            raw="$key = ${ROW_VALUE[$key]}$end"
        fi
        printf '%s%s' "$raw" "$nl"; last=$nl
        [[ -n $nl ]] || break
    done
    for key in "${ROW_KEYS[@]}"; do
        [[ -n ${used[$key]+x} ]] && continue
        if [[ -z $last ]]; then printf '%s' "$newline"; last=$newline; fi
        if [[ ${ROW_SECTION[$key]} != "$section" ]]; then
            section=${ROW_SECTION[$key]}
            if [[ -n $section ]]; then printf '%s%s%s' "$newline" "$section" "$newline"; fi
        fi
        printf '%s = %s%s' "$key" "${ROW_VALUE[$key]}" "$newline"
    done
}

# Set-BogdySettingFile: INI.new, already written, takes INI's place in one step, INI copied to BACKUP first. False when it
# cannot, with INI as it was. (A read-only file is left alone: the rename alone would replace it.)
bogdy_put_setting() { # INI BACKUP
    local target
    if [[ -w $1 ]] && target=$(readlink -f -- "$1") && cp -f -- "$1" "$2" && mv -f -- "$1.new" "$target"; then return 0; fi
    rm -f -- "$1.new" || true
    return 1
}

# Update-BogdyHudlessSetting, once, on an RX 9000: the 'fsr_hudless = off' our own template wrote becomes 'default' (the F10
# menu writes the same line, so an 'off' the player chose before is changed too).
bogdy_update_hudless_setting() { # TITLE_DATA
    local ini=$1/settings.ini marker=$1/victory-fsr-hudless-v31
    [[ ${victory_dry_run-} == 1 ]] && return 0
    [[ ${VICTORY_KEEP_SETTINGS-} =~ ^[[:space:]]*1[[:space:]]*$ || -e $marker || ! -f $ini ]] && return 0
    bogdy_readable "$ini" || return 0
    if LC_ALL=C sed -b '1s/^\xEF\xBB\xBF//' "$ini" | LC_ALL=C grep -qE '^fsr_hudless = off[[:blank:]]*'$'\r''?$'; then
        if ! { LC_ALL=C sed -b -E '1s/^\xEF\xBB\xBF//; s/^fsr_hudless = off([[:blank:]]*\r?)$/fsr_hudless = default\1/' "$ini" > "$ini.new" &&
            bogdy_put_setting "$ini" "$ini.bak-hudless"; }; then
            rm -f -- "$ini.new" || true
            bogdy_say 'settings.ini: fsr_hudless could not be brought up to date; the start goes on with the file as it is.'
            return 0
        fi
        bogdy_say "RX 9000: 'fsr_hudless = off' in settings.ini is now 'default', once, which keeps the HUD out of FSR frame generation. Earlier versions wrote that line by themselves; if you had chosen 'off', set it again and it stays (before: settings.ini.bak-hudless)."
    fi
    : > "$marker" || true
}

# This start's output size and ultrawide (Set-BogdyOutputSize).
bogdy_output_size() { # DATA
    local data=$1 ultrawide saved note current picked=0 size mode=0 height mode_name=${VICTORY_PICTURE_MODE-} forced
    # VICTORY_FORCE_<KEY> (one session) wins: the engine takes size and ultrawide from the variables set here alone.
    forced=$(bogdy_trim "${VICTORY_FORCE_ULTRAWIDE-}")
    if bogdy_match "$forced" '^(auto|on|off)$'; then export BOGDY_ULTRAWIDE=${forced,,}; fi
    forced=$(bogdy_trim "${VICTORY_FORCE_RESOLUTION-}")
    if bogdy_match "$forced" '^[0-9]{3,4}x[0-9]{3,4}$'; then
        export BOGDY_RESOLUTION=${forced,,} VICTORY_RESOLUTION_SOURCE=picked
        bogdy_say "Output size $BOGDY_RESOLUTION (VICTORY_FORCE_RESOLUTION, this start only)."
    fi
    if bogdy_picture_mode "${VICTORY_FORCE_PICTURE_MODE-}"; then mode_name=$VICTORY_FORCE_PICTURE_MODE; fi
    if bogdy_blank "${BOGDY_ULTRAWIDE-}"; then
        ultrawide=$(bogdy_saved_setting "$data" ultrawide)
        if bogdy_match "$ultrawide" '^(on|off)$'; then export VICTORY_ULTRAWIDE=${ultrawide,,}; else export VICTORY_ULTRAWIDE=auto; fi
    fi
    bogdy_blank "${BOGDY_RESOLUTION-}" || return 0
    if bogdy_picture_mode "$mode_name"; then mode=1; fi
    saved=$(bogdy_saved_setting "$data" resolution)
    [[ $saved =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]] || saved=
    note=$(bogdy_saved_setting "$data" resolution_picked)
    if [[ -n $saved && -n $note ]]; then
        if ((mode)); then
            current=${mode_name#"${mode_name%%[![:space:]]*}"}
            current=${current%"${current##*[![:space:]]}"}
        else current=f10; fi
        if [[ ${note,,} == "${current,,}" ]]; then picked=1; fi
    elif [[ -n $saved ]] && ! { ((mode)) && [[ -n $MODE_RESOLUTION ]]; }; then
        # No note: a size the scripts never write was picked by hand.
        [[ $saved == 2560x1440 ]] || picked=1
        if [[ $saved == 1920x1080 ]]; then
            height=$(hw_screen_height)
            if ((height > 1080)); then picked=1; else picked=0; fi
        fi
    fi
    if ((picked)); then size=$saved; elif ((mode)); then size=$MODE_RESOLUTION; else size=$saved; fi
    [[ -n $size ]] || return 0
    export BOGDY_RESOLUTION=$size
    if ((picked)); then export VICTORY_RESOLUTION_SOURCE=picked; else export VICTORY_RESOLUTION_SOURCE=default; fi
    bogdy_say "Output size $size."
}

# The launcher's Play page choices (the same keys and checks as ENV_AMD.ps1).
bogdy_launcher_switches() {
    local kv k v
    local -a list
    # The launcher asked for ray tracing On (bogdy_engine_environment gives the F10 menu's 'off' way).
    bogdy_rt_asked=0
    bogdy_blank "${VICTORY_LAUNCHER_SWITCHES-}" && return 0
    IFS=';' read -r -a list <<< "$VICTORY_LAUNCHER_SWITCHES"
    for kv in "${list[@]}"; do
        [[ $kv == *=* ]] || continue
        k=${kv%%=*} v=${kv#*=}
        k=${k^^}
        case $k in
            XESS_FG|HDR) [[ $v =~ ^[A-Za-z0-9.]{1,8}$ ]] && export "BOGDY_$k=$v" ;;
            FRAME_GENERATOR) [[ $v =~ ^[A-Za-z0-9.]{1,8}$ ]] && export BOGDY_FRAME_GENERATOR_START="$v" ;;
            RT) if [[ $v =~ ^(hardware|off)$ ]]; then export BOGDY_RT="$v"; if [[ $v == hardware ]]; then bogdy_rt_asked=1; else bogdy_rt_asked=0; fi; fi ;;
            # The launcher's output size: used exactly, over the picture mode's and the F10 menu's.
            RESOLUTION)
                if [[ $v =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]] && bogdy_blank "${BOGDY_RESOLUTION-}"; then
                    export BOGDY_RESOLUTION=$v VICTORY_RESOLUTION_SOURCE=picked
                fi ;;
            # V3.0: rows of settings.ini (one source of settings); the engine no longer reads BOGDY_<X>_DEFAULT.
            UPSCALER_SCALE|FRAME_GENERATION) ;;
            # V2.8: AMD only (the retired NVIDIA value and MFG_UNLOCKER are no longer taken).
            GPU_VENDOR) bogdy_match "$v" '^amd$' && export BOGDY_GPU_VENDOR="$v" ;;
            VEHICLE_AUTO_CENTER) bogdy_match "$v" '^(on|off)$' && export BOGDY_VEHICLE_AUTO_CENTER="${v,,}" ;;
            REVERB_BYPASS) [[ $v == 1 ]] && export BOGDY_REVERB_BYPASS=1 ;;
            ULTRAWIDE) [[ $v =~ ^(on|off)$ ]] && export BOGDY_ULTRAWIDE="$v" ;;
            STREAM_BUDGET_MB) [[ $v =~ ^[0-9]{1,5}$ ]] && export VICTORY_STREAM_BUDGET_MB="$v" ;;
            CARD_BUDGET_MB) [[ $v =~ ^[0-9]{1,6}$ ]] && export VICTORY_CARD_BUDGET_MB="$v" ;;
            VRAM_TARGET_PCT|AMD_VRAM_PCT) [[ $v =~ ^[0-9]{1,2}$ ]] && export "BOGDY_$k=$v" ;;
            KEPT_MIPS_MB) [[ $v =~ ^[0-9]{1,5}$ ]] && export BOGDY_KEPT_MIPS_MB="$v" ;;
            DSTORAGE_WORKERS) [[ $v =~ ^[0-9]{1,2}$ ]] && export BOGDY_DSTORAGE_WORKERS="$v" ;;
            INFLATE_CACHE_MB) [[ $v =~ ^[0-9]{1,4}$ ]] && export BOGDY_INFLATE_CACHE_MB="$v" ;;
            VRAM_GUARD) [[ $v =~ ^[01]$ ]] && export BOGDY_VRAM_GUARD="$v" ;;
            PRESET_PS5) [[ $v =~ ^(0|1|on|off)$ ]] && export BOGDY_PRESET_PS5="$v" ;;
        esac
    done
    return 0
}

# Test-BogdyLegacyLauncher (audit A #2): true when a launcher older than 2.2.0 started this run (it writes no settings.ini).
bogdy_legacy_launcher() { # SWITCHES F10_START VERSION
    local version=${3-}
    bogdy_blank "${1-}" && bogdy_blank "${2-}" && return 1
    version=${version#"${version%%[![:space:]]*}"}
    # Only the V3.0 launcher (2.2.0 on) sends VICTORY_LAUNCHER_VERSION; the published 2.0.0/2.1.0 never do.
    [[ -n $version ]] && return 1
    return 0
}

# Get-BogdyLegacyLauncherForce (audit A #2): sets LEGACY_FORCE (KEY -> value) and LEGACY_ORDER, as ENV_AMD.ps1.
bogdy_legacy_launcher_force() { # SWITCHES F10_START PRESET_PS5 PICTURE_MODE SAVED_RAY_TRACING RAISE_TO
    local pair k v mode ps5 ps5_key
    local -a list
    declare -gA LEGACY_FORCE=(); declare -ga LEGACY_ORDER=()
    _legacy_set() { [[ -n ${LEGACY_FORCE[$1]+x} ]] || LEGACY_ORDER+=("$1"); LEGACY_FORCE[$1]=$2; }
    _legacy_absent() { [[ -n $2 && -z ${LEGACY_FORCE[$1]+x} ]] && _legacy_set "$1" "$2"; return 0; }
    IFS=';' read -r -a list <<< "${2-}"
    for pair in "${list[@]}"; do
        [[ $pair == *=* ]] || continue
        k=$(bogdy_trim "${pair%%=*}") v=$(bogdy_trim "${pair#*=}")
        k=${k#!}; k=${k,,}
        if [[ $k =~ ^[a-z][a-z0-9_]{0,39}$ && $v =~ ^[A-Za-z0-9\ ._%-]{1,24}$ ]]; then _legacy_set "${k^^}" "$v"; fi
    done
    IFS=';' read -r -a list <<< "${1-}"
    for pair in "${list[@]}"; do
        [[ $pair == *=* ]] || continue
        k=$(bogdy_trim "${pair%%=*}") v=$(bogdy_trim "${pair#*=}")
        case $k in
            RT) if [[ $v == off ]]; then _legacy_set RAY_TRACING off
                elif [[ $v == hardware && ${5,,} == off && ${6-} =~ ^(lite|full)$ ]]; then _legacy_absent RAY_TRACING "$6"; fi ;;
            UPSCALER_SCALE)
                case $v in
                    1|1.0) _legacy_absent UPSCALER_MODE native ;;
                    0.77) _legacy_absent UPSCALER_MODE 'ultra quality' ;;
                    0.72) _legacy_absent UPSCALER_MODE 'high quality' ;;
                    0.667|0.67) _legacy_absent UPSCALER_MODE quality ;;
                    0.58) _legacy_absent UPSCALER_MODE balanced ;;
                    0.5) _legacy_absent UPSCALER_MODE performance ;;
                    0.333|0.33) _legacy_absent UPSCALER_MODE 'ultra performance' ;;
                esac ;;
            FRAME_GENERATION) [[ $v =~ ^(off|2x)$ ]] && _legacy_absent FRAME_GENERATION "$v" ;;
            FRAME_GENERATOR) [[ $v =~ ^(fsr|xess)$ ]] && _legacy_absent FRAME_GENERATOR "$v" ;;
            HDR) case $v in 0) _legacy_absent HDR off ;; 1) _legacy_absent HDR on ;; esac ;;
            RESOLUTION) [[ $v =~ ^[0-9]{3,4}x[0-9]{3,4}$ ]] && _legacy_absent RESOLUTION "$v" ;;
        esac
    done
    # (Spelled in two: VICTORY_FORCE_<KEY> of the PS5 row is no switch name for CHECK_SWITCHES.)
    ps5_key=BOGDY; ps5_key+=_PRESET
    ps5=$(bogdy_trim "${3-}")
    if [[ $ps5 =~ ^(1|on)$ ]]; then _legacy_set "$ps5_key" ps5
    elif [[ $ps5 =~ ^(0|off)$ ]]; then _legacy_set "$ps5_key" off; fi
    mode=$(bogdy_trim "${4-}"); mode=${mode,,}
    [[ $mode =~ ^(series-s-fsr|series-s|1080p-to-1440p|1080p-fsr|native-1440p|series-x)$ ]] && _legacy_absent PICTURE_MODE "$mode"
    return 0
}

# Set-BogdyEngineEnvironment. Folders are Linux paths; GAME_DIR may be empty. Sets BOGDY_CARD_VENDOR_IS.
bogdy_engine_environment() { # ROOT CACHE DATA GAME_DIR
    local root=$1 cache=$2 data=$3 game=$4 scripts=$1/scripts
    local room=${VICTORY_TEXTURE_ROOM_PERCENT-} profile=${VICTORY_TEXTURE_PROFILE-}
    [[ $room =~ ^[0-9]{1,2}$ ]] || room=
    if [[ -n $room ]]; then
        room=$((10#$room))
        ((room >= 50 && room <= 97)) || { bogdy_say "TextureRoomPercent $room is outside 50-97"; return 1; }
    fi
    bogdy_match "$profile" '^[a-z-]{1,40}$' || profile=default

    # 1. The caller's switches that the engine reads survive; the rest is cleared.
    local -A engine=() kept=()
    local -a dropped=()
    local name upper value line bad
    if [[ -f $scripts/engine-switches.txt ]]; then
        while IFS= read -r line || [[ -n $line ]]; do
            line=${line%$'\r'}
            [[ $line =~ ^BOGDY_[A-Z0-9_]+$ ]] && engine[$line]=1
        done < "$scripts/engine-switches.txt"
    fi
    for name in $(compgen -e); do
        upper=${name^^}
        [[ $upper == BOGDY_* ]] || continue
        value=${!name}
        case $upper in
            BOGDY_CACHE_DIR|BOGDY_DATA_DIR|BOGDY_GAME_DIR|BOGDY_FSR_PATH) ;;
            # 1 to 1024 printable ASCII characters (checked by length: a regex bound over 255 does not compile everywhere).
            # A path (BOGDY_MNK_BINDINGS, BOGDY_MODS_DIR) may hold any letter, accents too: no control characters (by their
            # numbers: [[:cntrl:]] takes bytes of some accented letters for them).
            *) if [[ $upper == BOGDY_MNK_BINDINGS || $upper == BOGDY_MODS_DIR ]]; then bad=$'[\x01-\x1f\x7f]'; else bad='[^ -~]'; fi
               if [[ -n ${engine[$upper]-} && -n $value ]] && ((${#value} <= 1024)) && (LC_ALL=C; [[ ! $value =~ $bad ]]); then
                   kept[$upper]=$value
               else dropped+=("$upper"); fi ;;
        esac
        unset "$name"
    done
    if ((${#dropped[@]})); then bogdy_say "Not read by this engine, dropped: ${dropped[*]}"; fi
    for name in "${!kept[@]}"; do export "$name=${kept[$name]}"; bogdy_say "Your switch kept: $name=${kept[$name]}"; done

    # 2. The launcher's choices.
    bogdy_launcher_switches

    # 3. Folders and switches for every card.
    export BOGDY_CACHE_DIR BOGDY_DATA_DIR BOGDY_FSR_PATH
    BOGDY_CACHE_DIR=$(engine_path "$cache")
    BOGDY_DATA_DIR=$(engine_path "$data")
    if [[ -n $game ]]; then export BOGDY_GAME_DIR; BOGDY_GAME_DIR=$(engine_path "$game"); fi
    BOGDY_FSR_PATH=$(engine_path "$root/fsr")
    # Asked here first, in the shell itself, so that it is said once (bogdy_saved_setting runs in subshells).
    line=$(bogdy_newest_ini "$data")
    if [[ -n $line ]]; then bogdy_readable "$line" || true; fi
    # (No BOGDY_PROMPTS: it would win over the player's "Prompts =" in bindings.ini; unset, the engine uses auto.)
    bogdy_default BOGDY_PRELOAD_THREADS max
    case ${profile,,} in
        default|detail|detail-and-streaming) ;;
        *) export BOGDY_MIP_BIAS=-0.5; bogdy_say 'Texture test: mip bias -0.5' ;;
    esac
    case ${profile,,} in
        default|detail|detail-and-streaming) ;;
        *) local bias_row
           bias_row=$(bogdy_saved_setting "$data" mip_bias)
           if [[ -n $bias_row && ${bias_row,,} != default ]]; then
               bogdy_say "Texture test without effect: mip_bias = $bias_row in settings.ini wins over it (put it back to default for the test)."
           fi ;;
    esac

    local vendor title_data=$data/7952987A defaults=$scripts/default-settings.ini height card
    vendor=$(bogdy_gpu_vendor "${BOGDY_GPU_VENDOR-}")
    BOGDY_CARD_VENDOR_IS=$vendor
    # V2.6: a wrong BOGDY_GPU_VENDOR (AMD from a launcher that knows no Intel) is corrected: INTEL for an Intel card (a Ryzen's own
    # graphics beside an Arc no longer wins), nothing for other cards. AMD and NVIDIA keep what was set (or nothing).
    if [[ $vendor == INTEL ]]; then export BOGDY_GPU_VENDOR=INTEL
    elif [[ $vendor == OTHER ]] && ! bogdy_blank "${BOGDY_GPU_VENDOR-}"; then unset BOGDY_GPU_VENDOR
    elif [[ $vendor == AMD || $vendor == NVIDIA ]] && ! bogdy_blank "${BOGDY_GPU_VENDOR-}" && [[ ${BOGDY_GPU_VENDOR^^} != "$vendor" ]]; then export BOGDY_GPU_VENDOR=$vendor; fi
    # The engine takes the start value (BOGDY_FRAME_GENERATOR_START) on AMD alone: any other card keeps the old fixed variable.
    if [[ $vendor != AMD && -n ${BOGDY_FRAME_GENERATOR_START-} ]]; then export BOGDY_FRAME_GENERATOR=$BOGDY_FRAME_GENERATOR_START; unset BOGDY_FRAME_GENERATOR_START; fi
    # V3.1 Deluxe (as ENV_AMD.ps1): a file with only a few rows (what the launcher saved) never got the tested settings and
    # gets them now, once; the rows it has are the player's and stay as they are.
    local first=0 partial=0
    if [[ -f $defaults ]]; then
        if [[ ! -e $title_data/settings.ini ]]; then first=1
        elif bogdy_partial_setting "$title_data" "$defaults"; then first=1 partial=1; fi
    fi
    if ((first)) && [[ ${victory_dry_run-} == 1 ]]; then
        bogdy_say "First start: $title_data/settings.ini would be written; values that come from it are not shown."
    elif ((first)); then
        local -a edits=(-e '1s/^\xEF\xBB\xBF//')
        height=$(hw_screen_height)
        if ((height > 0 && height <= 1080)); then edits+=(-e 's/^resolution = 2560x1440/resolution = 1920x1080/I'); fi
        card=$(bogdy_card_names)
        # V2.8: a hybrid PC runs on its AMD card and takes the AMD picks too.
        if [[ $vendor != AMD ]]; then
            edits+=(-e 's/^(upscaler|upscaler_sharpening|fsr_version|frame_generator|ray_tracing|antilag2|reflex|directional_shadow_quality|local_shadow_quality|reflection_quality|tex_lod_scale_global|image_preset) = [^\r]+/\1 = default/I'
                -e 's/^upscaler_mode = [^\r]+/upscaler_mode = quality/I')
        else
            # V2.7: the AMD picks that ask for card memory go by the card's own memory (bogdy_first_install_plan).
            # VICTORY_VRAM_SAVING=0 does not turn this off: these are picture settings written once.
            local first_bytes older=0
            first_bytes=$(hw_vram_bytes)
            if bogdy_older_radeon "$card"; then older=1; fi
            bogdy_card_class "$first_bytes"
            bogdy_first_install_plan "$first_bytes" "$CLASS_INTEGRATED" "$older"
            edits+=(-e "s/^ray_tracing = [^\r]+/ray_tracing = $PLAN_RT/I" -e "s/^tex_lod_scale_global = [^\r]+/tex_lod_scale_global = $PLAN_TEX/I"
                -e "s/^texture_detail = [^\r]+/texture_detail = $PLAN_DETAIL/I" -e "s/^frame_generation = [^\r]+/frame_generation = $PLAN_FG/I"
                -e "s/^image_preset = [^\r]+/image_preset = $PLAN_PRESET/I" -e "s/^upscaler_mode = [^\r]+/upscaler_mode = $PLAN_MODE/I"
                -e "s/^(directional|local)_shadow_quality = [^\r]+/\1_shadow_quality = $PLAN_SHADOWS/I"
                -e "s/^reflection_quality = [^\r]+/reflection_quality = $PLAN_REFLECT/I" -e "s/^motion_blur = [^\r]+/motion_blur = $PLAN_BLUR/I")
            local what='First install'
            if ((partial)); then what='Settings to fill in'; fi
            bogdy_say "$what, AMD card ($first_bytes bytes of its own${CLASS_EVIDENCE:+; $CLASS_EVIDENCE}): settings tier '$PLAN_TIER': ray_tracing = $PLAN_RT, tex_lod_scale_global = $PLAN_TEX, texture_detail = $PLAN_DETAIL, frame_generation = $PLAN_FG, image_preset = $PLAN_PRESET, upscaler_mode = $PLAN_MODE, shadows = $PLAN_SHADOWS (tried on one card, an RX 9060 XT 16 GB; estimates on any other; the F10 menu changes each)."
        fi
        # 3.1.1: a file of a few rows that was already played with keeps the picture it had.
        if ((partial)) && bogdy_played "$title_data"; then
            edits+=(-e 's/^(image_preset|directional_shadow_quality|local_shadow_quality|reflection_quality) = [^\r]+/\1 = default/I'
                -e 's/^upscaler_mode = [^\r]+/upscaler_mode = quality/I')
            bogdy_say 'This settings.ini was played with before: its picture quality stays as it was (F10, Image preset, Highest quality raises it).'
        fi
        if [[ $vendor == AMD ]] && bogdy_older_radeon "$card"; then edits+=(-e 's/^frame_generator = xess/frame_generator = fsr/I'); fi
        mkdir -p -- "$title_data"
        if ((partial)); then
            # V3.1.0 never wrote to such a file: one that cannot be written must not stop the start. Tried again next time.
            local ini=$title_data/settings.ini row main=
            bogdy_settings_rows < <(LC_ALL=C sed -b '1s/^\xEF\xBB\xBF//' "$ini")
            if { LC_ALL=C sed -b -E "${edits[@]}" "$defaults" | bogdy_merge_setting > "$ini.new"; } && bogdy_put_setting "$ini" "$ini.bak-first"; then
                for row in resolution frame_generation ray_tracing; do
                    [[ -n ${ROW_VALUE[$row]+x} ]] || main+="${main:+, }$row = $(bogdy_saved_setting "$data" "$row")"
                done
                bogdy_say "settings.ini had only ${#ROW_KEYS[@]} row(s): the tested settings fill in the rest, once${main:+, among them $main}. Yours stay: ${ROW_KEYS[*]}. F10 changes each; to go back, copy settings.ini.bak-first over settings.ini."
                : > "$title_data/victory-tested-settings-v23" || true
            else
                rm -f -- "$ini.new" || true
                bogdy_say 'settings.ini could not be completed with the tested settings; the start goes on with the file as it is.'
            fi
        else
            LC_ALL=C sed -b -E "${edits[@]}" "$defaults" > "$title_data/settings.ini"
            : > "$title_data/victory-tested-settings-v23"
        fi
    elif [[ $vendor == AMD ]]; then
        bogdy_update_tested_setting "$title_data" "$((($(hw_vram_bytes) + 524288) / 1048576))"
    fi
    bogdy_output_size "$data"
    # V3.0: the launcher's ray tracing On no longer raises an 'off' preset through VICTORY_F10_START: the engine
    # does not read it (one source of settings, docs/settings-v3.md); settings.ini's ray_tracing row decides.
    # Audit A #2: a launcher older than 2.2.0 writes no settings.ini, so its choices go as VICTORY_FORCE_<KEY> (this
    # session only; a caller's own VICTORY_FORCE_<KEY> wins). The catalog should still ask for launcher 2.2.0.
    if bogdy_legacy_launcher "${VICTORY_LAUNCHER_SWITCHES-}" "${VICTORY_F10_START-}" "${VICTORY_LAUNCHER_VERSION-}"; then
        local saved_rt raise_to=full key var from forced= prefix=VICTORY_FORCE
        saved_rt=$(bogdy_saved_setting "$data" ray_tracing)
        if ((bogdy_rt_asked)) && [[ ${saved_rt,,} == off && $vendor == AMD ]]; then
            local rt_bytes
            rt_bytes=$(hw_vram_bytes)
            bogdy_card_class "$rt_bytes"
            bogdy_first_install_plan "$rt_bytes" "$CLASS_INTEGRATED"
            raise_to=$PLAN_RT
        fi
        bogdy_legacy_launcher_force "${VICTORY_LAUNCHER_SWITCHES-}" "${VICTORY_F10_START-}" "${BOGDY_PRESET_PS5-}" \
            "${VICTORY_PICTURE_MODE-}" "$saved_rt" "$raise_to"
        for key in "${LEGACY_ORDER[@]}"; do
            var=${prefix}_$key
            if bogdy_blank "${!var-}"; then export "$var=${LEGACY_FORCE[$key]}"; forced+="${forced:+, }${key,,}=${LEGACY_FORCE[$key]}"; fi
        done
        if [[ -n ${VICTORY_LAUNCHER_VERSION-} ]]; then from="launcher $VICTORY_LAUNCHER_VERSION"; else from='a launcher older than 2.2.0'; fi
        bogdy_say "Started by $from: it writes no settings.ini, so its choices are forced for this start (VICTORY_FORCE_<KEY>): ${forced:-none}. Launcher 2.2.0 keeps them in settings.ini."
    elif ((bogdy_rt_asked)); then bogdy_say "Ray tracing on (launcher): BOGDY_RT=hardware; the preset is the ray_tracing row of settings.ini (F10, launcher, Bogdy Menu)."; fi
    if bogdy_picture_mode "${VICTORY_PICTURE_MODE-}"; then
        bogdy_say "Picture mode $VICTORY_PICTURE_MODE: Xbox $MODE_CONSOLE, output size ${BOGDY_RESOLUTION:-unchanged}."
    fi

    # 4. AMD only. A value the caller set wins (0 turns a switch off).
    if [[ $vendor != AMD ]]; then
        bogdy_say "Card: $vendor; the engine's own defaults (no AMD-only settings)"
        if [[ $vendor == INTEL ]]; then bogdy_say "Intel graphics support is experimental: not tested on Intel hardware by this project. Ray tracing off is left as it is; no AMD value is set."; fi
        # V2.6, NVIDIA only, opt-in (VICTORY_NV_SAFE_VRAM=1): VRAM guard on and 85% target; a caller's value wins.
        if [[ $vendor == NVIDIA && ${VICTORY_NV_SAFE_VRAM:-} == 1 ]]; then
            export BOGDY_VRAM_GUARD="${BOGDY_VRAM_GUARD:-1}"
            export BOGDY_VRAM_TARGET_PCT="${BOGDY_VRAM_TARGET_PCT:-85}"
            bogdy_say "NVIDIA safe VRAM (VICTORY_NV_SAFE_VRAM=1, experimental): guard $BOGDY_VRAM_GUARD, target $BOGDY_VRAM_TARGET_PCT% of the budget"
        fi
        return 0
    fi
    # Ray tracing fully off hung an RX 9060 XT (Windows): from RDNA 2 on, 'off' runs the lowest preset.
    local rt_off=0 rt_off_from_file=0 ini cards
    if bogdy_match "${BOGDY_RT-}" '^off$'; then rt_off=1; fi
    # V3.0 on, settings.ini wins over BOGDY_RT: a host_ray_tracing = off in the file is overruled for this start by
    # VICTORY_FORCE_HOST_RAY_TRACING, whatever the variable says (#342, #452; as ENV_AMD.ps1).
    for ini in "$data"/*/settings.ini; do
        [[ -f $ini ]] && bogdy_readable "$ini" || continue
        if grep -qiE '^[[:space:]]*host_ray_tracing[[:space:]]*=[[:space:]]*off[[:space:]]*([;#].*)?$' "$ini"; then rt_off_from_file=1; fi
    done
    if bogdy_blank "${BOGDY_RT-}"; then rt_off=$rt_off_from_file; fi
    cards=$(bogdy_card_names)
    # A file that could not be read may say off, and the engine may read it a moment later: the default, hardware, is forced.
    if ((${#BOGDY_UNREAD[@]})) && [[ ${VICTORY_RT_TRUE_OFF-} != 1 ]] && ! bogdy_older_radeon "$cards" && bogdy_blank "${VICTORY_FORCE_HOST_RAY_TRACING-}"; then
        export VICTORY_FORCE_HOST_RAY_TRACING=hardware
    fi
    if ((rt_off || rt_off_from_file)) && [[ ${VICTORY_RT_TRUE_OFF-} != 1 ]] && ! bogdy_older_radeon "$cards"; then
        # A caller's own VICTORY_FORCE_<KEY> wins. settings.ini itself is not changed.
        if ((rt_off_from_file)) && bogdy_blank "${VICTORY_FORCE_HOST_RAY_TRACING-}"; then export VICTORY_FORCE_HOST_RAY_TRACING=hardware; fi
        if ((rt_off)); then
            export BOGDY_RT=hardware BOGDY_RT_PRESET=off
            # Off only by the variable: the ray_tracing row of settings.ini decides, as since V3.0.
            if ((rt_off_from_file)) && bogdy_blank "${VICTORY_FORCE_RAY_TRACING-}"; then export VICTORY_FORCE_RAY_TRACING=off; fi
            local rt_row
            rt_row=$(bogdy_saved_setting "$data" ray_tracing)
            if ((!rt_off_from_file)) && bogdy_match "$rt_row" '^(lite|full)$' && bogdy_blank "${VICTORY_FORCE_RAY_TRACING-}"; then
                bogdy_say "Ray tracing: BOGDY_RT=off no longer decides; ray_tracing = $rt_row in settings.ini does (VICTORY_FORCE_RAY_TRACING=off turns it off for one start)."
            else bogdy_say 'Ray tracing off: the lowest preset (full off hangs some Radeon cards).'; fi
        fi
    fi
    local -a amd=(
        BOGDY_HOST_MAX_WAVE=32
        BOGDY_DSTORAGE_STAGING_MB=256
        BOGDY_DSTORAGE_PRIORITY=above
        BOGDY_THIN_BOOST=highest
        BOGDY_THIN_REWRITE_BOOST=1
        BOGDY_DSTORAGE_YIELD_MS=4
        BOGDY_THIN_SLOW_MS=30
        BOGDY_FSR_FG_PROXY=0
        BOGDY_OPT_VIEW_MIRROR=1
        BOGDY_OPT_RELEASE_HELD=1
        BOGDY_FEED_QUEUES=1
        BOGDY_CORE_THREADS=main
        BOGDY_COLD_SKIP=1
        # V2.7 (user-tested 18-12-2026 run M; as the $amd table in ENV_AMD.ps1): run-time only, no change of picture.
        BOGDY_EMPTY_LIST_FAST=1
        BOGDY_HIRES_SLEEP=1
        BOGDY_CONST_BARRIER_MERGE=1
        BOGDY_IDLE_SCRATCH_FREE=1
        BOGDY_EMPTY_HEAP_RELEASE_S=10
        BOGDY_AMD_KEPT_GHOSTS=1
        BOGDY_CARD_HEAP_AHEAD=1
        BOGDY_ASYNC_SAVES=1
        BOGDY_RETIRE_HOLD=1
    )
    # V2.7 (user-tested 18-12-2026 run M): on an RX 9000 (RDNA 4) only, frame generation through AMD's swap chain with the
    # colour without the interface handed to it; an older Radeon keeps the 0 above (the layer's own pacer), as in V2.6.0.
    # By the names of the AMD adapters only, as ENV_AMD.ps1.
    local amd_names='' gpu
    while IFS= read -r gpu; do if [[ ${gpu,,} == 1002\|* ]]; then amd_names+="${gpu#*|} "; fi; done < <(hw_gpus)
    if bogdy_match "$amd_names" 'rx[[:space:]]*9[0-9]{3}|pro[[:space:]]+r9[0-9]{3}'; then
        local -a kept_fg=()
        for line in "${amd[@]}"; do [[ $line == BOGDY_FSR_FG_PROXY=* ]] || kept_fg+=("$line"); done
        # V3.1 (#460, as ENV_AMD.ps1): auto, not 1, so a "Bogdy" frame generator chosen in settings.ini is not overruled.
        amd=("${kept_fg[@]}" BOGDY_FSR_FG_PROXY=auto BOGDY_FSR_HUDLESS=1 BOGDY_FSR_FG_PROXY_HUDLESS=1)
        # settings.ini wins over the variable above: the 'off' our own template wrote is taken back once.
        bogdy_update_hudless_setting "$title_data"
        bogdy_say "Frame generation: AMD's swap chain with the HUD kept out of it (RX 9000; BOGDY_FSR_FG_PROXY=0 brings the layer's own pacer back)."
    fi
    local cpus vram=0 small=0
    cpus=$(hw_cpus)
    # V2.7: not scaled further down for fewer cores: 6 is the engine's lowest count above the title's own 5.
    if ((cpus <= 12)); then amd+=(BOGDY_SUBRENDER_WORKERS=6); fi
    # V2.8 (as ENV_AMD.ps1, not a default): on an RX 9000 a fork saw lit tower windows blink dark at night with added
    # recording threads; BOGDY_SUBRENDER_WORKERS=5 (a value you set wins) is the test.
    if bogdy_match "$amd_names" 'rx[[:space:]]*9[0-9]{3}|pro[[:space:]]+r9[0-9]{3}' && ((cpus <= 12)) && bogdy_blank "${BOGDY_SUBRENDER_WORKERS-}"; then
        bogdy_say "Sub-render workers: 6 (RX 9000). If tower windows blink dark at night, try BOGDY_SUBRENDER_WORKERS=5 (the title's own count)."
    fi
    if ((cpus < 12)); then bogdy_say "Sub-render workers: 6 on $cpus logical processors (tested on 12): the engine has no lower count but the title's own 5 (BOGDY_SUBRENDER_WORKERS=5, not tested)."; fi
    if [[ ! ${VICTORY_VRAM_SAVING-} =~ ^[[:space:]]*0[[:space:]]*$ ]]; then
        # V2.5: by the card's own memory (as Get-BogdyVramPlan in ENV_AMD.ps1): 8 GiB or less leaves the kept-mip cap to the engine.
        vram=$(hw_vram_bytes)
        if ((vram > 0 && vram <= 8 * 1073741824 + 536870912)); then small=1
        elif ((vram >= 15 * 1073741824)); then amd+=(BOGDY_KEPT_MIPS_MB=2048); else amd+=(BOGDY_KEPT_MIPS_MB=1024); fi
        amd+=(BOGDY_VRAM_TARGET_PCT=88)
    fi
    # V2.7: the pacing tuning acts only under AMD's swap chain, so it is set only where the engine can make it: not with
    # BOGDY_FSR_FG_PROXY unset (the 0 above), 0 or off (read as the engine reads it: trimmed, by case); 1, on and any other
    # value (to the engine "not said": AMD's swap chain on an RX 9000) get it.
    # Kept on every start as in V2.6.0 after all (inert without AMD's swap chain; same environment as V2.6.0).
    amd+=(BOGDY_FSR_FG_PACING_TUNING=1)
    # V2.5: deferred pipeline compilation saves driver memory, so it is a default only on an AMD card of 8.5 GiB or less;
    # on a bigger card every pipeline is made at the start. A value the caller set wins; BOGDY_PIPELINE_FAMILY=0 turns the pair off.
    local card_bytes
    card_bytes=$(hw_vram_bytes)
    if ((card_bytes > 0 && card_bytes <= 8 * 1073741824 + 536870912)); then
        amd+=(BOGDY_PIPELINE_FAMILY=1 BOGDY_PIPELINE_HOLD=drawn)
        bogdy_say "Pipelines: card of $((card_bytes / 1073741824)) GiB (8.5 GiB or less): deferred compilation on to save VRAM (BOGDY_PIPELINE_FAMILY=1, BOGDY_PIPELINE_HOLD=drawn; set yours to change it)."
    else
        bogdy_say "Pipelines: card over 8.5 GiB or unknown: every pipeline is made at the start; BOGDY_PIPELINE_FAMILY and BOGDY_PIPELINE_HOLD are left unset (set them yourself to defer)."
    fi
    local off_re='^[[:space:]]*(0|off|false|no)[[:space:]]*$'
    if bogdy_match "${BOGDY_PIPELINE_FAMILY-}" "$off_re"; then
        local -a kept_amd=()
        for line in "${amd[@]}"; do [[ $line == BOGDY_PIPELINE_HOLD=* ]] || kept_amd+=("$line"); done
        amd=("${kept_amd[@]}")
    fi
    for line in "${amd[@]}"; do bogdy_default "${line%%=*}" "${line#*=}"; done
    local ram_gb
    ram_gb=$((($(hw_ram_bytes) + 536870912) / 1073741824))
    # V2.5: a card of 8.5 GiB or less keeps none of this; above it the values are those of V2.4.
    if ((small == 0 && ram_gb >= 16)); then
        bogdy_default BOGDY_KEEP_DRAWN_PIPELINES 1
        bogdy_default BOGDY_PRELOAD_NO_DEPTH all
    fi
    # V2.6 opt-in (PR #55): VICTORY_QUAD_LEAN=1 keeps the quad variants only on a card of 20 GiB or more, or unknown
    # (as Get-BogdyVramPlan -QuadLean). Off: as V2.5.
    local quad_lean=0
    if bogdy_match "${VICTORY_QUAD_LEAN-}" '^[[:space:]]*(1|on|true|yes)[[:space:]]*$'; then
        quad_lean=1
        bogdy_say 'Quad variants: only on a card of 20 GiB or more (VICTORY_QUAD_LEAN=1).'
    fi
    if ((small == 0 && ram_gb >= 32 && (quad_lean == 0 || vram <= 0 || vram >= 20 * 1073741824))); then
        bogdy_default BOGDY_KEEP_QUAD all
    fi
    # V2.7 opt-in (as ENV_AMD.ps1): VICTORY_LOAD_ALL_COMPUTE=1 with 24 GB of RAM or more makes every listed compute
    # pipeline at the start and keeps every compute pipeline (BOGDY_AMD_LOAD_ALL_COMPUTE=1). Run-time only. A value you set wins.
    if bogdy_match "${VICTORY_LOAD_ALL_COMPUTE-}" '^[[:space:]]*(1|on|true|yes)[[:space:]]*$'; then
        if ((ram_gb >= 24)); then
            bogdy_default BOGDY_AMD_LOAD_ALL_COMPUTE 1
            bogdy_say "Compute pipelines: all made at the start and kept (VICTORY_LOAD_ALL_COMPUTE=1, RAM $ram_gb GB; BOGDY_AMD_LOAD_ALL_COMPUTE=${BOGDY_AMD_LOAD_ALL_COMPUTE-})."
        else
            bogdy_say "Compute pipelines: VICTORY_LOAD_ALL_COMPUTE=1 asks for 24 GB of RAM or more (RAM $ram_gb GB): left as they are."
        fi
    fi
    # V2.8 opt-in (as ENV_AMD.ps1, A/B pending): VICTORY_MIMALLOC_RELAXED=1 with 16 GB of RAM or more sets mimalloc's purge
    # delay to 1000 ms and commits its pages up front (the engine's defaults: 200 ms, on demand). A value you set wins.
    if bogdy_match "${VICTORY_MIMALLOC_RELAXED-}" '^[[:space:]]*(1|on|true|yes)[[:space:]]*$'; then
        if ((ram_gb >= 16)); then
            bogdy_default MIMALLOC_PURGE_DELAY 1000
            bogdy_default MIMALLOC_PAGE_COMMIT_ON_DEMAND 0
            bogdy_say "Allocator: purge delay $MIMALLOC_PURGE_DELAY ms, commit on demand $MIMALLOC_PAGE_COMMIT_ON_DEMAND (VICTORY_MIMALLOC_RELAXED=1, RAM $ram_gb GB)."
        else
            bogdy_say "Allocator: VICTORY_MIMALLOC_RELAXED=1 asks for 16 GB of RAM or more (RAM $ram_gb GB): left as it is."
        fi
    fi
    if [[ -n $room ]] && ((room != 80)); then
        export BOGDY_VRAM_TARGET_PCT=$((room < 95 ? room : 95))
        bogdy_say "Texture room: card memory target $BOGDY_VRAM_TARGET_PCT% of the budget"
        local target_row
        target_row=$(bogdy_saved_setting "$data" vram_target)
        if [[ -n $target_row && ${target_row,,} != default ]]; then bogdy_say "vram_target = $target_row in settings.ini wins over the texture room."; fi
    fi
    bogdy_say "Card: AMD; $cpus logical processors, RAM $ram_gb GB"
}

# PLAY_AMD.ps1, after the environment: sets PLAY_CONSOLE, PLAY_STREAM_BUDGET, PLAY_CARD_BUDGET.
bogdy_play_settings() { # DATA CONSOLE
    local data=$1 mode mb card_mb ram_gb
    PLAY_CONSOLE=$2 PLAY_STREAM_BUDGET= PLAY_CARD_BUDGET=
    mode=${VICTORY_PICTURE_MODE-}
    if bogdy_picture_mode "${VICTORY_FORCE_PICTURE_MODE-}"; then mode=$(bogdy_trim "$VICTORY_FORCE_PICTURE_MODE"); fi
    bogdy_blank "$mode" && mode=$(bogdy_saved_setting "$data" picture_mode)
    case ${mode,,} in
        series-s-fsr|series-s) PLAY_CONSOLE=series-s ;;
        1080p-to-1440p|1080p-fsr|native-1440p|series-x) PLAY_CONSOLE=series-x ;;
    esac
    if [[ ${VICTORY_STREAM_BUDGET_MB-} =~ ^[[:space:]]*([0-9]+)[[:space:]]*$ ]]; then
        mb=$((10#${BASH_REMATCH[1]}))
        if ((mb > 0)); then PLAY_STREAM_BUDGET=$mb; fi
    elif [[ $BOGDY_CARD_VENDOR_IS == AMD ]]; then
        card_mb=$((($(hw_vram_bytes) + 524288) / 1048576))
        if ((card_mb > 0 && card_mb <= 6656)); then PLAY_STREAM_BUDGET=2000
        elif ((card_mb > 6656 && card_mb <= 8704)); then PLAY_STREAM_BUDGET=2500; fi
    fi
    if [[ $BOGDY_CARD_VENDOR_IS == AMD && ! ${VICTORY_PREFETCH-} =~ ^[[:space:]]*0[[:space:]]*$ ]] &&
        bogdy_blank "${BOGDY_DSTORAGE_PREFETCH_MB-}"; then
        ram_gb=$((($(hw_ram_bytes) + 536870912) / 1073741824))
        if ((ram_gb >= 32)); then export BOGDY_DSTORAGE_PREFETCH_MB=6144; fi
    fi
    if [[ ${VICTORY_CARD_BUDGET_MB-} =~ ^[[:space:]]*([0-9]+)[[:space:]]*$ ]]; then
        mb=$((10#${BASH_REMATCH[1]}))
        if ((mb >= 1024)); then PLAY_CARD_BUDGET=$mb; fi
    fi
}

# The engine's command line, as PLAY_AMD.ps1 builds it. Sets PLAY_ARGS (after bogdy_play_settings).
bogdy_play_args() { # TITLE_AS_THE_ENGINE_READS_IT INTRO(0|1) [DATA]
    PLAY_ARGS=(run "$1" --execute --console "$PLAY_CONSOLE")
    if [[ -n $PLAY_STREAM_BUDGET ]]; then PLAY_ARGS+=(--stream-budget "$PLAY_STREAM_BUDGET"); fi
    if [[ -n $PLAY_CARD_BUDGET ]]; then PLAY_ARGS+=(--card-budget "$PLAY_CARD_BUDGET"); fi
    PLAY_ARGS+=(--)
    # Issue #87: an explicit "off" keeps the title's intro (no -skipToIIS), asked in the engine's order since V3.0:
    # VICTORY_FORCE_SKIP_INTRO, skip_intro in settings.ini, VICTORY_SKIP_INTRO. 'default' and no value start as before.
    local intro_kept=$2 skip_asked
    skip_asked=$(bogdy_trim "${VICTORY_FORCE_SKIP_INTRO-}")
    if ((intro_kept == 0)); then
        if [[ -z $skip_asked || ${skip_asked,,} == default ]] && [[ -n ${3-} ]]; then skip_asked=$(bogdy_saved_setting "$3" skip_intro); fi
        if [[ -z $skip_asked || ${skip_asked,,} == default ]]; then skip_asked=${VICTORY_SKIP_INTRO-}; fi
        if bogdy_match "$skip_asked" '^[[:space:]]*(0|off|false|no)[[:space:]]*$'; then
            intro_kept=1
            bogdy_say 'Intro: kept (skip_intro = off)'
        fi
    fi
    if ((intro_kept == 0)); then PLAY_ARGS+=(-skipToIIS); fi
}

# ---- V2.6 safety net after a GPU hang (ENV_AMD.ps1: Use-BogdySlabReuseFallback, Register-BogdySlabReuseHang) --------------
# play.sh only, AMD only. A start that ends in a GPU hang with BOGDY_COPY_SLAB_REUSE on makes the next 3 starts run with
# BOGDY_COPY_SLAB_REUSE=0 (over any value), then the normal value comes back by itself; a hang with the reuse off (one of
# those 3 starts too) changes nothing. The count: LOGS/gpu-hang-slab-reuse-off.txt (the starts left, then the start and the
# line of the hang). VICTORY_HANG_FALLBACK=0 (off/false/no) turns the net off: nothing read, written or changed.
bogdy_slab_file=gpu-hang-slab-reuse-off.txt
bogdy_slab_starts=3
bogdy_slab_note=

bogdy_hang_fallback_off() { bogdy_match "${VICTORY_HANG_FALLBACK-}" '^[[:space:]]*(0|off|false|no)[[:space:]]*$'; }

# White space at both ends (and a byte-order mark) off, as PowerShell's Get-Content and Trim().
bogdy_trim() {
    local s=${1-}
    s=${s#$'\xef\xbb\xbf'}
    s=${s#"${s%%[![:space:]]*}"}
    printf '%s' "${s%"${s##*[![:space:]]}"}"
}

# play.sh, after the environment: while the net has starts left, BOGDY_COPY_SLAB_REUSE=0 for this start, counted at once
# (nothing written with victory_dry_run=1). Sets bogdy_slab_note: the line for this start's log (empty: not one of them).
bogdy_slab_fallback_use() { # LOGS VENDOR
    local file=$1/$bogdy_slab_file first='' why='' left from='' next
    bogdy_slab_note=
    [[ ${2-} == AMD && -f $file ]] || return 0
    if bogdy_hang_fallback_off; then return 0; fi
    { IFS= read -r first || true; IFS= read -r why || true; } < "$file" || true
    first=$(bogdy_trim "$first") why=$(bogdy_trim "$why")
    # A count that cannot be read still says that a hang was noted: one start without the reuse.
    if [[ $first =~ ^[0-9]{1,6}$ ]]; then
        left=$((10#$first))
        if ((left > bogdy_slab_starts)); then left=$bogdy_slab_starts; fi
    else left=1; fi
    # Counted now: a start whose terminal is closed counts too.
    if [[ ${victory_dry_run-} != 1 ]]; then
        if ((left > 1)); then
            if ! printf '%s\n%s\n' "$((left - 1))" "$why" > "$file"; then bogdy_say "Red de seguridad: no se pudo actualizar $file"; fi
        else rm -f -- "$file" || bogdy_say "Red de seguridad: no se pudo actualizar $file"; fi
    fi
    ((left > 0)) || return 0
    export BOGDY_COPY_SLAB_REUSE=0
    if [[ -n $why ]]; then from=" (${why%%: *})"; fi
    bogdy_slab_note="Red de seguridad: partida $((bogdy_slab_starts - left + 1)) de $bogdy_slab_starts con BOGDY_COPY_SLAB_REUSE=0 (sin reutilizar rangos de copia) tras un cuelgue de la GPU con el reuso encendido$from."
    if ((left > 1)); then next="quedan $((left - 1)); despues vuelve sola a lo normal"; else next='la siguiente partida vuelve sola a lo normal'; fi
    bogdy_say "$bogdy_slab_note Puede haber mas tirones; $next (VICTORY_HANG_FALLBACK=0 quita la red)."
}

# Whether reused copy ranges were on in the start that wrote LOG (Test-BogdySlabReuseOn): the engine's own line (on=true or
# on=false); without it, whether ASKED (that start's BOGDY_COPY_SLAB_REUSE) left them on on an AMD card (on by default
# there: anything but 0, off, false or no, unset included).
bogdy_slab_reuse_was_on() { # LOG ASKED VENDOR
    local line
    line=$(grep -m 1 -E 'BOGDY_COPY_SLAB_REUSE.*[[:space:]]on=(true|false)([^[:alnum:]_]|$)' -- "$1" 2>/dev/null) || line=
    if [[ $line =~ BOGDY_COPY_SLAB_REUSE.*[[:space:]]on=(true|false) ]]; then
        if [[ ${BASH_REMATCH[1]} == true ]]; then return 0; fi
        return 1
    fi
    if [[ ${3-} == AMD ]] && ! bogdy_match "${2-}" '^[[:space:]]*(0|off|false|no)[[:space:]]*$'; then return 0; fi
    return 1
}

# play.sh, after a start that ended with a code other than 0: a GPU hang in LOG (PLAY_AMD.ps1's detection, the last 3000
# lines) with the reuse on, in a start the net had not turned it off for (FORCED 0), gives the net its 3 starts; with the
# reuse off the hang is not laid on it and the count stays. Said on stderr and at the end of LOG.
bogdy_slab_after() { # LOGS LOG VENDOR FORCED(0|1) ASKED
    local hang why say by=''
    [[ ${3-} == AMD && -f $2 ]] || return 0
    if bogdy_hang_fallback_off; then return 0; fi
    hang=$(tail -n 3000 -- "$2" 2>/dev/null | grep -E 'host GPU device removed|DXGI_ERROR_DEVICE_HUNG|stall: no frame begun' | tail -n 1) || hang=
    [[ -n $hang ]] || return 0
    if [[ ${4-} != 1 ]] && bogdy_slab_reuse_was_on "$2" "${5-}" "$3"; then
        why="${2##*/}: $(bogdy_trim "$hang")"
        why=${why:0:400}
        if ! printf '%s\n%s\n' "$bogdy_slab_starts" "$why" > "$1/$bogdy_slab_file"; then bogdy_say "Red de seguridad: no se pudo escribir $1/$bogdy_slab_file"; fi
        say="Red de seguridad: cuelgue de la GPU con BOGDY_COPY_SLAB_REUSE encendido: las $bogdy_slab_starts proximas partidas arrancan con BOGDY_COPY_SLAB_REUSE=0 y despues vuelve solo a lo normal (VICTORY_HANG_FALLBACK=0 quita la red)."
    else
        if [[ ${4-} == 1 ]]; then by=' por la propia red'; fi
        say="Red de seguridad: este cuelgue de la GPU fue con BOGDY_COPY_SLAB_REUSE apagado$by: no se culpa al reuso de rangos de copia y la red no cambia."
    fi
    bogdy_say "$say"
    bogdy_log_note "$2" "$say"
}

# A line of play.sh at the end of a start's log, once the engine is gone, stamped as the engine's lines are.
bogdy_log_note() { # LOG TEXT
    [[ -f $1 ]] || return 0
    printf '%s  WARN play.sh: %s\n' "$(date -u +%Y-%m-%dT%H:%M:%S.000000Z)" "$2" >> "$1" 2>/dev/null || true
}
