"""engine3d and Blender do the same jobs on this machine, one at a time.

    python bench/speed_vs_blender/run.py --engine target/release/engine3d --out /tmp/speed

Needs Blender 4 or 5 (`--blender`), numpy and pillow. Keep the machine quiet. `--noise` also measures how far each
engine's pictures are from its own very long render (about half an hour more). See README.md for what is and is not
the same in both.
"""

import argparse
import json
import statistics
import subprocess
import time
from pathlib import Path

import scenes

HERE = Path(__file__).resolve().parent
SIZE = {"room": [640, 480], "many": [960, 600]}


class Ours:
    """One session, as an agent has: a request a line in, an answer a line out."""

    def __init__(self, engine, out):
        self.p = subprocess.Popen(
            [engine, "serve", "--out", str(out), "--assets", str(out)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )

    def ask(self, scene, ops, outputs):
        self.p.stdin.write(
            json.dumps({"version": 1, "scene": scene, "ops": ops, "outputs": outputs})
            + "\n"
        )
        self.p.stdin.flush()
        answer = json.loads(self.p.stdout.readline())
        bad = answer.get("error") or next(
            (o.get("error") for o in answer.get("outputs", []) if not o["ok"]), None
        )
        assert not bad, bad
        return answer

    def close(self):
        self.p.stdin.close()
        self.p.wait()


def ours_pictures(a, scene, quality, count, samples=None, name=None):
    e = Ours(a.engine, a.out)
    start = time.time()
    e.ask("s", getattr(scenes, scene)(), [])
    ready, times, name = time.time() - start, [], name or f"{scene}_ours_{quality}"
    for i in range(count):
        change = {"op": "node.update", "id": "n7", "translation": [i, 0.35, 5]}
        if scene == "room":
            change = {
                "op": "material.update",
                "id": "table_wood_mat",
                "roughness": 0.3 + 0.05 * i,
            }
        look = {
            "kind": "render",
            "camera": "cam",
            "size": SIZE[scene],
            "quality": quality,
            "tonemap": "agx",
            "path": name,
            "preset": "none" if scene == "room" else "sky",
        }
        if samples:
            look["samples"] = samples
        t = time.time()
        e.ask("s", [change], [look])
        times.append(time.time() - t)
    e.close()
    return {
        "ready": ready,
        "times": times,
        "picture": str(a.out / f"{name}_cam_f0000_color.png"),
    }


def ours_simulation(a, name, count):
    e, times = Ours(a.engine, a.out), []
    for i in range(count):
        t = time.time()
        e.ask(f"{name}{i}", getattr(scenes, name)(), [{"kind": "inspect", "frame": 60}])
        times.append(time.time() - t)
    e.close()
    return {"times": times}


def blender(a, **job):
    script = [str(HERE / "in_blender.py"), "--", json.dumps(job)]
    if Path(a.blender).name.startswith("python"):
        command = [a.blender, *script]
    else:
        command = [a.blender, "-b", "--factory-startup", "-P", *script]
    done = subprocess.run(command, capture_output=True, text=True, check=False)
    line = next((x for x in done.stdout.splitlines() if x.startswith("RESULT ")), None)
    assert line, done.stdout[-2000:] + done.stderr[-2000:]
    return json.loads(line[7:])


def blender_pictures(a, scene, engine, samples, count, name=None, stops=0):
    picture = str(a.out / f"{name or f'{scene}_blender_{engine}'}.png")
    r = blender(
        a,
        job="pictures",
        scene=scene,
        engine=engine,
        samples=samples,
        count=count,
        size=SIZE[scene],
        glb=str(a.out / f"{scene}.glb"),
        picture=picture,
        stops=stops,
        denoise=not name or "long" not in name,
    )
    return {**r, "picture": picture}


def later(r):
    """The usual time of a picture once the first has been made."""
    return statistics.median(r["times"][1:] or r["times"])


def brightness(picture):
    """The mean level of the lower half, where no sky is."""
    import numpy as np
    from PIL import Image

    x = np.asarray(Image.open(picture).convert("RGB"), dtype=float)
    return float(x[len(x) // 2 :].mean())


def as_bright(a, scene, picture):
    """The exposure at which Blender's picture is as bright as ours: noise shows less in the dark."""
    low, high, want = -8.0, 8.0, brightness(picture)
    for _ in range(8):
        stops = (low + high) / 2
        r = blender_pictures(a, scene, "cycles", 4, 1, f"{scene}_probe", stops)
        if brightness(r["picture"]) < want:
            low = stops
        else:
            high = stops
    return (low + high) / 2


def error(picture, truth):
    """Root mean square distance in levels of 255, over the picture."""
    import numpy as np
    from PIL import Image

    x, y = (
        np.asarray(Image.open(p).convert("RGB"), dtype=float) for p in (picture, truth)
    )
    return float(np.sqrt(((x - y) ** 2).mean()))


def main():
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("--engine", default="target/release/engine3d")
    p.add_argument(
        "--blender", default="blender", help="or a python that has the module bpy"
    )
    p.add_argument("--out", type=Path, default=Path("speed_out"))
    p.add_argument("--noise", action="store_true")
    a = p.parse_args()
    a.out = a.out.resolve()
    a.out.mkdir(parents=True, exist_ok=True)
    a.engine = str(Path(a.engine).resolve())
    e = Ours(a.engine, a.out)
    for s in ("room", "many"):
        e.ask(
            s,
            getattr(scenes, s)(),
            [{"kind": "export", "format": "glb", "path": f"{s}.glb"}],
        )
    e.close()

    rows, all_ = [], {}

    def row(job, ours, theirs, pick=later):
        rows.append((job, pick(ours), pick(theirs)))
        all_[job] = {"ours": ours, "blender": theirs}
        print(f"{job}: {rows[-1][1]:.2f} s, Blender {rows[-1][2]:.2f} s", flush=True)

    for s, what in (("room", "kitchen"), ("many", "2000 objects")):
        quick, eevee = (
            ours_pictures(a, s, "standard", 5),
            blender_pictures(a, s, "eevee", 16, 4),
        )
        row(f"{what}: open the scene", quick, eevee, lambda r: r["ready"])
        row(f"{what}: first quick picture", quick, eevee, lambda r: r["times"][0])
        row(f"{what}: change one thing, quick picture", quick, eevee)
        row(
            f"{what}: the same with bounced light and traced shadows (`high`; Eevee as above)",
            ours_pictures(a, s, "high", 3),
            eevee,
        )
        row(
            f"{what}: change one thing, path traced, 32 samples, noise removed",
            ours_pictures(a, s, "final", 3, 32),
            blender_pictures(a, s, "cycles", 32, 3),
        )
    row(
        "tower of 39 blocks, 60 frames",
        ours_simulation(a, "tower", 5),
        blender(a, job="tower", count=5),
    )
    ours = ours_simulation(a, "cloth", 3)
    row(
        "cloth 60 x 60, 60 frames, folds touch",
        ours,
        blender(a, job="cloth", count=3, self_collision=True),
    )
    row(
        "cloth 60 x 60, 60 frames, folds pass through each other in Blender",
        ours,
        blender(a, job="cloth", count=3, self_collision=False),
    )

    lines = ["| Job | engine3d | Blender | |", "|---|---|---|---|"]
    for job, x, y in rows:
        ratio = f"{y / x:.1f}x faster" if x <= y else f"{x / y:.1f}x slower"
        if max(x / y, y / x) < 1.1:
            ratio = "about even"
        lines.append(f"| {job} | {x:.2f} s | {y:.2f} s | {ratio} |")
    if a.noise:
        lines += [
            "",
            "| Scene | Samples | engine3d | its error | Cycles | its error |",
            "|---|---|---|---|---|---|",
        ]
        for s, what in (("room", "kitchen"), ("many", "2000 objects")):
            true_ours = ours_pictures(a, s, "final", 1, 1024, f"{s}_ours_long")[
                "picture"
            ]
            stops = as_bright(a, s, true_ours)
            print(f"{what}: Blender's exposure {stops:+.2f}", flush=True)
            true_theirs = blender_pictures(
                a, s, "cycles", 1024, 1, f"{s}_cycles_long", stops
            )["picture"]
            for n in (4, 8, 16, 32, 64, 128):
                cells = [what, str(n)]
                if n <= 32:
                    x = ours_pictures(a, s, "final", 2, n, f"{s}_ours_{n}")
                    # The first change is none: the same picture as the long one.
                    first = ours_pictures(a, s, "final", 1, n, f"{s}_ours_{n}")
                    cells += [
                        f"{later(x):.1f} s",
                        f"{error(first['picture'], true_ours):.2f}",
                    ]
                else:
                    cells += ["", ""]
                y = blender_pictures(a, s, "cycles", n, 2, f"{s}_cycles_{n}", stops)
                first = blender_pictures(a, s, "cycles", n, 1, f"{s}_cycles_{n}", stops)
                cells += [
                    f"{later(y):.1f} s",
                    f"{error(first['picture'], true_theirs):.2f}",
                ]
                lines.append("| " + " | ".join(cells) + " |")
                print(lines[-1], flush=True)
    (a.out / "table.md").write_text("\n".join(lines) + "\n")
    (a.out / "results.json").write_text(json.dumps(all_, indent=1) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
