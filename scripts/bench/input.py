"""XTest input and pixel checks on the private Xwayland display only."""

import json
import os
import subprocess
import sys
from difflib import SequenceMatcher
from pathlib import Path
from time import perf_counter, sleep

from PIL import Image, ImageChops
from Xlib import XK, X, display
from Xlib.ext import xtest

if os.getenv("DISPLAY") != ":87" or not Path("/bench/group").is_file() or not __debug__:
    sys.exit("Expected the isolated test display and verified chat")
d = display.Display()
root = d.screen().root
client = os.environ["CLIENT"]
native = client == "rs"
top = {"rs": 0, "tfl": 0, "web": 113}[client]
pane = (424, 565 + top, 580, 100)


def crop(rect):
    x, y, w, h = rect
    image = root.get_image(x, y, w, h, X.ZPixmap, 0xFFFFFFFF)
    return Image.frombytes("RGB", (w, h), image.data, "raw", "BGRX").convert("L")


def ink(image):
    return sum(image.histogram()[:185])


def delta(a, b, threshold=45):
    return sum(ImageChops.difference(a, b).histogram()[threshold:])


def move(x, y):
    xtest.fake_input(d, X.MotionNotify, x=x - 4, y=y)
    xtest.fake_input(d, X.MotionNotify, x=x, y=y)
    d.sync()
    sleep(0.1)


def button(code=1):
    xtest.fake_input(d, X.ButtonPress, code)
    xtest.fake_input(d, X.ButtonRelease, code)
    d.flush()


def key(name):
    code = d.keysym_to_keycode(XK.string_to_keysym(name))
    assert code > 0
    xtest.fake_input(d, X.KeyPress, code)
    xtest.fake_input(d, X.KeyRelease, code)
    d.flush()


def clock(action, ready):
    start = perf_counter()
    action()
    while not ready():
        if perf_counter() - start > 2:
            sys.exit("Expected pixels did not appear within 2 seconds")
        sleep(0.001)
    return round((perf_counter() - start) * 1000, 2)


def check():
    header = crop((390, 0, 600, 66)).resize((1800, 198))
    seen = (
        subprocess.check_output(
            ["tesseract", "stdin", "stdout", "--psm", "6"],
            input=b"P5\n1800 198\n255\n" + header.tobytes(),
            stderr=subprocess.DEVNULL,
        )
        .lower()
        .strip()
    )
    group = Path("group").read_bytes()
    # An observer without a cache may show the thread ID as its heading.
    assert native and (b"call harness" == seen or SequenceMatcher(None, seen, group.lower()).ratio() > 0.8)
    assert any(
        group in line and b"loaded" in line and b"messages" in line for line in Path("log").read_bytes().splitlines()
    )
    assert ink(crop(pane)) > 500


def typing():
    cy = 713 if native else 772 + top
    area = (478 if native else 488, cy - 11, 8, 22)
    move(520, cy)
    button()
    sleep(0.4)
    assert ink(crop(area)) >= 15
    key("m")
    sleep(0.4)
    samples = []
    try:
        for i in range(17):
            sleep(0.28)
            assert ink(crop(area)) <= 2
            try:
                t = clock(lambda: key("w"), lambda: ink(crop(area)) >= 15)
                if i >= 2:
                    samples.append(t)
            finally:
                sleep(0.13)
                key("BackSpace")
            sleep(0.12)
            assert ink(crop(area)) <= 2
    finally:
        key("BackSpace")
    sleep(0.35)
    assert ink(crop(area)) >= 15
    return samples


def bottom():
    move(880, 340 + top)
    button(5)
    sleep(0.6)
    baseline = crop(pane)
    assert ink(baseline) > 500
    return baseline


def wheel():
    start = bottom()
    samples = []
    for i in range(17):
        sleep(0.12)
        assert delta(start, crop(pane)) < 60
        t = clock(lambda: button(4), lambda: delta(start, crop(pane)) >= 300)
        sleep(0.49)
        assert delta(start, crop(pane)) >= 300
        button(5)
        sleep(0.57)
        assert delta(start, crop(pane)) < 60
        if i >= 2:
            samples.append(t)
    return samples


def bursts():
    baseline = bottom()
    samples = []
    for i in range(26):
        prev = crop(pane)
        assert delta(baseline, prev) < 60
        start = perf_counter()
        events, updates = [], []
        while (elapsed := perf_counter() - start) < 0.3:
            if len(events) < 6 and elapsed >= 0.05 * len(events):
                events.append(round(1000 * elapsed, 2))
                button(4 if len(events) <= 3 else 5)
            cur = crop(pane)
            if delta(prev, cur) >= 300:
                updates.append(round(1000 * (perf_counter() - start), 2))
                prev = cur
            sleep(0.001)
        assert len(events) == 6 and any(0 < t < 150 for t in updates)
        if i >= 2:
            samples.append({"input_ms": events, "update_ms": updates})
        sleep(0.48)
        button(5)
        sleep(0.4)
    assert delta(baseline, crop(pane)) < 60
    return samples


def scrolling():
    baseline = bottom()
    start = perf_counter()
    peak = 0
    for i in range(150):
        origin = start + i
        sleep(max(0, origin - perf_counter()))
        assert delta(baseline, crop(pane)) < 60
        for j in range(7):
            tick = origin + (0.52 if j == 6 else 0.05 * j)
            sleep(max(0, tick - perf_counter()))
            peak = max(peak, perf_counter() - tick)
            button(4 if j < 3 else 5)
            if j == 2:
                sleep(max(0, origin + 0.14 - perf_counter()))
                assert delta(baseline, crop(pane)) >= 300
        sleep(max(0, origin + 0.86 - perf_counter()))
        assert delta(baseline, crop(pane)) < 60
        if i == 1:
            Path("moving").touch()
        if Path("end-input").exists():
            assert peak < 0.025
            return {"bursts": i + 1, "max_lateness_ms": round(peak * 1000, 2)}
    sys.exit("Scroll sampling did not stop in time")


if __name__ == "__main__":
    action = {"check": check, "typing": typing, "wheel": wheel, "bursts": bursts, "scrolling": scrolling}
    print(json.dumps(action[sys.argv[1]]()))
