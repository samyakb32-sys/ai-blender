#!/bin/sh
# Puts engine3d into ~/.local/bin on Linux and macOS:
#   curl -fsSL https://raw.githubusercontent.com/samyakb32-sys/ai-blender/HEAD/scripts/install.sh | sh
# ENGINE3D_DIR names another folder, ENGINE3D_VERSION a release such as v0.1.0.
set -eu

main() {
    repo=https://github.com/samyakb32-sys/ai-blender
    dir=${ENGINE3D_DIR:-"$HOME/.local/bin"}
    case "$(uname -s)-$(uname -m)" in
        Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
        Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
        Darwin-arm64) target=aarch64-apple-darwin ;;
        Darwin-x86_64) target=x86_64-apple-darwin ;;
        *)
            echo "There is no ready-made engine3d for $(uname -s) $(uname -m). Build it: $repo#build-and-run" >&2
            exit 1
            ;;
    esac
    file=engine3d-$target.tar.gz
    if [ -n "${ENGINE3D_VERSION:-}" ]; then
        from=$repo/releases/download/$ENGINE3D_VERSION
    else
        from=$repo/releases/latest/download
    fi
    from=${ENGINE3D_FROM:-$from}
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    echo "Fetching $file"
    if ! curl -fSL --proto-redir =https --progress-bar -o "$tmp/$file" "$from/$file" ||
        ! curl -fsSL --proto-redir =https -o "$tmp/$file.sha256" "$from/$file.sha256"; then
        echo "It could not be fetched from $from. Is there a release yet? Building it yourself: $repo#build-and-run" >&2
        exit 1
    fi
    cd "$tmp"
    if command -v sha256sum > /dev/null; then sum=$(sha256sum "$file"); else sum=$(shasum -a 256 "$file"); fi
    if [ "${sum%% *}" != "$(cut -d' ' -f1 "$file.sha256")" ]; then
        echo "The file arrived damaged (its checksum is wrong). Nothing was installed." >&2
        exit 1
    fi
    tar xzf "$file"
    mkdir -p "$dir"
    # In place of an older one even while that runs.
    cp "engine3d-$target/engine3d" "$dir/.engine3d.new"
    chmod 755 "$dir/.engine3d.new"
    mv -f "$dir/.engine3d.new" "$dir/engine3d"
    "$dir/engine3d" --version
    echo "Installed: $dir/engine3d"
    case ":$PATH:" in
        *":$dir:"*) ;;
        *) echo "That folder is not in your PATH yet. Add this to your shell's start file: export PATH=\"$dir:\$PATH\"" ;;
    esac
    echo "See it: engine3d studio"
}

main
