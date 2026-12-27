import os
import signal
import subprocess
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2

STUCK_BY, INPUT = sys.argv[1], sys.argv[2]
WATCH_S = 25

started = time.monotonic()
window = Gtk.Window(default_width=1000, default_height=700)
page = WebKit2.WebView()
window.add(page)
window.show_all()
page.load_html("<body style='height:100vh'><button>Press</button><input autofocus></body>", "http://localhost/")


def say(text):
    print(f"::notice::{STUCK_BY}, {INPUT}: {text}", flush=True)


def spin(seconds):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        time.sleep(0.005)


def children():
    rows = subprocess.run(["ps", "-eo", "pid,ppid,stat,comm"], capture_output=True, text=True).stdout.splitlines()
    mine = [row.split() for row in rows if "WebKit" in row]
    return [(int(pid), stat, name) for pid, parent, stat, name in mine if int(parent) == os.getpid() or name.startswith("WebKitWeb")]


spin(4)
say(f"WebKitGTK {WebKit2.get_major_version()}.{WebKit2.get_minor_version()}.{WebKit2.get_micro_version()} {children()}")
stuck_at = time.monotonic()
page.connect("notify::is-web-process-responsive", lambda *_: say(f"responsive={page.get_is_web_process_responsive()} after {time.monotonic() - stuck_at:.1f} s"))
if STUCK_BY == "stopped":
    for pid, _, name in children():
        if name.startswith("WebKitWeb"):
            os.kill(pid, signal.SIGSTOP)
else:
    page.evaluate_javascript("for (;;) {}", -1, None, None, None, None)

beats = []
page.evaluate_javascript("1", -1, None, None, None, lambda *_: beats.append(time.monotonic() - stuck_at))
while time.monotonic() - stuck_at < WATCH_S:
    if INPUT != "none":
        press = ["click", "1"] if INPUT == "click" else []
        subprocess.Popen(["xdotool", "mousemove", str(200 + int(time.monotonic() * 37) % 300), "300", *press])
    spin(1)
say(f"heartbeat answered: {beats}; terminating")
ended = []
page.connect("web-process-terminated", lambda _, why: ended.append(why.value_nick))
page.terminate_web_process()
spin(1)
page.reload()
spin(3)
page.evaluate_javascript("1+1", -1, None, None, None, lambda view, result: say(f"after the reload: {view.evaluate_javascript_finish(result).to_string()}, ended {ended}"))
spin(3)
os._exit(0)
