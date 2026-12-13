//! Reaction keys: Teams' keys folded into the ones drawn, and the set the
//! picker offers.

/// Normalize a Teams reaction key to one we have a bundled image for.
pub fn reaction_key(key: &str) -> String {
    match key {
        "love" => "heart",
        "yes" => "like",
        other => other,
    }
    .to_string()
}

/// Reaction keys the picker offers (Teams emoticon keys) with the glyphs we
/// draw them as (the six classic ones have bundled artwork that wins in
/// badges). The service accepts any key; official clients render the ones
/// from their emoticon catalog.
pub const REACTION_SET: &[(&str, &str)] = &[
    ("like", "👍"),
    ("heart", "❤️"),
    ("laugh", "😆"),
    ("surprised", "😮"),
    ("sad", "😢"),
    ("angry", "😠"),
    ("party", "🎉"),
    ("cool", "😎"),
    ("wink", "😉"),
    ("cry", "😭"),
    ("clap", "👏"),
    ("applause", "👏"),
    ("fire", "🔥"),
    ("smile", "🙂"),
    ("kiss", "😘"),
    ("tongueout", "😛"),
    ("smirk", "😏"),
    ("speechless", "😶"),
    ("shocked", "😱"),
    ("facepalm", "🤦"),
    ("eyeroll", "🙄"),
    ("praying", "🙏"),
    ("muscle", "💪"),
    ("dance", "💃"),
    ("hearteyes", "😍"),
];

pub fn reaction_fallback(key: &str) -> &'static str {
    REACTION_SET.iter().find(|(k, _)| *k == key).map(|(_, g)| *g).unwrap_or("👍")
}

#[cfg(test)]
mod tests {
    use super::reaction_key;

    #[test]
    fn a_smile_reaction_stays_a_smile() {
        // "smile" is the smiling face in Teams' emoticon catalog (what the
        // phone app sends for it), not another name for the heart.
        assert_eq!(reaction_key("smile"), "smile");
        assert_eq!(reaction_key("yes"), "like");
    }
}
