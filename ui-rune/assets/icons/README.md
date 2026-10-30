The gpui-component icons the GPUI app draws (`gpui_component::IconName`:
Bell, Calendar, ChevronDown/Left/Right, PanelLeft, Search, Settings and the
four Window* ones), copied from vendor/gpui-component/crates/assets, which is
Apache-2.0; all but the Window* ones are Lucide's (ISC). The app's own icons
stay in the repo's assets/icons. build.rs turns both into `rune::Icon`s.
