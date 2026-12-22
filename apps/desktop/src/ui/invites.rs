//! Invites: creating, sharing and cancelling them, and arriving with one.
//!
//! An invite link (`sivryn://join/…`, see `links.rs`) opens the join dialog when
//! signed in to its instance; signed out, it fills in the login screen; signed in
//! elsewhere, a dialog offers to sign out and continue there. Links come from web
//! pages, so nothing is joined without a click.

use dioxus_native::prelude::dioxus_core::spawn_forever;
use dioxus_native::prelude::*;
use sivryn_client_core::protocol::GuildId;
use sivryn_client_core::protocol::api::{CreateInviteRequest, InviteCreated, InviteSummary};
use sivryn_client_core::protocol::permissions::Permissions;

use super::icons::{Icon, Svg};
use super::settings_view::ToggleRow;
use super::widgets::{IconButton, Segmented, SelectOption, set_if_alive};
use super::{AppState, Modal};
use crate::i18n::t;
use crate::links::{self, Invite};

/// An invite in hand, waiting for a session on its instance.
#[derive(Clone, PartialEq)]
pub struct PendingInvite {
    pub invite: Invite,
    /// It was signed up with, which joined its server already.
    pub signed_up: bool,
}

/// Picks up an invite link that started Sivryn or reached it since.
pub fn arrived(mut state: AppState) {
    let Some(invite) = links::take() else { return };
    state.invite.set(Some(PendingInvite { invite, signed_up: false }));
    process(state);
}

/// Acts on the pending invite once there is a session (also called after signing in).
pub fn process(mut state: AppState) {
    let Some(pending) = state.invite.peek().clone() else { return };
    // Signed out (or a saved session still being restored, then `signed_in`
    // comes back here): the login screen shows the invite.
    let Some(s) = state.session.peek().clone() else { return };
    if !pending.invite.is_for(s.api.base_url()) {
        state.modal.set(Some(Modal::ForeignInvite));
        return;
    }
    if !pending.signed_up {
        state.modal.set(Some(Modal::JoinGuild));
        return;
    }
    state.invite.set(None);
    let password = pending.invite.password.unwrap_or_default();
    spawn_forever(async move {
        // Opens the server it joined. An invite that signing up used up (or one
        // to the instance, which joins no server) fails here, which is fine.
        match s.api.accept_invite(&pending.invite.code, &password).await {
            Ok(g) => super::shell::open_joined_guild(state, g),
            Err(e) => {
                tracing::debug!(error = %e, "invite already used to sign up");
                state.report(state.refresh().await);
            }
        }
    });
}

/// Whether an invite field has an invite without its password in it.
pub fn needs_password(text: &str) -> bool {
    match links::pasted(text) {
        links::Pasted::Link(invite) => invite.password.is_none(),
        links::Pasted::Code(code) => !code.is_empty(),
    }
}

/// Hours an invite lasts.
const AGES: [(u32, &str); 4] =
    [(1, "invite.age_hour"), (24, "invite.age_day"), (7 * 24, "invite.age_week"), (30 * 24, "invite.age_month")];
const USES: [u32; 4] = [1, 5, 10, 100];

fn local_time(at: chrono::DateTime<chrono::Utc>) -> String {
    at.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string()
}

