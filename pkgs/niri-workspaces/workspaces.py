"""sway-like numbered workspaces on niri: a number exists while it holds windows
or is on screen, is unique across outputs, and is created where you go to it.

  niri-workspaces focus N   go to N, creating it on the focused output
  niri-workspaces move N    send the focused column to N, creating it there, and follow it
  niri-workspaces sort      put each output's named workspaces in order
  niri-workspaces scratch [--sticky ...]   float the focused window and hide it
      in the scratchpad, the workspace "stash"
  niri-workspaces show [--sticky ...]      hide the scratchpad windows on the
      focused workspace, else bring the next one there, hidden or shown on
      another, as far from the same screen corner as where it was last seen;
      windows matching a --sticky are scratchpad windows too, brought without focus
  niri-workspaces watch [--assign APP_ID_REGEX=N]... [--sticky APP_ID_REGEX=TITLE_REGEX]...
      keep it so: drop the name of an empty workspace left behind, give the
      lowest free number to an unnamed one that gets a window or is shown,
      send new matching windows to N, keep floating windows matching a
      --sticky on the workspace their screen shows unless hidden, even when
      their workspace moves to another screen, and at the aspect ratio they
      opened with, and leave "stash" when it gets focus;
      numbering waits for the overview to close, so workspaces do not move
      under the pointer while scrolling it

Talks to niri's socket rather than `niri msg`, which reads "1" as an index.
"""

import itertools
import json
import os
import re
import selectors
import socket
import sys
import time

STASH = "stash"


def connect():
    sock = socket.socket(socket.AF_UNIX)
    sock.connect(os.environ["NIRI_SOCKET"])
    return sock


def request(req):
    with connect() as sock:
        sock.sendall((json.dumps(req) + "\n").encode())
        reply = json.loads(sock.makefile().readline())
    if "Ok" not in reply:
        raise RuntimeError(f"niri refused {req}: {reply}")
    return reply["Ok"]


def action(kind, **args):
    request({"Action": {kind: args}})


def ref(ws):
    return {"Id": ws["id"]}


def workspaces():
    return request("Workspaces")["Workspaces"]


def empty(ws):
    return ws["active_window_id"] is None


def order(ws):
    name = ws["name"]
    return (0, int(name), "") if name.isdigit() else (1, 0, name)


def misplaced(wss):
    """The first named workspace not at its place in order on its output, and that place."""
    outputs = {}
    for ws in wss:
        if ws["name"] is not None:
            outputs.setdefault(ws["output"], []).append(ws)
    for named in outputs.values():
        for idx, ws in enumerate(sorted(named, key=order), 1):
            if ws["idx"] != idx:
                return ws, idx
    return None


def sort():
    # One move per pass, bounded so a move niri ignores cannot spin forever.
    for _ in range(100):
        move = misplaced(workspaces())
        if move is None:
            return
        ws, idx = move
        action("MoveWorkspaceToIndex", index=idx, reference=ref(ws))
    raise RuntimeError("workspaces still unsorted after 100 moves")


def find(wss, name):
    """The workspace named `name`, else an empty unnamed one to name so: niri
    keeps one at the end of each output, but not after an empty named one,
    which is then renamed. True when it has to be named."""
    for ws in wss:
        if ws["name"] == name:
            return ws, False
    output = next(ws for ws in wss if ws["is_focused"])["output"]
    blank = [
        ws for ws in wss if ws["output"] == output and ws["name"] is None and empty(ws)
    ] or [ws for ws in wss if ws["output"] == output and empty(ws)]
    return max(blank, key=lambda ws: ws["idx"]), True


def focus(name):
    wss = workspaces()
    target, new = find(wss, name)
    # Created and put in place before the switch: moving a workspace cancels
    # niri's switch animation, so the switch then slides like to an old one.
    if new:
        action("SetWorkspaceName", name=name, workspace=ref(target))
        sort()
    # Only what target replaces on its output is left; another output's stays shown.
    left = next(
        ws for ws in wss if ws["is_active"] and ws["output"] == target["output"]
    )
    if left["id"] != target["id"] and left["name"] is not None and empty(left):
        # Unnamed before it is left, niri removes it on the switch.
        action("UnsetWorkspaceName", reference=ref(left))
    action("FocusWorkspace", reference=ref(target))


def emptied(windows, moved):
    """Whether moving the focused column, or floating window, empties its workspace."""
    column = (
        None if moved["is_floating"] else moved["layout"]["pos_in_scrolling_layout"]
    )
    return all(
        w["id"] == moved["id"]
        or (
            column is not None
            and not w["is_floating"]
            and w["layout"]["pos_in_scrolling_layout"][0] == column[0]
        )
        for w in windows
        if w["workspace_id"] == moved["workspace_id"]
    )


