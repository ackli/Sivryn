//! GIF search with GIPHY.
//!
//! GIPHY's terms forbid copying its GIFs or passing them through another
//! server, so a GIF is sent as its link (inside the encrypted message) and
//! every client loads it from GIPHY itself. Only GIPHY's own media hosts count
//! as such a link: nobody can use one to make others contact their server.

use std::sync::OnceLock;
use std::time::Duration;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use sivryn_client_core::protocol::api::GifConfig;

const SEARCH_URL: &str = "https://api.giphy.com/v1/gifs/search";
const TRENDING_URL: &str = "https://api.giphy.com/v1/gifs/trending";
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BYTES: usize = 12 * 1024 * 1024;
/// GIPHY's limit for search terms.
const MAX_QUERY: usize = 50;
pub const PAGE: usize = 24;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gif {
    /// GIPHY's ID; the same GIF can have different links.
    pub id: String,
    pub title: String,
    /// Small version for the picker.
    pub preview: String,
    /// The link that is sent.
    pub url: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, PartialEq)]
pub enum GifError {
    /// GIPHY's hourly limit for this instance's key is used up.
    Busy,
    /// GIPHY doesn't accept this instance's key.
    BadKey,
    Unavailable,
}

/// Whether `text` is exactly one link to a GIF on GIPHY's media servers.
pub fn is_gif_link(text: &str) -> bool {
    if text.chars().any(|c| c.is_whitespace() || c == '\\') {
        return false;
    }
    let Ok(url) = Url::parse(text) else { return false };
    let host = url.host_str().unwrap_or_default();
    let shard = host.strip_suffix(".giphy.com").and_then(|h| h.strip_prefix("media"));
    let host_ok = host == "i.giphy.com" || shard.is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
    url.scheme() == "https"
        && host_ok
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().to_ascii_lowercase().ends_with(".gif")
}

impl Gif {
    /// A GIF from a message, which only has the link.
    pub fn from_link(url: &str, title: &str, width: u32, height: u32) -> Option<Gif> {
        if !is_gif_link(url) {
            return None;
        }
        let parsed = Url::parse(url).ok()?;
        let parts: Vec<&str> = parsed.path_segments()?.collect();
        // `/media/[tracking/]ID/giphy.gif`; the file name picks the size.
        let (id, preview) = match parts[..] {
            ["media", .., id, file] if !id.is_empty() => (id.to_owned(), url.replace(file, "200w_d.gif")),
            _ => (parsed.path().to_owned(), url.to_owned()),
        };
        Some(Gif { id, title: title.to_owned(), preview, url: url.to_owned(), width, height })
    }
}

/// Adds a GIF to the favorites (newest first), or removes it.
pub fn toggle_favorite(favorites: &mut Vec<Gif>, gif: &Gif) {
    let before = favorites.len();
    favorites.retain(|g| g.id != gif.id);
    if favorites.len() == before {
        favorites.insert(0, gif.clone());
    }
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(TIMEOUT)
            .https_only(true)
            // A redirect could lead away from GIPHY.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("sivryn-client/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("HTTP client builds")
    })
}

/// Search results, or what is trending for an empty query.
pub async fn search(config: &GifConfig, query: &str) -> Result<Vec<Gif>, GifError> {
    let key = config.giphy_api_key.as_deref().ok_or(GifError::BadKey)?;
    let query: String = query.trim().chars().take(MAX_QUERY).collect();
    let mut url = Url::parse(if query.is_empty() { TRENDING_URL } else { SEARCH_URL }).expect("valid URL");
    {
        let mut params = url.query_pairs_mut();
        params.append_pair("api_key", key).append_pair("rating", &config.rating);
        params.append_pair("limit", &PAGE.to_string());
        if !query.is_empty() {
            params.append_pair("q", &query).append_pair("lang", crate::i18n::current().code());
        }
    }
    // Errors carry the URL and with it the key: never log them.
    let resp = http().get(url).send().await.map_err(|_| GifError::Unavailable)?;
    match resp.status().as_u16() {
        200 => {}
        401 | 403 => return Err(GifError::BadKey),
        429 => return Err(GifError::Busy),
        _ => return Err(GifError::Unavailable),
    }
    let body = resp.bytes().await.map_err(|_| GifError::Unavailable)?;
    parse(&body).ok_or(GifError::Unavailable)
}

#[derive(Deserialize)]
struct Page {
    data: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(default)]
    title: String,
    images: std::collections::HashMap<String, Rendition>,
}

/// GIPHY sends sizes as strings, and leaves out what a rendition doesn't have.
#[derive(Deserialize)]
struct Rendition {
    #[serde(default)]
    url: String,
    #[serde(default)]
    width: String,
    #[serde(default)]
    height: String,
}

