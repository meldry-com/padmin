use super::*;

fn own_username() -> Option<String> {
    let mxid = crate::utils::storage::get_item("user_id")?;
    Some(mxid.strip_prefix('@')?.split(':').next()?.to_string())
}

/// One server page per account section. Keep only cursor history, never
/// duplicate the server's dataset in a local pagination window.
struct Pages<T: 'static> {
    list: AccountList,
    rows: Cage<Vec<T>>,
    cursors: Cage<Vec<String>>,
    next: Cage<Option<String>>,
}

impl<T> Copy for Pages<T> {}
impl<T> Clone for Pages<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: serde::de::DeserializeOwned + Clone + 'static> Pages<T> {
    fn new(scope: &Scope, list: AccountList) -> Self {
        Self {
            list,
            rows: scope.cage(Vec::new()),
            cursors: scope.cage(Vec::new()),
            next: scope.cage(None),
        }
    }

    async fn load(self, id: &str, mut cursors: Vec<String>) -> Result<(), HttpError> {
        loop {
            let page: PasionPage<T> = self
                .list
                .fetch(id, cursors.last().map(String::as_str))
                .await?;
            if page.data.is_empty() && cursors.pop().is_some() {
                continue;
            }
            if page
                .next_cursor
                .as_ref()
                .is_some_and(|next| cursors.contains(next))
            {
                return Err(HttpError::message("Pasion returned a repeated page cursor"));
            }
            let _ = self.rows.try_revise(|slot| *slot = page.data);
            let _ = self.next.try_revise(|slot| *slot = page.next_cursor);
            let _ = self.cursors.try_revise(|slot| *slot = cursors);
            return Ok(());
        }
    }

    fn controls(
        self,
        scope: &Scope,
        id: &str,
        label: &str,
        busy: Cage<bool>,
        message: Cage<String>,
    ) -> View {
        let button = |title: String, forward: bool| {
            let s = scope.clone();
            let id = id.to_owned();
            action(&title, move || {
                if busy.get() {
                    return;
                }
                let mut cursors = self.cursors.get();
                if forward {
                    let Some(after) = self.next.get() else {
                        return;
                    };
                    cursors.push(after);
                } else if cursors.pop().is_none() {
                    return;
                }
                let id = id.clone();
                load_quiet(&s, busy, message, async move {
                    self.load(&id, cursors).await?;
                    Ok("Page loaded".into())
                });
            })
        };
        view().fill((
            button(format!("Previous {label}"), false).enabled(self.cursors.map(|c| !c.is_empty())),
            text().content(self.cursors.map(|c| format!("Page {}", c.len() + 1))),
            button(format!("Next {label}"), true).enabled(self.next.map(|n| n.is_some())),
        ))
    }

    async fn refresh_after_write(self, id: &str, message: String) -> Result<String, HttpError> {
        let cursors = self.cursors.try_get().unwrap_or_default();
        match self.load(id, cursors).await {
            Ok(()) => Ok(message),
            Err(error) => Err(HttpError::message(format!(
                "{message}. Refresh account to update the list: {error}"
            ))),
        }
    }
}

async fn reload(
    id: &str,
    user: Cage<Option<PasionUser>>,
    emails: Pages<PasionUserEmail>,
    browser: Pages<PasionBrowserSession>,
    oauth: Pages<PasionOAuth2Session>,
) -> Result<(), HttpError> {
    let u = pasion_get_user(id).await?;
    let _ = user.try_revise(|slot| *slot = Some(u));
    emails.load(id, Vec::new()).await?;
    browser.load(id, Vec::new()).await?;
    oauth.load(id, Vec::new()).await?;
    Ok(())
}

