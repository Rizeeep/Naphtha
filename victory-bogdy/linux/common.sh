# shellcheck shell=bash
# VICTORY-SCRIPT-SET: 2.8.0
# Paths, hardware and Proton for play.sh and setup.sh. Sourced, not run.
# The Proton choice, the Wine path rules, the pressure-vessel paths and the compiler download follow upstream
# vodka's linux/ scripts (XiRIseven, LarpCity, HadesX23; GPL-3.0): see NOTICE.md.

die() { printf 'VIctory Bogdy: %s\n' "$*" >&2; exit 1; }

# Port of scripts/START_CHECKS_AMD.ps1 (V2.7): victory-amd.exe is built for x86-64-v3 and on a processor without it
# closes at once with nothing in any log. The x86-64-v3 flags /proc/cpuinfo lacks (LZCNT is listed as abm); nothing
# when it cannot be read.
cpu_missing_flags() {
    local flags flag missing=''
    [[ -r /proc/cpuinfo ]] || return 0
    flags=$(awk -F': *' '/^flags[[:space:]]*:/ { print $2; exit }' /proc/cpuinfo 2>/dev/null) || return 0
    [[ -n $flags ]] || return 0
    for flag in avx2 bmi1 bmi2 fma abm popcnt; do
        if [[ " $flags " != *" $flag "* ]]; then
            if [[ $flag == abm ]]; then flag=lzcnt; fi
            missing+="${missing:+, }${flag^^}"
        fi
    done
    printf '%s' "$missing"
}
# The message for this processor and the executable $1, or nothing: only for a build that carries the marker
# BUILD_AMD.ps1's x86-64-v3 builds embed (a custom generic build starts as before; an unreadable one is taken as
# marked), and never with VICTORY_SKIP_CPU_CHECK=1. play.sh stops with code 30.
cpu_block_text() {
    local missing
    [[ ! ${VICTORY_SKIP_CPU_CHECK:-} =~ ^[[:space:]]*1[[:space:]]*$ ]] || return 0
    missing=$(cpu_missing_flags)
    [[ -n $missing ]] || return 0
    if [[ -r $1 ]] && ! grep -qaF 'BOGDY-CPU:x86-64-v3;' -- "$1"; then return 0; fi
    printf '%s' "This processor lacks instructions victory-amd.exe needs (missing: $missing). The program is built for" \
        " x86-64-v3 (AVX2, BMI1/2, FMA) and would close at the very start without any log. A processor with AVX2 is" \
        " needed: AMD Ryzen, or Intel Core 4th generation (Haswell) or newer; many Pentium and Celeron chips lack them." \
        " If you know your processor has them (this check is wrong), set VICTORY_SKIP_CPU_CHECK=1 and start again."
}

