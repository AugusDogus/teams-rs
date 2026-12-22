"""Time a switch or warm launch to a verified test conversation on Xwayland."""

import json
import subprocess
import sys
from pathlib import Path
from time import perf_counter, sleep

from input import button, client, clock, crop, d, delta, ink, move, native, root, top
from PIL import Image
from Xlib import X, error
from Xlib.ext import xtest

row = (127, 232, 28, 20) if native else (131, top + 412, 30, 20)
peer = (156, 242) if native else (149, top + 422)
personal = (169, 104) if native else (181, top + 318)
body = (488, 217, 170, 22) if native else (472, top + 683, 175, 27)
prompt = (471, 702, 90, 19) if native else (481, top + 761, 96, 23)
chat = (20, 182 + top, 24, 24)


def verify_targets():
    if native:
        image = crop((0, 0, 327, 820)).resize((981, 2460))
        output = subprocess.check_output(
            ["tesseract", "stdin", "stdout", "--psm", "6", "tsv"],
            input=b"P5\n981 2460\n255\n" + image.tobytes(),
            stderr=subprocess.DEVNULL,
        )
        words = [line.split("\t") for line in output.decode().lower().splitlines() if line.startswith("5\t")]
        for name, (_, y) in (("ask", peer), ("coderabbit", personal)):
            assert any(word[-1] == name and abs(int(word[7]) / 3 - y) < 12 for word in words)
    else:
        script = """[["ask",422],["coderabbit",318]].every(([name,y]) => {
          const item = document.elementFromPoint(150,y)?.closest("[role=treeitem]");
          return item?.innerText.trim().toLowerCase().startsWith(name) && item.offsetHeight===32;
        })"""
        result = subprocess.check_output(["/tools/agent-browser", "--session", "coderabbit", "eval", script])
        assert json.loads(result) is True


def reference():
    verify_targets()
    move(*personal)
    button()
    move(1000, 500)
    sleep(0.8)
    assert ink(crop(row)) > 60
    crop(row).save("inactive-peer.png")
    move(*peer)
    button()
    sleep(3)
    move(1000, 500)
    sleep(0.5)
    for name, rect in (("peer", row), ("body", body), ("prompt", prompt)):
        image = crop(rect)
        assert ink(image) > (60 if name == "peer" else 120)
        image.save(name + ".png")


def matches(rect, ref):
    return delta(crop(rect), ref, 40) < ink(ref) * 0.2


def switch():
    ref = Image.open("body.png")

    def ready():
        return matches(body, ref)

    assert ready()
    samples = []
    for i in range(17):
        move(*personal)
        button()
        sleep(0.68)
        for _ in range(46):
            if not ready():
                break
            sleep(0.05)
        assert not ready()
        move(*peer)
        t = clock(button, ready)
        sleep(0.5)
        assert ready()
        if i >= 2:
            samples.append(t)
    return samples


def windows():
    for w in root.query_tree().children:
        try:
            g = w.get_geometry()
            if g.width > 620 and g.height > 490 and w.get_attributes().map_state == X.IsViewable:
                yield w
        except (error.BadDrawable, error.BadWindow):
            # Electron can retire a helper between query_tree and get_geometry.
            continue


def click(x, y):
    xtest.fake_input(d, X.MotionNotify, x=x - 3, y=y)
    xtest.fake_input(d, X.MotionNotify, x=x, y=y)
    button()
    xtest.fake_input(d, X.MotionNotify, x=1000, y=500)
    d.flush()


def tabs():
    if native:
        return

    # Sample the unselected Chat icon. Its vertical position depends on
    # whether the web client's banner is visible at startup.
    def evaluate(script):
        return json.loads(subprocess.check_output(["/tools/agent-browser", "--session", "coderabbit", "eval", script]))

    def activate(name):
        assert evaluate(f"""(()=>{{const b=document.querySelector('button[aria-label="{name}"]');
            if(!b)return false; b.click(); return true}})()""")
        sleep(2)

    activate("Calendar")
    y = evaluate("""(()=>{const b=document.querySelector('button[aria-label="Chat"]');
        return b.getAttribute("aria-pressed")==="false" ? b.getBoundingClientRect().y : -1})()""")
    assert y in (136, 172)
    icon = crop((20, top + y + 10, 24, 24))
    assert ink(icon) > 80
    icon.save("inactive-chat.png")
    activate("Chat")


def launch():
    cmd = {"web": "chrome", "tfl": "teams-for-linux", "rs": "teams"}[client]
    subprocess.run(["pkill", "-TERM", "-P", Path("client.pid").read_text().strip(), "-x", cmd], check=True)
    for _ in range(120):
        sleep(0.05)
        if not list(windows()):
            break
    sleep(1)
    assert not list(windows())
    labels = (Image.open("inactive-peer.png"), Image.open("peer.png"))
    message = Image.open("body.png")
    box = Image.open("prompt.png")
    if not native:
        tab = Image.open("inactive-chat.png")
    move(1000, 500)
    d.sync()
    start = perf_counter()
    proc = subprocess.Popen(
        ["bash", "/scripts/launch.sh"],
        start_new_session=True,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )

    def ms():
        return round(1000 * (perf_counter() - start), 2)

    def check():
        if proc.poll() is not None or ms() > 40000:
            sys.exit("App did not reach the reference view")
        sleep(0.01)

    while not (wins := list(windows())):
        check()
    window = wins[0]
    window.configure(x=0, y=0, width=1280, height=820 + top)
    window.set_input_focus(X.RevertToParent, X.CurrentTime)
    d.sync()
    offsets = (0,) if native else (0, -36)
    clicks = []
    while True:
        offset = next((k for k in offsets if any(matches((row[0], row[1] + k, *row[2:]), ref) for ref in labels)), None)
        if offset is not None:
            break
        if not native and (not clicks or ms() - clicks[-1] > 125):
            for k in offsets:
                if matches((chat[0], chat[1] + k, *chat[2:]), tab):
                    clicks.append(ms())
                    click(34, 194 + top + k)
                    break
        check()
    sidebar = ms()
    if not matches(body, message):
        click(peer[0], peer[1] + offset)
    while not (matches(body, message) and matches(prompt, box)):
        check()
    ready = ms()
    sleep(0.4)
    assert matches(body, message) and matches(prompt, box)
    return {"ready_ms": ready, "sidebar_ms": sidebar, "chat_clicks_ms": clicks}


if __name__ == "__main__":
    print(json.dumps({"reference": reference, "switch": switch, "launch": launch, "tabs": tabs}[sys.argv[1]]()))
