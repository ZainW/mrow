# desktop

What Mrow asks of the desktop around it: notifications, a folder from its own dialog, light or dark,
reduced motion, the caret's blink, one running copy and the count on its icon. On Linux that's D-Bus, through [`dbus`](../dbus/README.md),
and the rest of this page is about that. On macOS it's AppKit: `Desk.Native` in `mac.blood`, over
`pkg/ui/mac/desk_mac.m`, with the menu bar and Quit besides. It has no thread, no `Station` and no
`Brain`; the window's thread calls it and `Desk.events()` takes what has happened.

```blood
let station = desktop.Station.open(desktop.App { id: "com.example.app", name: "Example" })?
if !station.claim(true) { station.close(); return 0 }   // another copy runs, and was told to come forward
let line = station.line()?
defer line.release()
provide { desktop.Desk.Live(line), MyNudge(window) } {
    scope {
        let bus = fork { line.serve() }
        run_the_window()                            // Desk.post, Desk.badge, Desk.events
        line.quit()
        bus.join_ok()
    }
}
```

- `Desk` is what the window uses. Nothing on it waits: orders go into a queue, and `Desk.events()`
  takes what has happened. `Desk.Scripted` is for tests, and `Desk.Off` for a window without a desktop.
- `Nudge` is what the app implements to wake its window from another thread.
- `Station` is the connection, `Line` the queues between the two threads. `Line.serve` sleeps on the
  socket and a waker. Inside a scope std wakes it once a second to look for a cancellation it might
  have missed; it looks at nothing else then.
- `Brain` decides everything, without a socket or a clock. It outlives connections.

| When | What happens |
|---|---|
| No bus | One copy by a lock in `XDG_RUNTIME_DIR`. No notifications. The bus is tried again after 2 s, then later each time, up to a minute |
| A bus that doesn't answer | The window opens after 1.5 s at most, as the first copy |
| No notification server | A note waits 3 s for one, then it's dropped |
| The server restarts | The next note goes to the new one. A click on an old one does not count |
| A sandbox | Notifications go through the portal |
| A folder is asked for | The portal's dialog opens, and `Event.Picked` says how it ended. Everything else goes on meanwhile |
| No portal, one that fails or goes away, or an answer that isn't a folder | The choice is `Failed`, which isn't `Cancelled` |
| Quit | An open dialog is closed, the count cleared and the name given back. The thread ends within a second, whatever the bus does |

`live_tests.blood` runs all of it over a `dbus-daemon` of its own, with the test as the server and the
portal. `line_model_tests.blood` checks every order of the two threads' steps.