def move(name):
    wss = workspaces()
    target, new = find(wss, name)
    source = next(ws for ws in wss if ws["is_focused"])
    if source["active_window_id"] is None or target["id"] == source["id"]:
        return
    # Not the focused window: the overview takes keyboard focus away from it.
    windows = request("Windows")["Windows"]
    moved = next(w for w in windows if w["id"] == source["active_window_id"])
    # As in focus: named and in place before the switch, so it slides.
    if new:
        action("SetWorkspaceName", name=name, workspace=ref(target))
        sort()
    # Unnamed before it is left, niri removes it on the switch.
    if (
        source["name"] is not None
        and source["output"] == target["output"]
        and emptied(windows, moved)
    ):
        action("UnsetWorkspaceName", reference=ref(source))
    action("MoveColumnToWorkspace", reference=ref(target), focus=True)


def matches(sticky, window):
    return any(
        re.search(app, window["app_id"] or "")
        and re.search(title, window["title"] or "")
        for app, title in sticky
    )


def scratchpad_file():
    # Window ids only mean something to the running niri.
    return os.path.join(os.environ["XDG_RUNTIME_DIR"], "niri-scratchpad.json")


def load():
    """The ids sent to the scratchpad, in order, and where each was last seen
    before it was hidden (see `spot`)."""
    try:
        with open(scratchpad_file()) as f:
            data = json.load(f)
    except FileNotFoundError:
        data = {}
    spots = {int(i): spot for i, spot in data.get("spots", {}).items()}
    return data.get("order", []), spots


def save(order, spots):
    with open(scratchpad_file(), "w") as f:
        json.dump(
            {"order": order, "spots": {i: spots[i] for i in order if i in spots}}, f
        )


def members(windows, sticky, ids):
    """The scratchpad's windows, in the order `show` brings them: those of
    `ids` still floating, then the sticky ones."""
    floating = {w["id"]: w for w in windows if w["is_floating"]}
    order = [i for i in ids if i in floating]
    order += [i for i, w in floating.items() if i not in order and matches(sticky, w)]
    return order


def hide(ids, spots):
    wss = workspaces()
    windows = {w["id"]: w for w in request("Windows")["Windows"]}
    target, new = find(wss, STASH)
    if new:
        action("SetWorkspaceName", name=STASH, workspace=ref(target))
    for i in ids:
        if (where := spot(windows[i], wss)) is not None:
            spots[i] = where
        action("MoveWindowToWorkspace", window_id=i, reference=ref(target), focus=False)


def scratch(sticky):
    windows = request("Windows")["Windows"]
    window = next((w for w in windows if w["is_focused"]), None)
    if window is None:
        return
    if not window["is_floating"]:
        action("ToggleWindowFloating", id=window["id"])
        window["is_floating"] = True
    ids, spots = load()
    order = members(windows, sticky, ids)
    if window["id"] not in order:
        order.append(window["id"])
    hide([window["id"]], spots)
    save(order, spots)


def show(sticky):
    wss = workspaces()
    focused = next(ws for ws in wss if ws["is_focused"])
    stash = {ws["id"] for ws in wss if ws["name"] == STASH}
    windows = {w["id"]: w for w in request("Windows")["Windows"]}
    ids, spots = load()
    order = members(windows.values(), sticky, ids)
    here = [i for i in order if windows[i]["workspace_id"] == focused["id"]]
    if here:
        hide(here, spots)
    elif order:
        # A hidden one first, else one shown on another workspace.
        i = next((i for i in order if windows[i]["workspace_id"] in stash), order[0])
        where = spot(windows[i], wss) or spots.get(i)
        action(
            "MoveWindowToWorkspace", window_id=i, reference=ref(focused), focus=False
        )
        if where is not None:
            place(i, where, focused["output"])
        if not matches(sticky, windows[i]):
            action("FocusWindow", id=i)
        # Last in line, so the next `show` brings another.
        order.remove(i)
        order.append(i)
    save(order, spots)


