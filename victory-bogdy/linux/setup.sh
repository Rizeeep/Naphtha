#!/usr/bin/env bash
# VIctory Bogdy on Linux: checks what play.sh needs, and fetches Microsoft's shader compiler on request.
set -euo pipefail
# shellcheck source=linux/common.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/common.sh"

usage() {
    printf 'Usage: bash linux/setup.sh [--check | --install-compiler]\n'
    printf 'Only --install-compiler downloads: D3DCompiler_47 from the Microsoft Windows SDK (its licence terms\n'
    printf 'apply), checked by SHA-256, put beside victory-amd.exe.\n'
}
[[ $# -le 1 ]] || die 'One option at a time.'
case ${1:---check} in
    -h|--help) usage; exit 0 ;;
    --check)
        layout
        bad=0
        say() { printf '%-8s %s\n' "$1" "$2"; if [[ $1 == MISSING ]]; then bad=1; fi; }
        for file in "$exe" "$bin/fsr/amd_fidelityfx_loader_dx12.dll" "$bin/SDL3.dll" "$bin/shader-replace-amd"; do
            if [[ -e $file ]]; then say ok "$file"; else say MISSING "$file"; fi
        done
        if [[ -r /proc/cpuinfo ]] && grep -qw avx2 /proc/cpuinfo; then say ok 'processor with AVX2'; else say MISSING 'AVX2'; fi
        if command -v umu-run >/dev/null; then say ok umu-run; else say MISSING 'umu-run (umu-launcher)'; fi
        if proton=$(find_proton); then say ok "Proton: $proton"; else say MISSING 'GE-Proton or Proton Experimental'; fi
        if have_compiler; then say ok 'Microsoft shader compiler'
        else say MISSING 'Microsoft shader compiler (--install-compiler)'; fi
        printf 'Adapters:\n'; detect_gpus; printf '\n'
        printf 'Saves and settings: %s\nLogs: %s\nCache: %s\nPrefix: %s\n' "$data" "$logs" "$cache" "$prefix"
        printf 'This checks files and tools only, not the driver or the game.\n'
        exit "$bad" ;;
    --install-compiler) layout ;;
    *) usage >&2; exit 2 ;;
esac

target=$bin/d3dcompiler_47.dll
if have_compiler; then printf 'The compiler is already there.\n'; exit 0; fi
[[ ! -e $target && ! -L $target ]] || die "Another $target is there: not replaced."
for tool in curl cabextract sha256sum; do command -v "$tool" >/dev/null || die "Install $tool."; done
# The cabinet and member upstream vodka names (XiRIseven, #204).
url=https://download.microsoft.com/download/38ab8f6d-3676-4860-ae84-3361308b9d7f/KIT_BUNDLE_WINDOWSSDK_MEDIACREATION/Installers/61d57a7a82309cd161a854a6f4619e52.cab
member=fil3585cb2ea5db13cc0838f8d06b5c9679
temp=$(mktemp -d -- "$bin/.compiler.XXXXXXXX")
trap 'rm -rf -- "$temp"' EXIT
curl -q --proto '=https' --proto-redir '=https' -fsSL --retry 2 -o "$temp/sdk.cab" "$url"
matches_hash "$temp/sdk.cab" d951f1eefc051643ed28a0ba8bee804097bb9d6e7ee309d5c1be04f8272c0486 ||
    die 'The downloaded cabinet is not the expected one. Nothing installed.'
cabextract -q -L -F "$member" -d "$temp" "$temp/sdk.cab"
matches_hash "$temp/$member" "$compiler_sha" || die 'The compiler is not the expected one. Nothing installed.'
mv -n -- "$temp/$member" "$target"
printf 'Installed %s\n' "$target"
