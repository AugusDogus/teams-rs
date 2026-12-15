use super::*;
use crate::testing::art;

#[test]
fn suggestions_lowercase_and_replace_spaces_with_hyphens() {
    assert_eq!(suggested_name(Path::new("/tmp/Party Parrot-2.png")), "party-parrot-2");
    assert_eq!(suggested_name(Path::new("Party_Parrot 2.gif")), "party_parrot-2");
    assert_eq!(suggested_name(Path::new("Agent-On-It.GIF")), "agent-on-it");
    assert_eq!(suggested_name(Path::new("Agent   On  It--2.gif")), "agent-on-it--2");
    assert_eq!(suggested_name(Path::new("  Agent   On It  .gif")), "agent-on-it");
    assert_eq!(suggested_name(Path::new("  -Agent--  .gif")), "-agent--");
    assert_eq!(suggested_name(Path::new("    .png")), "");
    let stem = "a".repeat(48);
    assert_eq!(suggested_name(Path::new(&format!("{stem}   B.png"))), format!("{stem}-b"));
    assert_eq!(suggested_name(Path::new(&format!("{}.jpg", "a".repeat(51)))), "a".repeat(50));
}

#[test]
fn special_characters_separate_words_without_changing_explicit_delimiters() {
    for (input, expected) in [
        ("!!Agent...On / It?!", "agent-on-it"),
        (":agent_2--on-it:", "agent_2--on-it"),
        ("Café & Code!", "cafe-code"),
        ("Cafe\u{301}☕Code", "cafe-code"),
        ("Agent # - @ On..._It", "agent-on_it"),
        ("🤖!!!", ""),
    ] {
        assert_eq!(normalize_name(input), expected, "{input:?}");
    }
    assert_eq!(suggested_name(Path::new("!!Café & Code!.gif")), "cafe-code");
}

#[test]
fn custom_emoji_name_limits_match_teams() {
    for good in ["agent-on-it", "agent_on_it", "a", &"9".repeat(50)] {
        assert_eq!(name_problem(good), None, "{good:?}");
    }
    for bad in ["", &"a".repeat(51), "agent on it", "agent.on.it", "agent!", "Agent", " agent", "pärrot"] {
        let why = name_problem(bad).unwrap();
        assert!(why.contains("hyphens") && why.contains("lowercase") && why.contains("50"), "{bad:?}: {why}");
    }
}

#[test]
fn custom_emoji_size_and_format_are_checked_before_publication() {
    let mut png = art::emoji(16);
    png.resize(2_999_232, 0);
    assert_eq!(picture_bytes(Ok(png)).map(|b| b.len()), Ok(2_999_232));
    for size in [0, 2_999_233] {
        assert_eq!(picture_bytes(Ok(vec![0; size])).unwrap_err(), SIZE_ERROR);
    }
    assert!(picture_bytes(Ok(art::animated_gif("peek", 16, 16, 2, 100))).is_ok());
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode_image(&image::RgbImage::new(4, 4)).unwrap();
    assert!(picture_bytes(Ok(jpeg)).is_ok());
    for bad in [b"not an image".as_slice(), b"GIF89a", b"RIFF1234WEBP"] {
        assert!(picture_bytes(Ok(bad.to_vec())).is_err_and(|e| e.contains("PNG, GIF or JPEG")));
    }
    assert!(picture_bytes(Err(std::io::Error::other("gone"))).is_err_and(|e| e.contains("could not be read: gone")));
}
