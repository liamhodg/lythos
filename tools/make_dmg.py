#!/usr/bin/env python3
"""Builds the Lythos disk image: the app, a shortcut to Applications, a background that says what
to do, laid-out icons and the app's icon on the volume.

    python3 tools/make_dmg.py <path/to/lythos.app> <out.dmg>

The window layout is set through Finder, which asks macOS for permission to control it the first
time. If that is refused the image is still made, with the shortcut but without the layout."""
import pathlib, shutil, subprocess, sys, tempfile, time
from PIL import Image, ImageDraw, ImageFilter, ImageFont

ROOT = pathlib.Path(__file__).resolve().parent.parent
VOL = "Lythos"
W, H = 660, 400                      # the window's content, in points
APP_AT, APPS_AT = (165, 190), (495, 190)


def draw_background(k):
    """The picture at `k` pixels per point, with everything that matters inside the window."""
    img = Image.new("RGB", (W * k, H * k))
    px = img.load()
    for y in range(H * k):
        t = y / (H * k - 1)
        c = (int(0xF8 + (0xEE - 0xF8) * t), int(0xF2 + (0xE6 - 0xF2) * t), int(0xE6 + (0xD2 - 0xE6) * t))
        for x in range(W * k):
            px[x, y] = c
    d = ImageDraw.Draw(img)
    semi = ROOT / "crates/chrome/fonts/Inter-SemiBold.ttf"
    reg = ROOT / "crates/chrome/fonts/Inter-Regular.ttf"
    title = ImageFont.truetype(str(semi), 28 * k)
    small = ImageFont.truetype(str(reg), 14 * k)
    for text, font, y, ink in (("Drag Lythos into Applications", title, 50, (0x2A, 0x22, 0x1E)), ("Then open it from Launchpad or the Applications folder.", small, 92, (0x7A, 0x71, 0x66))):
        w = d.textlength(text, font=font)
        assert w < (W - 80) * k, f"{text!r} is wider than the window"
        d.text(((W * k - w) / 2, y * k), text, font=font, fill=ink)
    y = APP_AT[1] * k
    x0, x1 = (APP_AT[0] + 92) * k, (APPS_AT[0] - 92) * k
    red = (0xB3, 0x30, 0x1A)
    d.line([(x0, y), (x1 - 14 * k, y)], fill=red, width=5 * k)
    d.polygon([(x1, y), (x1 - 24 * k, y - 15 * k), (x1 - 24 * k, y + 15 * k)], fill=red)
    return img


def background(folder):
    """background.tiff holds both sizes; Finder picks the one for the screen and draws it at the
    window's size, so the picture is never larger than the window."""
    one, two = folder / "bg1x.png", folder / "bg2x.png"
    draw_background(1).save(one, dpi=(72, 72))
    draw_background(2).save(two, dpi=(144, 144))
    r = subprocess.run(["tiffutil", "-cathidpicheck", str(one), str(two), "-out", str(folder / "background.tiff")], capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit("tiffutil failed: " + r.stderr.strip())
    one.unlink()
    two.unlink()


def run(*cmd, check=True):
    r = subprocess.run(cmd, capture_output=True, text=True)
    if check and r.returncode != 0:
        sys.exit(f"{' '.join(cmd[:2])} failed: {r.stderr.strip() or r.stdout.strip()}")
    return r


def main(app, out):
    app, out = pathlib.Path(app), pathlib.Path(out)
    work = pathlib.Path(tempfile.mkdtemp(prefix="lythos-dmg-"))
    stage = work / "stage"
    stage.mkdir()
    shutil.copytree(app, stage / "Lythos.app", symlinks=True)
    (stage / "Applications").symlink_to("/Applications")
    (stage / ".background").mkdir()
    background(stage / ".background")
    icns = ROOT / "assets/icon/lythos.icns"
    if icns.exists():
        shutil.copy(icns, stage / ".VolumeIcon.icns")
    size_mb = int(sum(f.stat().st_size for f in stage.rglob("*") if f.is_file()) / 1048576) + 160
    rw = work / "rw.dmg"
    run("hdiutil", "detach", f"/Volumes/{VOL}", "-force", check=False)
    # Create a blank writable image and populate it while mounted: `hdiutil create -srcfolder`
    # frequently fails with "Resource busy" on macOS while Spotlight scans the copied bundle.
    run("hdiutil", "create", "-size", f"{size_mb}m", "-fs", "HFS+", "-volname", VOL, "-ov", str(rw))
    attach = run("hdiutil", "attach", "-readwrite", "-noverify", "-noautoopen", str(rw))
    mount = next((ln.split("\t")[-1].strip() for ln in attach.stdout.splitlines() if "/Volumes/" in ln), f"/Volumes/{VOL}")
    disk = pathlib.Path(mount).name
    try:
        (pathlib.Path(mount) / ".metadata_never_index").write_bytes(b"")
        for item in stage.iterdir():
            dest = pathlib.Path(mount) / item.name
            if item.is_symlink():
                dest.symlink_to(item.readlink())
            elif item.is_dir():
                shutil.copytree(item, dest, symlinks=True)
            else:
                shutil.copy2(item, dest)
        if icns.exists():
            run("SetFile", "-a", "C", mount, check=False)
            run("SetFile", "-a", "V", f"{mount}/.VolumeIcon.icns", check=False)
        script = f'''
tell application "Finder"
  tell disk "{disk}"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {{200, 120, {200 + W}, {120 + H + 22}}}
    set theOptions to the icon view options of container window
    set arrangement of theOptions to not arranged
    set icon size of theOptions to 128
    set text size of theOptions to 13
    set background picture of theOptions to file ".background:background.tiff"
    set position of item "Lythos.app" of container window to {{{APP_AT[0]}, {APP_AT[1]}}}
    set position of item "Applications" of container window to {{{APPS_AT[0]}, {APPS_AT[1]}}}
    close
    open
    update without registering applications
    delay 2
    close
  end tell
end tell
'''
        r = run("osascript", "-e", script, check=False)
        if r.returncode != 0:
            print("Finder layout skipped:", r.stderr.strip()[:200])
        time.sleep(2)
        if icns.exists():
            # Finder may have rewritten the volume's top level: put the icon back last.
            shutil.copy(icns, f"{mount}/.VolumeIcon.icns")
            run("SetFile", "-a", "C", mount, check=False)
        print("volume holds:", " ".join(sorted(p.name for p in pathlib.Path(mount).iterdir())))
        run("sync")
    finally:
        run("hdiutil", "detach", mount, check=False)
        time.sleep(1)
        run("hdiutil", "detach", mount, "-force", check=False)
    if out.exists():
        out.unlink()
    run("hdiutil", "convert", str(rw), "-format", "UDZO", "-imagekey", "zlib-level=9", "-o", str(out))
    shutil.rmtree(work, ignore_errors=True)
    print("wrote", out)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
