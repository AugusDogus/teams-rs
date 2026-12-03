#!/bin/sh
# Check out the pinned gpui-component revision into vendor/gpui-component and
# apply the local patches on top. `Cargo.toml`'s `[patch]` section points the
# gpui-component crates at that tree, so this must run before the first build
# and again whenever the pinned revision or patches/ change (like
# vendor-zed.sh, which this mirrors). Already-applied patches are left alone.
#
# Patches:
#   gpui-component-inline-flow-text-style.patch
#                                An inline flow (a paragraph with pictures in
#                                it, our inline emoji) measured its wrapping
#                                with the window's default text style: the
#                                measure closure runs at layout time, outside
#                                the element's style scope, so lines wrapped
#                                for 16 px text while being drawn at 14 px,
#                                short and ragged, with an outsized gap at
#                                each picture (see inline-flow-captured-style
#                                for the fix). Its lines are filled
#                                from words, spaces and pictures measured as
#                                shaped (the text system's wrapper estimates
#                                every character with the paragraph's font,
#                                so bold runs came out narrow and a line was
#                                given more than fit, its end clipped).
#   gpui-component-html-line-break.patch
#                                A `<br>` inside a paragraph fell into the
#                                inline parser's default arm, which merges
#                                an element's children: none, so the break
#                                vanished and a multi-line message ran
#                                together. It is a newline in the paragraph
#                                text, as a markdown hard break is, marked
#                                as one on its inline node. A block closes
#                                as a browser closes it: trailing whitespace
#                                is dropped, a `<br>` right before the end
#                                adds no line, and a block of nothing but
#                                breaks is one line; whitespace-only text
#                                between blocks (the official client's
#                                newlines between `<p>`s) had been a
#                                paragraph of its own, a stray gap. A list
#                                item's child of pictures alone (an emoji
#                                after its text) counts as content; it had
#                                been dropped for having no text.
#   gpui-component-mention-links.patch
#                                Links whose href starts with `mention:` (a
#                                person's name in a message) take the link
#                                colour but no underline.
#   gpui-component-mention-tone.patch
#                                A `mention:` link is drawn in the theme's
#                                `link_hover` colour, so the app can set a
#                                link in the text's colour (underlined) and
#                                a mention in the link tone, with no fill.
#   gpui-component-link-under-pointer.patch
#                                text::link_under_pointer(): the link the
#                                pointer is over (with its text element's
#                                bounds), for a host's context menu on it.
#   gpui-component-selection-survives-unmount.patch
#                                A window selection outlives the unmounting
#                                of the text it began or ends in: a virtual
#                                list scrolling a participant out no longer
#                                drops it from the selection registry (it is
#                                kept, out of hit testing, with its bounds
#                                pushed far out on the side it left), and
#                                text::with_document_order_base() lets a host
#                                order a list's items by index rather than
#                                by paint order, which is renewed each frame.
#   gpui-component-inline-images.patch
#                                `text::InlineImages`, a global of pictures
#                                an app has ready by address: an inline
#                                image whose address is listed is drawn
#                                from it, not loaded. The app lists each
#                                emoji's animation (frames cut from the
#                                CDN's sprite sheet, alpha kept) under its
#                                still picture's address, so emoji in a
#                                message's words move.
#   gpui-component-notification-image.patch
#                                Follows the vendored gpui's notification
#                                image field (zed-notification-with-image):
#                                its own notification carries none.
#   gpui-component-effect-layers-compat.patch
#                                Builds against the vendored gpui with
#                                zed-effect-layers.patch: PaintQuad's
#                                corner_shapes and LinearColorStop's hint.
#   gpui-component-spanning-copy-text.patch
#                                A selection participant can carry a
#                                spanning copy text: what it contributes to
#                                a copy of a selection that spans other
#                                participants too, in place of its selected
#                                text (a structured form of itself, as alt
#                                text stands in for a picture); TextView
#                                takes one with spanning_copy_text(). Also
#                                text::document_order_base() and
#                                text::selection_document_order(), so a
#                                host's own participants sort among the
#                                views around them.
#   gpui-component-text-styler-inlays.patch
#                                An input outside code-editor mode takes a
#                                TextStyler (set_text_styler): style runs
#                                for its bytes, read at every paint, and
#                                inlays, text drawn before a buffer byte
#                                but not in the buffer (a markup composer's
#                                markers while the caret is on the span).
#                                The wrap map follows the display text
#                                (DisplayMap::replace_text rewraps it) and
#                                the caret, selection, IME range and mouse
#                                hits map between buffer and display bytes.
#                                Overlays: ranges the styler names get an
#                                element of the host's drawn over their
#                                characters' box (an emoji's picture, a
#                                mention's chip), one box per wrapped row
#                                with the piece of the range it holds; a
#                                clear highlight colour draws its run
#                                clear (a highlight blends over the text's
#                                colour, so clear had changed nothing).
#   gpui-component-blockquote-style.patch
#                                TextViewStyle::blockquote: a style
#                                refinement over a blockquote's default
#                                (muted text, the theme's secondary bar).
#   gpui-component-inline-flow-captured-style.patch
#                                The inline flow measures with its own text
#                                style, captured before layout: the measure
#                                closure runs outside the element's style
#                                scope, where the window default (16 px)
#                                stands in, so a paragraph with an emoji
#                                broke its lines short and set the picture
#                                past the drawn text by the difference.
#   gpui-component-list-style.patch
#                                TextViewStyle::list: a style refinement
#                                for a list outside any other list (its
#                                indent, the space above and below it); a
#                                margin against the document's or a
#                                quote's own edge is dropped.
#                                A list's markers stand in a gutter its
#                                items' text hangs from: numbers set
#                                against the gutter's far edge (as wide as
#                                the list's longest), bullets drawn (disc,
#                                ring, square by depth) in the text's
#                                colour, a nested list's under its item's
#                                text. They had been characters ahead of
#                                the text: bullets from the font, small and
#                                each its own width, and a tenth item's
#                                text a digit further in than the ninth's.
#                                An item's text asks for its own width, so
#                                a box that fits its contents (a bubble)
#                                fits a list's lines.
#   gpui-component-inline-code-font.patch
#                                Inline code is drawn in the theme's code
#                                font, as a code block is: its highlight
#                                carries a mark (a fade of nothing) that
#                                the text's runs are built from, where it
#                                had only a colour and a ground.
#   gpui-component-table-edge-space.patch
#                                The scrolling table stands half a line
#                                off the blocks round it and flush with
#                                the document's own edge, where it had a
#                                line under it and nothing over it.
#   gpui-component-text-plates.patch
#                                Inline code's ground is painted behind the
#                                words as a plate with rounded corners, a
#                                little wider than its letters and shorter
#                                than its line, where the run's own
#                                background was a hard-edged box.
#   gpui-component-mention-chips.patch
#                                A mention is a chip: an outlined, tinted,
#                                rounded box painted behind its name
#                                (firmer where its link ends "#me", one
#                                of the reader), the name in the text's
#                                colour at
#                                medium weight, where it had been a name
#                                in the link tone.
#   gpui-component-mention-unboxed.patch
#                                A mention has no box, as T3 Code's chips
#                                have had none since its pull request
#                                25066: its name in the mention's tone
#                                (the theme's `link_hover`, which the app
#                                solves to read on every surface) at
#                                medium weight. One of the reader keeps
#                                its box and the text's colour; one whose
#                                link ends "#text" (in a bubble the tone
#                                was not solved for) is in the text's
#                                colour too, with no box.
#   gpui-component-block-edges.patch
#                                A paragraph with nothing in it is a short
#                                break, not a whole line. A quote and a
#                                table keep 4 px from the document's own
#                                edge, where text has its leading, so a
#                                box round the document clears a block as
#                                it clears words. A table's cells have 11
#                                either side of their text and its frame
#                                a block's 8 px corner. A chip and inline
#                                code's plate are one shape.
#                                TextViewStyle::table_frame: a refinement
#                                for the scrolling table's frame (its
#                                ground, and its border's colour, which
#                                the lines between rows and columns take).
#                                A list gives up its lower margin to a
#                                table after it.
#   gpui-component-tall-lines.patch
#                                TextStyler::line_heights: a line an overlay
#                                stands taller than (a picture drawn over
#                                its token) is given blank rows under its
#                                text. The rows count in the wrap map, so
#                                the box grows and scrolls by them; a click
#                                in them lands at the line's end, and Up
#                                and Down pass them. Up and Down also work
#                                in display offsets, so they keep their
#                                line past an inlay's padding.
#   gpui-component-atoms.patch
#                                TextStyler::atoms: ranges the caret never
#                                stands inside (a chip drawn over a name).
#                                An arrow, a word move and a delete step
#                                over one whole, a selection grows to hold
#                                all of it, and a click or a move from
#                                another row lands at its nearer edge.
#   gpui-component-list-start.patch
#                                A numbered list counts from its `start`
#                                (`<ol start="3">`, a markdown list begun
#                                at 3): its items were numbered from 1
#                                whatever it said, drawn and copied.
set -eu
cd "$(dirname "$0")/.."
REV=$(grep -m1 -o 'gpui-component?rev=[0-9a-f]*' Cargo.lock | sed 's/.*rev=//' || true)
if [ -z "$REV" ]; then
    REV=$(sed -n 's/^# gpui-component-rev: \([0-9a-f]*\).*/\1/p' Cargo.toml | head -1)
