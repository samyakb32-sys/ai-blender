# First steps

engine3d makes 3D scenes, pictures, films and files for other programs out of short commands. An
AI agent writes the commands; you say what you want, watch, and change things by hand.

## 1. Get it

**Linux and macOS**, in a terminal:

```bash
curl -fsSL https://raw.githubusercontent.com/samyakb32-sys/ai-blender/HEAD/scripts/install.sh | sh
```

**Windows**, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/samyakb32-sys/ai-blender/HEAD/scripts/install.ps1 | iex
```

These fetch a ready-made program from the
[releases](https://github.com/samyakb32-sys/ai-blender/releases), check it and put it in a folder
of yours: no administrator rights, nothing else changed. It is one file; deleting it removes
everything. If there is no release for your computer yet,
[build it](https://github.com/samyakb32-sys/ai-blender#build-and-run).

The programs are not signed with a paid certificate. If you download one in a browser instead,
Windows or macOS may warn you before the first start.

## 2. Look at it

```bash
engine3d studio
```

Your browser opens with an empty scene. Press **Add**, pick a person, a dog or a car, drag it with
**Move**, and press **Render**. **Save** writes files for Blender, games, phones or 3D printers.

## 3. Let an AI build

With `--studio` you watch at <http://127.0.0.1:7333/> while the AI works, and can change things
yourself. Pictures and files go to the folder after `--out`.

**Claude Code:**

```bash
claude mcp add engine3d -- engine3d mcp --studio --out "$HOME/engine3d"
```

**Claude Desktop, Cursor** and others that read an `mcpServers` list (Claude Desktop: Settings,
Developer, Edit Config; Cursor: `~/.cursor/mcp.json`). Give the whole path of the program, as
`which engine3d` (Windows: `where.exe engine3d`) prints it:

```json
{
  "mcpServers": {
    "engine3d": {
      "command": "/home/you/.local/bin/engine3d",
      "args": ["mcp", "--studio", "--out", "/home/you/engine3d"]
    }
  }
}
```

On Windows write paths with two backslashes: `"C:\\Users\\you\\AppData\\Local\\engine3d\\engine3d.exe"`.
Then start the program anew.

## 4. Things to ask for

- "Build a cosy reading corner with an armchair, a lamp and a cat, and show me a picture."
- "A woman walks her dog through a park. Make a 5 second film of it."
- "Make a low-poly island with palm trees and give me a .glb for my game."
- "Put my logo (logo.svg) in gold letters on a dark stage, turning slowly." For files of yours
  add `--assets` and their folder to the command above.
- "A name sign with the word MAYA to 3D print, 12 cm wide, as .stl."
- "Save the scene as a .blend, I want to go on in Blender."

Say what to change as you would to a person: "warmer light", "the cat on the chair", "closer".

## 5. Without an AI

Commands are JSON, one request per line:

```json
{"version":1,"scene":"hello","ops":[{"op":"animal.create","id":"fox","kind":"fox"},{"op":"light.sun","id":"sun"},{"op":"camera.look_at","id":"cam","eye":[1.6,0.8,1.8],"target":[0,0.35,0]}],"outputs":[{"kind":"render","preset":"sky","ground":true,"quality":"high"}]}
```

```bash
engine3d apply hello.json --out .
```

Every command is explained in the [README](https://github.com/samyakb32-sys/ai-blender), and
[examples](https://github.com/samyakb32-sys/ai-blender/tree/HEAD/examples) has over a hundred
scenes to start from. `engine3d schema animal.create` lists the fields of one command.

## If something does not work

| What you see | What helps |
|---|---|
| `engine3d` is not found | Open a new terminal, or give the whole path |
| `GPU_UNAVAILABLE` on a render | No graphics driver was found. On Linux: `apt install mesa-vulkan-drivers`, which also draws without a graphics card, only slower. Without one, ask for `"quality": "draft"`: quick pictures that need none |
| The studio's 3D view stays empty | WebGL 2 is turned off in the browser |
| The address of the studio is another | Another engine3d was running already. Ask the AI for the address, or look at its messages |
| Final pictures take long | `"quality":"final"` follows light as it really goes. Use `"high"` until all is as you want it |

Something else? [Tell us](https://github.com/samyakb32-sys/ai-blender/issues), with the command and
what came back.
