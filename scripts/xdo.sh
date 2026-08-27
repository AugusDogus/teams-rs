#!/usr/bin/env bash
# Drive the running headless session (scripts/session.sh) with xdotool, using
# ABSOLUTE screen coordinates (gpui ignores window-relative synthetic events but
# honors absolute ones on Xvfb). The framebuffer is 1280x820; the window is
# centered (~92,30 offset for a 1100x760 window).
#
# Examples:
#   scripts/xdo.sh mousemove 200 308 click 1     # click a sidebar row
#   scripts/xdo.sh type 'hello world'            # type into the focused input
#   scripts/xdo.sh key Return                    # press Enter
#   scripts/xdo.sh key Escape
set -uo pipefail
DISPLAY=:99 xdotool "$@"