fi
[ -n "$REV" ] || { echo "could not find the pinned gpui-component revision (Cargo.lock or '# gpui-component-rev:' in Cargo.toml)" >&2; exit 1; }
if [ ! -d vendor/gpui-component/.git ]; then
    git init -q vendor/gpui-component
    git -C vendor/gpui-component remote add origin https://github.com/longbridge/gpui-component.git
fi
if [ "$(git -C vendor/gpui-component rev-parse HEAD 2>/dev/null || true)" != "$REV" ]; then
    git -C vendor/gpui-component fetch -q --depth 1 origin "$REV"
    git -C vendor/gpui-component checkout -q --force FETCH_HEAD
    git -C vendor/gpui-component clean -qfd
fi
# Patches build on one another; alphabetical order is not their application
# order. Keep this list in sync when adding a patch.
PATCHES="blockquote-style copy-paragraph-lines effect-layers-compat
inline-flow-text-style link-under-pointer mention-links notification-image
popover-glass selection-survives-unmount spanning-copy-text text-styler-inlays
selection-groups copy-headings window-selection-miss copy-gap-filler
word-drag-selection html-line-break flow-single-run inline-flow-captured-style
mention-tone list-style inline-code-font
table-edge-space text-plates
mention-chips block-edges tall-lines atoms list-start mention-unboxed
inline-images"
STAMP=vendor/gpui-component/.git/teams-patches
CHECKSUM=$({ printf '%s\n' "$REV" "$PATCHES"; cat patches/gpui-component-*.patch; } | cksum)
# Later patches can change earlier patches' context, so reverse-apply alone
# cannot recognize a completed stack on the next run.
if [ -f "$STAMP" ] && [ "$(cat "$STAMP")" = "$CHECKSUM" ]; then
    echo "vendor/gpui-component at $REV, patches already applied"
    exit 0
