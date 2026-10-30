//! The app's icons as rune icons, made by build.rs from the GPUI app's SVGs:
//! its own (`icons::NAME`, from assets/icons) and the gpui-component ones
//! it draws (`icons::component::NAME`). Tint one with `.color()`.

include!(concat!(env!("OUT_DIR"), "/icons.rs"));
