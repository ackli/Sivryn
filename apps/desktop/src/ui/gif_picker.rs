//! GIF picker of the message box, and GIFs in messages.

use std::sync::Arc;
use std::time::Duration;

use dioxus_native::prelude::dioxus_core::Task;
use dioxus_native::prelude::*;
use sivryn_client_core::protocol::ChannelId;
use sivryn_client_core::protocol::api::GifConfig;
use sivryn_media::RgbaFrame;
use tokio::sync::watch;

use super::AppState;
use super::emoji_picker::PickerTarget;
use super::icons::{Icon, Svg};
use super::media::{FrameCanvas, Frames, MAX_CHAT_HEIGHT, MAX_CHAT_WIDTH, chat_size};
use crate::files;
use crate::gifs::{self, Gif, GifError};
use crate::i18n::t;

/// Wait for a pause in typing: every search counts towards GIPHY's limit.
const TYPING_PAUSE: Duration = Duration::from_millis(500);
/// Width of a result in the picker.
const TILE_WIDTH: u32 = 170;

pub fn open(mut state: AppState, channel: ChannelId) {
    state.picker.set(Some(PickerTarget::Gif(channel)));
}

#[derive(Clone, PartialEq)]
enum Results {
    Loading,
    /// This instance has no GIPHY key.
    Off,
    Failed(&'static str),
    Found(Vec<Gif>),
}

fn message(error: GifError) -> &'static str {
    match error {
        GifError::Busy => t("gif.busy"),
        GifError::BadKey => t("gif.bad_key"),
        GifError::Unavailable => t("gif.unavailable"),
    }
}

#[component]
pub fn GifPicker(channel: ChannelId) -> Element {
    let mut state = use_context::<AppState>();
    let mut query = use_signal(String::new);
    let mut config = use_signal(|| None::<GifConfig>);
    let mut results = use_signal(|| Results::Loading);
    let mut running = use_signal(|| None::<Task>);
    let mut favorites = use_signal(|| false);
    // Every tile loads and plays a GIF: not all favorites at once.
    let mut shown = use_signal(|| gifs::PAGE);

    // Typing again drops the search before it.
    let mut search = move |pause: bool| {
        if let Some(task) = running.take() {
            task.cancel();
        }
        let task = spawn(async move {
            if pause {
                tokio::time::sleep(TYPING_PAUSE).await;
            }
            let known = config.peek().clone();
            let settings = match known {
                Some(c) => c,
                None => {
                    let Some(s) = state.session.cloned() else { return };
                    match s.api.gif_config().await {
                        Ok(c) => {
                            config.set(Some(c.clone()));
                            c
                        }
                        // A server from before GIFs.
                        Err(e) if e.is_not_found() => return results.set(Results::Off),
                        Err(_) => return results.set(Results::Failed(t("gif.unavailable"))),
                    }
                }
            };
            if settings.giphy_api_key.is_none() {
                return results.set(Results::Off);
            }
            results.set(Results::Loading);
            let wanted = query.peek().clone();
            results.set(match gifs::search(&settings, &wanted).await {
                Ok(found) => Results::Found(found),
                Err(e) => Results::Failed(message(e)),
            });
        });
        running.set(Some(task));
    };
    use_hook(move || search(false));

    rsx! {
        div { class: "menu-backdrop", onmousedown: move |_| state.picker.set(None) }
        div { class: "emoji-picker gif-picker", onmousedown: move |e| e.stop_propagation(),
            div { class: "emoji-search",
                Svg { icon: Icon::Search, size: 16 }
                input {
                    autofocus: "true",
                    value: "{query}",
                    placeholder: t("gif.search"),
                    oninput: move |e| {
                        query.set(e.value());
                        favorites.set(false);
                        search(true);
                    },
                    onkeydown: move |e| {
                        if e.key() == Key::Escape {
                            state.picker.set(None);
                        }
                    },
                }
            }
            div { class: "gif-tabs",
                div {
                    class: if *favorites.read() { "gif-tab" } else { "gif-tab active" },
                    onclick: move |_| {
                        favorites.set(false);
                        if !query.peek().is_empty() {
                            query.set(String::new());
                            search(false);
                        }
                    },
                    {t("gif.trending")}
                }
                div {
                    class: if *favorites.read() { "gif-tab active" } else { "gif-tab" },
                    onclick: move |_| {
                        shown.set(gifs::PAGE);
                        favorites.set(true);
                    },
                    Svg { icon: Icon::Star, size: 14 }
                    {t("gif.favorites")}
                }
            }
            if *favorites.read() {
                div { class: "gif-grid",
                    if state.settings.read().favorite_gifs.is_empty() {
                        div { class: "gif-note muted", {t("gif.no_favorites")} }
                    }
                    for gif in state.settings.read().favorite_gifs.iter().take(*shown.read()).cloned() {
                        GifTile { key: "{gif.id}", channel, gif }
                    }
                    if state.settings.read().favorite_gifs.len() > *shown.read() {
                        button { class: "button gif-more", onclick: move |_| shown += gifs::PAGE, {t("gif.more")} }
                    }
                }
            } else {
                div { class: "gif-grid",
                match results.read().clone() {
                    Results::Loading => rsx! { div { class: "gif-note", div { class: "spinner small" } } },
                    Results::Off => rsx! { div { class: "gif-note muted", {t("gif.off")} } },
                    Results::Failed(text) => rsx! { div { class: "gif-note muted", "{text}" } },
                    Results::Found(found) if found.is_empty() => rsx! { div { class: "gif-note muted", {t("gif.none")} } },
                    Results::Found(found) => rsx! {
                        for gif in found {
                            GifTile { key: "{gif.id}", channel, gif }
                        }
                    },
                }
                }
            }
            div { class: "gif-credit", "Powered by GIPHY" }
        }
    }
}

