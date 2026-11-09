//! The GPUI app's icons, made into rune icons by build.rs: every one draws,
//! in its element's colour.

#[test]
fn every_icon_the_gpui_app_uses_draws() {
    let all = teams_rune::icons::ALL.iter().chain(teams_rune::icons::component::ALL);
    let mut n = 0;
    for icon in all {
        let coverage = rune::text::icon_coverage(icon, 32);
        assert!(coverage.iter().any(|&c| c > 0), "{} draws nothing", icon.name);
        n += 1;
    }
    assert_eq!(n, 69 + 12, "the app's own icons and the gpui-component ones it uses");
}

#[test]
fn every_icon_draws_in_its_elements_colour() {
    // rune draws an icon whose body names a colour of its own in that
    // colour (the Appearance icon's #000 drew black on the dark themes);
    // the GPUI app draws every one as a mask in its element's colour.
    let all = teams_rune::icons::ALL.iter().chain(teams_rune::icons::component::ALL);
    for icon in all {
        for attr in ["fill=\"", "stroke=\""] {
            for (at, _) in icon.body.match_indices(attr) {
                let value = icon.body[at + attr.len()..].split('"').next().unwrap_or_default();
                assert!(matches!(value, "currentColor" | "none"), "{}'s {attr}{value}\"", icon.name);
            }
        }
    }
}