fn parse(body: &[u8]) -> Option<Vec<Gif>> {
    let page: Page = serde_json::from_slice(body).ok()?;
    let gifs = page.data.into_iter().filter_map(|item| {
        let pick = |names: &[&str]| names.iter().filter_map(|n| item.images.get(*n)).find(|r| is_gif_link(&r.url));
        let full = pick(&["downsized_medium", "downsized", "fixed_width"])?;
        let preview = pick(&["fixed_width_downsampled", "fixed_width_small", "fixed_width"]).unwrap_or(full);
        Some(Gif {
            preview: preview.url.clone(),
            url: full.url.clone(),
            width: full.width.parse().unwrap_or(0),
            height: full.height.parse().unwrap_or(0),
            title: item.title.clone(),
            id: item.id.clone(),
        })
    });
    Some(gifs.collect())
}

/// Loads a GIF from GIPHY. Nothing is kept on disk (GIPHY doesn't allow it).
pub async fn fetch(url: &str) -> Option<Vec<u8>> {
    if !is_gif_link(url) {
        return None;
    }
    let mut resp = http().get(url).send().await.ok()?;
    if resp.status() != reqwest::StatusCode::OK {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BYTES {
            return None;
        }
    }
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_giphy_media_counts_as_a_gif() {
        assert!(is_gif_link("https://media.giphy.com/media/abc/giphy.gif"));
        assert!(is_gif_link("https://media3.giphy.com/media/v1.Y2lk/abc/200w.gif?cid=1&rid=200w.gif&ct=g"));
        assert!(is_gif_link("https://i.giphy.com/abc.gif"));
        for bad in [
            "http://media.giphy.com/media/abc/giphy.gif",
            "https://media.giphy.com.evil.example/a.gif",
            "https://evil.example/media.giphy.com/a.gif",
            "https://media.evil.giphy.com/a.gif",
            "https://media.giphy.com@evil.example/a.gif",
            "https://user@media.giphy.com/a.gif",
            "https://media.giphy.com:8443/a.gif",
            "https://media.giphy.com/a.mp4",
            "https://media.giphy.com/a.gif and text",
            "https://evil.example\\@media.giphy.com/a.gif",
            "",
        ] {
            assert!(!is_gif_link(bad), "{bad}");
        }
    }

    #[test]
    fn favorites_recognize_a_gif_by_its_id() {
        let link = "https://media3.giphy.com/media/v1.Y2lk/abc/giphy.gif?cid=1&rid=giphy.gif&ct=g";
        let sent = Gif::from_link(link, "Cat", 480, 270).unwrap();
        assert_eq!((sent.id.as_str(), sent.url.as_str()), ("abc", link));
        assert_eq!(sent.preview, "https://media3.giphy.com/media/v1.Y2lk/abc/200w_d.gif?cid=1&rid=200w_d.gif&ct=g");
        let found = Gif::from_link("https://media1.giphy.com/media/abc/200w.gif?cid=2", "", 0, 0).unwrap();
        let other = Gif::from_link("https://i.giphy.com/xyz.gif", "", 0, 0).unwrap();
        assert_eq!(other.preview, other.url);
        assert!(Gif::from_link("https://evil.example/media/abc/giphy.gif", "", 0, 0).is_none());

        let mut favorites = Vec::new();
        toggle_favorite(&mut favorites, &sent);
        toggle_favorite(&mut favorites, &other);
        assert_eq!(favorites, [other.clone(), sent]);
        toggle_favorite(&mut favorites, &found);
        assert_eq!(favorites, [other]);
    }

    #[test]
    fn reads_search_results() {
        let body = br#"{"data":[
            {"type":"gif","id":"a","title":"Cat","images":{
                "original":{"width":"480","height":"270"},
                "downsized_medium":{"url":"https://media1.giphy.com/media/a/giphy.gif?cid=x","width":"480","height":"270","size":"9"},
                "fixed_width_downsampled":{"url":"https://media1.giphy.com/media/a/200w_d.gif?cid=x","width":"200","height":"113"}}},
            {"type":"gif","id":"b","images":{"downsized_medium":{"url":"https://evil.example/b.gif","width":"1","height":"1"}}}
        ],"pagination":{},"meta":{}}"#;
        let gifs = parse(body).unwrap();
        assert_eq!(gifs.len(), 1);
        assert_eq!((gifs[0].width, gifs[0].height, gifs[0].title.as_str()), (480, 270, "Cat"));
        assert!(gifs[0].url.ends_with("giphy.gif?cid=x"));
        assert!(gifs[0].preview.contains("200w_d"));
        assert!(parse(b"oops").is_none());
    }
}