def tidy(assign, seen):
    windows = request("Windows")["Windows"]
    for window in windows:
        if window["id"] in seen:
            continue
        seen.add(window["id"])
        for pattern, name in assign:
            if re.search(pattern, window["app_id"] or ""):
                wss = workspaces()
                target, new = find(wss, name)
                if new:
                    action("SetWorkspaceName", name=name, workspace=ref(target))
                if window["workspace_id"] != target["id"]:
                    action(
                        "MoveWindowToWorkspace",
                        window_id=window["id"],
                        reference=ref(target),
                        focus=False,
                    )
                break
    seen.intersection_update(w["id"] for w in windows)

    if request("OverviewState")["OverviewState"]["is_open"]:
        return
    wss = sorted(workspaces(), key=lambda ws: (ws["output"] or "", ws["idx"]))
    for ws in wss:
        if ws["name"] is not None and empty(ws) and not ws["is_active"]:
            action("UnsetWorkspaceName", reference=ref(ws))
            ws["name"] = None
    names = {ws["name"] for ws in wss if ws["name"] is not None}
    for ws in wss:
        if ws["name"] is None and (ws["is_active"] or not empty(ws)):
            name = next(str(i) for i in itertools.count(1) if str(i) not in names)
            names.add(name)
            action("SetWorkspaceName", name=name, workspace=ref(ws))
    sort()


def spot(window, wss):
    """Which corner of its screen the window is nearest, and how far from it,
    or None when its workspace is not shown (niri gives it no position)."""
    layout = window["layout"]
    pos = layout["tile_pos_in_workspace_view"]
    output = next(
        (ws["output"] for ws in wss if ws["id"] == window["workspace_id"]), None
    )
    if pos is None or output is None:
        return None
    screen = request("Outputs")["Outputs"][output]["logical"]
    (x, y), (w, h) = pos, layout["tile_size"]
    right = x + w / 2 > screen["width"] / 2
    bottom = y + h / 2 > screen["height"] / 2
    return [
        right,
        bottom,
        screen["width"] - x - w if right else x,
        screen["height"] - y - h if bottom else y,
    ]


def place(window_id, where, output):
    """Move a window shown on `output` to the corner and distance of `where`."""
    right, bottom, dx, dy = where
    window = next(w for w in request("Windows")["Windows"] if w["id"] == window_id)
    layout = window["layout"]
    if layout["tile_pos_in_workspace_view"] is None:
        return
    screen = request("Outputs")["Outputs"][output]["logical"]
    (x, y), (w, h) = layout["tile_pos_in_workspace_view"], layout["tile_size"]
    want_x = screen["width"] - w - dx if right else dx
    want_y = screen["height"] - h - dy if bottom else dy
    action(
        "MoveFloatingWindow",
        id=window_id,
        x={"AdjustFixed": want_x - x},
        y={"AdjustFixed": want_y - y},
    )


def follow(sticky):
    """Bring the floating windows matching `sticky` to the workspace their
    screen shows, unless hidden, and leave the stash for the workspace above
    when focused."""
    wss = workspaces()
    focused = next((ws for ws in wss if ws["is_focused"]), None)
    if focused is not None and focused["name"] == STASH:
        action("FocusWorkspaceUp")
        return
    by_id = {ws["id"]: ws for ws in wss}
    shown = {ws["output"]: ws for ws in wss if ws["is_active"]}
    for window in request("Windows")["Windows"]:
        source = by_id.get(window["workspace_id"])
        if source is None or source["name"] == STASH or source["is_active"]:
            continue
        target = shown.get(source["output"])
        if (
            target is not None
            and target["name"] != STASH
            and window["is_floating"]
            and matches(sticky, window)
        ):
            action(
                "MoveWindowToWorkspace",
                window_id=window["id"],
                reference=ref(target),
                focus=False,
            )


def keep_screens(sticky, last):
    """Send the floating windows matching `sticky` whose workspace moved to
    another screen back to the one it left, at the same corner: only the
    scratchpad changes their screen. `last` holds each one's workspace, screen
    and `spot` as last seen."""
    wss = workspaces()
    by_id = {ws["id"]: ws for ws in wss}
    shown = {ws["output"]: ws for ws in wss if ws["is_active"]}
    windows = [
        w
        for w in request("Windows")["Windows"]
        if w["is_floating"] and matches(sticky, w)
    ]
    for window in windows:
        workspace = by_id.get(window["workspace_id"])
        if workspace is None or workspace["name"] == STASH:
            continue
        output = workspace["output"]
        before = last.get(window["id"])
        # Same workspace on another screen: the workspace moved, not the window.
        if before is not None and before[0] == workspace["id"] and before[1] != output:
            target = shown.get(before[1])
            if target is not None and target["name"] != STASH:
                action(
                    "MoveWindowToWorkspace",
                    window_id=window["id"],
                    reference=ref(target),
                    focus=False,
                )
                if before[2] is not None:
                    place(window["id"], before[2], before[1])
                last[window["id"]] = (target["id"], before[1], before[2])
                continue
        where = spot(window, wss)
        # A workspace not shown gives no position: keep the last one seen.
        if where is not None or before is None or before[0] != workspace["id"]:
            last[window["id"]] = (workspace["id"], output, where)
    for gone in last.keys() - {w["id"] for w in windows}:
        del last[gone]


