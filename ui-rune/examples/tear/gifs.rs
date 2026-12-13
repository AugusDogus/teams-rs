//! The GIF picker after trending. Every answer fills the same rows with
//! new URLs. The grid must ask for their previews even if no row moved.

use rune::{ElementInfo, Runtime};
use serde::Serialize;
use teams_core::api::models::Gif;
use teams_rune::{Pic, Teams, testing};
use tear_host::{Choice, Failure, Hosts, Test, TestInfo, World, g};

use super::{Action, HOST, Window, WindowHost, size_gen};

const SKIP_PREVIEWS: &str = "skip-previews";

pub(super) fn open(width: u32, height: u32) -> Runtime<Teams> {
    let mut rt = testing::runtime_sized(testing::notes(), (width as f32, height as f32));
    testing::settle(&mut rt);
    testing::tap(&mut rt, "composer-gif");
    rt
}

fn results(seq: u64) -> Vec<Gif> {
    let mut gifs = testing::fixture_gifs(12);
    for gif in &mut gifs {
        let prefix = format!("search-{seq}-");
        gif.url = gif.url.replace("fx-", &prefix);
        gif.webp = gif.webp.replace("fx-", &prefix);
    }
    gifs
}

pub(super) fn reply(rt: &mut Runtime<Teams>, seq: u64, bug: Option<&str>) {
    rt.update_if(|s, _| {
        if bug == Some(SKIP_PREVIEWS) && seq == s.ui.gifs.seq
            && let Some(picker) = &mut s.ui.layers.gif_picker
            && !picker.gifs.is_empty()
        {
            // The pre-9b810092 behavior: replace the GIFs and rely on
            // the grid reporting a change in visible rows.
            picker.gifs = results(seq);
            return true;
        }
        s.on_gifs(seq, Ok(results(seq)))
    });
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct Grid {
    query: String,
    seq: u64,
    urls: Vec<String>,
    tiles: usize,
    missing: Option<usize>,
}

pub(super) fn grid(rt: &Runtime<Teams>, elements: &[ElementInfo]) -> Option<Grid> {
    let picker = rt.state.ui.layers.gif_picker.as_ref()?;
    let media = &rt.state.m.read().media;
    let mut tiles = elements.iter().filter_map(|e| e.key.as_deref()?.strip_prefix("gif-")?.parse::<usize>().ok());
    Some(Grid {
        query: rt.state.ui.gifs.search.text.clone(),
        seq: rt.state.ui.gifs.seq,
        urls: picker.gifs.iter().map(|gif| gif.webp.clone()).collect(),
        tiles: tiles.clone().count(),
        missing: tiles.find(|&i| !picker.gifs.get(i).is_some_and(|gif| media.holds(&Pic::Remote(gif.webp.clone())))),
    })
}

/// Searches can return out of order. Only the most recent request may
/// change the grid, and while it is pending the previous results stay up.
#[derive(Clone, Debug, Default, Serialize)]
pub(super) struct Searches {
    query: String,
    latest: u64,
    pending: Vec<u64>,
    shown: Option<u64>,
}

pub(super) struct GifSearch;

impl Test for GifSearch {
    type State = Searches;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "gif-search".to_owned(),
            description: Some("GIF searches over trending, late answers and resizes".to_owned()),
            max_steps: Some(10),
            bug: Some(SKIP_PREVIEWS.to_owned()),
            hosts: vec![HOST.to_owned()],
            ..TestInfo::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host(HOST, WindowHost)
    }

    fn state(&self) -> Searches {
        Searches::default()
    }

    fn choices(&self, w: &World<'_, Searches>) -> Vec<Choice<Action>> {
        if !w.app::<Window>(HOST).snap.started {
            return vec![Choice::generated("open_gifs", size_gen("open_gifs"))];
        }
        let mut choices = vec![Choice::generated("resize", size_gen("resize"))];
        if w.state.shown.is_some() {
            let typed = g::object([("kind", g::constant("search_gifs")), ("text", g::element(["right", " you", " know"]))]);
            choices.push(Choice::generated("search_gifs", typed).weight(3));
        }
        for &seq in &w.state.pending {
            choices.push(Choice::exact(Action::GifReply { seq }).weight(4));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, Searches>, action: Action) -> Result<(), Failure> {
        let s = &mut w.state;
        match &action {
            Action::OpenGifs { .. } => {
                s.latest = 1;
                s.pending.push(s.latest);
            }
            Action::SearchGifs { text } => {
                s.query.push_str(text);
                // Typing cancels the previous search. The debounce then
                // issues a new one during the half second after the key.
                s.latest += 2;
                s.pending.push(s.latest);
            }
            Action::GifReply { seq } => {
                s.pending.retain(|n| n != seq);
                if *seq == s.latest {
                    s.shown = Some(*seq);
                }
            }
            _ => {}
        }
        w.send(HOST, action);
        Ok(())
    }

    fn check(&self, w: &World<'_, Searches>) -> Result<(), Failure> {
        let snap = &w.app::<Window>(HOST).snap;
        if !snap.started {
            return Ok(());
        }
        let Some(grid) = &snap.gifs else {
            return Err(Failure::assert("gif-picker", format!("picker missing at {:?}", snap.size)));
        };
        if grid.seq != w.state.latest || grid.query != w.state.query {
            return Err(Failure::assert("gif-query", format!("expected search {} for {:?}, got {} for {:?}", w.state.latest, w.state.query, grid.seq, grid.query)));
        }
        let expected = w.state.shown.map(results).unwrap_or_default();
        if !grid.urls.iter().eq(expected.iter().map(|gif| &gif.webp)) || (!expected.is_empty() && grid.tiles == 0) {
            return Err(Failure::assert("gif-results", format!("expected {:?}, got {grid:?}", w.state.shown)));
        }
        if let Some(i) = grid.missing {
            return Err(Failure::assert("gif-previews", format!("tile {i} of search {:?} has no preview request in {:?}", w.state.shown, snap.size)));
        }
        Ok(())
    }
}
