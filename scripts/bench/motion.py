"""Check synthetic video before and after each series, without retaining frames."""

import json
import os
import subprocess
from pathlib import Path
from time import perf_counter, sleep

from PIL import Image, ImageChops
from Xlib import X, display

assert os.environ["DISPLAY"] == ":87" and Path("/bench/meeting.link").is_file()
client = os.environ["CLIENT"]
root = display.Display().screen().root


def video():
    if client == "rs":
        assert b"frames converted and pushed" in Path("log").read_bytes()
        return (648, 295, 336, 206)
    expression = """[...document.querySelectorAll('video')].filter(v=>!v.paused && v.videoWidth===640 &&
        v.videoHeight===360 && v.clientWidth>400).map(v=>[v.clientWidth,v.clientHeight])"""
    result = subprocess.check_output(["/tools/agent-browser", "--session", "call", "eval", expression])
    ((width, height),) = json.loads(result)
    return (465, 370 + (113 if client == "web" else 0), width, height)


def frame():
    image = root.get_image(x, y, 336, 206, X.ZPixmap, 0xFFFFFFFF)
    return Image.frombytes("RGB", (336, 206), image.data, "raw", "BGRX").convert("L")


x, y, width, height = video()
previous = frame()
start = perf_counter()
changes = 0
while perf_counter() - start < 4.5:
    current = frame()
    if sum(ImageChops.difference(current, previous).histogram()[3:]) >= 80:
        changes += 1
        previous = current
    sleep(0.009)
assert changes >= 20, "No sustained motion in test pattern"
print(json.dumps({"changes": changes, "width": width, "height": height}))
