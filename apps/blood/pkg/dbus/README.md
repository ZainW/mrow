# dbus

A D-Bus client in Blood: addresses, the `EXTERNAL` login, every type of the wire format in both byte
orders, calls with timeouts, signals, and answering calls. Its only C call is libc's `connect`, for
abstract sockets.

| File | What | Needs |
|---|---|---|
| `signature`, `value`, `wire`, `message`, `names`, `rule`, `address` | the format, as values | nothing |
| `client` | one connection as a state machine: bytes and the time go in, bytes and `Event`s come out | nothing |
| `link` | the socket under it, and the one wait a thread needs | `Poll`, `Net`, `Clock`, `Dial` |

```blood
let link = dbus.Link.open()?
let .Some(fd) = dbus.Dial.dial(dbus.session()) else { return }
link.attach(move fd)?
let c = dbus.Client.new(std.os.current_euid() ?? 0, std.sys.Clock.now(), 5_000_000_000, 4_194_304)
let id = c.call(dbus.bus().call("ListNames"), std.sys.Clock.now(), 1_000_000_000)?
loop {
    link.turn(mut c, .None)?
    for e in c.events() { if e is .Answered { id: got, answer: .Reply(m) } && got == id { return m.values()? } }
}
```

- **Every call ends once**, as a `Reply`, an `Error`, `Timeout` or `Lost`. A reply counts only from
  whoever was asked. `client_model_tests.blood` checks that over every order of events, and runs the
  same steps against `Client`.
- **Names and match rules** are plain calls on `dbus.bus()` (`RequestName`, `AddMatch`).
  `Rule.text` writes a rule for `AddMatch`; matching received signals is the caller's.
- **What a peer sends can't trap, hang or fill memory.** Lengths are checked before anything is
  kept: 128 MiB a message (the caller sets less), 64 MiB an array, 64 levels, and a cap on the values
  a body unpacks to. A body stays bytes until `Message.values()`.
- **Left out**: passing file descriptors (never negotiated), introspection, and buses that aren't
  Unix sockets.

`Dial` is the service that reaches a bus. `Dial.Live` needs `dbus.Kernel` for abstract sockets,
which std's `connect` doesn't take. Tests that talk to a real `dbus-daemon` start one of their own.
