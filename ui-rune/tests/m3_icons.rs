//! The GPUI app's icons, made into rune icons by build.rs: every one draws.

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
