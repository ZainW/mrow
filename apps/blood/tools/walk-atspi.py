"""External libatspi client. Run inside private-atspi.py only."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

home = os.environ["HOME"]
assert os.environ["AT_SPI_BUS_ADDRESS"].startswith("unix:path=" + home + "/reader,")
assert os.environ["DBUS_SESSION_BUS_ADDRESS"].startswith("unix:path=" + home + "/session,")
assert home == os.environ["XDG_RUNTIME_DIR"] and "DISPLAY" not in os.environ
assert os.environ["WAYLAND_DISPLAY"].startswith("wayland-") and "/" not in os.environ["WAYLAND_DISPLAY"]
assert Path(home, os.environ["WAYLAND_DISPLAY"]).is_socket()
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi as A, GLib

binary, directory, *scenes = sys.argv[1:]
out = Path(directory)
out.mkdir(exist_ok=True)
events = []


def event(e):
    events.append([e.type, e.detail1, e.detail2, str(e.any_data) if isinstance(e.any_data, str) else ""])


def pump(seconds):
    end = time.monotonic() + seconds
    ctx = GLib.MainContext.default()
    while time.monotonic() < end:
        ctx.iteration(False)
        time.sleep(.001)


def until(predicate):
    """A successful action queues input. Wait for the next committed tree."""
    deadline = time.monotonic() + 4
    while not predicate():
        if time.monotonic() >= deadline:
            raise AssertionError(f"no committed change at line {predicate.__code__.co_firstlineno}: {events[-5:]}")
        pump(.025)


def walk(node, path, rows, nodes):
    if node is None:
        raise RuntimeError("null child at " + path)
    nodes.append(node)
    attrs = node.get_attributes() or {}
    actions = [node.get_action_name(i) for i in range(node.get_n_actions())] if "Action" in node.get_interfaces() else []
    rows.append(dict(path=path, name=node.get_name(), role=node.get_role_name(),
                     states=sorted(s.value_nick for s in node.get_state_set().get_states()),
                     description=node.get_description(), pos=attrs.get("posinset"), size=attrs.get("setsize"),
                     level=attrs.get("level"), actions=actions))
    if node.is_hyperlink():
        link = node.get_hyperlink()
        assert link.is_valid() and link.get_n_anchors() == 1
        assert link.get_object(0).path == node.path
        assert link.get_start_index() == link.get_end_index() == -1
        rows[-1]["url"] = link.get_uri(0)
        assert rows[-1]["url"] == attrs["url"] and attrs["url"].startswith(("http://", "https://"))
    for i in range(node.get_child_count()):
        walk(node.get_child_at_index(i), f"{path}/{i}", rows, nodes)


def descendants(node):
    yield node
    for i in range(node.get_child_count()):
        yield from descendants(node.get_child_at_index(i))


def exercise(app, scene, nodes, rows):
    links = {
        "hover-reference": {"!240": "ledger/-/merge_requests/240", "!169": "ledger/-/merge_requests/169",
                            "#12": "ledger/-/issues/12"},
        "to-review": {"#12": "ledger/-/issues/12"},
        "ask-long": {"The export guide": "ledger/docs/export.md"},
        "pipeline": {"Open the full log": "hooks/-/jobs/9104"},
    }
    for name, path in links.get(scene, {}).items():
        url = "https://gitlab.example.com/fieldnotes/" + path
        assert any(r["role"] == "link" and r["name"] == name and r.get("url") == url
                   and "click" in r["actions"] for r in rows), name
    if scene in ("ask-chat", "tabs-overflow", "since-review"):
        tabs = [r for r in rows if r["role"] == "page tab"]
        assert tabs and all("focusable" in r["states"] for r in tabs)
        assert not any("focusable" in r["states"] for r in rows
                       if r["role"] in ("page tab list", "panel", "label") and "focused" not in r["states"])
    if scene == "since-review":
        group = next(r for r in rows if r["name"] == "Review by")
        assert "focusable" not in group["states"]
        assert all("focusable" in r["states"] for r in rows if r["role"] in ("radio button", "tree item"))
        changed = next(r for r in rows if r["role"] == "check box" and r["name"] == "Changed since viewed")
        assert "indeterminate" in changed["states"] and "checked" not in changed["states"]
    if scene == "inbox-grouped":
        options = [r for r in rows if r["role"] == "list item"]
        assert options and all("focusable" in r["states"] for r in options)
        if "keyboard" in scenes:
            earlier = next(n for n, r in zip(nodes, rows) if r["role"] == "list item" and r["actions"] == ["click"])
            with subprocess.Popen(["wtype", "-M", "shift", "-m", "shift", "-s", "1200"]) as keyboard:
                assert earlier.grab_focus()
                until(lambda: earlier.get_state_set().contains(A.StateType.FOCUSED))
                assert keyboard.wait() == 0
    if scene.startswith("window-review"):
        assert app.get_child_count() == 2
        main, review = (app.get_child_at_index(i) for i in range(2))
        assert main.path != review.path and main.get_child_count() and review.get_child_count()
        assert main.get_name() == "Mrow" and review.get_name().startswith("fieldnotes/ledger!214 — "), (
            main.get_name(), review.get_name())
        title = review.get_name()
        assert sum(n.get_name() == title for n in descendants(review)) == 1
    if scene in ("to-review", "no-sidebar", "approve-waits", "window-review"):
        table = next(n for n in nodes if "Table" in n.get_interfaces())
        assert table.get_n_rows() == 3 and table.get_n_columns() == 3
        for col, name in enumerate(("Rows", "Before", "After")):
            header = table.get_column_header(col)
            assert header.get_name() == name and header.path == table.get_accessible_at(0, col).path
        for row, values in enumerate((("10k", "1.2 s", "0.3 s"), ("1M", "94 s", "11 s")), 1):
            for col, name in enumerate(values):
                cell = table.get_accessible_at(row, col)
                assert cell.get_role_name() == "table cell" and cell.get_name() == name
                assert table.get_index_at(row, col) == row * 3 + col
                attrs = cell.get_attributes()
                assert attrs["rowindex"] == str(row + 1) and attrs["colindex"] == str(col + 1)
    if scene == "approve-waits":
        summary, = [r for r in rows if r["name"] == "How I tested it"]
        assert summary["role"] == "button" and summary["actions"] == ["click"]
        assert {"expandable", "collapsed"} <= set(summary["states"])
        disclosure = nodes[rows.index(summary)]
        assert disclosure.do_action(0)
        until(lambda: disclosure.get_state_set().contains(A.StateType.EXPANDED))
    if scene == "first-run" and "keyboard" in scenes:
        subprocess.run(["wtype", "-k", "Tab", "-s", "150", "-k", "Tab", "-s", "150"], check=True)
        pump(.4)
        focus = [e[1] for e in events if e[0] == "object:state-changed:focused"]
        assert 1 in focus and 0 in focus, focus
    if scene == "snooze-date":
        days = [r["states"] for r in rows if r["role"] == "table cell"]
        assert days and all(("focusable" in s) == ("enabled" in s) for s in days)
        table = next(n for n in nodes if "Table" in n.get_interfaces() and n.get_name().startswith("Calendar"))
        assert table.get_n_columns() == 7 and table.get_n_rows() == 7
        assert table.get_column_header(0).get_name()
        assert table.get_accessible_at(2, 3).get_name()
        assert table.get_index_at(2, 3) == 17
    if scene == "palette":
        field = next(n for n in nodes if n.get_role_name() == "entry")
        if "keyboard" in scenes:
            # A headless Sway seat has no keyboard until a virtual one connects.
            with subprocess.Popen(["wtype", "-M", "shift", "-m", "shift", "-s", "1200"]) as keyboard:
                assert field.grab_focus()
                until(lambda: field.get_state_set().contains(A.StateType.FOCUSED))
                assert keyboard.wait() == 0
            pump(.2)
        else:
            assert field.grab_focus()
        assert field.set_text_contents("é🙂")
        until(lambda: A.Text.get_text(field, 0, -1) == "é🙂")
        assert field.set_caret_offset(1)
        until(lambda: field.get_caret_offset() == 1)
        assert field.add_selection(0, 2)
        until(lambda: A.Text.get_n_selections(field) == 1)
        assert field.delete_text(0, 2)
        until(lambda: A.Text.get_text(field, 0, -1) == "")
        until(lambda: any(e[0].startswith("object:active-descendant-changed") for e in events))
        assert any(e[0].startswith("object:text-changed") for e in events)
        assert any(e[0] == "object:text-caret-moved" and e[1] == 1 for e in events)
    if scene in ("to-review", "ask"):
        name = "Resize Ask" if scene == "ask" else "Resize Sidebar"
        splitter = next(n for n in nodes if n.get_role_name() == "separator" and n.get_name() == name)
        assert any(r.get_relation_type() == A.RelationType.CONTROLLER_FOR and r.get_n_targets() == 1
                   for r in splitter.get_relation_set())
        start = splitter.get_current_value()
        assert splitter.set_current_value(start + 8)
        until(lambda: splitter.get_current_value() == start + 8)
        queue = next(n for n in nodes if n.get_role_name() == "list box")
        assert queue.get_n_selected_children() == 1
        assert queue.get_selected_child(0).get_name()
    if scene == "changes":
        hunk = next(n for n in nodes if n.get_role_name() == "button" and n.get_name() == "Ask")
        assert hunk.do_action(0)
        until(lambda: any(n.get_name() == "Ask about this change…" and "EditableText" in n.get_interfaces()
                          for n in descendants(app)))
    if scene == "changes-file-filter":
        tree = [(n, row) for n, row in zip(nodes, rows) if row["role"] == "tree item"]
        assert len(tree) > 1 and all(row["actions"] == ["click"] for _, row in tree)
        folder = next(n for n, row in tree[1:] if "expanded" in row["states"])
        assert folder.do_action(0)
        until(lambda: folder.get_state_set().contains(A.StateType.COLLAPSED))
        assert folder.do_action(0)
        until(lambda: folder.get_state_set().contains(A.StateType.EXPANDED))
    if scene in ("toast-stack", "toast-over-panel", "toast-over-sheet"):
        import dbus
        dismiss = [n for n, row in zip(nodes, rows) if row["actions"][:1] == ["Dismiss"]]
        assert len(dismiss) == 3, len(dismiss)
        bus = dbus.bus.BusConnection(os.environ["AT_SPI_BUS_ADDRESS"])
        stale = bus.get_object(app.app.bus_name, dismiss[0].path, introspect=False)
        assert dismiss[0].do_action(0)
        pump(.35)
        assert sum(n.get_role_name() == "status bar" for n in descendants(app)) == 2
        try:
            dbus.Interface(stale, "org.a11y.atspi.Action").DoAction(dbus.Int32(0))
        except dbus.DBusException as e:
            assert e.get_dbus_name() == "org.freedesktop.DBus.Error.UnknownObject", e
        else:
            raise AssertionError("dismissed message still accepts actions")
        if scene != "toast-stack":
            assert any(n.get_role_name() == "dialog" for n in descendants(app))
            assert "Toggle Sidebar" not in [n.get_name() for n in descendants(app)]
        announced = [e[3] for e in events if e[0] == "object:announcement"]
        assert len(announced) == len(set(announced)) == 3, announced
    if scene in ("reviewers", "inbox-grouped"):
        name = "Remove from favourites" if scene == "reviewers" else "Mark Done"
        row = next(n for n in nodes if "Action" in n.get_interfaces() and n.get_n_actions() == 2
                   and n.get_action_name(1) == name)
        before = row.get_name()
        assert row.do_action(1)
        until(lambda: before not in [n.get_name() for n in descendants(app) if n.get_role_name() == "list item"])
    if scene == "settings-queue":
        days = next(n for n in nodes if n.get_role_name() == "spin button")
        assert days.get_minimum_value() == 1 and days.get_maximum_value() == 90
        assert days.set_current_value(22)
        until(lambda: days.get_current_value() == 22)
    if scene in ("edit-request", "ask"):
        prefix = "Description of the " if scene == "edit-request" else "How can I help with "
        editor = next(n for n in nodes if n.get_name().startswith(prefix) and "EditableText" in n.get_interfaces())
        assert editor.get_state_set().contains(A.StateType.MULTI_LINE)
        assert editor.set_text_contents("New\né🙂")
        until(lambda: A.Text.get_text(editor, 0, -1) == "New\né🙂")
        assert editor.add_selection(4, 6)
        until(lambda: A.Text.get_n_selections(editor) == 1 and editor.get_caret_offset() == 6)
        assert editor.delete_text(4, 6)
        until(lambda: A.Text.get_text(editor, 0, -1) == "New\n")
    if scene == "settings-notifications":
        group = next(n for n in nodes if n.get_role_name() == "radio button" and n.get_name() == "Inbox")
        assert group.do_action(0)
        until(lambda: group.get_state_set().contains(A.StateType.CHECKED))
    if scene == "settings":
        tab = next(n for n in nodes if n.get_role_name() == "page tab" and n.get_name() == "Queue")
        assert tab.do_action(0)
        until(lambda: tab.get_state_set().contains(A.StateType.SELECTED))
    if scene == "lightbox-thread":
        photos = [n for n in nodes if n.get_name().startswith("Open Image: ")]
        assert len(photos) == 2
        for button in photos:
            assert button.get_role_name() == "button" and button.get_action_name(0) == "click"
            photo = button.get_child_at_index(0)
            assert photo.get_role_name() == "image" and "Action" not in photo.get_interfaces()
            assert photo.get_name() and button.get_name() == "Open Image: " + photo.get_name()
        frame = app.get_child_at_index(0)
        name = photos[0].get_child_at_index(0).get_name()
        assert photos[0].do_action(0)
        until(lambda: (dialog := frame.get_child_at_index(0)) and dialog.get_role_name() == "dialog"
              and dialog.get_name() == name)
    if scene == "lightbox":
        assert any(r["role"] == "image" and r["name"] == "The ledger dashboard while an export runs"
                   and not r["actions"] for r in rows)
        copy = next(r for r in rows if r["name"] == "Copy Image")
        assert not copy["actions"] and not {"enabled", "sensitive"} & set(copy["states"])
        assert "Close" in [n.get_name() for n in nodes]
        assert "Toggle Sidebar" not in [n.get_name() for n in nodes]
        assert next(n for n in nodes if n.get_name() == "Close").do_action(0)
        pump(.45)
        assert "Toggle Sidebar" in [n.get_name() for n in descendants(app)]
    if scene == "lightbox-diagram":
        assert {"Delivered?", "Done", "Tries < 5?"} <= {n.get_name() for n in nodes}
    if scene == "tabs-overflow":
        tabs = [n.get_name() for n in nodes if n.get_role_name() == "page tab"]
        assert len(tabs) == 22 and all(tabs)
    if scene in ("tabs-overflow", "approve-waits"):
        approve, = [r for r in rows if r["name"] == "Approve"]
        assert not approve["actions"] and not {"enabled", "sensitive"} & set(approve["states"])
        assert "changes haven’t loaded" in approve["description"]
    if scene == "approve-draft":
        assert any(r["name"] == "Approve" and "enabled" in r["states"] and "click" in r["actions"] for r in rows)
    if scene in ("image-diff-swipe", "image-diff-onion"):
        slider = next(n for n in nodes if n.get_role_name() == "slider")
        value = .25 if slider.get_current_value() > .4 else .75
        assert slider.set_current_value(value)
        until(lambda: abs(slider.get_current_value() - value) < .001)
    if scene in ("first-run", "desktop-session"):
        import dbus
        bus = dbus.bus.BusConnection(os.environ["DBUS_SESSION_BUS_ADDRESS"])
        status = dbus.Interface(bus.get_object("org.a11y.Bus", "/org/a11y/bus"), "test.Reader")
        for enabled in (False, True):
            status.Enable(enabled)
            for _ in range(50):
                pump(.05)
                if bool(desktop.get_child_count()) == enabled:
                    break
            assert bool(desktop.get_child_count()) == enabled
        pump(.3)
        assert desktop.get_child_at_index(0).get_child_count() == 1


def switches(pid):
    counts = {}
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            status = (task / "status").read_text().splitlines()
            counts[task.name] = next(int(line.split()[1]) for line in status
                                     if line.startswith("voluntary_ctxt_switches:"))
        except FileNotFoundError:
            continue
    return counts


def run(scene):
    events.clear()
    args = [binary, "--scene", scene, "--size", "1240x2300" if scene.startswith("pipeline") else "1240x820"]
    with open(out / (scene + ".log"), "w") as log:
        env = dict(os.environ, LD_LIBRARY_PATH=str(Path("pkg/ui/linux/third_party/wgpu/lib").resolve()))
        if scene == "desktop-session":
            tools = Path(home, ".local/bin")
            tools.mkdir(parents=True, exist_ok=True)
            for name in ("gh", "glab"):
                (tools / name).symlink_to("/usr/bin/false")
            env.update(PATH=str(tools), MROW_READ_ONLY="1")
            args = [binary, "--size", "1240x820"]
        if "timing" in scenes:
            env["MROW_ACCESS_TIMING"] = "1"
        if "discover" in scenes:
            env.pop("AT_SPI_BUS_ADDRESS")
        p = subprocess.Popen(args, stderr=log, stdout=log, env=env)
        try:
            if scene == "idle":
                raise ValueError("missing scene")
            if "idle" in scenes:
                time.sleep(2)
                assert p.poll() is None, log.name
                before = switches(p.pid)
                start = time.monotonic()
                time.sleep(5)
                end = time.monotonic()
                after = switches(p.pid)
                assert p.poll() is None, log.name
                delta = {k: after[k] - before[k] for k in before.keys() & after.keys()}
                result = dict(start=start, end=end, pid=p.pid,
                              total=sum(delta.values()), main=delta[str(p.pid)], threads=delta,
                              churn=len(before.keys() ^ after.keys()))
                (out / (scene + ".idle")).write_text(json.dumps(result))
                print(scene, "voluntary switches/5s", result["total"], "main", result["main"],
                      "churn", result["churn"], flush=True)
                return
            for _ in range(80):
                pump(.1)
                assert p.poll() is None, log.name
                roots = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
                app = next((r for r in roots if r and r.get_process_id() == p.pid and r.get_child_count()), None)
                if app:
                    break
            assert app, log.name
            pump(.55)
            rows, nodes = [], []
            walk(app, "0", rows, nodes)
            (out / (scene + ".json")).write_text(json.dumps(rows, ensure_ascii=False, indent=1))
            if "exercise" in scenes:
                exercise(app, scene, nodes, rows)
            print(scene, len(rows), rows[0]["name"], len(events), flush=True)
            (out / (scene + ".events")).write_text(json.dumps(events, ensure_ascii=False))
        finally:
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(2)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()


if "idle" not in scenes:
    A.init()
    listener = A.EventListener.new(event)
    listener.register("object")
    desktop = A.get_desktop(0)
for scene in scenes:
    if scene not in ("idle", "exercise", "timing", "discover", "keyboard"):
        run(scene)
