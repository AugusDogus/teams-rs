# Rune control inventory

Reviewed at `fd70f1322e4f8339bdfa470099b7d065d6d78830` (rune-kit).

## How to use this list

Run `python3 scripts/rune-controls.py` from the repository root. It checks
the Kit revision and every row below. The Linux build reports changes as
a warning. Use `--list` for the current registrations. Review each change
before editing the decision. When updating Kit, compare the retained
behaviors against the pinned Kit source. Update [the window guide](app.md#rune-gaps) as well as the revision above.

Each source is a file under [src](../src) without its `.rs` suffix, followed
by the function. Closures belong to their enclosing function. Counts refer
to source occurrences. One picker loop can render hundreds of buttons.
The middle column lists constructors, handlers and interaction modifiers,
including ordinary Kit uses so that a second action on a row is visible.
The decision covers the individual targets, including the ones that share
a layout. “Kit” identifies a styled control, “Rune” a runtime behavior,
and “Keep” explains a local requirement. The shared dialog and menu
helpers have their own rows.

The check scans Rust source for [known interaction APIs](../../scripts/rune-controls.py).
It cannot infer types, expand macros or catch a change that leaves the same
names and counts in a function. Review those changes in the diff. Add new
registration APIs to the scanner when adopting them. Test both keyboard
and pointer use, focus retention, accessible names in streamer mode and
the smallest supported layout before replacing a target.

## Candidates for a trial

- **Team and channel rows.** Test `ListRow` with the secondary menu on the
  outer slot. Preserve expansion, channel indentation, waiting counts,
  muted and unread indicators, truncated-name help and search selection.
  Section and chat drag targets are separate decisions.
- **Rich link cards.** Try `Button::label_with` for the open action only.
  Keep the hover-only Remove action a sibling, check long text and masked
  thumbnails, and verify that removing a preview never opens the link.
- **File and video previews.** Try a separate ghost button for the body
  beneath each Kit header. Keep Download independent. Check loading,
  errors, selection, poster dimensions and playback focus.

These are untested combinations of existing Kit components. The current
implementation and reason for each retained interaction follow.

## Activity and reminders

| Source | Registrations | Decision |
|---|---|---|
| `activity/feed::feed` | on_visible_rows scroll virtual_rows | Rune viewport. Keep the shared scrolling behavior. |
| `activity/feed::shell` | ListRow on_press title_with | Kit feed row with an aligned avatar and unread dot. |
| `activity/stack::stack` | Button on_hover_change on_press | Kit activity button. Keep hover across the fan of overlapping cards. |
| `activity/stack::card_el` | acts_on_press_down×2 on_hover_change on_press | Keep the overlapping card hit region around independent Kit Join, Snooze and Dismiss actions. A single button would nest controls. |
| `activity/view::mark_all` | Button on_press | Kit Mark all action. |
| `activity/waiting::section` | Button ListRow help_when_truncated on_press×2 title_with | Kit rows and section action. |
| `reminders::pill_sized` | Button | Kit reminder action. |
| `reminders::acts_on_press_down` | on_drag on_press | Keep immediate pointer-down actions and keyboard press on reminder buttons. |
| `reminders::dismiss_button` | IconButton help | Kit reminder dismissal. |
| `reminders::snooze_pill_sized` | opens_on_press_down | Kit Snooze button with pointer-down menu opening. |
| `reminders::snooze_view` | MenuItem on_select | Kit snooze duration menu items. |
| `reminders::section` | acts_on_press_down×2 | Kit Join and Bring back buttons with pointer-down activation. |
| `reminders::dismiss` | acts_on_press_down | Kit dismiss button with pointer-down activation. |
| `reminders::alert_row` | ListRow on_press title_with | Kit alert row with independent trailing reminder actions. |

## Calendar and scheduling

| Source | Registrations | Decision |
|---|---|---|
| `calendar/agenda::view` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `calendar/agenda::item_row` | Button ListRow on_press×2 title_with | Kit row and independent Join button with conflict and response indicators. |
| `calendar/card::join_pill` | Button on_press | Kit Join button inside a timed event. |
| `calendar/card::timed` | button cursor×2 help hover hover_group on_double_press on_drag×2 on_press on_secondary_press | Keep event geometry, move and resize grips, separate single and double clicks, and the contextual menu. Join stays independent. |
| `calendar/card::all_day_chip` | cursor hover | Keep the all-day lane span and response tint. See pressable. |
| `calendar/card::month_row` | cursor help hover | Keep month lane geometry, status tint and overflow help. See pressable. |
| `calendar/card::pressable` | on_double_press on_drag on_press | Keep the press position for the anchored sheet and double-click for event details. |
| `calendar/event::attendee_list` | Collapsible on_toggle scroll title_with | Kit disclosure around the scrollable roster. |
| `calendar/event::location` | Link on_link on_link_secondary selectable×2 | Rune text link. Preserve selectable locations, inline wrapping and secondary clicks. |
| `calendar/event::modal_view` | Button×3 CopyButton IconButton ListRow×2 cursor×2 help modal modal_scope on_drag on_press×8 on_secondary_press scroll×2 title_with | Keep the anchored event sheet, press shield and outside dismissal. Kit actions and related-event rows inside. |
| `calendar/event::menu_view` | MenuItem×2 on_select×2 | Kit event menu including destructive actions. |
| `calendar/event::calendars_view` | MenuItem checked×2 focus_selected menuitemcheckbox menuitemradio on_press×2 on_select scroll | Keep masked calendar checkboxes and view radios in a Kit menu. MenuItem ties checked state to checkbox semantics and initial focus. |
| `calendar/find::view` | Button Dialog ListRow TextInput on_change on_edit on_key on_press×2 scroll selected title_with | Kit search field and rows. Field owns Enter, series expansion has a separate button. |
| `calendar/grid::view` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `calendar/grid::all_day` | Button×2 on_press×2 | Kit expand and collapse controls for all-day overflow. |
| `calendar/grid::columns` | on_drag | Keep blank-time drag across day columns. The selected interval follows pointer coordinates. |
| `calendar/help::group` | ListRow | Kit help row. |
| `calendar/help::look` | ListRow | Kit help row. |
| `calendar/help::view` | Dialog scroll | Kit rows inside the shared dialog. |
| `calendar/mod::menu_layer` | cursor on_press | Keep the calendar panel press shield so a click inside cannot dismiss the underlying sheet. |
| `calendar/month::cell` | Button×2 help label_with×2 on_press×2 | Kit date and overflow buttons. Leave slot geometry with the month. |
| `calendar/toolbar::arrow` | IconButton help | Kit navigation icon. |
| `calendar/toolbar::lead` | Button on_press×4 | Kit Today and previous or next period controls. |
| `calendar/toolbar::trail` | Button×4 IconButton SegmentedControl help×5 on_pick on_press×4 opens_on_press_down | Kit view segments, event, search, conflict and agenda actions. Calendar menu opens on pointer down. |
| `calendar/toolbar::mini_month` | Button label_with on_press×3 | Kit day and month buttons. Keep the independently highlighted view range and flexible cell widths. |
| `new_event/details::compact` | Button modal modal_scope on_press on_submit | Keep the slot-anchored modal scope. Kit title field, date and time buttons, online switch, options and submit. |
| `new_event/details::quick_picker` | Button label_with opens_on_press_down | Kit compact picker button with pointer-down opening. |
| `new_event/details::form` | Dialog cursor on_press | Keep the form press shield that closes only its picker. Use the shared dialog. |
| `new_event/details::switch` | Switch on_toggle | Kit event switch. |
| `new_event/details::menu_button` | Button IconButton help×2 label_with opens_on_press_down | Kit text or icon trigger with pointer-down opening. |
| `new_event/details::primary` | Button on_press | Kit submit button. |
| `new_event/details::field` | TextInput on_edit on_key | Kit event field with Escape handling. |
| `new_event/details::attendee_field` | on_change on_submit | Kit field driving attendee search, with Enter accepting the current result. |
| `new_event/details::kind_control` | focus_group focus_selected focusable interactive on_press opens_on_press_down radio | Keep Event and Series radios. Series must open a menu on pointer down. SegmentedControl selects on release. |
| `new_event/details::details` | Button TextArea on_edit on_key×2 on_press scroll | Kit event fields, multiline editor and scheduler button inside a scrolling form. |
| `new_event/details::chips` | IconButton help on_press | Kit remove action beside each attendee. |
| `new_event/details::preview` | IconButton cursor help hover on_press×2 scroll | Keep 48 half-hour hit regions aligned to conflicts and the selection overlay. Kit previous, next and date buttons. |
| `new_event/pickers::item` | MenuItem checked on_select | Kit menu item for event choices. |
| `new_event/pickers::toggle` | focusable on_press | Keep a single keyboard target around a Kit switch. The row toggles without closing the menu. |
| `new_event/pickers::picker_view` | on_press scroll | Keep tabular times and the selected time in a bounded viewport within Menu. Standard choices use MenuItem. |
| `new_event/pickers::dates` | DatePicker on_edit on_escape on_select | Kit DatePicker for start and end dates. |
| `new_event/scheduler::view` | Button IconButton help on_press×2 scroll_xy | Kit details and time navigation actions on a two-axis viewport. |
| `new_event/scheduler::sheet` | IconButton cursor help hover on_press×2 | Keep attendee and combined availability cells aligned to half-hour bands across days. Kit remove buttons. |

## Calls and meetings

| Source | Registrations | Decision |
|---|---|---|
| `call/backgrounds/gallery::gallery` | Button IconButton help label_with on_press×5 press_on_return pressed | Kit background tiles and separate remove buttons. The image is decorative. |
| `call/backgrounds::pack_row` | Link ListRow on_press title_with | Kit model row and link. |
| `call/backgrounds::button` | Button | Kit setup action. |
| `call/backgrounds::view` | Dialog on_press×2 | Kit setup actions in the shared dialog. |
| `call/devices::device_picker` | Select on_choose | Kit device select. Preserve current device and system default. |
| `call/devices::camera_select` | Select×2 on_choose on_close on_toggle | Kit device select. Preserve current device and system default. |
| `call/devices::select` | Select on_close on_toggle | Kit device select. Preserve current device and system default. |
| `call/incoming::view` | cursor on_press×3 | Kit Accept and Decline. Keep a press shield over the app behind the incoming call. |
| `call/keep::controls` | Button×2 on_press×2 | Kit keep and clear buttons. |
| `call/keep::overlay` | Button cursor on_pointer_move_local on_press×2 | Keep pixel hit testing for object outlines and selection on the live preview. Kit Done exits the picker. |
| `call/notes::view` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `call/notes::editor` | TextArea on_change on_edit on_key on_secondary_press scroll | Kit notes editor with field menu and shared document updates. |
| `call/people::view` | Button ListRow on_press scroll title_with | Kit participant rows and actions with microphone state. |
| `call/popovers::view` | cursor on_press | Keep popover press containment without blocking the call bar. |
| `call/popovers::devices_menu` | on_press scroll | Keep device choices lit on pointer hover while a chat field has focus. Kit MenuItem follows keyboard focus. |
| `call/popovers::camera_menu` | on_press | Keep the same independent pointer highlight on the preview toggle. |
| `call/popovers::video_panel` | Button on_press | Kit camera action. |
| `call/popovers::reactions` | IconButton on_press | Kit reaction buttons. |
| `call/prejoin::view` | Button×2 IconButton Switch cursor×2 help modal modal_scope on_press×5 on_toggle scroll | Keep the outer meeting canvas, scoped dismissal and panel shield. Kit switches, buttons and device selects inside. |
| `call/prejoin::device_row` | on_close on_toggle | Kit device select. Preserve current device and system default. |
| `call/side::view` | IconButton cursor help on_press×2 | Kit Close button. Keep side-panel presses from dismissing the call menu underneath. |
| `call/side::edge` | cursor on_drag on_window_focus | Keep the outside drag strip beside the Kit inspector grip. It handles focus loss and extends into the stage. |
| `call/stage::strip` | ScrollOverflow on_scroll_offset on_wheel scroll_x | Rune horizontal viewport. Keep vertical wheel mapping and strip offset tracking. |
| `call/stage::share` | cursor on_double_press on_drag on_magnify on_wheel | Keep share-specific drag, pinch, wheel and double-click over the live video surface. Preview assumes a still image. |
| `call/view::surface` | SplitView cursor on_press | Kit SplitView and inspector. Keep stage presses closing menus while leaving the call bar full width. |
| `call/view::button` | IconButton help on_press | Kit call button with focus retained by the window. |
| `call/view::chevron` | IconButton help on_press | Kit icon button beside the primary action. There is no styled split button. |
| `call/view::bar` | IconButton help×2 on_press×2 | Kit microphone, camera, share and leave actions. |
| `call/view::switches` | Button IconButton help×2 label_with on_press×2 | Kit panel toggles with chat activity indicators. |
| `call/window::root` | on_drop_files on_drop_hover | Keep file drops and hover feedback across the whole detached meeting window. |

## Chat and composition

| Source | Registrations | Decision |
|---|---|---|
| `composer/art::grow` | scroll | Rune viewport shared by the editor and measured emoji and mention artwork. |
| `composer/stash::dock` | Button×2 help label_with on_any_press on_press×2 scroll | Kit stash controls. Keep outside press tracking without taking focus from the editor. |
| `composer/stash::menu_row` | Button IconButton help label_with on_pointer_move_local on_press×2 | Kit restore and delete actions. Pointer movement and composer keys share the active entry. |
| `composer/suggested/edits::view` | IconButton×2 help×2 on_press×2 | Kit apply and dismiss actions. |
| `composer/suggested/view::card` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `composer/suggested/view::insert_button` | Button help on_press | Kit draft insertion action. |
| `composer/suggested/view::dismiss_button` | on_press | Kit dismissal via the shared cross. |
| `composer/suggested/view::picker_row` | Collapsible help on_toggle title_with | Kit disclosure for draft previews. |
| `composer/suggested/view::draft_row` | Button label_with on_press | Kit jump button. Keep insert and dismiss independent. |
| `composer/suggested/view::draft_preview` | Collapsible on_toggle title_with | Kit disclosure for draft previews. |
| `composer/suggested/view::change_row` | Button help on_press×2 | Kit replace, clear and keep actions. |
| `composer/suggested/view::preview` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `composer/suggested/view::cross` | IconButton help | Kit icon action for draft controls. |
| `composer/suggested/view::feedback_row` | Button TextInput help on_edit on_key on_press×2 on_submit | Kit feedback field and buttons. Trap Tab within feedback to prevent accidental sends. |
| `composer/suggested/view::settings` | Button on_press | Kit feed settings action. |
| `composer/suggested/view::config_field` | TextInput on_edit | Kit configuration field. |
| `composer/view::view` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `composer/view::composer_box` | IconButton×2 cursor help×2 on_background_press on_edit on_input_change on_input_key on_input_paste on_press×5 on_submit preserve_focus_on_press text_input | Keep Rune text_input for editable ranges, shared artwork, paste and quote handling. Kit Send, Attach, GIF and Emoji buttons preserve editor focus. |
| `composer/view::tool` | IconButton help | Kit composer icon action. |
| `composer/view::hint` | help | Rune tooltip for the composer hint. |
| `composer/view::context_bar` | IconButton help on_press | Kit cancel action beside reply or edit context. |
| `composer/view::staged` | IconButton help×2 on_press×5 pressed | Kit mask and remove actions over kept pictures, staged images and files. |
| `composer/view::toast` | Button IconButton help on_press×2 | Kit retry, copy and dismiss actions. Keep undo timing and position relative to the composer. |
| `delete_confirm::view` | Button Dialog on_press×2 | Kit confirmation actions in the shared dialog. |
| `forward::field` | Field | Kit labelled fields for recipients and message. |
| `forward::view` | Button×2 Dialog PopupItem PopupList TextInput help label_with on_change on_choose on_edit on_key on_press×2 on_submit scroll×2 selectable | Kit search field, embedded PopupList, recipient and forward buttons. Keep the rich composer, selectable errors and original preview. |
| `gifs::view` | TextInput on_change on_edit on_key on_visible_rows scroll virtual_rows | Kit search field. Keep virtual rows, animation visibility and search focus. |
| `gifs::tile_row` | IconButton on_press | Kit icon button for each GIF, named before decoding. A click sends immediately. Keep tiles out of the Tab order. |
| `reactions/chips::view` | Button label_with on_hover_change on_press pressed | Kit toggle with rolling count and reaction face. Keep delayed people preview and the accent edge. |
| `reactions/chips::people_list` | on_hover_change | Keep hover grace from chip to people list. Rows use ListRow. |
| `reactions/new_emoji::view` | Button×2 Dialog Field TextInput on_change on_edit on_press×2 | Kit name field, cancel and add buttons in the shared dialog. |
| `reactions/picker::view` | TextInput on_edit on_key on_submit on_visible_rows scroll virtual_rows | Kit search field. Keep virtual sections, Enter for the first match and Escape to dismiss. |
| `reactions/picker::grid_row` | IconButton×2 on_press pressed | Kit icon buttons for artwork and Add. Only message reactions are toggles. Search keeps focus. |
| `reactions/popup::person_row` | ListRow title_with | Kit masked person row. |
| `reactions/popup::picker_backdrop` | cursor on_drag on_press on_secondary_press | Keep primary-down and secondary dismissal plus an interior shield for floating grids. |
| `reactions/toolbar::wrap` | on_hover_change | Keep message hover state while the pointer travels to the action strip. |
| `reactions/toolbar::view` | IconButton×2 help on_hover_change on_press×2 pressed | Kit quick reaction and command buttons. Keep shared hover grace with the message. |
| `suggestions::list_headed` | cursor focus_selected hover on_drag on_press×2 option preserve_focus_on_press×2 scroll | Keep field-owned selection for mentions and attendees. PopupList chooses on release and shares hover with keyboard selection. These options pick on down. |

## Transcript, files and media

| Source | Registrations | Decision |
|---|---|---|
| `files::view` | Button×2 label_with on_press scroll | Kit breadcrumb buttons over a scrollable file list. |
| `files::entry_row` | ListRow on_press title_with | Kit file and folder row. |
| `html_view/link_tip::preview` | on_link_hover | Keep range-aware hover for the full destination beside an inline link. |
| `html_view/render::styled_code_block` | CopyButton ScrollOverflow on_copy scroll_x selectable | Kit copy button. Keep horizontally scrollable, selectable code. |
| `html_view/render::marked` | Link on_link on_link_secondary×2 selectable | Rune inline links share selection with styled text and dispatch link or message context menus. |
| `html_view/render::inline_words` | selectable | Keep selectable marked spans and masked mention text in the paragraph. |
| `media/lightbox::view` | cursor×3 modal on_drag on_magnify on_press×2 on_secondary_press on_wheel | Keep single-click zoom, plain wheel zoom, pinch, pan, outside close and image context menu. Kit ImageZoom uses double-click and ordinary wheel pan. |
| `media/lightbox::menu_view` | MenuItem on_select_tx | Kit Copy image menu item. |
| `recap::card` | Button×3 label_with on_press×3 | Kit recap, transcript and thumbnail buttons. |
| `recap::view` | Button×3 Dialog TextInput label_with on_edit on_key on_press×5 scroll title_with | Kit player, playback and download actions with a search field in the shared dialog. |
| `recap::cue_row` | selectable | Rune selectable transcript lines. |
| `recordings/view::view` | scroll | Rune viewport. Keep the shared scrolling behavior. |
| `recordings/view::layout_switch` | SegmentedControl on_pick | Kit list and grid segments. |
| `recordings/view::list_row` | ListRow on_press title_with | Kit recording row. |
| `recordings/view::card` | Button label_with on_press press_on_return | Kit recording button with a fixed space for transcription status. |
| `recordings/view::recording` | Button×2 CopyButton ScrollOverflow cursor help on_press×3 scroll scroll_x | Keep play or pause on the native share and participant stage. Kit back, transcription, copy and media controls. |
| `recordings/view::cue_row` | Button hover_group label_with on_press press_on_return selectable | Kit seek action on the heading. Keep transcript words separately selectable. |
| `transcript/body::picture` | cursor hover_group on_press on_secondary_press selectable | Keep selection across image placeholders, drag-to-copy, open and secondary menu on one image. |
| `transcript/link_cards::card` | Link cursor hover hover_group on_press×3 | Kit Link for compact cards and a separate remove button. Trial a multiline Button label for rich previews with Remove outside the open target. |
| `transcript/members::panel` | ListRow help hover on_hover_change on_press scroll title_with | Kit member rows plus management action. Retain delayed profile hover. |
| `transcript/mod::view` | on_at_bottom on_drop_files on_drop_hover on_pointer_move_local on_selection_change on_visible_rows on_visible_rows_detail scroll×2 selectable virtual_rows | Keep virtual transcript selection including image boundaries, file drops, pointer movement and scroll tracking. |
| `transcript/mod::jump_button` | on_press | Kit jump action via the shared chip. |
| `transcript/parts::forwarded` | Button cursor hover_group label_with on_press press_on_return | Kit masked source button with keyboard activation. Keep static when the source is unavailable. |
| `transcript/parts::thread_pill` | Button label_with | Kit thread button with replier faces, count and time. |
| `transcript/parts::call_line` | Button×2 on_press×2 | Kit call and meeting actions. |
| `transcript/receipts::foot` | on_hover_change×2 | Keep delayed hover shared by the read receipt and its people list. |
| `transcript/row::message` | hover_group on_hover_change×2 | Keep separate avatar, bubble and action bar hover regions while selecting text. |
| `transcript/row::thread_pill` | on_press | Kit thread button opens the selected root. |
| `transcript/row::with_menu` | on_secondary_press | Keep the secondary menu anchored to a message and its current selection. |
| `transcript/row::header` | selectable | Rune selectable author line. |
| `transcript/row::timestamp` | help selectable | Rune selectable time with full timestamp help. |
| `transcript/row::emoji_run` | selectable | Keep a selectable glyph behind the artwork so copied text includes the emoji. |
| `transcript/row::lone_emoji` | selectable | Keep a selectable glyph behind the artwork so copied text includes the emoji. |
| `transcript/row::forced_color_note` | Button help on_press | Kit action to remove forced colors. |
| `video/view::card` | interactive on_press×2 | Kit header and download. Trial a separate ghost button for the poster while retaining loading and failed states. |
| `video/view::inline` | cursor on_press×2 | Keep play or pause on the native video surface and shield presses inside the player. Kit controls are separate. |
| `video/view::picture` | CopyButton help scroll | Kit copy action over scrolling playback error details. |
| `video/view::controls` | IconButton Slider×2 help on_cancel on_change×2 on_press×3 | Kit scrubber, volume, play, mute and expand controls. |
| `video/view::layer_view` | Button Dialog cursor on_press×3 | Keep play or pause on the native picture in the shared dialog. Kit browser and download buttons. |
| `viewers/card::header` | ListRow | Kit file row with independent trailing control. |
| `viewers/card::download` | IconButton help on_press | Kit download button. |
| `viewers/card::card` | interactive on_press×2 | Kit header and download. Trial a separate ghost button for the preview body, checking image, text and error layouts. |
| `viewers/sheet::view` | Dialog SegmentedControl on_pick on_press×2 on_wheel scroll virtual_rows | Keep virtual sheet wheel routing, frozen index and both axes. Kit Table hides viewport offsets. Kit tab and file actions. |
| `viewers/text::view` | Dialog on_copy on_press×2 scroll virtual_rows | Kit open, download and copy controls inside the shared dialog. |
| `viewers/text::line` | selectable | Rune selectable virtual text lines. |
| `viewers/text::button` | Button | Kit file action. |

## Menus and identity

| Source | Registrations | Decision |
|---|---|---|
| `menus/dialogs::field` | TextInput on_edit on_key on_submit | Kit dialog field with Escape and submit. |
| `menus/dialogs::cancel_and` | Button×2 on_press×2 | Kit cancel and submit actions. |
| `menus/dialogs::inline_rename` | Button×2 SidebarRow on_focus_within_change on_press×2 selected | Kit inline SidebarRow rename with save and cancel, tracking focus across both. |
| `menus/dialogs::rename_view` | Dialog | Kit edit field and actions in the shared dialog. |
| `menus/dialogs::new_section_view` | Dialog | Kit edit field and actions in the shared dialog. |
| `menus/dialogs::add_member_view` | Dialog NumberField RadioGroup RadioItem×3 on_change on_edit on_select×3 | Kit history radios and number field inside the shared dialog. |
| `menus/field::view` | MenuItem×3 on_select_tx×3 | Kit field menu actions. |
| `menus/members::view` | IconButton MenuItem×3 cursor help on_hover_change on_key on_press×2 on_select×3 press_on_return scroll | Keep bounded masked member rows with hover or keyboard reveal of a nested Kit Remove button. Other actions use MenuItem. |
| `menus/message::view` | IconButton×2 MenuItem×8 on_press×2 on_select×2 on_select_tx×6 pressed | Kit message menu items and quick reaction buttons. |
| `menus/message::cell` | focus_highlight menuitem | Kit icon button with menu item focus behavior for arrow navigation. |
| `menus/message::link_view` | MenuItem×2 on_select_tx×2 | Kit link menu items. |
| `menus/mod::opens_on_press_down` | on_drag on_press | Keep pointer-down opening at the press coordinates and keyboard opening at the anchor. |
| `menus/mod::backdrop` | modal_scope modal_tx on_drag on_secondary_press | Keep scoped dismissal on primary down or secondary click and restore focus on close. |
| `menus/mod::kit_menu_tx` | Menu | Kit Menu with app-owned positioning at an existing anchor and scoped backdrop. |
| `menus/mod::submenu` | modal on_key | Keep keyboard-only submenu scope and Left to return. Pointer-opened panels leave focus alone. |
| `menus/presence::view` | TextInput on_edit on_key on_press×3 on_submit | Keep independent edit, clear and sign-out rows while the Kit status field is active. |
| `menus/presence::held` | hover | Keep the active submenu highlighted while typing in the status field. |
| `menus/presence::plain` | on_hover_change | Keep hover closing a sibling submenu without moving keyboard focus. |
| `menus/presence::sub_row` | on_hover_change on_key on_press | Keep pointer and keyboard submenu entry separate while editing status. |
| `menus/presence::status_submenu` | on_press×3 | Keep availability, duration and reset rows in the shared presence focus group. |
| `menus/presence::location_submenu` | on_press×2 | Keep work location and clear actions in the same focus group. |
| `menus/presence::duration_view` | Button×2 Dialog RadioGroup×2 RadioItem×2 on_press×2 on_select×2 | Kit status and duration radios with cancel and done in the shared dialog. |
| `menus/sidebar::view` | Menu modal_scope on_close | Kit sidebar menu in the window interaction scope. |
| `menus/sidebar::action` | MenuItem on_select_tx | Kit sidebar command. |
| `menus/sidebar::submenu` | MenuItem on_select on_submenu | Kit submenus for sections, mute and notifications. |
| `menus/sidebar::sections_submenu` | checked | Kit checked menu items for filing a chat in a section. |
| `menus/sidebar::notify_submenu` | checked×2 | Kit checked menu items for inherited or custom notifications. |
| `profile/mod::view` | cursor on_hover_change on_press×3 | Keep shared hover grace between avatar and panel and shield interior presses. Kit Chat and Org buttons. |
| `profile/mod::action` | Button | Kit profile action. |
| `profile/mod::card_body` | CopyButton help on_copy selectable×2 | Kit copy action and description list. Keep text selectable only outside streamer mode. |
| `profile/mod::reply` | button focusable interactive on_press press_on_return | Keep a keyboard trigger on the full multiline auto-reply card. Kit Collapsible fixes the trigger height. |
| `profile/org::view` | Button×2 Dialog SegmentedControl on_pick on_press×2 scroll | Kit tab switch, Chat and Organization in the shared dialog. |
| `profile/org::chart` | Button IconButton×2 help×2 on_press×6 | Kit home, history, manager expansion and paging actions. |
| `profile/org::org_card` | Button ListRow button on_press×2 title_with | Kit person row with separate profile action on the current person. |
| `profile/org::works_card` | Button label_with on_press press_on_return | Kit person button with a custom portrait and title. |

## Settings and search

| Source | Registrations | Decision |
|---|---|---|
| `palette/view::view` | TextInput cursor×2 modal modal_scope on_change on_edit on_key on_press×2 on_secondary_press×2 scroll | Keep the scoped backdrop, inner press shield and field context menu. Kit search field owns keyboard selection. |
| `palette/view::item_view` | ListRow on_press option selected title_with | Kit row with option semantics. Arrow navigation belongs to the search field. |
| `settings/add_theme::button` | Button | Kit theme action. |
| `settings/add_theme::view` | Dialog TextInput on_edit on_key on_press×2 on_submit scroll | Kit import, search field and search action in the shared dialog. |
| `settings/add_theme::extension_row` | Button ListRow on_press | Kit extension row and install button. |
| `settings/appearance::theme` | Button SegmentedControl on_pick on_press | Kit appearance segments and Add theme. |
| `settings/appearance::accent` | Button×2 on_press×2 | Kit accent and reset actions. |
| `settings/appearance::accent_picker` | Button×2 ColorPicker on_change on_press×2 | Kit color picker, apply and cancel. |
| `settings/appearance::layout` | SegmentedControl Select on_choose on_close on_pick on_toggle | Kit zoom select and layout segments. |
| `settings/appearance::interface` | Combobox×2 on_choose×2 | Kit interface and monospace font comboboxes. |
| `settings/appearance::palette_tile` | on_press×2 | Keep the paired light and dark radio previews. See orb. |
| `settings/appearance::imported_tile` | IconButton help on_press×2 | Keep the imported palette preview with a separate Kit remove button. |
| `settings/appearance::orb` | cursor hover radio | Keep radial artwork and radio semantics. RadioItem accepts text. Review checked state and keyboard movement separately. |
| `settings/audio::mic_test` | Button on_press | Kit microphone test button. |
| `settings/audio::model_status` | Button on_press | Kit model action. |
| `settings/camera::view` | Button on_press | Kit camera action. |
| `settings/keybindings::view` | Button TextInput help×2 label_with on_edit on_key on_press×4 | Kit filter and edit, remove, add and reset buttons. |
| `settings/keybindings::action` | Button | Kit shortcut action. |
| `settings/keybindings::controls` | Button×3 label_with on_focus_within_change on_key_preview on_press×3 | Keep logical key capture and focus-loss handling on Kit buttons. ShortcutRecorder stores physical keys. |
| `settings/view::sidebar` | Button Sidebar SidebarRow×2 TextInput help on_change on_edit on_key_preview on_press on_select×2 selected×2 window_drag | Kit filter, navigation rows and Back button. Rune window drag on empty space. |
| `settings/view::content` | scroll window_drag | Rune scrolling and title area drag. |
| `settings/view::setting_row_marked` | ListRow title_with | Kit setting row with independent trailing control and custom badge. |
| `settings/view::kit_switch` | Switch on_toggle_tx | Kit switch. |
| `settings/view::toggle_row` | hover on_press | Keep whole-row activation on ListRow with one keyboard stop on the Kit switch. |
| `settings/view::slider_held` | IconButton Slider help on_change on_press | Kit slider and reset action. |
| `settings/view::agents_page` | Button CopyButton ListRow help×2 hover on_press×2 selectable title_with | Kit agent rows, server switch, address copy and revoke actions. Keep the switch row clickable without a second Tab stop. |

## Navigation and windows

| Source | Registrations | Decision |
|---|---|---|
| `lib::spec_with` | on_key | Keep main window key routing for commands, layers and fields. |
| `lib::meeting_spec_with` | on_key | Keep meeting window key routing separate from the main window. |
| `lib::with_field_menu` | on_field_menu | Rune native field menu hook. Extend spelling and editing commands in the window. |
| `lib::app` | on_close×2 on_focus×4 | Rune main and meeting window focus and close handlers. |
| `sidebar::icon_button` | IconButton help | Kit sidebar icon action. |
| `sidebar::filter_row` | TextInput hover on_action on_change on_edit on_key on_press on_secondary_press×2 on_submit | Kit chat search, clear and compose controls. Retain field menus and Enter to open a match. |
| `sidebar::nav_button` | on_press | Kit Activity and Calendar icon buttons. |
| `sidebar::footer` | Button focusable help label_with on_press×3 | Kit masked profile button and navigation icons. |
| `sidebar_rows::list` | cursor on_press on_scroll_offset on_visible_rows scroll virtual_rows | Keep virtual row versions and visible-range callbacks, scroll tracking and the pinned heading press shield. |
| `sidebar_rows::build_row` | Button button interactive on_drag×2 on_press×5 on_secondary_press×3 | Keep full section and chat drag targets, insertion edges, menus and avatars. Kit Show more. Trial ListRow for team expansion and channel opening with separate secondary actions. |
| `sidebar_rows::draft_row` | ListRow on_press title_with | Kit draft row with a leading face or tile, masked title, preview icon and count. |
| `sidebar_rows::thread_row` | ListRow on_press selected title_with | Kit mini thread row with selection and unread dot. Keep the branch connector outside the target. |
| `sidebar_rows::whole_when_cut` | help_when_truncated | Rune truncation help only for unmasked titles. |
| `sidebar_rows::conv_row` | help on_hover_change×2 | Keep avatar hover independent of chat activation and dragging. Suppress full-name help while masked. |
| `sidebar_rows::lit` | interactive | Keep row highlight shared by chat and channel until the ListRow trial. |
| `spaces::view` | on_press×2 on_secondary_press scroll | Kit home and team tiles. Secondary click opens the team menu. |
| `spaces::tile` | Button help label_with press_on_return pressed | Kit button for each rail tile with separate unread decoration. |
| `threads::panel` | Button IconButton help on_press×2 | Kit follow and close controls. |
| `threads::resize_handle` | cursor on_drag | Keep direct drag over the thread boundary with chat-specific limits and cancellation. |
| `topbar::view` | Button help label_with on_press×2 | Kit sidebar and agenda actions. |
| `topbar::pill` | Button | Kit labelled toolbar action. |
| `topbar::action` | help on_press×2 | Kit text or icon button depending on room. |
| `topbar::beside_title` | Button×3 help×3 label_with×4 on_press×4 | Kit files, meeting and participant actions. |
| `view::root` | SplitView button on_drop_files on_drop_hover on_press | Kit SplitView. Keep the narrow drawer dismissal area and window-wide file drop target. |
| `view::resize_handle` | cursor on_double_press on_drag on_window_focus | Keep a grip on the settings overlay independent of SplitView folding, with double-click reset and lost-focus recovery. |
| `window_frame::buttons` | on_press | Kit window buttons for Linux minimize, maximize, restore and close. |
| `window_frame::resize_edges` | window_resize | Rune native resize regions on untiled Linux edges. |

## Shared controls and input

| Source | Registrations | Decision |
|---|---|---|
| `autoscroll::on_middle` | cursor on_drag pointer_buttons | Keep middle-button drag and directional cursors across platforms. Rune disables this gesture on macOS. |
| `autoscroll::text_column` | cursor on_press | Keep primary presses on selectable text so dragging selects text instead of scrolling. |
| `autoscroll::overlay` | cursor on_pointer_move_local on_press on_secondary_press pointer_buttons | Keep the window-wide pointer tracker and cancellation on either button while autoscroll is active. |
| `chrome::menu` | cursor focus_group on_press | Keep one focus group and a press shield for composite menus with embedded editors. |
| `chrome::menu_row_shape` | menuitem | Keep the shared menu item role and geometry for composite rows described below. |
| `chrome::menu_row` | focus_highlight focusable | Keep keyboard highlighting for rows with nested actions or custom selection semantics. |
| `chrome::menu_row_held` | focus_highlight | Keep the held highlight when focus enters the submenu. |
| `chrome::bar_menu_row` | focusable interactive | Keep pointer hover independent of the chat field and preserve Tab access in the call bar. |
| `chrome::menu_choice` | focus_selected | Keep initial keyboard selection separate from checked state in custom menus. |
| `chrome::kit_menu_surface` | cursor on_press | Kit menu surface. Keep the interior press shield and glass edge. |
| `chrome::build_with_modal_overlays` | IconButton help modal modal_scope on_key on_press | Keep the shared dialog for masked title elements, glass, scoped overlays and local keys. Kit Close and footer actions. |
| `chrome::keeps_focus` | focusable preserve_focus_on_press | Keep focus on the field or window by removing the Kit action from Tab order and preserving pointer focus. |
| `chrome::recipient` | Button label_with on_press | Kit remove button with a masked name and face. |
| `chrome::chip` | IconButton help | Kit icon action on an opaque surface over artwork. |
| `chrome::filled` | Button | Kit button skin with readable foreground on success and danger fills. |
| `chrome::filled_skin` | hover pressed | Kit button skin with readable foreground on success and danger fills. |
| `mcp::approval_card` | cursor on_press×3 | Kit Allow and Deny. Keep approval card presses from reaching the underlying window. |
| `notice::error_callout` | CopyButton help | Kit error action. |
| `notice::error_text` | selectable | Rune selectable error detail. |
| `notice::copy_button` | CopyButton help on_copy | Kit copy action. |
| `notice::view` | Button IconButton help on_press×2 | Kit notice actions. Keep the composer-relative position, undo lifetime and dismissal rules. |
| `scrollbar::module` | headless | Keep the headless track geometry for jump and drag. The styled thumb handles normal drags. |
| `scrollbar::glides` | on_wheel | Keep shared wheel and trackpad handling for consistent notch distance and fling motion. |
| `scrollbar::framed` | on_any_press on_drag scroll_bar_styled | Keep track presses behind the Kit thumb. A full native Linux track pages instead of jumping and dragging. |
| `smooth::smooth_wheel` | on_wheel | Keep shared motion for notches, fractional deltas, finger tracking and momentum. |
| `status::view` | help | Rune connection status tooltip. |
| `streamer::selectable_name` | selectable | Rune selectable text. Mask identities before rendering and suppress private selection. |
| `streamer::with_names` | selectable | Rune selectable text. Mask identities before rendering and suppress private selection. |
