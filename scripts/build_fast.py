"""Build engine3d so that the compiler knows what runs often (profile-guided optimisation).

    python scripts/build_fast.py

Builds it once with counters, lets that do a mix of usual jobs, and builds it again with what they counted. The result
is `target/fast/engine3d`: the same program, a quarter smaller (the profile `download` in Cargo.toml), which draws
path-traced pictures 10 to 20 % faster. It takes many times as long as `cargo build --release`. The programs to
download are made this way.

Jobs that do not work on this machine (no graphics driver, for one) are left out. Needs the rustup component
llvm-tools, which it adds if it can.
"""

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "target" / "fast"
EXE = "engine3d.exe" if os.name == "nt" else "engine3d"
EXAMPLES = ["final", "cloth", "breaking", "people"]
TOOL = "llvm-profdata" + (".exe" if os.name == "nt" else "")


def said(*command):
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


def profdata(host):
    """LLVM's tool that joins the counts, of the very version the compiler has."""
    path = (
        Path(said("rustc", "--print", "sysroot").strip())
        / "lib/rustlib"
        / host
        / "bin"
        / TOOL
    )
    if not path.exists():
        subprocess.run(["rustup", "component", "add", "llvm-tools"], check=True)
    return path


def build(host, flags):
    # With a target named, the flags are for the program only and not for build scripts.
    command = ["cargo", "build", "--profile", "download", "--locked"]
    command += ["-p", "engine3d-cli", "--target", host]
    # In this form a folder's name may have spaces in it.
    flags = "\x1f".join([*os.environ.get("RUSTFLAGS", "").split(), flags])
    env = {
        **os.environ,
        "CARGO_ENCODED_RUSTFLAGS": flags,
        "CARGO_TARGET_DIR": str(WORK / "build"),
    }
    subprocess.run(command, cwd=ROOT, env=env, check=True)
    return WORK / "build" / host / "download" / EXE


def jobs():
    """Names, and what to ask: a request a line."""
    sys.path.insert(0, str(ROOT / "bench" / "speed_vs_blender"))
    import scenes

    def look(scene, size, **how):
        sky = {} if scene == "room" else {"preset": "sky"}
        ops = getattr(scenes, scene)()
        out = [{"kind": "render", "camera": "cam", "size": size, **sky, **how}]
        return json.dumps({"version": 1, "scene": "s", "ops": ops, "outputs": out})

    for scene, size in (("many", [480, 300]), ("room", [480, 360])):
        yield f"{scene} final", look(scene, size, quality="final", samples=12)
        yield f"{scene} standard", look(scene, size)
        yield f"{scene} high", look(scene, size, quality="high")
    for name in EXAMPLES:
        yield name, (ROOT / "examples" / f"{name}.jsonl").read_text(encoding="utf-8")


def learn(exe):
    counts, out = WORK / "counts", WORK / "pictures"
    env = {**os.environ, "LLVM_PROFILE_FILE": str(counts / "%p-%m.profraw")}
    command = [exe, "serve", "--out", out, "--assets", ROOT, "--brief"]
    for name, ask in jobs():
        try:
            done = subprocess.run(
                command,
                input=ask if ask.endswith("\n") else ask + "\n",
                env=env,
                capture_output=True,
                encoding="utf-8",
                timeout=1200,
                check=False,
            )
            first = json.loads(done.stdout.splitlines()[0])
            bad = first.get("error") or [
                o["error"] for o in first.get("outputs", []) if o.get("error")
            ]
        except (subprocess.TimeoutExpired, IndexError, ValueError) as e:
            bad = repr(e)
        print(f"{name}: {f'left out: {bad}' if bad else 'done'}", flush=True)
    return counts


def main():
    host = next(x[6:] for x in said("rustc", "-vV").splitlines() if x[:6] == "host: ")
    tool = profdata(host)
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    exe = WORK / f"counting_{EXE}"
    shutil.copy2(build(host, f"-Cprofile-generate={WORK / 'counts'}"), exe)
    counts = learn(exe)
    known = WORK / "engine3d.profdata"
    subprocess.run([tool, "merge", "-o", known, counts], check=True)
    shutil.copy2(build(host, f"-Cprofile-use={known}"), WORK / EXE)
    for rest in ("build", "counts", "pictures"):
        shutil.rmtree(WORK / rest, ignore_errors=True)
    exe.unlink(missing_ok=True)
    print(WORK / EXE)


if __name__ == "__main__":
    main()
