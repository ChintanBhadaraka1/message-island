"""Shows made-up notifications on the session bus, for the tests. Usage: notify.py <app> <sender> <text> [how many]"""
import sys
import dbus
import dbus.lowlevel

app, sender, text = sys.argv[1:4]
bus = dbus.SessionBus()
for i in range(int(sys.argv[4]) if len(sys.argv) > 4 else 1):
    name = "org.freedesktop.Notifications"
    call = dbus.lowlevel.MethodCallMessage(name, "/org/freedesktop/Notifications", name, "Notify")
    who = f"{sender} {i % 25}" if len(sys.argv) > 4 else sender
    actions, hints = dbus.Array([], signature="s"), dbus.Dictionary({}, signature="sv")
    call.append(app, dbus.UInt32(0), "", who, f"{text} {i}" if i else text, actions, hints, -1, signature="susssasa{sv}i")
    call.set_no_reply(True)
    bus.send_message(call)
bus.flush()
