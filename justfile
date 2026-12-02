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
    # build.rs only warns when the Swift module fails, and a stale mlx.metallib
    # can survive in target/; ask the fresh engine whether it links the backend.
    if [[ "$(uname -m)" == arm64 && -z "${COURSE2MD_NO_APPLE:-}" ]] \
        && target/release/course2mdke doctor 2>&1 | grep -q "Apple native backend is not included"; then
        echo "The Apple native speech module did not build; see the swift build warnings above." >&2
        echo "It needs full Xcode and its Metal Toolchain: xcodebuild -downloadComponent MetalToolchain" >&2
        echo "After fixing the toolchain, rerun the Swift build with: cargo clean --release -p course2md" >&2
        exit 1
    fi
    cargo build --release --manifest-path desktop/Cargo.toml
    # The desktop links its own copy of the core, whose cached build script can
    # still carry an earlier failure (for example from before Xcode was selected).
    if [[ "$(uname -m)" == arm64 && -z "${COURSE2MD_NO_APPLE:-}" ]]; then
        core=$(ls -t desktop/target/release/build/course2md-*/output | grep -E '/course2md-[0-9a-f]{16}/output$' | head -1)
        if ! grep -q "^cargo:rustc-cfg=apple_native$" "$core"; then
            echo "The desktop build lacks the Apple native speech module ($core)." >&2
            echo "Run: cargo clean --release -p course2md --manifest-path desktop/Cargo.toml" >&2
            exit 1
        fi
    fi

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