#[component]
fn GifTile(channel: ChannelId, gif: Gif) -> Element {
    let mut state = use_context::<AppState>();
    let height = match gif.width {
        0 => TILE_WIDTH,
        w => (TILE_WIDTH * gif.height / w).clamp(60, 240),
    };
    let (frames, failed) = use_gif(gif.preview.clone(), TILE_WIDTH * 2, 480, true);
    let title = gif.title.clone();
    let starred = gif.clone();
    rsx! {
        div {
            class: "gif-tile",
            style: "width: {TILE_WIDTH}px; height: {height}px;",
            title: "{title}",
            onclick: move |_| {
                state.picker.set(None);
                super::chat_view::send_gif(state, channel, &gif);
            },
            GifCanvas { frames, failed }
            GifStar { gif: starred }
        }
    }
}

/// Adds a GIF to the favorites or removes it.
#[component]
fn GifStar(gif: Gif) -> Element {
    let state = use_context::<AppState>();
    let on = state.settings.read().favorite_gifs.iter().any(|g| g.id == gif.id);
    rsx! {
        div {
            class: if on { "gif-star on" } else { "gif-star" },
            title: if on { t("gif.favorite_remove") } else { t("gif.favorite_add") },
            onclick: move |e| {
                // Not a click on the GIF, which would send or open it.
                e.stop_propagation();
                state.update_settings(|s| gifs::toggle_favorite(&mut s.favorite_gifs, &gif));
            },
            Svg { icon: Icon::Star, size: 16, filled: on }
        }
    }
}

type GifFrames = Signal<Option<watch::Receiver<Option<Arc<RgbaFrame>>>>>;

/// Loads and plays a GIF as long as the component is shown.
fn use_gif(url: String, max_w: u32, max_h: u32, load: bool) -> (GifFrames, Signal<bool>) {
    let mut frames: GifFrames = use_signal(|| None);
    let mut failed = use_signal(|| false);
    let mut started = use_signal(|| false);
    use_effect(use_reactive!(|load| {
        if !load || *started.peek() {
            return;
        }
        started.set(true);
        let url = url.clone();
        spawn(async move {
            let Some(bytes) = gifs::fetch(&url).await else { return failed.set(true) };
            match tokio::task::spawn_blocking(move || files::decode(&bytes, max_w, max_h)).await {
                Ok(Ok(decoded)) => frames.set(Some(files::play(decoded))),
                _ => failed.set(true),
            }
        });
    }));
    (frames, failed)
}

#[component]
fn GifCanvas(frames: GifFrames, failed: Signal<bool>) -> Element {
    // The canvas binds its frames once; keys only take effect in lists.
    let shown = frames.read().clone().map(|f| ("gif", f));
    rsx! {
        for (key, f) in shown.clone() {
            FrameCanvas { key: "{key}", frames: Frames(f) }
        }
        if *failed.read() {
            div { class: "image-failed", Svg { icon: Icon::File, size: 20 } span { {t("media.unavailable")} } }
        } else if shown.is_none() {
            div { class: "image-loading", div { class: "spinner small" } }
        }
    }
}

/// A GIF in a message. With loading turned off, it waits for a click.
#[component]
pub fn GifView(url: String, title: String, width: Option<u32>, height: Option<u32>) -> Element {
    let state = use_context::<AppState>();
    let mut clicked = use_signal(|| false);
    let load = state.settings.read().load_gifs || *clicked.read();
    // Sizes come from the sender: keep them sane.
    let (w, h) = chat_size(width.unwrap_or(0).min(8192), height.unwrap_or(0).min(8192));
    let starred = Gif::from_link(&url, &title, w, h);
    let (frames, failed) = use_gif(url.clone(), MAX_CHAT_WIDTH * 2, MAX_CHAT_HEIGHT * 2, load);
    rsx! {
        div {
            class: "chat-image",
            style: "width: {w}px; aspect-ratio: {w} / {h};",
            onclick: move |_| {
                if load { files::open_link(&url) } else { clicked.set(true) }
            },
            if load {
                GifCanvas { frames, failed }
            } else {
                div { class: "image-loading", Svg { icon: Icon::Image, size: 20 } span { {t("gif.click_to_load")} } }
            }
            div { class: "gif-mark", "GIPHY" }
            if let Some(gif) = starred {
                GifStar { gif }
            }
        }
    }
}
