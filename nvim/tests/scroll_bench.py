"""How a scroll of nvim's markdown page reaches the screen, in half a zellij tab and fullscreen.

    nix-shell -p wf-recorder ffmpeg --run 'uv run --no-project nvim/tests/scroll_bench.py FILE.md'

Turns the wheel for 3 s in an off-screen kitty and counts the pictures the screen shows, from a
recording of a part of it: frames tspane sent say nothing of those the terminal had time for. Text
scrolled the same way is the reference. `TSPANE`, `ZELLIJ_BIN` and `SIZE_PX` (2560x1440) choose
what is measured."""

import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
KITTY = HERE.parent.parent / "scripts/headless-kitty"
ZELLIJ = os.environ.get("ZELLIJ_BIN", "zellij")
TSPANE = os.environ.get("TSPANE", "tspane")
# Where each has text, in half the screen as in all of it.
REGIONS = {"text": "80,300 160x500", "page": "900,300 160x500"}
SECONDS = 3
WHEEL = f"""(function()
  local at, turns, start = vim.fn.win_screenpos(1), 0, vim.uv.hrtime()
  local timer = vim.uv.new_timer()
  timer:start(0, 8, vim.schedule_wrap(function()
    if vim.uv.hrtime() - start > {SECONDS}e9 then
      return timer:is_closing() or timer:close()
    end
    turns = turns + 1
    vim.api.nvim_input_mouse("wheel", turns % 250 < 125 and "down" or "up", "", 0, at[1] + 10, at[2] + 20)
  end))
  return 0
end)()"""


def run(*command, **options):
    return subprocess.run(command, capture_output=True, text=True, **options).stdout


def main():
    # Not $TMPDIR, whose length a socket's path may not have room for.
    work = Path(tempfile.mkdtemp(prefix="scroll-bench.", dir="/tmp"))
    socket = work / "nvim.sock"
    os.environ["ZELLIJ_SOCKET_DIR"] = str(work / "z")
    (work / "z").mkdir()
    arguments = ["-u", "NONE", "-i", "NONE", "-n", "--listen", str(socket)]
    arguments += ["--cmd", f"set rtp^={HERE.parent} termguicolors mouse=a"]
    arguments += ["--cmd", f"let g:tspane='{TSPANE}'", str(Path(sys.argv[1]).resolve())]
    quoted = " ".join(f'"{a}"' for a in arguments)
    (work / "layout.kdl").write_text(
        'layout { pane split_direction="vertical" {\n'
        f'  pane command="nvim" {{ args {quoted}; }}\n'
        '  pane command="sleep" { args "10000"; }\n}\n}\n'
    )
    size = os.environ.get("SIZE_PX", "2560x1440")
    session = f"scroll-bench-{os.getpid()}"
    subprocess.run(
        [KITTY, "start", size, "--", ZELLIJ, "-s", session, "-n", work / "layout.kdl"],
        check=True,
    )
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    os.environ["WAYLAND_DISPLAY"] = (
        (runtime / "headless-kitty/wayland-display").read_text().strip()
    )

    def ask(expression):
        return run("nvim", "--server", socket, "--remote-expr", expression)

    def fullscreen():
        run(ZELLIJ, "-s", session, "action", "toggle-fullscreen")
        time.sleep(1.5)

    def measure(name, region):
        video = work / "screen.mkv"
        lossless = ["-c", "libx264rgb", "-p", "preset=ultrafast", "-p", "crf=0"]
        recorder = subprocess.Popen(
            ["wf-recorder", "-y", "-g", region, *lossless, "-f", video],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        time.sleep(1.2)
        ask("luaeval('" + WHEEL.replace("'", "''").replace("\n", " ") + "')")
        time.sleep(2 * SECONDS)
        recorder.send_signal(signal.SIGINT)
        # It ends on the next change of the screen.
        while recorder.poll() is None:
            for key in ("G", "gg"):
                run("nvim", "--server", socket, "--remote-send", key)
                time.sleep(0.3)
        frames = run(
            "ffmpeg",
            "-v",
            "error",
            "-i",
            video,
            "-f",
            "framemd5",
            "-fps_mode",
            "passthrough",
            "-enc_time_base",
            "1:1000",
            "-",
        )
        rows = [
            line.split(",") for line in frames.splitlines() if not line.startswith("#")
        ]
        shown = [row for before, row in zip(rows, rows[1:]) if row[5] != before[5]]
        # Stamps are in milliseconds; the first change is the first turn of the wheel.
        times = [(int(row[2]) - int(shown[0][2])) / 1000 for row in shown]
        moving = [t for t in times if t < SECONDS]
        late = max((t for t in times if t < 2 * SECONDS - 0.5), default=0) - SECONDS
        print(
            f"{name:16} {len(moving) / SECONDS:4.0f} pictures/s, still {max(0, late) * 1000:4.0f} ms after"
        )

    try:
        while ask("1").strip() != "1":
            time.sleep(0.1)
        for page in ("text", "page"):
            if page == "page":
                ask("execute(\"lua require('mdview').toggle_here()\")")
                time.sleep(3)
            measure(page, REGIONS[page])
            fullscreen()
            measure(f"{page} fullscreen", REGIONS[page])
            fullscreen()
    finally:
        run(ZELLIJ, "kill-session", session)
        subprocess.run([KITTY, "stop"])
        subprocess.run(["rm", "-rf", work])


main()
