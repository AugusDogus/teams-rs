#!/usr/bin/env python3
"""Move the pointer on an X display: `xwarp.py <display> <x> <y>`.

xdotool 4's mousemove leaves the pointer where it is on Xvfb, so the shot
scripts warp it with python-xlib instead.
"""
import sys

from Xlib import display

d = display.Display(sys.argv[1])
d.screen().root.warp_pointer(int(sys.argv[2]), int(sys.argv[3]))
d.sync()