# Port of the end of PLAY_AMD.ps1 (V2.7), on stderr: the run's notice: lines (what the layer went without on this PC;
# only the log's first 512 KB and last 256 KB are read, cut at whole lines), what the engine's own exit codes (20-25)
# mean and the engine's last 'Error:' line ($3: the file with its stderr). Messages only; any failure says nothing.
bogdy_run_report() {
    local log=$1 code=$2 errors=${3-} size text notices meaning='' last
    if [[ -r $log ]]; then
        size=$(stat -c %s -- "$log" 2>/dev/null) || size=0
        if ((size <= 786432)); then text=$(cat -- "$log" 2>/dev/null) || text=''
        else text=$(head -c 524288 -- "$log" | sed '$d'; tail -c 262144 -- "$log" | sed '1d') || text=''; fi
        notices=$(printf '%s\n' "$text" | tr -d '\r' | sed -n -e 's/\x1b\[[0-9;]*m//g' -e 's/^.*notice: \(.*[^[:space:]]\)[[:space:]]*$/\1/p' |
            awk '!seen[$0]++') || notices=''
        if [[ -n $notices ]]; then
            printf 'Notices of this run (what the game went without on this PC):\n' >&2
            printf '%s\n' "$notices" | sed 's/^/  - /' >&2
        fi
    fi
    ((code != 0)) || return 0
    case $code in
        20) meaning="This PC's graphics card lacks what the game needs (Direct3D 12 with feature level 12_0, Shader Model 6.6 and enhanced barriers; for AMD, a Radeon RX 6000 or newer). Install your card's newest driver; if it stays the same, this card is not supported." ;;
        21) meaning='The Direct3D 12 files beside the program (the D3D12 folder, D3D12Core.dll) are missing or not the ones of this version. Extract the whole ZIP again, with its folders.' ;;
        22) meaning="No graphics card could make a Direct3D 12 device (only a software adapter, or a driver that does not work). Install or update your graphics card's driver (Mesa) and Vulkan support." ;;
        23) meaning="The game's executable (game_scarlett_master.exe) is not a build this version of VIctory Bogdy knows, so the game cannot start. Use the game version this release supports, or a VIctory Bogdy release made for yours." ;;
        24) meaning="The game's picture could not follow the window's new size or format (the swap chain failed again and again for 10 seconds or more), so the game closed instead of staying on a frozen picture. It usually follows a change of resolution, monitor or HDR mode: start the game again; if it happens again, update your graphics card's driver." ;;
        # V2.8: no AMD card (the engine's EXIT_NOT_AMD). PLAY_AMD.ps1 says it in the language of Windows; Linux has no such
        # choice here, so both lines, the Spanish one first, word for word as the engine's own text (vendor::AMD_ONLY_TEXT).
        25) meaning="VICTORY BOGDY ES SOLO AMD. Si quieres jugar con NVIDIA, prueba nuestro port VIctory Suspect en nuestra web: https://git.victorybogdy.com/victory-bogdy/victory-suspect"$'\n'"VICTORY BOGDY IS AMD ONLY. If you want to play on NVIDIA, try our VIctory Suspect port on our website: https://git.victorybogdy.com/victory-bogdy/victory-suspect" ;;
    esac
    if [[ -n $meaning ]]; then printf '%s\n' "$meaning" >&2; fi
    if [[ -n $errors && -r $errors ]]; then
        last=$(tail -n 400 -- "$errors" 2>/dev/null | tr -d '\r' | sed -n 's/^Error: //p' | tail -n 1) || last=''
        if [[ -n $last ]]; then printf 'Detail: %s\n' "$last" >&2; fi
    fi
}

# Microsoft's D3DCompiler_47 (Windows SDK, x64). Wine's own does not compile every shader of the engine.
compiler_sha=3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914
matches_hash() {
    local digest
    [[ -f $1 && -r $1 ]] || return 1
    digest=$(sha256sum < "$1") || return 1
    [[ ${digest%% *} == "$2" ]]
}

# An absolute Linux path that Wine can name (no colon, backslash or newline).
linux_path() {
    local path
    path=$(realpath -m -- "$1") || die "Cannot resolve: $1"
    [[ $path != *:* && $path != *\\* && $path != *$'\n'* && $path != *$'\r'* ]] ||
        die "Wine cannot name a path with colons, backslashes or newlines: $1"
    printf '%s' "$path"
}
engine_path() {
    local path
    path=$(linux_path "$1") || return 1
    printf 'Z:%s' "${path//\//\\}"
}

