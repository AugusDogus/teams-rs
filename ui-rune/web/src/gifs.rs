//! Original, bundled reactions. The URL is only a key for the picture cache.
use teams_core::api::models::Gif;

struct Reaction {
    title: &'static str,
    terms: &'static str,
    url: &'static str,
    bytes: &'static [u8],
}

macro_rules! reaction {
    ($id:literal, $title:literal, $terms:literal) => {
        Reaction {
            title: $title, terms: $terms,
            url: concat!("https://larkspur.example/gifs/", $id, ".gif"),
            bytes: include_bytes!(concat!("../gifs/", $id, ".gif")),
        }
    };
}

const GIFS: &[Reaction] = &[
    reaction!("happy", "Happy dance", "smile laugh hi hello wave yay"),
    reaction!("rocket", "Rocket launch", "ship go blast off deploy space"),
    reaction!("heart", "Heart", "love like hug thanks"),
    reaction!("coffee", "Coffee break", "tea morning cup hot"),
    reaction!("party", "Party star", "confetti celebrate happy birthday congrats yay"),
    reaction!("eyes", "Side eye", "eyes look watching blink wow"),
    reaction!("yes", "Yes", "done check ok great agree approve good job"),
    reaction!("thanks", "Thanks a bunch", "thank you flower daisy good job"),
    reaction!("moon", "Good night", "moon sleep tired stars bye"),
];

pub fn bytes(url: &str) -> Option<&'static [u8]> {
    GIFS.iter().find(|gif| gif.url == url).map(|gif| gif.bytes)
}

pub fn search(query: &str) -> Vec<Gif> {
    let query = query.to_lowercase();
    GIFS.iter().filter(|g| query.split_whitespace().all(|q| g.title.to_lowercase().contains(q) || g.terms.contains(q)))
        .map(|g| Gif {
            title: g.title.into(), url: g.url.into(), width: 144, height: 144,
            preview: g.url.into(), preview_width: 144, preview_height: 144, webp: g.url.into(),
        }).collect()
}
