#!/usr/bin/env bash
# Checks of the Linux scripts that need nothing but bash (no Proton, no GPU, no game, nothing written outside a
# temporary folder). Safe in any CI. Run from anywhere: bash linux/tests/syntax.sh
# The behaviour check against the Windows scripts is scripts/CHECK_LINUX_PARITY.ps1 (needs Windows and PowerShell 7).
set -euo pipefail

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
linux=$(dirname -- "$here")
root=$(dirname -- "$linux")
failed=0
ok() { printf 'ok      %s\n' "$1"; }
bad() { printf 'FAILED  %s\n' "$1" >&2; failed=1; }

# 1. Syntax of every script.
for file in "$linux"/*.sh "$here"/*.sh; do
    if bash -n "$file" 2>/dev/null; then ok "syntax ${file#"$root"/}"; else bad "syntax ${file#"$root"/}"; fi
done

# 2. No CRLF (a shell script with CRLF does not run; PACKAGE_AMD.ps1 refuses it too).
for file in "$linux"/*.sh "$here"/*.sh; do
    if grep -q $'\r' -- "$file"; then bad "CRLF in ${file#"$root"/}"; else ok "LF only ${file#"$root"/}"; fi
done

# 3. The entry points answer --help without starting anything.
if bash "$linux/play.sh" --help >/dev/null 2>&1; then ok 'play.sh --help'; else bad 'play.sh --help'; fi
if bash "$linux/setup.sh" --help >/dev/null 2>&1; then ok 'setup.sh --help'; else bad 'setup.sh --help'; fi

# 4. The switch list env_amd.sh reads: one BOGDY_NAME per line, sorted, no duplicates, no stray lines.
list="$root/scripts/engine-switches.txt"
if [[ -f $list ]]; then
    stray=$(tr -d '\r' < "$list" | grep -vcE '^BOGDY_[A-Z0-9_]+$' || true)
    dups=$(tr -d '\r' < "$list" | sort | uniq -d | wc -l)
    if [[ $stray -eq 0 && $dups -eq 0 ]]; then ok "engine-switches.txt format ($(wc -l < "$list") names)"
    else bad "engine-switches.txt: $stray stray lines, $dups duplicates"; fi
else
    printf 'skipped engine-switches.txt (not beside linux/: this is a package without scripts/)\n'
fi

# 5. Every VICTORY-SCRIPT-SET marker is the same (the scripts are ported together).
sets=$(grep -h '^# VICTORY-SCRIPT-SET:' "$linux"/*.sh | sort -u | wc -l)
if [[ $sets -le 1 ]]; then ok 'VICTORY-SCRIPT-SET equal in every script'; else bad 'VICTORY-SCRIPT-SET differs between scripts'; fi

# 6. shellcheck, when it is installed (not required).
if command -v shellcheck >/dev/null 2>&1; then
    if shellcheck -x -S warning "$linux"/*.sh >/dev/null 2>&1; then ok 'shellcheck'; else bad 'shellcheck (run it to see)'; fi
else
    printf 'skipped shellcheck (not installed)\n'
fi

exit "$failed"