def snap(sticky, sizes):
    """Keep the floating windows matching `sticky` at the aspect ratio they
    opened with (a PiP's is its video's): the side changed since `sizes` last
    saw them holds, else the width. Resized (Mod+R, the mouse, or to keep the
    ratio), they keep the distance to the screen corner they were nearest:
    niri resizes from the top left. `sizes` holds each one's size, ratio and
    `spot` as last seen."""
    wss = workspaces()
    output_of = {ws["id"]: ws["output"] for ws in wss}
    windows = [
        w
        for w in request("Windows")["Windows"]
        if w["is_floating"] and matches(sticky, w)
    ]
    for window in windows:
        layout = window["layout"]
        old = tuple(layout["window_size"])
        width, height = old
        before = sizes.get(window["id"])
        ratio = width / height if before is None else before[2]
        if before is not None and before[0] == width and before[1] != height:
            if abs(width - height * ratio) > 1:
                width = round(height * ratio)
                action("SetWindowWidth", id=window["id"], change={"SetFixed": width})
        elif abs(height - width / ratio) > 1:
            height = round(width / ratio)
            action("SetWindowHeight", id=window["id"], change={"SetFixed": height})
        where = spot(window, wss)
        anchor = None if before is None else before[3]
        if (
            where is not None
            and anchor is not None
            and (width, height) != (before[0], before[1])
        ):
            right, bottom, dx, dy = anchor
            screen = request("Outputs")["Outputs"][output_of[window["workspace_id"]]]
            screen = screen["logical"]
            x, y = layout["tile_pos_in_workspace_view"]
            # The tile is the window and its border; the border keeps its size.
            tile_w = layout["tile_size"][0] - old[0] + width
            tile_h = layout["tile_size"][1] - old[1] + height
            want_x = screen["width"] - tile_w - dx if right else dx
            want_y = screen["height"] - tile_h - dy if bottom else dy
            if abs(want_x - x) > 0.5 or abs(want_y - y) > 0.5:
                action(
                    "MoveFloatingWindow",
                    id=window["id"],
                    x={"AdjustFixed": want_x - x},
                    y={"AdjustFixed": want_y - y},
                )
            where = anchor
        sizes[window["id"]] = (width, height, ratio, where or anchor)
    for gone in sizes.keys() - {w["id"] for w in windows}:
        del sizes[gone]


def watch(assign, sticky):
    with connect() as sock:
        sock.sendall(b'"EventStream"\n')
        sel = selectors.DefaultSelector()
        sel.register(sock, selectors.EVENT_READ)
        seen = {w["id"] for w in request("Windows")["Windows"]}
        follow(sticky)
        last = {}
        keep_screens(sticky, last)
        sizes = {}
        snap(sticky, sizes)
        tidy(assign, seen)
        print("watching", flush=True)
        # Events come in bursts, ours included: tidy once a burst has had time
        # to settle, so a `focus`/`move` mid-way is not taken for a stray state.
        due = None
        # Snapping waits for events to stop, so it does not fight a resize drag.
        settled = None
        while True:
            deadlines = [d for d in (due, settled) if d is not None]
            timeout = max(0.0, min(deadlines) - time.monotonic()) if deadlines else None
            if sel.select(timeout):
                if not sock.recv(65536):
                    return 1
                # Not debounced: the window should be there when the switch ends.
                follow(sticky)
                if sticky:
                    keep_screens(sticky, last)
                now = time.monotonic()
                if due is None:
                    due = now + 0.2
                if sticky:
                    settled = now + 0.3
            else:
                now = time.monotonic()
                if due is not None and due <= now:
                    due = None
                    tidy(assign, seen)
                if settled is not None and settled <= now:
                    settled = None
                    snap(sticky, sizes)


def options(args):
    """--assign and --sticky pairs, or None when an argument is neither."""
    parsed = {"--assign": [], "--sticky": []}
    for arg in args:
        flag, _, value = arg.partition("=")
        if flag not in parsed or "=" not in value:
            return None
        split = value.rsplit if flag == "--assign" else value.split
        parsed[flag].append(tuple(split("=", 1)))
    return parsed["--assign"], parsed["--sticky"]


def main(args):
    match args:
        case ["focus", name]:
            focus(name)
        case ["move", name]:
            move(name)
        case ["sort"]:
            sort()
        case ["scratch", *rest] if (opts := options(rest)) and not opts[0]:
            scratch(opts[1])
        case ["show", *rest] if (opts := options(rest)) and not opts[0]:
            show(opts[1])
        case ["watch", *rest] if (opts := options(rest)) is not None:
            return watch(*opts)
        case _:
            print(__doc__, file=sys.stderr)
            return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
