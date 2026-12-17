use std::rc::Rc;

use glory::ui::*;

use crate::api::server_info::{RoomPolicy, room_policy};
use crate::ui::widgets::{action, confirm, label, load_quiet, select, status, submit};
use crate::utils::error::HttpError;
use crate::utils::i18n::{Language, translate_text};

pub(super) fn panel(scope: &Scope, refresh_status: Rc<dyn Fn()>) -> View {
    let language = crate::ui::context::get(scope).map(|ctx| ctx.language);
    let tr =
        move |key: &str| translate_text(key, language.map(|l| l.get()).unwrap_or(Language::En));
    let live = scope.cage(None::<RoomPolicy>);
    let selected = scope.cage(None::<String>);
    let busy = scope.cage(false);
    let message = scope.cage(String::new());
    let accept = move |policy: RoomPolicy| {
        let _ = selected.try_revise(|v| *v = Some(policy.mode.clone()));
        let _ = live.try_revise(|v| *v = Some(policy));
    };
    let reload = {
        let scope = scope.clone();
        move || {
            if busy.get() {
                return;
            }
            live.revise(|v| *v = None);
            selected.revise(|v| *v = None);
            load_quiet(&scope, busy, message, async move {
                match room_policy().await {
                    Ok(policy) => {accept(policy);Ok(String::new())}
                    Err(e) if e.status == 404 => Ok("This Palpo version uses the server configuration. Upgrade Palpo to edit this policy.".into()),
                    Err(e) => Err(e),
                }
            });
        }
    };
    reload();
    let summary = scope.bond(move || {
        let Some(policy) = live.get() else {
            return String::new();
        };
        tr(if policy.private_room_creation {
            "Private creation is required for new rooms."
        } else {
            "Standard room creation rules apply."
        })
    });
    let changed = scope.bond(move || {
        !busy.get()
            && live.get().is_some_and(|p| {
                selected
                    .get()
                    .is_some_and(|mode| mode != p.mode && p.requires_private(&mode).is_ok())
            })
    });
    let selector = select("room-creation-policy")
        .name(tr("Room creation mode"))
        .options([
            sapid::select_option("inherit", tr("Server default")),
            sapid::select_option("private", tr("Require private rooms")),
            sapid::select_option("standard", tr("Standard rules")),
        ])
        .value(selected)
        .enabled(scope.bond(move || !busy.get() && live.get().is_some()))
        .on_value_change(move |mode| {
            if let (Some(policy), Some(mode)) = (live.get(), mode) {
                if let Err(e) = policy.requires_private(&mode) {
                    message.revise(|v| *v = e.to_string());
                    return;
                }
                selected.revise(|v| *v = Some(mode));
                message.revise(String::clear);
            }
        });
    let s = scope.clone();
    let save = action("Save room policy", move || {
        let (Some(policy), Some(mode)) = (live.get(), selected.get()) else {
            return;
        };
        let Ok(private) = policy.requires_private(&mode) else {
            return;
        };
        if !confirm(if private {
            "Require private rooms for new conversations?"
        } else {
            "Use standard creation rules? New rooms may be public or unencrypted."
        }) {
            return;
        }
        let refresh = refresh_status.clone();
        submit(&s, busy, message, async move {
            match policy.save(&mode).await {
                Ok(updated) => {
                    accept(updated);
                    refresh();
                    Ok("Room policy saved".into())
                }
                Err(e) if e.status == 409 => {
                    let _ = live.try_revise(|v| *v = None);
                    Err(HttpError::message(
                        "Room policy changed elsewhere. Reload before saving.",
                    ))
                }
                Err(e) => Err(e),
            }
        });
    })
    .enabled(changed);
    view().class("panel registration-policy").fill((
        view().class("registration-copy").fill((
            label("Private room creation").kind(glory::render::TextKind::Heading(2)),
            text().content(summary),
            label("Private rooms start invite-only without guest access. New chats start encrypted. Existing rooms and later changes are unaffected."),
            status(message),
        )),
        view().class("registration-actions").fill((
            selector, save, action("Reload room policy",reload).enabled(busy.map(|v| !*v)),
        )),
    ))
}
