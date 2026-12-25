# SPDX-License-Identifier: GPL-3.0-or-later
"""Where a frame's time goes, from a runtime log: the 5 s frame lines, the card's busy share, the
hitch parts, the profiler's thread classes, and (v1.0.1) the CPU meters
(`cpu frame work`, `binds a frame`, `driver times`, `render phases`, `title sync`).

    python -I cpu-stages.py <runtime.log> [--min-draws 1000]

Only windows of play are counted: at least --min-draws draws per frame (menus, loading and the
intro have far fewer). Prints medians; never prints a raw line, so the output can be shared.
"""
import re
import statistics
import sys
from collections import defaultdict

ANSI = re.compile(r"\x1b\[[0-9;]*m")
NUM = r"(-?[\d.]+)"


def median(xs):
    return statistics.median(xs) if xs else None


def fmt(x, digits=1):
    return "-" if x is None else f"{x:.{digits}f}"


def main():
    args = sys.argv[1:]
    min_draws = 1000
    if "--min-draws" in args:
        i = args.index("--min-draws")
        min_draws = int(args[i + 1])
        del args[i : i + 2]
    path = args[0]
    frame_re = re.compile(
        NUM + r" fps, " + NUM + r" ms/frame \(" + NUM + r" ms preparing: copies " + NUM + r" ms [\d.]+ MB; "
        + NUM + r" ms on the GPU; " + NUM + r" ms copying back [\d.]+ MB\), " + NUM + r" draws/frame"
    )
    busy_re = re.compile(r"frame rates: presented_fps=" + NUM + r" card_busy_pct=" + NUM + r"(?: card_busy_ms=" + NUM + ")?")
    hitch_re = re.compile(r"hitch: frame interval exceeded threshold (.*)")
    kv_re = re.compile(r"(\w+)=(-?[\d.]+)")
    class_re = re.compile(r"^\s+([\d.]+)%\s+(\S.*?)\s+run\s+(\d+)%\s+wait\s+(\d+)%\s+sys\s+(\d+)%")
    meters = ["cpu frame work", "cpu frame work more", "binds a frame", "driver times", "render phases", "title sync", "join wake", "draw caches"]

    mem_re = re.compile(r"8 GB check")
    alias_re = re.compile(r"alias pool: \S+ laid out on the host: (\d+) members of \d+ with pages under them, (\d+) MB with memory of its own each, (\d+) MB in")
    alias_need_re = re.compile(r"alias pool: (\d+) members, (\d+) MB .*?: (shared|not shared)")
    alloc_fail_re = re.compile(r"could not allocate|E_OUTOFMEMORY|0x8007000e|out of (?:video )?memory", re.I)
    sl_re = re.compile(r"Streamline: (.*?)(?: \(said (\d+) times so far.*)?$")
    driver_re = re.compile(r"driver times \(.*?\): (.*)")
    mem = defaultdict(list)
    alias, alias_need, alloc_fail, driver = [], [], 0, []
    sl_said = defaultdict(int)
    frames, busy, hitch_parts, hitch_n = [], [], defaultdict(list), 0
    classes = defaultdict(list)
    seen_meters = defaultdict(int)
    in_profile = False
    last_draws = 0
    with open(path, encoding="utf-8", errors="replace") as f:
        for raw in f:
            line = ANSI.sub("", raw.rstrip("\n"))
            m = frame_re.search(line)
            if m:
                fps, ms, prep, copies, gpu, back, draws = (float(g) for g in m.groups())
                last_draws = draws
                if draws >= min_draws:
                    frames.append((fps, ms, prep, gpu, draws))
                continue
            m = busy_re.search(line)
            if m:
                if last_draws >= min_draws:
                    busy.append(float(m.group(2)))
                continue
            if mem_re.search(line):
                for k, v in kv_re.findall(line):
                    mem[k].append(float(v))
                continue
            m = alias_re.search(line)
            if m:
                alias.append(tuple(int(g) for g in m.groups()))
                continue
            m = alias_need_re.search(line)
            if m:
                alias_need.append((int(m.group(1)), int(m.group(2)), m.group(3)))
                continue
            if alloc_fail_re.search(line):
                alloc_fail += 1
            m = sl_re.search(line)
            if m and (" ERROR " in line or " WARN " in line):
                text = re.sub(r"\d+", "#", m.group(1))[:90]
                sl_said[text] = max(sl_said[text] + 1, int(m.group(2) or 0))
                continue
            m = driver_re.search(line)
            if m:
                driver.append(m.group(1))
                continue
            m = hitch_re.search(line)
            if m:
                parts = dict((k, float(v)) for k, v in kv_re.findall(m.group(1)))
                if parts.get("draws", 0) >= min_draws:
                    hitch_n += 1
                    for k, v in parts.items():
                        hitch_parts[k].append(v)
                continue
            if "bogdy_gpu::prof: profile: last" in line:
                in_profile = last_draws >= min_draws
                continue
            if in_profile:
                m = class_re.match(line)
                if m:
                    share, name, run, wait, sys_ = m.groups()
                    classes[name.strip()].append((float(share), int(run), int(wait)))
                elif re.match(r"^\d{4}-", line):
                    in_profile = False
            for name in meters:
                if f" {name}" in line and re.match(r"^\d{4}-", line):
                    seen_meters[name] += 1

    print(f"log: {path.split(chr(92))[-1]}")
    print(f"windows of play (>= {min_draws} draws/frame): {len(frames)}")
    if frames:
        cols = list(zip(*frames))
        print(f"  median real fps {fmt(median(cols[0]))}, ms/frame {fmt(median(cols[1]))}, preparing {fmt(median(cols[2]))} ms, "
              f"on the GPU (waited) {fmt(median(cols[3]))} ms, draws/frame {fmt(median(cols[4]), 0)}")
        print(f"  card busy {fmt(median(busy), 0)} % (median of {len(busy)})")
        # FPS against draws: the CPU-bound sign.
        buckets = defaultdict(list)
        for fps, ms, prep, gpu, draws in frames:
            buckets[int(draws // 1000) * 1000].append(fps)
        print("  fps by draws/frame: " + ", ".join(f"{k}-{k + 999}: {fmt(median(v))} ({len(v)})" for k, v in sorted(buckets.items())))
    if hitch_n:
        keys = [k for k in hitch_parts if k.endswith("_ms") and k != "dt_ms"]
        tops = sorted(keys, key=lambda k: -sum(hitch_parts[k]))
        print(f"hitches in play: {hitch_n}, median {fmt(median(hitch_parts['dt_ms']))} ms; summed parts: "
              + ", ".join(f"{k} {sum(hitch_parts[k]):.0f}" for k in tops[:7]))
    if classes:
        print("profiler thread classes in play (share of samples, running %, waiting %):")
        for name, xs in sorted(classes.items(), key=lambda kv: -median([x[0] for x in kv[1]])):
            print(f"  {name:24s} {fmt(median([x[0] for x in xs]))}%  run {fmt(median([x[1] for x in xs]), 0)}%  wait {fmt(median([x[2] for x in xs]), 0)}%")
    print("v1.0.1 meters seen: " + (", ".join(f"{k} x{v}" for k, v in seen_meters.items()) or "none (an older engine, or the meter was off)"))
    if driver:
        print(f"driver times (last of {len(driver)}): {driver[-1][:200]}")
    if mem.get("card_mb"):
        print(f"card memory ({len(mem['card_mb'])} checks): median {fmt(median(mem['card_mb']), 0)} MB, most {max(mem['card_mb']):.0f} MB "
              f"of a budget of {fmt(median(mem.get('budget_mb', [])), 0)} MB; least headroom {fmt(min(mem.get('min_headroom_mb', [0])), 0)} MB; "
              f"samples over the target {sum(mem.get('over_target_samples', [])):.0f}; refused for the budget "
              f"{fmt(median(mem.get('refused_budget_per_frame', [])), 2)}/frame, for room {fmt(median(mem.get('refused_room_per_frame', [])), 2)}/frame")
    for members, own, held in alias:
        saved = own - held
        print(f"alias pool laid out: {members} members, {own} MB with memory of their own each, {held} MB held: "
              f"{saved} MB saved ({100 * saved / own if own else 0:.0f} %)")
    for members, own, verdict in alias_need:
        print(f"alias pool by need: {members} members, {own} MB: {verdict}")
    print(f"allocation failures said: {alloc_fail}")
    for text, n in sorted(sl_said.items(), key=lambda kv: -kv[1])[:5]:
        print(f"Streamline warning or error x{n}: {text}")


if __name__ == "__main__":
    main()