# The release folder and the folders this player's files live in.
layout() {
    local base
    [[ ${HOME:-} == /* ]] || die 'HOME is not set.'
    root=$(linux_path "$(dirname -- "${BASH_SOURCE[0]}")/..")
    exe=$(linux_path "${VICTORY_EXE:-$root/victory-amd.exe}")
    bin=$(dirname -- "$exe")
    # V3.0: one folder for a launcher start and a start by hand, the launcher's (VIctoryBogdy, as
    # %LOCALAPPDATA%\VIctoryBogdy on Windows): the same settings.ini, saves and change channel.
    local share=${XDG_DATA_HOME:-$HOME/.local/share}
    [[ $share == /* ]] || share=$HOME/.local/share
    base=$(linux_path "${VICTORY_LINUX_DATA:-$share/VIctoryBogdy}")
    data=$base/data
    # Before V3.0 the scripts kept them in victory-bogdy/data: copied over once (that folder is left
    # as it is), when this folder has none yet.
    local before=$share/victory-bogdy/data
    if [[ -z ${VICTORY_LINUX_DATA:-} && ! -e $data && -d $before ]]; then
        mkdir -p -- "$base" && cp -a -- "$before" "$data" &&
            printf 'VIctory Bogdy: saves and settings.ini copied from %s to %s (the old folder is kept)\n' "$before" "$data" >&2
    fi
    logs=$(linux_path "${VICTORY_LINUX_LOGS:-$base/logs}")
    prefix=$(linux_path "${VICTORY_LINUX_PREFIX:-$base/proton}")
    # An existing pre-V3.0 Proton prefix is used where it is rather than made again.
    if [[ -z ${VICTORY_LINUX_PREFIX:-} && -z ${VICTORY_LINUX_DATA:-} && ! -e $prefix && -d $share/victory-bogdy/proton ]]; then
        prefix=$share/victory-bogdy/proton
    fi
    cache=$(linux_path "${VICTORY_LINUX_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/victory-bogdy}")/bogdy-cache
    folder_file=${XDG_CONFIG_HOME:-$HOME/.config}/victory-bogdy/game-folder.txt
}

prefix_system32() {
    if [[ -d $prefix/pfx/drive_c ]]; then printf '%s' "$prefix/pfx/drive_c/windows/system32"
    else printf '%s' "$prefix/drive_c/windows/system32"; fi
}
have_compiler() {
    matches_hash "$bin/d3dcompiler_47.dll" "$compiler_sha" ||
        matches_hash "$(prefix_system32)/d3dcompiler_47.dll" "$compiler_sha"
}

# PROTONPATH, else the newest GE-Proton from 11-16 on, else Proton Experimental, else the newest official Steam
# Proton (steamapps/common/Proton N.N, or one named like it in compatibilitytools.d), else an older GE-Proton.
find_proton() {
    local steam candidate name major minor best_major=-1 best_minor=-1 best='' experimental=''
    local official='' off_major=-1 off_minor=-1
    if [[ -n ${PROTONPATH:-} ]]; then
        [[ -x $PROTONPATH/proton ]] || die "PROTONPATH has no executable proton: $PROTONPATH"
        linux_path "$PROTONPATH"
        return
    fi
    for steam in "$HOME/.local/share/Steam" "$HOME/.steam/root" \
        "$HOME/.var/app/com.valvesoftware.Steam/.local/share/Steam" /usr/share/steam; do
        for candidate in "$steam"/compatibilitytools.d/GE-Proton*; do
            [[ -x $candidate/proton ]] || continue
            name=${candidate##*/}
            [[ $name =~ ^GE-Proton([0-9]+)-([0-9]+)($|[-.]) ]] || continue
            major=$((10#${BASH_REMATCH[1]})) minor=$((10#${BASH_REMATCH[2]}))
            if ((major > best_major || (major == best_major && minor > best_minor))); then
                best=$candidate best_major=$major best_minor=$minor
            fi
        done
        for candidate in "$steam"/steamapps/common/Proton\ [0-9]* "$steam"/compatibilitytools.d/Proton[\ -][0-9]*; do
            [[ -x $candidate/proton ]] || continue
            name=${candidate##*/}
            [[ $name =~ ^Proton[\ -]([0-9]+)(\.([0-9]+))? ]] || continue
            major=$((10#${BASH_REMATCH[1]})) minor=$((10#${BASH_REMATCH[3]:-0}))
            if ((major > off_major || (major == off_major && minor > off_minor))); then
                official=$candidate off_major=$major off_minor=$minor
            fi
        done
        candidate="$steam/steamapps/common/Proton - Experimental"
        if [[ -z $experimental && -x $candidate/proton ]]; then experimental=$candidate; fi
    done
    if ((best_major > 11 || (best_major == 11 && best_minor >= 16))); then linux_path "$best"
    elif [[ -n $experimental ]]; then linux_path "$experimental"
    elif [[ -n $official ]]; then linux_path "$official"
    elif [[ -n $best ]]; then
        printf 'VIctory Bogdy: using %s; GE-Proton 11-16 or newer is advised.\n' "${best##*/}" >&2
        linux_path "$best"
    else
        die 'Install GE-Proton or a Proton from Steam (or set PROTONPATH).'
    fi
}

# Folders outside the home folder have to be named to see them inside Steam's runtime container.
expose_paths() {
    local path
    for path in "$@"; do
        case $path in
            /run/media/*) ;;
            /|/home/*|/usr/*|/run/*|/tmp/*|/nix/*|/etc/*|/dev/*|/sys/*|/proc/*) continue ;;
        esac
        case ":${PRESSURE_VESSEL_FILESYSTEMS_RW:-}:" in *":$path:"*) continue ;; esac
        export PRESSURE_VESSEL_FILESYSTEMS_RW="${PRESSURE_VESSEL_FILESYSTEMS_RW:+$PRESSURE_VESSEL_FILESYSTEMS_RW:}$path"
    done
}

# What env_amd.sh asks about this PC. Names: Vulkan's, else lspci's, else only the vendor ids.
detect_gpus() {
    local out='' card id name
    if command -v vulkaninfo >/dev/null 2>&1; then
        out=$(vulkaninfo --summary 2>/dev/null | awk -F'= *' '
            /vendorID/ { id = tolower($2); sub(/^0x/, "", id); sub(/[[:space:]]+$/, "", id) }
            /deviceName/ { if (id == "1002" || id == "10de" || id == "8086") print id "|" $2 }') || out=''
    fi
    if [[ -z $out ]] && command -v lspci >/dev/null 2>&1; then
        out=$(lspci -nn 2>/dev/null |
            sed -n -E 's/^.*\[03[0-9a-f]{2}\]: (.*) \[([0-9a-f]{4}):[0-9a-f]{4}\].*$/\2|\1/p') || out=''
    fi
    if [[ -z $out ]]; then
        for card in /sys/class/drm/card[0-9]*; do
            [[ ${card##*/} != *-* && -r $card/device/vendor ]] || continue
            id=$(< "$card/device/vendor")
            id=${id#0x} name=''
            # Without a name: an AMD adapter with 3.5 GB or more of its own is taken for a Radeon card.
            if [[ $id == 1002 && -r $card/device/mem_info_vram_total ]] &&
                (($(< "$card/device/mem_info_vram_total") >= 3758096384)); then name='AMD Radeon RX (name unknown)'; fi
            out+="$id|$name"$'\n'
        done
    fi
    printf '%s' "$out"
}
hw_gpus() { printf '%s\n' "$gpu_list"; }
# Two GPUs of different makers (a laptop with an AMD or Intel iGPU and an NVIDIA card): the environment is
# chosen from the Vulkan list, but the program takes the first adapter Direct3D lists, which may be the other
# one. Only warns on stderr (no variable is set for you): DXVK_FILTER_DEVICE_NAME / VKD3D_FILTER_DEVICE_NAME
# choose the card. Says nothing when one of them is already set.
warn_mixed_gpus() {
    local id name ids='' first='' mixed=0
    [[ -z ${DXVK_FILTER_DEVICE_NAME:-} && -z ${VKD3D_FILTER_DEVICE_NAME:-} ]] || return 0
    while IFS='|' read -r id name; do
        [[ -n $id ]] || continue
        if [[ -z $first ]]; then first=$id; elif [[ $id != "$first" ]]; then mixed=1; fi
        ids+="  ${name:-vendor $id}"$'\n'
    done < <(hw_gpus)
    ((mixed)) || return 0
    printf 'VIctory Bogdy: GPUs of different makers were found:\n%s' "$ids" >&2
    printf '  The environment follows the list above, but the program may start on another one.\n' >&2
    printf '  Check "selected hardware adapter" in the -runtime.log; set VKD3D_FILTER_DEVICE_NAME (and\n' >&2
    printf '  DXVK_FILTER_DEVICE_NAME) to part of the card'\''s name to choose it.\n' >&2
}
# Port of PLAY_AMD.ps1's note (V2.6, AMD only): other programs holding more than 1 GiB of the card's own memory.
# Read from the DRM clients' fdinfo (drm-memory-vram, else drm-resident-vram; the kernel's amdgpu reports them),
# the card being the device that holds the most, the desktop compositor left out. Only a note on stderr: never
# changes the environment or the command, never stops the start; any failure, or more than 3 s, says nothing.
warn_other_vram() {
    command -v timeout >/dev/null 2>&1 || return 0
    local rows pid kib name total=0 line
    local -A by_name=()
    rows=$(timeout 3 bash -c '
        find /proc -mindepth 3 -maxdepth 3 -path "/proc/[0-9]*/fd/*" -lname "/dev/dri/*" -printf "%h/../fdinfo/%f\0" 2>/dev/null |
            xargs -0 -r awk '\''
                function flush(  val, mult) {
                    if (pid == "" || id == "" || (pid SUBSEP id) in seen) return
                    seen[pid SUBSEP id] = 1
                    val = (v != "") ? v : r; mult = (v != "") ? vu : ru
                    if (val > 0) kib[dev SUBSEP pid] += val * (mult == "MiB" ? 1024 : mult == "GiB" ? 1048576 : mult == "B" ? 1 / 1024 : 1)
                }
                FNR == 1 { flush(); split(FILENAME, a, "/"); pid = a[3]; id = ""; dev = "?"; v = ""; r = "" }
                $1 == "drm-client-id:" { id = $2 }
                $1 == "drm-pdev:" { dev = $2 }
                $1 == "drm-memory-vram:" { v = $2; vu = $3 }
                $1 == "drm-resident-vram:" { r = $2; ru = $3 }
                END {
                    flush()
                    for (k in kib) { split(k, b, SUBSEP); sum[b[1]] += kib[k] }
                    for (d in sum) if (best == "" || sum[d] > sum[best]) best = d
                    for (k in kib) { split(k, b, SUBSEP); if (b[1] == best) printf "%s %d\n", b[2], kib[k] }
                }'\'' 2>/dev/null') || return 0
    while read -r pid kib; do
        [[ -n $pid && -r /proc/$pid/comm ]] || continue
        name=$(< "/proc/$pid/comm") || continue
        case $name in Xorg|Xwayland|gnome-shell|kwin_wayland|kwin_x11|sway|Hyprland|weston|gamescope*|victory-amd*|game_scarlett*) continue ;; esac
        by_name[$name]=$(( ${by_name[$name]:-0} + kib ))
        total=$((total + kib))
    done <<< "$rows"
    ((total > 1048576)) || return 0
    # The names stay out of arithmetic (a process name is anyone's text).
    line=$(for name in "${!by_name[@]}"; do
        kib=${by_name[$name]}
        if ((kib >= 32768)); then printf '%s %s\n' "$kib" "$name"; fi
    done | sort -rn | head -n 6 | awk '{ kib = $1; sub(/^[0-9]+ /, ""); printf "%s%s (%d MB)", (NR > 1 ? ", " : ""), $0, kib / 1024 }') || line=''
    printf 'Aviso: otros programas ocupan %d MB de la memoria de la tarjeta: %s.\n' "$((total / 1024))" "$line" >&2
    printf 'El juego tendra menos memoria y puede descartar texturas. Cierralos (o quitales la aceleracion por hardware) antes de jugar. El juego arranca igual.\n' >&2
}
hw_vram_bytes() {
    local file value best=0
    for file in /sys/class/drm/card[0-9]*/device/mem_info_vram_total; do
        [[ -r $file ]] || continue
        value=$(< "$file")
        if ((value > best)); then best=$value; fi
    done
    printf '%s' "$best"
}
# Linux reports a little less than the fitted memory (31.2 GiB for 32): rounded up to whole GiB, so that the
# 16 and 32 GB thresholds mean what they mean on Windows.
hw_ram_bytes() { awk '/^MemTotal:/ { g = int($2 / 1048576); if ($2 > g * 1048576) g++; printf "%.0f", g * 1073741824 }' /proc/meminfo; }
hw_cpus() { nproc; }
# The tallest mode of a connected screen (its first listed mode is the native one).
hw_screen_height() {
    local dir mode height best=0
    for dir in /sys/class/drm/card*-*; do
        [[ -r $dir/status && -r $dir/modes && $(< "$dir/status") == connected ]] || continue
        mode=''
        IFS= read -r mode < "$dir/modes" || true
        height=${mode#*x} height=${height%%[!0-9]*}
        if [[ -n $height ]] && ((height > best)); then best=$height; fi
    done
    printf '%s' "$best"
}
