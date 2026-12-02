# Install this checkout as /Applications/course2mdke.app and open it.
install:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ "$(uname -s)" != Darwin ]]; then
        echo "just install is macOS-only." >&2
        exit 1
    fi
    if [[ ! -d desktop/.deps/zed || ! -d desktop/.deps/component ]]; then
        echo "Run uv run python desktop/scripts/sources.py first." >&2
        exit 1
    fi
    cargo build --release
    cargo build --release --manifest-path desktop/Cargo.toml

    app=desktop/target/install/course2mdke.app
    bin="$app/Contents/MacOS"
    res="$app/Contents/Resources"
    rm -rf "$app"
    mkdir -p "$bin" "$res"
    uv run python - "$app" <<'PY'
    from pathlib import Path
    import plistlib, tomllib, sys
    sys.path.insert(0, "desktop/scripts")
    from package import macos_versions
    app = Path(sys.argv[1])
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    plistlib.dump({
        "CFBundleName": "course2mdke",
        "CFBundleDisplayName": "course2mdke",
        "CFBundleIdentifier": "dev.course2mdke.desktop",
        "CFBundleExecutable": "course2mdke-desktop",
        "CFBundlePackageType": "APPL",
        **macos_versions(version),
        "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication",
        "LSMinimumSystemVersion": "15.0",
        "CFBundleIconFile": "course2mdke.icns",
    }, (app / "Contents/Info.plist").open("wb"))
    PY
    cp desktop/assets/icon.icns "$res/course2mdke.icns"
    cp target/release/course2mdke "$bin/course2mdke"
    cp desktop/target/release/course2mdke-desktop "$bin/course2mdke-desktop"
    chmod 755 "$bin/course2mdke" "$bin/course2mdke-desktop"
    if [[ -f target/release/mlx.metallib ]]; then
        cp target/release/mlx.metallib "$res/mlx.metallib"
        ln -s ../Resources/mlx.metallib "$bin/mlx.metallib"
    elif [[ "$(uname -m)" == arm64 && -z "${COURSE2MD_NO_APPLE:-}" ]]; then
        echo "missing mlx.metallib from the CLI release build" >&2
        exit 1
    fi
    codesign --force --sign - "$bin/course2mdke"
    codesign --force --sign - "$bin/course2mdke-desktop"
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"

    dest=/Applications/course2mdke.app
    if pgrep -f "$dest/Contents/MacOS/course2mdke-desktop" >/dev/null; then
        osascript -e 'tell application "course2mdke" to quit' >/dev/null 2>&1 || true
        for _ in {1..30}; do
            pgrep -f "$dest/Contents/MacOS/course2mdke-desktop" >/dev/null || break
            sleep 0.3
        done
    fi
    staging=/Applications/.course2mdke.app.installing
    rm -rf "$staging"
    ditto "$app" "$staging"
    rm -rf "$dest"
    mv "$staging" "$dest"
    open "$dest"