#[component]
pub fn InviteDialog(guild: GuildId) -> Element {
    let mut state = use_context::<AppState>();
    // One person, one day: a link that leaks later is worth nothing.
    let mut hours = use_signal(|| 24u32);
    let mut uses = use_signal(|| 1u32);
    let mut separate = use_signal(|| false);
    let mut created = use_signal(|| None::<InviteCreated>);
    let mut active = use_signal(Vec::<InviteSummary>::new);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);

    let reload = move || async move {
        let Some(s) = state.session.cloned() else { return };
        match s.api.invites(guild).await {
            Ok(list) => set_if_alive(active, list),
            Err(e) => set_if_alive(error, Some(e.to_string())),
        }
    };
    use_hook(move || spawn(reload()));

    let create = move |_| {
        let Some(s) = state.session.cloned() else { return };
        if *busy.peek() {
            return;
        }
        busy.set(true);
        error.set(None);
        let req = CreateInviteRequest { max_age_hours: Some(*hours.peek()), max_uses: Some(*uses.peek()) };
        spawn(async move {
            match s.api.create_invite(guild, &req).await {
                Ok(invite) => {
                    set_if_alive(created, Some(invite));
                    reload().await;
                }
                Err(e) => set_if_alive(error, Some(e.to_string())),
            }
            set_if_alive(busy, false);
        });
    };
    let mut cancel = move |code: String| {
        let Some(s) = state.session.cloned() else { return };
        // Goes through even if the dialog is closed right away.
        spawn_forever(async move {
            match s.api.cancel_invite(guild, &code).await {
                Ok(()) => state.toast(t("invite.cancelled"), false),
                // Used up, expired or cancelled by someone else meanwhile.
                Err(e) if e.is_not_found() => {}
                Err(e) => return state.report(Err(e.to_string())),
            }
            if let Ok(mut list) = active.try_write() {
                list.retain(|i| i.code != code);
            }
            if let Ok(mut shown) = created.try_write() {
                shown.take_if(|i| i.code == code);
            }
        });
    };

    let base = state.session.read().as_ref().map(|s| s.api.base_url().to_owned()).unwrap_or_default();
    let may_create = state.permissions(guild).allows(Permissions::CREATE_INVITE);
    let shown = created.read().clone().map(|i| {
        let password = Some(i.password.clone()).filter(|_| !*separate.read());
        (Invite { instance: base.clone(), code: i.code, password }.url(), i.password)
    });
    let ages = AGES.map(|(h, label)| SelectOption { value: h.to_string(), label: t(label).to_string() });
    let counts = USES.map(|n| SelectOption { value: n.to_string(), label: n.to_string() });
    rsx! {
        div { class: "overlay", onclick: move |_| state.modal.set(None),
            div { class: "dialog invite-dialog", onclick: move |e| e.stop_propagation(),
                div { class: "dialog-header",
                    h2 { {t("invite.title")} }
                    IconButton { icon: Icon::X, size: 18, onclick: move |_| state.modal.set(None) }
                }
                p { class: "muted", {t("invite.hint")} }
                if may_create {
                    div { class: "field",
                        label { class: "field-label", {t("invite.age")} }
                        Segmented {
                            value: hours.read().to_string(),
                            options: ages.to_vec(),
                            onchange: move |v: String| hours.set(v.parse().unwrap_or(24)),
                        }
                    }
                    div { class: "field",
                        label { class: "field-label", {t("invite.people")} }
                        Segmented {
                            value: uses.read().to_string(),
                            options: counts.to_vec(),
                            onchange: move |v: String| uses.set(v.parse().unwrap_or(1)),
                        }
                    }
                    button { class: if *busy.read() { "button primary busy" } else { "button primary" }, onclick: create,
                        if shown.is_some() { {t("invite.create_another")} } else { {t("invite.create")} }
                    }
                }
                if let Some((link, password)) = shown {
                    CopyField { label: t("invite.link"), value: link }
                    if *separate.read() {
                        CopyField { label: t("invite.password"), value: password }
                    }
                    ToggleRow {
                        label: t("invite.separate").to_string(),
                        hint: t("invite.separate_hint").to_string(),
                        on: *separate.read(),
                        onchange: move |v| separate.set(v),
                    }
                }
                if let Some(err) = error.read().as_ref() {
                    div { class: "form-error", "{err}" }
                }
                if !active.read().is_empty() {
                    label { class: "field-label", {t("invite.active")} }
                    div { class: "invite-list",
                        for invite in active.read().iter().cloned() {
                            div { key: "{invite.code}", class: "invite-row",
                                div { class: "invite-info",
                                    span { class: "code", "{invite.code}" }
                                    span { class: "muted small",
                                        "{state.display_name_in(Some(guild), invite.created_by)} · {invite.uses}/{invite.max_uses} · {t(\"invite.valid_until\")} {local_time(invite.expires_at)}"
                                    }
                                }
                                button { class: "button danger-ghost", onclick: move |_| cancel(invite.code.clone()), {t("invite.cancel")} }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn CopyField(label: &'static str, value: String) -> Element {
    let state = use_context::<AppState>();
    rsx! {
        div { class: "field",
            label { class: "field-label", "{label}" }
            div { class: "invite-code",
                span { class: "code", "{value}" }
                button {
                    class: "button",
                    onclick: move |_| {
                        super::menu::copy_to_clipboard(&value);
                        state.toast(t("toast.copied"), false);
                    },
                    Svg { icon: Icon::Copy, size: 16 }
                    {t("invite.copy")}
                }
            }
        }
    }
}

/// The invite's instance isn't the one signed in to.
#[component]
pub fn ForeignInviteDialog() -> Element {
    let mut state = use_context::<AppState>();
    let Some(pending) = state.invite.read().clone() else { return rsx! {} };
    let host = |url: &str| url.split_once("://").map_or(url, |(_, rest)| rest).trim_end_matches('/').to_owned();
    let theirs = host(&pending.invite.instance);
    let ours = state.session.read().as_ref().map(|s| host(s.api.base_url())).unwrap_or_default();
    let mut cancel = move || {
        state.invite.set(None);
        state.modal.set(None);
    };
    // The invite stays pending: the login screen picks it up.
    let switch = move |_| {
        spawn_forever(state.sign_out(true));
    };
    rsx! {
        div { class: "overlay", onclick: move |_| cancel(),
            div { class: "dialog", onclick: move |e| e.stop_propagation(),
                div { class: "dialog-header",
                    h2 { {t("invite.foreign_title")} }
                    IconButton { icon: Icon::X, size: 18, onclick: move |_| cancel() }
                }
                p { class: "muted", "{t(\"invite.foreign_text_1\")} {theirs}{t(\"invite.foreign_text_2\")} {ours}{t(\"invite.foreign_text_3\")}" }
                div { class: "dialog-actions",
                    button { class: "button ghost", onclick: move |_| cancel(), {t("common.cancel")} }
                    button { class: "button primary", autofocus: "true", onclick: switch, {t("invite.foreign_action")} }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_login_screen_only_asks_for_a_password_the_link_lacks() {
        use blitz_dom::Document;
        use dioxus_native::DioxusDocument;

        fn login() -> Element {
            let state = super::super::use_app_state(crate::settings::Settings::default);
            use_context_provider(|| state);
            rsx! { super::super::login::Login {} }
        }

        let mut doc = DioxusDocument::new(VirtualDom::new(login), Default::default());
        doc.initial_build();
        let mut state = doc.vdom.in_scope(ScopeId::APP, consume_context::<AppState>);
        // Instance, username, password and the invite; then also its password.
        for (link, inputs) in [("sivryn://join/chat.example.com/ab/c-d", 4), ("sivryn://join/chat.example.com/ab", 5)] {
            let invite = links::parse(link).unwrap();
            state.invite.set(Some(PendingInvite { invite, signed_up: false }));
            while doc.poll(None) {}
            assert_eq!(doc.query_selector_all("input").unwrap().len(), inputs, "{link}");
        }
    }

    #[test]
    fn a_whole_link_needs_no_password() {
        assert!(!needs_password(""));
        assert!(!needs_password("https://chat.example.com/ab#c-d"));
        assert!(needs_password("https://chat.example.com/ab"));
        assert!(needs_password("ab"));
    }
}
