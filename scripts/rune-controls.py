#!/usr/bin/env python3
"""Check the Rune control inventory against the desktop source. See controls.md."""

import argparse
from collections import Counter, defaultdict
from pathlib import Path
import re
import sys
import tomllib

APP = Path(__file__).resolve().parents[1] / "ui-rune"
GUIDE = APP / "docs/controls.md"

# Count registrations, not rendered instances. Include Kit handlers too, so
# adding a raw press beside an existing button still changes the inventory.
HOOKS = """
on_press on_any_press on_background_press on_double_press on_secondary_press
on_drag on_drop_files on_drop_hover on_hover_change on_pointer_move_local
on_magnify on_wheel on_key on_key_preview on_link on_link_secondary on_link_hover
on_selection_change on_input_change on_input_key on_input_paste on_field_menu
on_focus on_focus_within_change on_window_focus on_submit on_action on_select on_select_tx
on_pick on_toggle on_toggle_tx on_close on_submenu on_choose on_change on_edit on_cancel on_escape on_copy
focusable focus_selected focus_group focus_highlight press_on_return pointer_buttons
cursor interactive hover hover_group selectable scroll scroll_x scroll_xy
help help_when_truncated on_scroll_offset preserve_focus_on_press
on_visible_rows on_visible_rows_detail on_at_bottom virtual_rows
pressed checked label_with title_with
scroll_bar_styled window_drag window_resize modal modal_scope modal_tx
""".split()
# Include control constructors to flag substitutions with the same handlers.
CONTROLS = """
Button IconButton CopyButton Link ListRow SidebarRow Menu MenuItem PopupList
PopupItem TextInput TextArea Select Combobox RadioGroup SegmentedControl Slider
Switch SplitView Sidebar ScrollOverflow Field Collapsible ColorPicker DatePicker NumberField Dialog RadioItem
""".split()
CALL = re.compile(
    rf"\.\s*({'|'.join(HOOKS)})\s*\("
    rf"|\b({'|'.join(CONTROLS)})::(?:<\w+>::)?(?:new|options|from_el|from_el_with)\s*\("
    r'|\.role\(\s*"(button|option|radio|menuitem\w*|link|switch|checkbox|tab)"'
    r"|\b(text_input|text_area)\s*\("
    r"|\.(selected)\((?!\))"
    r"|rune_kit::(headless)::"
    r"|\b(on_key):\s*Some\("
    r"|\b(opens_on_press_down|acts_on_press_down)\("
)
FUNCTION = re.compile(r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)", re.M)


def sites():
    counts = defaultdict(Counter)
    for path in sorted((APP / "src").rglob("*.rs")):
        name = path.relative_to(APP / "src").with_suffix("").as_posix()
        source = re.sub(r"^\s*//.*$", "", path.read_text(), flags=re.M)
        # Inline unit tests drive methods such as Smooth::on_wheel directly.
        source = re.sub(r"^#\[cfg\(test\)\]\s*mod \w+ \{.*?^\}", "", source, flags=re.M | re.S)
        chunks = FUNCTION.split(source)
        for function, body in zip(["module", *chunks[1::2]], chunks[::2], strict=True):
            for call in CALL.finditer(body):
                counts[f"{name}::{function}"][call[call.lastindex]] += 1
    return {
        site: " ".join(hook if n == 1 else f"{hook}×{n}" for hook, n in sorted(hooks.items()))
        for site, hooks in counts.items()
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", action="store_true", help="print all detected sites")
    args = parser.parse_args()
    actual = sites()
    total = len(actual)
    if args.list:
        for site, hooks in actual.items():
            print(f"| `{site}` | {hooks} | |")
        return 0

    guide = GUIDE.read_text()
    pin = tomllib.loads((APP / "Cargo.toml").read_text())["dependencies"]["rune-kit"]["rev"]
    problems = []
    if f"Reviewed at `{pin}`" not in guide:
        problems.append(f"Review Kit changes through {pin} and update the inventory.")
    for line in guide.splitlines():
        if not line.startswith("| `"):
            continue
        cells = line.strip("|").split("|", 2)
        if len(cells) != 3:
            problems.append(f"Malformed inventory row: {line}")
            continue
        site, hooks, decision = (cell.strip() for cell in cells)
        site = site.strip("`")
        current = actual.pop(site, None)
        if current is None:
            problems.append(f"Removed or duplicate site: {site}")
        elif current != hooks or not decision:
            problems.append(f"Review {site}: {current}")
    problems.extend(f"New site {site}: {hooks}" for site, hooks in actual.items())
    if problems:
        print("Update ui-rune/docs/controls.md after reviewing these changes:", *problems, sep="\n", file=sys.stderr)
        return 1
    print(f"Rune Kit {pin[:7]} control inventory matches {total} source sites.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
