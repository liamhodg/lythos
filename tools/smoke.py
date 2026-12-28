"""Run the packaged selftest binary against private copies of the reference deck."""
import json
import os
import pathlib
import platform
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
CHECKS = {
    "recovery_a": r"\[recovery\] verified backup",
    "recovery_b": r"\[recovery\] adopted unsaved edit",
    "recovery_c": r"\[recovery\] verified saved edit",
    "roundtrip": r"\[roundtrip\] after in-place redraw: \(6, 31, \[\]\) title Some.*errors \[\]",
    "interactive": r"\[interactive\] done",
    "jank": r"\[jank\] done",
    "savecheck": r"\[savecheck\] saved: true .*dirty after: false",
    "edit": r"\[edit\] engine title after ending: .*second line.*editing false",
    "equations": r"stored html has KaTeX: true",
    "scene": r"\[scene\] shot.new: Some",
    "present": r"\[present\] fullscreen: edit refused true · text edit started false · title unchanged true",
    "hide": r"\[hide\] back from 8: 6 ",
    "export": r"\[export\] standalone: shots listed Some\(31\).*errors Some\(\[\]\)",
    "crash": r"\[crash\] t=4[5-9] shot Some\(6\).*stopped false paints Some",
}


def interrupt_renderer(proc, exe):
    """Stop one verified renderer child of this test instance only."""
    children = subprocess.run(["pgrep", "-P", str(proc.pid)], capture_output=True, text=True)
    package = exe.parents[2] if exe.parent.name == "MacOS" else exe.parent
    for child in sorted(map(int, children.stdout.split())):
        info = subprocess.run(["ps", "-ww", "-p", str(child), "-o", "ppid=,command="],
                              capture_output=True, text=True).stdout.strip().split(maxsplit=1)
        if (len(info) == 2 and info[0] == str(proc.pid) and info[1].startswith(str(package) + "/")
                and "--type=renderer" in info[1].split() and proc.poll() is None):
            try:
                os.kill(child, signal.SIGKILL)
                return child
            except ProcessLookupError:
                continue
    return None


def run(exe, root, mode):
    out = root / mode
    out.mkdir()
    deck = out / "fixture.lys"
    shutil.copyfile(ROOT / "fixtures/free-decompression-v3.lys", deck)
    log = out / "run.log"
    env = {k: v for k, v in os.environ.items() if not k.startswith("LYTHOS_")}
    if "LYTHOS_CPU_FRAMES" in os.environ:
        env["LYTHOS_CPU_FRAMES"] = "1"
    recover = root / "recovery" if mode.startswith("recovery_") else out / "recovery"
    env.update(LYTHOS_CACHE=str(out / "cache"), LYTHOS_RECOVER_DIR=str(recover),
               LYTHOS_RECENT_FILE=str(out / "recent.json"), LYTHOS_SELFTEST=str(out),
               LYTHOS_SELFTEST_MODE=mode)
    checkpoint = mode in ("recovery_a", "recovery_b")
    start = time.monotonic()
    found = False
    renderer = None
    with log.open("wb") as stream:
        proc = subprocess.Popen([exe, deck], env=env, stdout=stream, stderr=stream)
        try:
            timeout = 360 if mode == "export" else 180
            while proc.poll() is None and time.monotonic() - start < timeout:
                if mode == "crash" and renderer is None and "shot Some(6)" in log.read_text(errors="replace"):
                    renderer = interrupt_renderer(proc, exe)
                if checkpoint and re.search(CHECKS[mode], log.read_text(errors="replace")):
                    proc.kill()
                    found = True
                    break
                time.sleep(0.05)
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait()
    text = log.read_text(errors="replace")
    passed = found if checkpoint else proc.returncode == 0 and bool(re.search(CHECKS[mode], text))
    transport = re.search(r"\[selftest\] frame transport (cpu|gpu)", text)
    if mode == "crash":
        passed = passed and renderer is not None and "[crash] reloaded at shot 6" in text
    if mode == "savecheck":
        passed = (passed and 'title Some("Typed, then saved while editing")' in text
                  and "[savecheck] stray temp files: []" in text)
    if mode == "present":
        passed = passed and "[present] editing is back: true" in text
    if mode == "export":
        pdf = out / "export.pdf"
        passed = passed and pdf.exists() and all(x in pdf.read_bytes() for x in (b"/Count 31", b"/Outlines", b"(Stieltjes"))
    report = dict(mode=mode, passed=passed, elapsed=time.monotonic() - start,
                  exit_code=proc.returncode, platform=platform.platform(), binary=str(exe),
                  frame_transport=transport.group(1) if transport else None, renderer_interrupted=renderer,
                  profile="release" if "release" in exe.parts else "debug" if "debug" in exe.parts else "unknown",
                  cpu_frames_requested="LYTHOS_CPU_FRAMES" in env, log=str(log))
    if mode == "equations":
        passed = report["passed"] = (passed and "error status: Undefined control sequence" in text
                                      and 'block kinds: ["Tag", "Title", "Tex", "Tex"' in text)
    if mode == "interactive" and passed:
        metrics = json.loads((out / "interactive.json").read_text())
        report["timings"] = metrics["summary"]
        passed = report["passed"] = (metrics["shot_time"] > 1 and metrics["summary"]["paint"]["samples"] > 0
                                      and metrics["summary"]["equation"]["samples"] > 0
                                      and metrics["summary"]["save_receipt"]["samples"] == 12)
    if mode == "jank" and passed:
        metrics = json.loads((out / "jank.json").read_text())
        report["timings"] = metrics["summary"]
        passed = report["passed"] = (metrics["summary"]["frame"]["samples"] > 0
                                      and metrics["summary"]["next_paint"]["samples"] > 0)
    if mode == "export":
        rate = re.search(r"throughput ([0-9.]+) shots/s", text)
        report["shots_per_second"] = float(rate.group(1)) if rate else None
    print(json.dumps(report), flush=True)
    (out / "result.json").write_text(json.dumps(report, indent=2))
    return passed


if __name__ == "__main__":
    binary = pathlib.Path(sys.argv[1]).resolve(strict=True)
    modes = sys.argv[2:] or list(CHECKS)
    folder = pathlib.Path(tempfile.mkdtemp(dir=ROOT / "target", prefix="smoke-"))
    print(folder, flush=True)
    results = [run(binary, folder, scenario) for scenario in modes]
    sys.exit(0 if all(results) else 1)
