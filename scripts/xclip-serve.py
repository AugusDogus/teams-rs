#!/usr/bin/env python3
"""Own the X CLIPBOARD selection on DISPLAY and serve one PNG as image/png
(and TARGETS) until killed: a stand-in for xclip on the headless display,
so a headless composer can be given a picture with ctrl+v. Needs
python-xlib. Launch via the harness run_in_background; it exits when the
display goes away."""
import sys
from Xlib import X, Xatom, display
from Xlib.protocol import event as xevent

png = open(sys.argv[1], "rb").read()
d = display.Display()
w = d.screen().root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
CLIPBOARD = d.intern_atom("CLIPBOARD")
TARGETS = d.intern_atom("TARGETS")
IMAGE_PNG = d.intern_atom("image/png")
w.set_selection_owner(CLIPBOARD, X.CurrentTime)
d.flush()
print("owning CLIPBOARD", flush=True)
while True:
    e = d.next_event()
    if e.type != X.SelectionRequest:
        continue
    prop = e.property if e.property != X.NONE else e.target
    if e.target == TARGETS:
        e.requestor.change_property(prop, Xatom.ATOM, 32, [TARGETS, IMAGE_PNG])
    elif e.target == IMAGE_PNG:
        e.requestor.change_property(prop, IMAGE_PNG, 8, png[:16384])
        for i in range(16384, len(png), 16384):
            e.requestor.change_property(prop, IMAGE_PNG, 8, png[i : i + 16384], mode=X.PropModeAppend)
    else:
        prop = X.NONE
    e.requestor.send_event(
        xevent.SelectionNotify(time=e.time, requestor=e.requestor, selection=e.selection, target=e.target, property=prop),
        0,
        0,
    )
    d.flush()
