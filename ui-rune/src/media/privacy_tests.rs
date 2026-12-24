use super::{Arc, ImageCache, Picture};

#[test]
fn streamer_pixels_blur_edges_before_rendering_and_leave_the_source_intact() {
    let cache = ImageCache::new(Arc::new(|| {}));
    let mut rgba = [0u8, 0, 0, 255].repeat(64 * 32);
    rgba.extend([255u8; 4].repeat(64 * 32));
    let image = cache.rgba(64, 64, rgba.clone());
    assert!(image.wait().is_ok());
    let picture = Picture::new(image);
    let Some(private) = picture.private_pixels() else { panic!("missing private thumbnail") };
    let (w, h) = private.size();
    assert!(w <= 15 && h <= 15);
    // The edge lies between mip rows, so a downsample alone would still
    // give only black and white. Check for a gradient across the boundary.
    let pixels = private.rgba();
    let row = |y: u32| pixels[(y * w * 4) as usize];
    assert!(row(0) < row(h / 2 - 1) && row(h / 2 - 1) < row(h / 2) && row(h / 2) < row(h - 1));
    assert_eq!(picture.clone().private_pixels().map(rune::Pixels::signature), Some(private.signature()));
    assert_eq!(picture.image.mip_to_rgba(0), Some((64, 64, rgba)));
}
