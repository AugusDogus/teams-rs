use super::Layout;

#[test]
fn a_length_is_said_to_the_minute_as_the_gpui_apps() {
    use super::short_duration;
    assert_eq!(short_duration(6), "6 sec");
    assert_eq!(short_duration(26 * 60 + 4), "26 min");
    assert_eq!(short_duration(26 * 60 + 30), "27 min");
    assert_eq!(short_duration(3600 + 2 * 60 + 59), "1 h 2 min");
    assert_eq!(short_duration(3599), "1 h 0 min", "no hour of 60 min");
}

#[test]
fn tiles_lay_out_as_the_calls_do() {
    let three = Layout::new(3, false, None);
    assert_eq!((three.cols, three.w, three.avatar), (2, 340.0, 64.0));
    let strip = Layout::new(3, true, None);
    assert_eq!((strip.cols, strip.w, strip.avatar), (3, 160.0, 36.0));
    // Narrowed to fit, never under 72.
    assert_eq!(Layout::new(2, false, Some(500.0)).w, 244.0);
    assert_eq!(Layout::new(5, false, Some(100.0)).w, 72.0);
}