fi
for name in $PATCHES; do
    p="patches/gpui-component-$name.patch"
    if git -C vendor/gpui-component apply --check --reverse "../../$p" 2>/dev/null; then
        continue  # already applied
    fi
    git -C vendor/gpui-component apply "../../$p"
done
printf '%s\n' "$CHECKSUM" > "$STAMP"
echo "vendor/gpui-component at $REV, $(ls patches/gpui-component-*.patch 2>/dev/null | wc -l | tr -d ' ') patch(es) applied"
#   gpui-component-copy-paragraph-lines.patch
#                                The HTML parser wraps every block element
#                                in a group of its own, and a copy ended a
#                                group with a line after the paragraph's
#                                own: a blank line between every two
#                                paragraphs of a message, where a paragraph
#                                is a line. A group whose text already ends
#                                a line adds none.
#   gpui-component-word-drag-selection.patch
#                                A double click selected a word (a triple
#                                the run) as a fixed selection of the text
#                                view's own, so a drag from it did nothing.
#                                The click now begins a window selection
#                                of that unit, and the run under the moving
#                                pointer extends it by whole units in either
#                                direction, as an editor's does; the view's
#                                own multi-click state goes.
#   gpui-component-flow-single-run.patch
#                                A paragraph with pictures in its text (our
#                                inline emoji) was split into a selectable
#                                run per piece of text, each knowing only
#                                itself: a picture was a wall to a drag, a
#                                word or paragraph under a click stopped at
#                                it, and a copy left it out. The flow is one
#                                run whose text is the whole paragraph's,
#                                each picture standing in for its alt text
#                                (an emoji is its character); its fragments
#                                add their part to one selection, a picture
#                                in the band is selected and tinted, and a
#                                click's word or line is found in the whole
#                                text with its ends resolved through the
#                                fragments drawn.
#   gpui-component-window-selection-miss.patch
#                                A press in blank space fell to the piece
#                                above it, however far, and a stand-in there
#                                (a link card) counted as reached and
#                                copied its whole message: a drag begun in
#                                the gap over a message copied the one
#                                before it too. The miss falls to the
#                                nearer piece, and a stand-in whose endpoint
#                                lies past it, on the side the selection
#                                leaves, is not in the copy.
