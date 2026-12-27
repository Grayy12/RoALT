import json
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2

URL, LABEL = sys.argv[1], sys.argv[2]
LIMIT_S = 8
ICONS = """JSON.stringify([...document.querySelectorAll('.island [data-tip], .island [popovertarget], [popovertarget]')]
  .filter((e) => e.offsetWidth).map((e) => { const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }))"""
OPEN = "document.querySelectorAll(':popover-open').length"

BEFORE_LOAD = """const start = document.startViewTransition?.bind(document);
if (start) document.startViewTransition = (...change) => { console.log("view transition starts"); return start(...change); };"""
if os.environ.get("ROALT_WITHOUT_GPU"):
    BEFORE_LOAD += "window.__ROALT_WITHOUT_GPU = true; window.__ROALT_VIEW_TRANSITIONS = false;"

window = Gtk.Window(default_width=1100, default_height=760)
page = WebKit2.WebView()
page.get_settings().set_enable_write_console_messages_to_stdout(True)
page.connect("web-process-terminated", lambda _, why: result(f"page process ended: {why.value_nick}"))
window.connect("destroy", lambda _: result("window closed"))
page.get_user_content_manager().add_script(
    WebKit2.UserScript(BEFORE_LOAD, WebKit2.UserContentInjectedFrames.TOP_FRAME, WebKit2.UserScriptInjectionTime.START, None, None)
)
window.add(page)
window.show_all()


def spin(seconds):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        time.sleep(0.005)


def ask(script):
    answer = []

    def done(view, result):
        try:
            answer.append(view.evaluate_javascript_finish(result).to_string())
        except GLib.Error as error:
            answer.append(f"error: {error.message}")

    asked = time.monotonic()
    page.evaluate_javascript(script, -1, None, None, None, done)
    while not answer and time.monotonic() - asked < LIMIT_S:
        Gtk.main_iteration_do(False)
        time.sleep(0.002)
    return (answer or [None])[0], time.monotonic() - asked


def result(verdict, **details):
    version = f"{WebKit2.get_major_version()}.{WebKit2.get_minor_version()}.{WebKit2.get_micro_version()}"
    print(f"::notice::{LABEL}, WebKitGTK {version}: {verdict} {json.dumps(details)}", flush=True)
    os._exit(0 if verdict == "answers" else 1)


page.load_uri(URL)
for _ in range(60):
    spin(1)
    icons = json.loads(ask(ICONS)[0] or "[]")
    if len(icons) > 4:
        break
else:
    result("never loaded")
spin(4)

slowest, most_open = 0, 0
for around in range(3):
    icons = json.loads(ask(ICONS)[0] or "[]")
    for n, (x, y) in enumerate(icons):
        press = ["click", "1"] if around else []
        subprocess.Popen(["xdotool", "mousemove", str(round(x)), str(round(y)), *press])
        spin(0.7)
        opened, took = ask(OPEN)
        slowest = max(slowest, took)
        if opened is None:
            result("STOPPED ANSWERING", round=around, icon=n, at=[x, y])
        most_open = max(most_open, int(float(opened)) if opened[0].isdigit() else 0)
result("answers", slowest_s=round(slowest, 2), popovers_open=most_open)
