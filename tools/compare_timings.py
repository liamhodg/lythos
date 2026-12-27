"""Pool repeated measure or interactive runs, keeping individual trial times in ms."""
import argparse
import json
import math
from pathlib import Path
import statistics


def pool(files):
    combined = {}
    receipt_clock = None
    for path in files:
        data = json.loads(path.read_text())
        if not isinstance(data, dict) or not data:
            raise ValueError(f"{path} has no timing data")
        if "samples_ms" in data:
            if data["shot_time"] <= 1:
                raise ValueError(f"{path} did not sustain playback")
            samples = data["samples_ms"]
            clock = data.get("save_receipt_clock", "next_tick")
            if receipt_clock is not None and clock != receipt_clock:
                raise ValueError("Save completion clocks differ within this group")
            receipt_clock = clock
        else:
            samples = {key: value["raw_ms"] for key, value in data.items()}
        if not isinstance(samples, dict) or not samples:
            raise ValueError(f"{path} has no samples")
        if combined and samples.keys() != combined.keys():
            raise ValueError(f"{path} contains different operations")
        for name, times in samples.items():
            if not isinstance(times, list) or not times or any(not math.isfinite(t) or t < 0 for t in times):
                raise ValueError(f"{path} has invalid samples for {name}")
            combined.setdefault(name, []).extend(times)
    return combined, receipt_clock


def summary(samples):
    ordered = sorted(samples)
    count = len(ordered)
    return count, statistics.median(ordered), ordered[math.ceil(count * .95) - 1], ordered[-1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for side in ("baseline", "current"):
        parser.add_argument(f"--{side}", type=Path, nargs="+", required=True)
    args = parser.parse_args()
    try:
        old, old_clock = pool(args.baseline)
        new, new_clock = pool(args.current)
        if old_clock != new_clock:
            raise ValueError("Save completion clocks differ. Run both versions with the same interactive probe.")
    except (KeyError, TypeError, ValueError, OSError) as error:
        parser.error(str(error))
    if not old or old.keys() != new.keys():
        parser.error("Compare the same set of operations on both versions")
    print("Operation       Samples    Median ms        p95 ms           Max ms       p95 change")
    for name in old:
        a, b = summary(old[name]), summary(new[name])
        delta = f"{b[2] / a[2] - 1:+.1%}" if a[2] else "n/a"
        pairs = "  ".join(f"{x:7.3f}/{y:7.3f}" for x, y in zip(a[1:], b[1:]))
        print(f"{name:15} {a[0]:4}/{b[0]:<4} {pairs} {delta:>8}")
    print("Each pair shows baseline/current. Times are pooled across runs.")


if __name__ == "__main__":
    main()
