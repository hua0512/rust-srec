use hls::{Map, MediaSegment};
use url::Url;

/// TwitCasting serves its playlists from hosts under `twitcasting.tv`.
pub(crate) fn is_twitcasting_playlist(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|host| host == "twitcasting.tv" || host.ends_with(".twitcasting.tv"))
}

/// Until a new broadcast has enough video of its own, its playlist starts with
/// a loading screen in a different format, which would end up as a separate
/// recording file.
///
/// It is recognized by a `preroll-` name or, where the segments are numbered
/// together with the real ones, by an init map with a negative number
/// (`init.-1.mp4`, against `init.2.mp4` for the broadcast).
pub(crate) fn is_preroll_segment(segment: &MediaSegment, map: Option<&Map>) -> bool {
    segment.uri.contains("preroll-") || map.is_some_and(|map| has_negative_number(&map.uri))
}

fn has_negative_number(uri: &str) -> bool {
    let path = uri.split(['?', '#']).next().unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or_default();
    name.split('.').any(|part| {
        part.strip_prefix('-')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    })
}
