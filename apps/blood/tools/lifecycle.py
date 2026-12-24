"""Run inside private-atspi.py: lifecycle.py BINARY CASE [idle]. Omit idle for tools and reader."""
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import time

import dbus

binary, case = sys.argv[1:3]
home = Path(os.environ["HOME"])
assert str(home) == os.environ["XDG_RUNTIME_DIR"] == os.environ["XDG_CONFIG_HOME"]
assert os.environ["DBUS_SESSION_BUS_ADDRESS"].startswith(f"unix:path={home}/session,")
assert os.environ["AT_SPI_BUS_ADDRESS"].startswith(f"unix:path={home}/reader,")
assert "DISPLAY" not in os.environ and "/" not in os.environ["WAYLAND_DISPLAY"]
assert (home / os.environ["WAYLAND_DISPLAY"]).is_socket()
sock, = home.glob("sway-ipc.*.sock")
bus = dbus.bus.BusConnection(os.environ["DBUS_SESSION_BUS_ADDRESS"])
name = "com.zain.mrow-blood"
tools = home / ".local/bin"
tools.mkdir(parents=True)
for tool in ("gh", "glab", "curl"):
    path = tools / tool
    path.write_text("#!/bin/sh\n" + ("""
echo started > "$HOME/busy"
while [ ! -f "$HOME/release" ]; do /usr/bin/sleep .1; done
""" if case == "quit" and tool != "curl" else "") + "exit 1\n")
    path.chmod(0o700)
env = dict(os.environ, PATH=str(tools), SHELL="/usr/bin/false", WAYLAND_DEBUG="client",
           LD_LIBRARY_PATH=str(Path("pkg/ui/linux/third_party/wgpu/lib").resolve()))
trace = home / "wayland.log"
drafts = home / "mrow-blood/drafts.json"
children = []


def launch(**extra):
    with trace.open("ab") as log:
        p = sp.Popen([binary], env={**env, **extra}, stderr=log)
    children.append(p)
    return p


def sway(*args):
    return json.loads(sp.check_output(["swaymsg", "-s", sock, "-r", *args]))


def visible(p):
    def find(node):
        return node.get("pid") == p.pid or any(find(n) for n in node["nodes"] + node["floating_nodes"])
    return find(sway("-t", "get_tree"))


def since(start):
    with trace.open("rb") as f:
        f.seek(start)
        return f.read().decode(errors="replace")


def check_token(token, start):
    until(lambda: f'activate("{token}"' in since(start), "missing activation token")
    sent = since(start).split(f'activate("{token}"', 1)[0]
    assert ".attach(wl_buffer" in sent, "activation sent before the window had a buffer"


def until(check, what, timeout=15):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if check():
            return
        time.sleep(.05)
    raise AssertionError(what)


def desktop_connection(p):
    daemon = dbus.Interface(bus.get_object(dbus.BUS_DAEMON_NAME, dbus.BUS_DAEMON_PATH),
                            dbus.BUS_DAEMON_IFACE)
    def connections():
        return [n for n in bus.list_names() if n.startswith(":") and
                daemon.GetConnectionUnixProcessID(n) == p.pid]
    until(connections, "desktop worker never connected")
    target, = connections()
    return target


def activate(target, options):
    app = bus.get_object(target, "/com/zain/mrow_blood", introspect=False)
    dbus.Interface(app, "org.freedesktop.Application").Activate(dbus.Dictionary(options, signature="sv"))


def keyboard(*keys):
    # Sway advertises a keyboard only once wtype has attached one. Let the client
    # bind the new seat capability before sending the test's key.
    start = trace.stat().st_size
    key = sp.Popen(["wtype", "-M", "shift", "-m", "shift", "-s", "900", *keys, "-s", "3000"])
    children.append(key)
    until(lambda: ".key(" in since(start), "test key not delivered", 6)


def quit_app():
    keyboard("-M", "ctrl", "-k", "q", "-m", "ctrl")


