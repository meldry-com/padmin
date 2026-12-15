use super::*;

use crate::utils::i18n::{Language, translate_text};

fn describe(policy: &RegistrationPolicy, lang: Language) -> String {
    let mode = match policy.registration_mode.as_deref() {
        Some("closed") => {
            "Public registration is closed. Administrators can still create accounts."
        }
        Some("invite_only") => "New members need a valid invitation.",
        Some("open") if !policy.password_registration_enabled => {
            "Open. Password registration is disabled."
        }
        Some("open") if policy.registration_token_required => {
            "Open. Password registration requires a token."
        }
        Some("open") => "Public registration is open.",
        _ => "Registration follows the configured sign-in methods.",
    };
    let source = if policy.override_mode.is_some() {
        "Pasion override"
    } else {
        "Server configuration"
    };
    format!(
        "{} · {}",
        translate_text(mode, lang),
        translate_text(source, lang)
    )
}

pub(super) fn panel(scope: &Scope) -> View {
    let language = crate::ui::context::get(scope).map(|ctx| ctx.language);
    let lang = move || language.map(|l| l.get()).unwrap_or(Language::En);
    let tr = move |s: &str| translate_text(s, lang());
    let live = scope.cage(None::<RegistrationPolicy>);
    let selected = scope.cage(None::<String>);
    let busy = scope.cage(false);
    let message = scope.cage(String::new());
    let accept = move |policy: RegistrationPolicy| {
        let _ = selected.try_revise(|v| *v = Some(policy.selection().into()));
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
                match registration_policy().await {
                    Ok(policy) => {accept(policy); Ok(String::new())}
                    Err(e) if e.status==404 => Ok("This Pasion version does not support live registration settings. Use the server configuration.".into()),
                    Err(e) => Err(e),
                }
            });
        }
    };
    reload();
    let s = scope.clone();
    let editable = scope.bond(move || !busy.get() && live.get().is_some());
    let changed = scope.bond(move || {
        !busy.get()
            && live.get().is_some_and(|p| {
                selected
                    .get()
                    .is_some_and(|mode| mode != p.selection() && p.update_body(&mode).is_ok())
            })
    });
    view().class("panel registration-policy").fill((
        view().class("registration-copy").fill((
            label("Registration").kind(glory::render::TextKind::Heading(2)),
            text().content(scope.bond(move || live.get().as_ref().map(|p|describe(p,lang())).unwrap_or_default())),
            label("Changes apply immediately and override workspace settings until you choose Server default."),
            status(message),
        )),
        view().class("registration-actions").fill((
            crate::ui::widgets::select("registration-policy")
                .name(tr("Registration mode"))
                .options([
                    sapid::select_option("inherit",tr("Server default")),
                    sapid::select_option("open",tr("Open")),
                    sapid::select_option("invite_only",tr("Invitation only")),
                    sapid::select_option("closed",tr("Closed")),
                ])
                .value(selected)
                .enabled(editable)
                .on_value_change(move |mode| {
                    if let (Some(policy), Some(next)) = (live.get(), mode) {
                        if let Err(e) = policy.update_body(&next) {
                            message.revise(|v| *v=e.to_string());
                            return;
                        }
                        selected.revise(|v| *v=Some(next));
                        message.revise(String::clear);
                    }
                }),
            action("Save registration",move || {
                let (Some(current),Some(mode))=(live.get(),selected.get()) else {return};
                let prompt = match mode.as_str() {
                    "open" => "Allow public registration immediately?",
                    "inherit" => "Restore the server configuration? This may reopen registration.",
                    "invite_only" => "Require an invitation? All valid registration tokens will be accepted.",
                    _ => "Close public registration? Existing members can still sign in.",
                };
                if !confirm(prompt) {return;}
                submit(&s,busy,message,async move {
                    match update_registration_policy(&current,&mode).await {
                        Ok(policy) => {accept(policy); Ok("Registration policy saved".into())}
                        Err(e) if e.status==409 => {
                            let _ = live.try_revise(|v| *v=None);
                            Err(HttpError::message("Registration changed elsewhere. Reload before saving."))
                        }
                        Err(e) => Err(e),
                    }
                });
            }).enabled(changed),
            action("Reload registration",reload).enabled(busy.map(|b| !*b)),
        )),
    ))
}