pub(super) fn render(scope: &Scope, id: String) -> View {
    let user = scope.cage(None::<PasionUser>);
    let emails = Pages::<PasionUserEmail>::new(scope, AccountList::Emails);
    let browser = Pages::<PasionBrowserSession>::new(scope, AccountList::BrowserSessions);
    let oauth = Pages::<PasionOAuth2Session>::new(scope, AccountList::ClientSessions);
    let busy = scope.cage(false);
    let message = scope.cage(String::new());
    let email_pages = emails.controls(scope, &id, "emails", busy, message);
    let browser_pages = browser.controls(scope, &id, "browser sessions", busy, message);
    let oauth_pages = oauth.controls(scope, &id, "client sessions", busy, message);
    let (name, name_input) = field(scope, "Display name");
    let (locale, locale_input) = field(scope, "Preferred locale");
    let (avatar, avatar_input) = field(scope, "Avatar URL");
    let first = scope.cage(true);
    let s = scope.clone();
    let uid = id.clone();
    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let id = uid.clone();
        load_quiet(&s, busy, message, async move {
            reload(&id, user, emails, browser, oauth).await?;
            if first.try_get().unwrap_or(false) {
                if let Ok(Some(u)) = user.try_get() {
                    let _ = name.try_revise(|slot| *slot = u.display_name.unwrap_or_default());
                    let _ =
                        locale.try_revise(|slot| *slot = u.preferred_locale.unwrap_or_default());
                    let _ = avatar.try_revise(|slot| *slot = u.avatar_url.unwrap_or_default());
                }
                let _ = first.try_revise(|slot| *slot = false);
            }
            Ok("Account loaded".into())
        });
    });
    refresh();
    let s = scope.clone();
    let uid = id.clone();
    let profile=view().name("Account profile").fill((label("Profile"),name_input,locale_input,avatar_input,action("Save profile",move||{
        let id=uid.clone();let n=name.get();let l=locale.get();let a=avatar.get();submit(&s,busy,message,async move{let u=pasion_update_user(&id,serde_json::json!({"display_name":nullable(n),"preferred_locale":nullable(l),"avatar_url":nullable(a)})).await?;let _=user.try_revise(|slot| *slot = Some(u));Ok("Profile saved".into())});
    }).enabled(user.map(|u|u.as_ref().is_some_and(|u|u.deactivated_at.is_none())))));
    let (erase, erase_input) = check_field(
        scope,
        "Erase homeserver data on deactivation (irreversible)",
        false,
    );
    let mut controls = Vec::new();
    for (title, property, value, protect_self) in [
        ("Grant administrator", "admin", true, false),
        ("Revoke administrator", "admin", false, true),
        ("Lock account", "locked", true, true),
        ("Unlock account", "locked", false, false),
        ("Deactivate account", "deactivated", true, true),
        ("Reactivate account", "deactivated", false, false),
    ] {
        let s = scope.clone();
        let uid = id.clone();
        controls.push(
            action(title, move || {
                let Some(u) = user.get() else {
                    return;
                };
                if protect_self && own_username().as_deref() == Some(u.username.as_str()) {
                    message.revise(|slot| {
                        *slot = "This operation is disabled for your own account".into()
                    });
                    return;
                }
                if !confirm(&format!(
                    "{title} for {}?{}",
                    u.username,
                    if property == "deactivated" && value && erase.get() {
                        " Homeserver data will be erased permanently."
                    } else {
                        ""
                    }
                )) {
                    return;
                }
                let id = uid.clone();
                let mut payload = serde_json::json!({property:value});
                if property == "deactivated" && value {
                    payload["hs_erase"] = erase.get().into();
                }
                submit(&s, busy, message, async move {
                    let u = pasion_update_user(&id, payload).await?;
                    let _ = user.try_revise(|slot| *slot = Some(u));
                    let _ = erase.try_revise(|slot| *slot = false);
                    reload(&id, user, emails, browser, oauth).await?;
                    Ok(format!("{title} completed"))
                });
            })
            .enabled(user.map(move |u| {
                u.as_ref().is_some_and(|u| {
                    let self_account = own_username().as_deref() == Some(u.username.as_str());
                    if protect_self && self_account {
                        return false;
                    }
                    match property {
                        "admin" => u.admin != value,
                        "locked" => (u.locked_at.is_some()) != value,
                        "deactivated" => (u.deactivated_at.is_some()) != value,
                        _ => false,
                    }
                })
            })),
        );
    }
    let controls = view().name("Account access").fill((
        label("Access and account state"),
        erase_input,
        view().fill(controls),
    ));
    let (password, password_input) = field(scope, "New password");
    let (skip, skip_input) = check_field(scope, "Skip password policy", false);
    let (end_sessions, end_input) =
        check_field(scope, "End browser sessions after password reset", true);
    let s = scope.clone();
    let uid = id.clone();
    let password_form = view().name("Password reset").fill((
        label("Set password"),
        password_input.purpose(Purpose::Password),
        skip_input,
        end_input,
        action("Reset password", move || {
            if !confirm("Set a new password for this sign-in account?") {
                return;
            }
            let id = uid.clone();
            let pw = password.get();
            let skip = skip.get();
            let end = end_sessions.get();
            submit(&s, busy, message, async move {
                required(pw.clone(), "Password")?;
                let count = pasion_reset_password(&id, &pw, skip, end).await?;
                let _ = password.try_revise(|slot| *slot = String::new());
                if end {
                    return browser
                        .refresh_after_write(
                            &id,
                            format!("Password changed. {count} browser sessions terminated"),
                        )
                        .await;
                }
                Ok("Password changed".into())
            });
        })
        .enabled(user.map(|u| u.as_ref().is_some_and(|u| u.deactivated_at.is_none()))),
    ));
    let (reason, reason_input) = field(scope, "Risk action reason (optional)");
    let mut risk_buttons = Vec::new();
    for (title, risk) in [
        ("Terminate browser sessions", "terminate_sessions"),
        ("Risk: lock account", "lock"),
    ] {
        let s = scope.clone();
        let uid = id.clone();
        risk_buttons.push(
            action(title, move || {
                if risk != "terminate_sessions"
                    && user
                        .get()
                        .as_ref()
                        .is_some_and(|u| own_username().as_deref() == Some(u.username.as_str()))
                {
                    message.revise(|slot| *slot = "Cannot lock your own account".into());
                    return;
                }
                if !confirm(title) {
                    return;
                }
                let id = uid.clone();
                let reason = optional(reason.get());
                submit(&s, busy, message, async move {
                    let result = pasion_risk_action(&id, risk, reason.as_deref()).await?;
                    reload(&id, user, emails, browser, oauth).await?;
                    Ok(format!(
                        "Risk action completed; {} sessions terminated",
                        result.sessions_terminated.unwrap_or(0)
                    ))
                });
            })
            .enabled(busy.map(|b| !b)),
        );
    }
    let risks = view().name("Risk actions").fill((
        label("Risk actions"),
        reason_input,
        view().fill(risk_buttons),
    ));
    let (email, email_input) = field(scope, "New email address");
    let s = scope.clone();
    let uid = id.clone();
    let es = scope.clone();
    let es_user = id.clone();
    let email_section = view().name("Account emails").fill((
        label("Email addresses"),
        email_input.purpose(Purpose::Email),
        action("Add email", move || {
            let id = uid.clone();
            let address = email.get();
            submit(&s, busy, message, async move {
                let address = required(address, "Email")?;
                if !address.contains('@') || address.chars().any(char::is_whitespace) {
                    return Err(HttpError::message("Enter a valid email address"));
                }
                pasion_add_user_email(&id, &address).await?;
                let _ = email.try_revise(|slot| *slot = String::new());
                emails.load(&id, Vec::new()).await?;
                Ok("Email added".into())
            });
        }),
        email_pages,
        each(
            emails.rows,
            |e| e.id.clone(),
            move |e, _| {
                let id = e.get().id;

                let s = es.clone();
                let user_id = es_user.clone();

                view().fill((
                    text().content(e.map(|e| {
                        format!(
                            "{} · {} · {}",
                            e.email,
                            if e.is_primary { "primary" } else { "secondary" },
                            if e.confirmed_at.is_some() {
                                "confirmed"
                            } else {
                                "unconfirmed"
                            }
                        )
                    })),
                    action("Remove email", move || {
                        if !confirm("Remove this email address?") {
                            return;
                        }
                        let id = id.clone();
                        let user_id = user_id.clone();
                        submit(&s, busy, message, async move {
                            pasion_delete_user_email(&id).await?;
                            emails
                                .refresh_after_write(&user_id, "Email removed".into())
                                .await
                        });
                    }),
                ))
            },
        ),
    ));
    let bs = scope.clone();
    let bs_user = id.clone();
    let os = scope.clone();
    let os_user = id.clone();
    let sessions = view().name("Account sessions").fill((
        label("Active browser sessions"),
        browser_pages,
        each(
            browser.rows,
            |r| r.id.clone(),
            move |r, _| {
                let s = bs.clone();
                let user_id = bs_user.clone();
                let id = r.get().id;
                view().fill((
                    text().content(r.map(|r| {
                        format!(
                            "{} · created {} · last active {} · IP {} · {}",
                            r.id,
                            r.created_at,
                            r.last_active_at.as_deref().unwrap_or("—"),
                            r.last_active_ip.as_deref().unwrap_or("—"),
                            r.user_agent.as_deref().unwrap_or("—")
                        )
                    })),
                    action("End browser session", move || {
                        if !confirm("End this browser session?") {
                            return;
                        }
                        let id = id.clone();
                        let user_id = user_id.clone();
                        submit(&s, busy, message, async move {
                            pasion_finish_browser_session(&id).await?;
                            browser
                                .refresh_after_write(&user_id, "Browser session ended".into())
                                .await
                        });
                    }),
                ))
            },
        ),
        label("Active OAuth2 client sessions"),
        oauth_pages,
        each(
            oauth.rows,
            |r| r.id.clone(),
            move |r, _| {
                let s = os.clone();
                let user_id = os_user.clone();
                let id = r.get().id;
                view().fill((
                    text().content(r.map(|r| {
                        format!(
                            "{} · client {} · scope {} · last active {}",
                            r.id,
                            r.client_id,
                            r.scope,
                            r.last_active_at.as_deref().unwrap_or("—")
                        )
                    })),
                    action("End client session", move || {
                        if !confirm("End this client session and revoke its tokens?") {
                            return;
                        }
                        let id = id.clone();
                        let user_id = user_id.clone();
                        submit(&s, busy, message, async move {
                            pasion_finish_oauth2_session(&id).await?;
                            oauth
                                .refresh_after_write(&user_id, "Client session ended".into())
                                .await
                        });
                    }),
                ))
            },
        ),
    ));
    page("Sign-in account").fill((
        action("Back to accounts", || {
            crate::ui::navigate("/pasion/accounts")
        }),
        detail("Account ID", id),
        action("Refresh account", move || refresh()).enabled(busy.map(|b| !b)),
        status(message),
        text().content(user.map(|u| {
            u.as_ref()
                .map(|u| {
                    format!(
                        "{} · {} · {} · created {}",
                        u.username,
                        if u.admin { "administrator" } else { "user" },
                        if u.deactivated_at.is_some() {
                            "deactivated"
                        } else if u.locked_at.is_some() {
                            "locked"
                        } else {
                            "active"
                        },
                        u.created_at
                    )
                })
                .unwrap_or_default()
        })),
        profile,
        controls,
        password_form,
        risks,
        email_section,
        sessions,
    ))
}