def switches(p):
    result = {}
    for task in Path(f"/proc/{p.pid}/task").iterdir():
        try:
            result[int(task.name)] = next(int(line.split()[1]) for line in
                                          (task / "status").read_text().splitlines()
                                          if line.startswith("voluntary_ctxt_switches:"))
        except FileNotFoundError:
            pass
    return result


def check_click(p):
    assert sway(f"[pid={p.pid}]", "kill")[0]["success"]
    until(lambda: not visible(p), "main window still visible")
    until(drafts.exists, "drafts missing on close", 4)
    start = trace.stat().st_size
    msg = dbus.lowlevel.SignalMessage("/org/freedesktop/portal/desktop",
                                      "org.freedesktop.portal.Notification", "ActionInvoked")
    options = dbus.Dictionary({"activation-token": "portal-test-token"}, signature="sv")
    msg.append("fictional-review", "default", [options], signature="ssav")
    bus.send_message(msg)
    bus.flush()
    until(lambda: visible(p), "notification did not reopen the main window")
    check_token("portal-test-token", start)
    quit_app()
    assert p.wait(timeout=15) == 0


def check_reader(p):
    reader = dbus.bus.BusConnection(os.environ["AT_SPI_BUS_ADDRESS"])
    def accessible(name, path):
        return dbus.Interface(reader.get_object(name, path, introspect=False), "org.a11y.atspi.Accessible")
    registry = accessible("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root")
    until(registry.GetChildren, "no registered app")
    root, = registry.GetChildren()
    app = accessible(*root)
    until(app.GetChildren, "no accessible window")
    window, = app.GetChildren()
    assert sway(f"[pid={p.pid}]", "kill")[0]["success"]
    until(lambda: not visible(p) and not app.GetChildren(), "hidden window still accessible")
    try:
        accessible(*window).GetChildren()
    except dbus.DBusException as e:
        assert e.get_dbus_name() == "org.freedesktop.DBus.Error.UnknownObject", e
    else:
        raise AssertionError("hidden window still answers calls")
    activate(desktop_connection(p), {})
    until(lambda: visible(p) and app.GetChildren() == [window], "window was not restored")
    assert accessible(*window).GetChildren()
    quit_app()
    assert p.wait(timeout=15) == 0


def check_tools(p):
    import gi
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib
    Atspi.init()
    desktop = Atspi.get_desktop(0)

    def paths(node):
        if node is None:
            return
        value = (node.get_attributes() or {}).get("placeholder-text")
        if value:
            yield value
        for i in range(node.get_child_count()):
            yield from paths(node.get_child_at_index(i))

    def found():
        GLib.MainContext.default().iteration(False)
        for i in range(desktop.get_child_count()):
            root = desktop.get_child_at_index(i)
            if root.get_process_id() == p.pid:
                return {str(tools / "gh"), str(home / "glab")} <= set(paths(root))
        return False

    until(lambda: desktop.get_child_count() > 0, "no AT-SPI registration")
    (tools / "gh").unlink()
    (tools / "gh").symlink_to("/usr/bin/false")
    (tools / "glab").rename(home / "glab")
    keyboard("-M", "ctrl", "-k", "comma", "-m", "ctrl")
    until(found, "missing symlink or login-shell placeholder", 8)


