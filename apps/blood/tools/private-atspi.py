"""Run with env -i PATH=/usr/bin python3 tools/private-atspi.py SCRATCH COMMAND ..."""

import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

if set(os.environ) - {"PATH", "LC_CTYPE"} or os.environ["PATH"] != "/usr/bin":
    sys.exit("start with env -i PATH=/usr/bin")

children = []


def spawn(*args, **kw):
    child = sp.Popen(args, **kw)
    children.append(child)
    return child


def bus(name):
    config = Path(home, name + ".conf")
    config.write_text(f"""<busconfig><type>session</type><listen>unix:path={home}/{name}</listen>
      <auth>EXTERNAL</auth><policy context="default"><allow user="*"/><allow own="*"/>
      <allow send_destination="*" eavesdrop="true"/><allow receive_sender="*" eavesdrop="true"/>
      </policy></busconfig>""")
    daemon = spawn("dbus-daemon", "--config-file", config, "--nofork", "--print-address", stdout=sp.PIPE)
    address = daemon.stdout.readline().decode().strip()
    assert address.startswith(f"unix:path={home}/{name},")
    return address


def run():
    os.environ.update(HOME=home, XDG_RUNTIME_DIR=home, XDG_CONFIG_HOME=home,
                      WLR_BACKENDS="headless", WLR_RENDERER="gles2", WLR_RENDER_DRM_DEVICE="/dev/dri/renderD128", WLR_LIBINPUT_NO_DEVICES="1",
                      DBUS_SYSTEM_BUS_ADDRESS=f"unix:path={home}/disabled",
                      DBUS_SESSION_BUS_ADDRESS=bus("session"), AT_SPI_BUS_ADDRESS=bus("reader"))
    conf = Path(home, "sway.conf")
    conf.write_text("xwayland disable\noutput * mode 1600x2400\ndefault_border none\n")
    sway = spawn("sway", "-c", conf, stderr=sp.DEVNULL)
    for _ in range(200):
        sockets = [p for p in Path(home).glob("wayland-*") if p.is_socket()]
        if sockets:
            break
        assert sway.poll() is None
        time.sleep(.02)
    os.environ["WAYLAND_DISPLAY"] = sockets[0].name
    import dbus
    import dbus.service
    from dbus.mainloop.glib import DBusGMainLoop
    from gi.repository import GLib
    DBusGMainLoop(set_as_default=True)
    session = dbus.bus.BusConnection(os.environ["DBUS_SESSION_BUS_ADDRESS"])
    reader = dbus.bus.BusConnection(os.environ["AT_SPI_BUS_ADDRESS"])
    props = "org.freedesktop.DBus.Properties"

    class Status(dbus.service.Object):
        enabled = "idle" not in sys.argv

        @dbus.service.method(props, in_signature="ss", out_signature="v")
        def Get(self, iface, key):
            return dbus.Boolean(key in ("IsEnabled", "ScreenReaderEnabled") and self.enabled)

        @dbus.service.signal(props, signature="sa{sv}as")
        def PropertiesChanged(self, interface, changes, invalidated):
            pass

        @dbus.service.method("test.Reader", in_signature="b")
        def Enable(self, enabled):
            self.enabled = bool(enabled)
            self.PropertiesChanged("org.a11y.Status", {"IsEnabled": enabled}, [])

        @dbus.service.method("org.a11y.Bus", out_signature="s")
        def GetAddress(self):
            return os.environ["AT_SPI_BUS_ADDRESS"]

    status = Status(dbus.service.BusName("org.a11y.Bus", session), "/org/a11y/bus")
    registry = spawn("/usr/lib/at-spi2-registryd")
    loop = GLib.MainLoop()

    def start():
        if not reader.name_has_owner("org.a11y.atspi.Registry"):
            if registry.poll() is not None:
                loop.quit()
            return True
        command = spawn(*sys.argv[2:])
        GLib.child_watch_add(command.pid, lambda pid, status: (
            setattr(command, "returncode", os.waitstatus_to_exitcode(status)), loop.quit()))
        return False

    GLib.timeout_add(25, start)
    loop.run()
    assert len(children) == 5
    return children[-1].returncode


with tempfile.TemporaryDirectory(dir=sys.argv[1], prefix="b") as home:
    try:
        sys.exit(run())
    finally:
        for child in reversed(children):
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(2)
                except sp.TimeoutExpired:
                    child.kill()
                    child.wait()
