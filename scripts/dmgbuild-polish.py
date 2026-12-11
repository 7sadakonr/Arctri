#!/usr/bin/env python3
"""
Thin wrapper around dmgbuild (invoked via electron-builder's CUSTOM_DMGBUILD_PATH) that fixes
three macOS Finder quirks in dmgbuild's default JSON mode:
  1. WindowBounds height includes macOS's 28px titlebar; adding +28 gives a viewport of exactly the
     configured size.
  2. icvp fallback backgroundColor defaults to white (1, 1, 1); matching the dark bottom edge
     (#18181c) eliminates any white band during rubber-band scroll or when hidden files are shown.
  3. Marks the dotfiles invisible (SetFile -a V + chflags hidden) and gives every one a position
     inside the window: with "Show Hidden Files" (Cmd+Shift+.) on, an item outside it, or one
     Finder places by itself, makes the window scrollable.
"""
import argparse
import os
import subprocess
import sys

import dmgbuild.core as core
from ds_store import DSStoreEntry

# Matches darkPalette.bgBottom in scripts/make-dmg-bg.swift (#18181c)
BG_COLOR_RGB = (0.095, 0.095, 0.112)
TITLEBAR_HEIGHT = 28
HIDDEN_DOTFILES = [
    (".background.tiff", (70, 80)),
    (".VolumeIcon.icns", (590, 80)),
    (".DS_Store", (70, 230)),
    (".fseventsd", (590, 230)),
]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("-s", "--settings", required=True)
    parser.add_argument("volume_name")
    parser.add_argument("filename")
    args = parser.parse_args()

    options: dict = {}
    core.load_json(args.settings, options)

    # 1. Compensate WindowBounds height for macOS titlebar so content viewport equals background size
    if "window_rect" in options:
        (x, y), (w, h) = options["window_rect"]
        options["window_rect"] = ((x, y), (w, h + TITLEBAR_HEIGHT))

    # 2. Hide dotfiles with SetFile -a V + chflags hidden and keep their Iloc inside the viewport
    hide = list(options.get("hide", []))
    locs = dict(options.get("icon_locations", {}))
    for name, pos in HIDDEN_DOTFILES:
        if name not in hide:
            hide.append(name)
        locs.setdefault(name, pos)
    options["hide"] = hide
    options["icon_locations"] = locs

    def create_hook(mount_point: str, _opts: dict) -> None:
        for name, _ in HIDDEN_DOTFILES:
            p = os.path.join(mount_point, name)
            if os.path.exists(p):
                subprocess.call(["/usr/bin/chflags", "hidden", p])
                subprocess.call(["/usr/bin/SetFile", "-a", "V", p])

    options["create_hook"] = create_hook

    # 3. Replace dmgbuild's hardcoded white fallback backgroundColor in icvp with our dark edge color
    orig_dsstore_open = core.DSStore.open

    class PatchedDSStore:
        def __init__(self, inner):
            self._inner = inner

        def __enter__(self):
            self._inner.__enter__()
            return self

        def __exit__(self, *exc):
            return self._inner.__exit__(*exc)

        def __getitem__(self, key):
            if key == ".":
                return _DotProxy(self._inner[key])
            return self._inner[key]

    class _DotProxy:
        def __init__(self, proxy):
            self._proxy = proxy

        def __setitem__(self, code, value):
            if code == "icvp" and isinstance(value, dict):
                value = dict(value)
                value["backgroundColorRed"] = BG_COLOR_RGB[0]
                value["backgroundColorGreen"] = BG_COLOR_RGB[1]
                value["backgroundColorBlue"] = BG_COLOR_RGB[2]
            self._proxy[code] = value

    def patched_open(path, mode="r"):
        return PatchedDSStore(orig_dsstore_open(path, mode))

    core.DSStore.open = staticmethod(patched_open)
    try:
        core.build_dmg(args.filename, args.volume_name, settings=options)
    finally:
        core.DSStore.open = orig_dsstore_open


if __name__ == "__main__":
    main()