def run():
    if case == "diagnostic":
        p = launch(WAYLAND_DISPLAY="missing")
        assert p.wait(15) == 2
        log = home / ".cache/mrow-blood/rune.log"
        assert log.exists() and "window" in log.read_text(), "missing launch diagnostic"
        first = log.read_text()
        assert launch(WAYLAND_DISPLAY="missing").wait(15) == 2
        assert log.read_text().startswith(first) and len(log.read_text()) > len(first)
        log.write_text("x" * 65537)
        assert launch(WAYLAND_DISPLAY="missing").wait(15) == 2
        assert log.stat().st_size < 65536 and "window" in log.read_text()
        return
    if case == "tools":
        shell = home / "login"
        shell.write_text('#!/bin/sh\n[ "$2" = "command -v glab" ] && echo "$HOME/glab"\n')
        shell.chmod(0o700)
        env["SHELL"] = str(shell)
    if case == "click":
        bus.request_name("org.freedesktop.portal.Desktop")
        env["FLATPAK_ID"] = name
    p = launch()
    until(lambda: visible(p), "main window never mapped")
    if case == "click":
        check_click(p)
        return
    if case == "reader":
        check_reader(p)
        return
    if case == "tools":
        check_tools(p)
        return
    if case == "disconnect":
        assert sway(f"[pid={p.pid}]", "kill")[0]["success"]
        until(lambda: not visible(p) and drafts.exists(), "main window didn't hide and save")
        assert p.poll() is None
        sp.run(["swaymsg", "-s", sock, "exit"], stdout=sp.DEVNULL)
        assert p.wait(timeout=15) == 2
        assert "window.display" in (home / ".cache/mrow-blood/rune.log").read_text()
        return
    target = desktop_connection(p)
    if case == "activate":
        keyboard("-k", "Escape")
        activate(target, {})
        until(lambda: "get_activation_token(" in trace.read_text(), "no token requested", 3)
        until(lambda: ".activate(" in trace.read_text(), "no activation sent", 3)
        return
    if case == "local":
        other = launch()
        until(lambda: visible(other) and visible(p), "local copies could not run together")
        assert not bus.name_has_owner(name)
        assert sway(f"[pid={p.pid}]", "kill")[0]["success"]
        until(lambda: not visible(p), "local copy didn't hide")
        activate(target, {})
        until(lambda: visible(p) and visible(other), "local copy couldn't reopen")
        return
    if case == "quit":
        until((home / "busy").exists, "forge stub never started")
        assert bus.name_has_owner(target)
        quit_app()
        start = time.monotonic()
        until(drafts.exists, "drafts not saved before slow forge finished", 4)
        until(lambda: not visible(p), "window still open during join", 4)
        until(lambda: not bus.name_has_owner(target), "desktop worker still connected during join", 4)
        print("seconds after observing the key until drafts, unmap and bus disconnect:", time.monotonic() - start)
        assert p.poll() is None, "expected worker to still be waiting"
        saved = drafts.stat().st_mtime_ns
        (home / "release").touch()
        assert p.wait(timeout=15) == 0
        assert drafts.stat().st_mtime_ns == saved, "late worker rewrote the saved drafts"
        return
    assert case in ("close", "handover")
    assert bus.name_has_owner(name) == (case == "handover")
    for token in ("", "second-launch-test", "startup-id-test"):
        drafts.unlink(missing_ok=True)
        assert sway(f"[pid={p.pid}]", "kill")[0]["success"]
        until(lambda: not visible(p), "window still mapped")
        until(drafts.exists, "drafts missing on close", 4)
        time.sleep(.5)
        assert p.poll() is None and bus.name_has_owner(target), "closing quit the app"
        start = trace.stat().st_size
        before = switches(p)
        time.sleep(5)
        after = switches(p)
        delta = {i: after[i] - before[i] for i in before.keys() & after.keys()}
        print("hidden voluntary switches/5s: main", delta[p.pid], "process", sum(delta.values()))
        assert "attach(" not in since(start), "painted while closed"
        if case == "handover":
            second = launch(XDG_ACTIVATION_TOKEN="" if token == "startup-id-test" else token,
                            DESKTOP_STARTUP_ID="startup-id-test" if token else "")
            assert second.wait(timeout=10) == 0
        else:
            key = "desktop-startup-id" if token == "startup-id-test" else "activation-token"
            activate(target, {key: token} if token else {})
        until(lambda: visible(p), "activation did not reopen first window")
        if token:
            check_token(token, start)
    quit_app()
    assert p.wait(timeout=15) == 0


try:
    run()
    print(case, "passed")
except Exception:
    print(trace.read_text(errors="replace")[-1100:], file=sys.stderr)
    raise
finally:
    (home / "release").touch()
    for child in children:
        if child.poll() is None:
            if case != "quit":
                child.terminate()
            try:
                child.wait(timeout=5)
            except sp.TimeoutExpired:
                child.kill()
                child.wait()
