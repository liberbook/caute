//! Commands of the settings screens: network, servers, privacy, own
//! profile, database, console; and the forms of the detail screens.
//!
//! Each page is a sheet filled on the worker thread from `App::queries`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sx_application::ports::{
    ChatLifetime, ConditionsAcceptance, ConsoleKind, HostMode, NetworkSettings, OwnProfile, PrivateRouting,
    RoutingFallback, ServerKind, SessionMode, UserServer,
};
use sx_application::{App, Result};
use sx_domain::Allow;

use super::{Inbox, Presenter, Reply};
use crate::composer::expand_path;
use crate::format::duration_label;
use crate::intent::{Intent, SettingsIntent, SettingsPage};
use crate::modal::{Confirm, Field, Form, FormPurpose, Menu, MenuItem, Modal, Sheet, SheetKind};

/// How long messages may be kept, as offered in the menus (seconds).
pub const LIFETIMES: [u64; 5] = [86_400, 7 * 86_400, 30 * 86_400, 90 * 86_400, 365 * 86_400];

pub(crate) fn allow_name(allow: Allow) -> &'static str {
    match allow {
        Allow::Always => "always",
        Allow::Yes => "yes",
        Allow::No => "no",
    }
}

pub(crate) fn lifetime_name(lifetime: ChatLifetime) -> String {
    match lifetime {
        ChatLifetime::FollowProfile => "as the profile says".to_owned(),
        ChatLifetime::Never => "kept for ever".to_owned(),
        ChatLifetime::After(seconds) => format!("deleted after {}", long_span(seconds)),
    }
}

/// A span of days or more, in words (`duration_label` stops at months of u32).
pub(crate) fn long_span(seconds: u64) -> String {
    match seconds {
        s if s >= 365 * 86_400 => format!("{}y", s / (365 * 86_400)),
        s => duration_label(u32::try_from(s).unwrap_or(u32::MAX)),
    }
}

pub(crate) fn host_mode_name(mode: HostMode) -> &'static str {
    match mode {
        HostMode::OnionViaSocks => "onion hosts when a SOCKS proxy is used",
        HostMode::Onion => "onion hosts always",
        HostMode::Public => "public hosts only",
    }
}

pub(crate) fn routing_name(mode: PrivateRouting) -> &'static str {
    match mode {
        PrivateRouting::Always => "always",
        PrivateRouting::Unknown => "to unknown servers",
        PrivateRouting::Unprotected => "when the IP address is not protected",
        PrivateRouting::Never => "never",
    }
}

pub(crate) fn fallback_name(mode: RoutingFallback) -> &'static str {
    match mode {
        RoutingFallback::Allow => "send directly when routing fails",
        RoutingFallback::AllowProtected => "send directly only when the IP address is protected",
        RoutingFallback::Prohibit => "never send directly",
    }
}

pub(crate) fn session_name(mode: SessionMode) -> &'static str {
    match mode {
        SessionMode::User => "one connection per profile",
        SessionMode::Session => "new connections at every start",
        SessionMode::Server => "one connection per server",
        SessionMode::Entity => "one connection per contact and group",
    }
}

pub(crate) fn kind_name(kind: ServerKind) -> &'static str {
    match kind {
        ServerKind::Messages => "message server (SMP)",
        ServerKind::Files => "file server (XFTP)",
    }
}

/// Puts data into the open sheets that wait for it.
pub(super) fn fill(inbox: &Inbox, update: impl Fn(&mut SheetKind) + Send + 'static) {
    inbox.post(Reply::Update(super::SheetUpdate(Box::new(update))));
}

fn load_page(app: &App, inbox: &Inbox, page: SettingsPage) -> Result<()> {
    let queries = app.queries();
    match page {
        SettingsPage::Network => {
            let found = queries.network_settings()?;
            fill(inbox, move |kind| {
                if let SheetKind::Network { settings } = kind {
                    *settings = Some(found.clone());
                }
            });
        }
        SettingsPage::NetworkStatistics => {
            let found = queries.network_statistics()?;
            fill(inbox, move |kind| {
                if let SheetKind::NetworkStatistics { statistics } = kind {
                    *statistics = Some(found.clone());
                }
            });
        }
        SettingsPage::Servers => {
            let (found_operators, found_servers) = (queries.operators()?, queries.servers()?);
            let found_conditions = queries.conditions().ok();
            fill(inbox, move |kind| {
                if let SheetKind::Servers { operators, servers, conditions } = kind {
                    *operators = Some(found_operators.clone());
                    *servers = Some(found_servers.clone());
                    conditions.clone_from(&found_conditions);
                }
            });
        }
        SettingsPage::Conditions => {
            let found = queries.conditions()?;
            fill(inbox, move |kind| {
                if let SheetKind::Conditions { conditions } = kind {
                    *conditions = Some(found.clone());
                }
            });
        }
        SettingsPage::Privacy => {
            let found = queries.privacy_settings()?;
            let shown = app.change_privacy().notification_preview();
            fill(inbox, move |kind| {
                if let SheetKind::Privacy { settings, preview } = kind {
                    *settings = Some(found);
                    *preview = Some(shown);
                }
            });
        }
        SettingsPage::OwnProfile => {
            let found = queries.own_profile()?;
            let address = queries.address().ok().map(|address| address.is_some());
            fill(inbox, move |kind| {
                if let SheetKind::OwnProfile { profile, has_address } = kind {
                    *profile = Some(found.clone());
                    *has_address = address;
                }
            });
        }
        SettingsPage::Database => {
            let found = queries.files_usage().ok();
            let kept = queries.profile_lifetime().ok();
            fill(inbox, move |kind| {
                if let SheetKind::Database { usage, lifetime } = kind {
                    *usage = found;
                    *lifetime = kept;
                }
            });
        }
        SettingsPage::Console => {
            let on = queries.console_recording();
            fill(inbox, move |kind| {
                if let SheetKind::Console { recording, .. } = kind {
                    *recording = on;
                }
            });
        }
    }
    Ok(())
}

/// A number of seconds typed into a form.
fn seconds(text: &str) -> Option<Duration> {
    text.trim().parse::<u64>().ok().filter(|value| *value <= 3600).map(Duration::from_secs)
}

impl Presenter {
    // ---- settings

    pub(crate) fn settings(&mut self, intent: SettingsIntent) {
        use SettingsIntent as S;
        match intent {
            S::Show(page) => self.show_settings_page(page),
            S::ShowCloseMenu => {
                use crate::presenter::CloseBehavior as C;
                let items = [C::Ask, C::Tray, C::Quit]
                    .into_iter()
                    .map(|choice| MenuItem::new(capitalised(choice.label()), Intent::Settings(S::SetCloseBehavior(choice))))
                    .collect();
                self.push(Modal::Menu(Menu::new("When the window is closed", items)));
            }
            S::SetCloseToTray(on) => {
                let choice = if on { crate::presenter::CloseBehavior::Tray } else { crate::presenter::CloseBehavior::Quit };
                self.set_close_behavior(choice);
            }
            S::SetCloseBehavior(choice) => self.set_close_behavior(choice),
            S::AskOnClose { remember } => {
                let mark = if remember { "☑" } else { "☐" };
                let items = vec![
                    MenuItem::new(
                        "Keep running in the tray: it keeps receiving messages",
                        Intent::Settings(S::AnswerClose { keep: true, remember }),
                    ),
                    MenuItem::new("Quit: messages won't be received", Intent::Settings(S::AnswerClose { keep: false, remember })),
                    MenuItem::new(
                        format!("{mark} Remember my choice (you can change it later in Settings)"),
                        Intent::Settings(S::AskOnClose { remember: !remember }),
                    ),
                ];
                self.push(Modal::Menu(Menu::new("Keep SimpleX Lite running in the tray when the window is closed?", items)));
            }
            S::AnswerClose { keep, remember } => {
                use crate::presenter::CloseBehavior as C;
                let choice = if keep { C::Tray } else { C::Quit };
                if remember {
                    self.set_close_behavior(choice);
                }
                self.close_answer = Some(choice);
                if !keep {
                    self.handle(Intent::Quit);
                }
            }
            S::ShowStyleMenu => {
                use crate::appearance::UiStyle;
                let items = UiStyle::ALL.into_iter().map(|style| MenuItem::new(style.label(), Intent::Settings(S::SetStyle(style)))).collect();
                self.push(Modal::Menu(Menu::new("Interface style", items)));
            }
            S::ShowKeyModeMenu => {
                use crate::appearance::KeyMode;
                let items = KeyMode::ALL.into_iter().map(|mode| MenuItem::new(mode.label(), Intent::Settings(S::SetKeyMode(mode)))).collect();
                self.push(Modal::Menu(Menu::new("Keys", items)));
            }
            S::SetStyle(style) => self.change_appearance(crate::appearance::PREF_UI_STYLE, style.word(), move |look| look.style = style),
            S::SetKeyMode(keys) => {
                self.pending_keys = crate::keymode::Pending::None;
                self.change_appearance(crate::appearance::PREF_KEY_MODE, keys.word(), move |look| look.keys = keys);
            }
            S::SetTheme { dark } => {
                self.change_appearance(crate::appearance::PREF_THEME, if dark { "dark" } else { "light" }, move |look| look.dark = dark);
            }
            S::ToggleTheme => {
                let dark = !self.appearance().dark;
                self.handle(Intent::Settings(S::SetTheme { dark }));
            }

            S::ShowProxyForm => {
                let current = self.network().and_then(|settings| settings.socks_proxy).unwrap_or_default();
                let form = Form::new("SOCKS proxy", FormPurpose::Proxy, vec![Field::new("Proxy").with_text(current)])
                    .note("host:port, as in 127.0.0.1:9050 for Tor. Leave it empty to connect without a proxy.")
                    .submit("Apply");
                self.push(Modal::Form(form));
            }
            S::ShowHostModeMenu => self.choice_menu("Server addresses", &[HostMode::OnionViaSocks, HostMode::Onion, HostMode::Public], host_mode_name, |mode| S::SetHostMode(*mode)),
            S::SetHostMode(mode) => self.change_network(move |settings| settings.host_mode = mode),
            S::SetRequiredHostMode(on) => self.change_network(move |settings| settings.required_host_mode = on),
            S::ShowPrivateRoutingMenu => self.choice_menu(
                "Private message routing",
                &[PrivateRouting::Always, PrivateRouting::Unknown, PrivateRouting::Unprotected, PrivateRouting::Never],
                routing_name,
                |mode| S::SetPrivateRouting(*mode),
            ),
            S::SetPrivateRouting(mode) => self.change_network(move |settings| settings.private_routing = mode),
            S::ShowRoutingFallbackMenu => self.choice_menu(
                "When private routing is not possible",
                &[RoutingFallback::Allow, RoutingFallback::AllowProtected, RoutingFallback::Prohibit],
                fallback_name,
                |mode| S::SetRoutingFallback(*mode),
            ),
            S::SetRoutingFallback(mode) => self.change_network(move |settings| settings.routing_fallback = mode),
            S::ShowSessionModeMenu => self.choice_menu(
                "Transport isolation",
                &[SessionMode::User, SessionMode::Session, SessionMode::Server, SessionMode::Entity],
                session_name,
                |mode| S::SetSessionMode(*mode),
            ),
            S::SetSessionMode(mode) => self.change_network(move |settings| settings.session_mode = mode),
            S::ShowTimeoutsForm => {
                let Some(settings) = self.network() else {
                    return;
                };
                let field = |label: &str, value: u64| Field::new(label).with_text(value.to_string());
                let fields = vec![
                    field("Connection timeout, seconds", settings.connect_timeout.0.as_secs()),
                    field("Connection timeout in the background, seconds", settings.connect_timeout.1.as_secs()),
                    field("Response timeout, seconds", settings.response_timeout.0.as_secs()),
                    field("Response timeout in the background, seconds", settings.response_timeout.1.as_secs()),
                    field("Ping interval, seconds", settings.ping_interval.as_secs()),
                    field("Pings without answer before reconnecting", u64::from(settings.ping_count)),
                ];
                self.push(Modal::Form(Form::new("Network timeouts", FormPurpose::Timeouts, fields).submit("Apply")));
            }
            S::Reconnect => self.ask(|app, inbox| {
                app.change_network().reconnect()?;
                inbox.notice("Reconnecting to the servers…");
                Ok(())
            }),
            S::ResetStatistics => self.ask(|app, inbox| {
                app.change_network().reset_statistics()?;
                load_page(app, inbox, SettingsPage::NetworkStatistics)
            }),

            S::SetOperatorEnabled(id, on) => {
                let Some(mut operators) = self.servers_data().map(|(operators, _)| operators) else {
                    return;
                };
                for operator in &mut operators {
                    if operator.id == id {
                        operator.enabled = on;
                    }
                }
                self.ask(move |app, inbox| {
                    app.change_servers().set_operators(&operators)?;
                    load_page(app, inbox, SettingsPage::Servers)
                });
            }
            S::AcceptConditions => {
                let Some(operators) = self.servers_data().map(|(operators, _)| operators) else {
                    return;
                };
                let waiting: Vec<i64> =
                    operators.iter().filter(|o| matches!(o.conditions, ConditionsAcceptance::Required { .. })).map(|o| o.id).collect();
                self.ask(move |app, inbox| {
                    app.change_servers().accept_conditions(&waiting)?;
                    inbox.notice("Conditions accepted.");
                    load_page(app, inbox, SettingsPage::Servers)
                });
            }
            S::ShowServerMenu(index) => {
                let Some(server) = self.server(index) else {
                    return;
                };
                let mut items = vec![
                    if server.enabled {
                        MenuItem::new("Do not use for new connections", Intent::Settings(S::SetServerEnabled(index, false)))
                    } else {
                        MenuItem::new("Use for new connections", Intent::Settings(S::SetServerEnabled(index, true)))
                    },
                    MenuItem::new("Test the server", Intent::Settings(S::TestServer(index))),
                    MenuItem::new("Copy the address", Intent::CopyText(server.address.clone())),
                ];
                // The server's other way in, for those who look for it.
                let parts = server.address_parts();
                if let Some(onion) = parts.onion_host().filter(|onion| *onion != parts.host()) {
                    items.push(MenuItem::new("Copy the onion address", Intent::CopyText(onion.to_owned())).hint("for Tor"));
                }
                if !server.preset {
                    items.push(MenuItem::new("Delete…", Intent::Settings(S::ConfirmDeleteServer(index))).danger());
                }
                self.push(Modal::Menu(Menu::new(server_host(&server.address), items)));
            }
            S::SetServerEnabled(index, on) => self.change_servers(move |servers| {
                if let Some(server) = servers.get_mut(index) {
                    server.enabled = on;
                }
            }),
            S::TestServer(index) => {
                let Some(server) = self.server(index) else {
                    return;
                };
                self.say(format!("Testing {}…", server_host(&server.address)));
                self.ask(move |app, inbox| {
                    let failure = app.change_servers().test(&server.address)?;
                    inbox.notice(match &failure {
                        None => format!("{} works.", server_host(&server.address)),
                        Some(reason) => format!("{} failed: {reason}", server_host(&server.address)),
                    });
                    let passed = failure.is_none();
                    fill(inbox, move |kind| {
                        if let SheetKind::Servers { servers: Some(servers), .. } = kind {
                            if let Some(found) = servers.get_mut(index) {
                                found.tested = Some(passed);
                            }
                        }
                    });
                    Ok(())
                });
            }
            S::ConfirmDeleteServer(index) => {
                let Some(server) = self.server(index) else {
                    return;
                };
                self.push(Modal::Confirm(
                    Confirm::new(
                        format!("Delete the server {}?", server_host(&server.address)),
                        "It will not be used for new connections. Existing connections through it keep working.",
                        "Delete",
                        Intent::Settings(S::DeleteServer(index)),
                    )
                    .danger(),
                ));
            }
            S::DeleteServer(index) => self.change_servers(move |servers| {
                if index < servers.len() && !servers[index].preset {
                    servers.remove(index);
                }
            }),
            S::ShowAddServer(kind) => {
                let form = Form::new(format!("Add a {}", kind_name(kind)), FormPurpose::AddServer(kind), vec![Field::new("Server address")])
                    .note(match kind {
                        ServerKind::Messages => "smp://<fingerprint>@<host>[:port], as the server's operator gives it.",
                        ServerKind::Files => "xftp://<fingerprint>@<host>[:port], as the server's operator gives it.",
                    })
                    .submit("Add");
                self.push(Modal::Form(form));
            }

            S::Privacy(change) => self.ask(move |app, inbox| {
                app.change_privacy().execute(change)?;
                load_page(app, inbox, SettingsPage::Privacy)
            }),
            S::ShowNotificationPreviewMenu => {
                use sx_application::notifications::NotificationPreview;
                let items = NotificationPreview::ALL
                    .iter()
                    .map(|mode| MenuItem::new(mode.title(), Intent::Settings(S::SetNotificationPreview(*mode))).hint(mode.description()))
                    .collect();
                self.push(Modal::Menu(Menu::new("Show preview", items)));
            }
            S::SetNotificationPreview(mode) => self.ask(move |app, inbox| {
                app.change_privacy().set_notification_preview(mode)?;
                load_page(app, inbox, SettingsPage::Privacy)
            }),

            S::ShowEditProfile => {
                let Some(own) = self.own_profile() else {
                    return;
                };
                let fields = vec![
                    Field::new("Profile name").with_text(own.display_name),
                    Field::new("Full name (optional)").with_text(own.full_name),
                    Field::new("About you (optional)").with_text(own.bio),
                ];
                let form = Form::new("Your profile", FormPurpose::OwnProfile, fields).note("Your contacts are sent the changes.").submit("Save");
                self.push(Modal::Form(form));
            }
            S::ShowPictureForm => {
                let form = Form::new("Profile picture", FormPurpose::ProfilePicture, vec![Field::new("Picture file").starting_with("~/")])
                    .note("The path of a jpg, png, gif or webp file. Its middle square is used, made small enough to travel in the profile.")
                    .submit("Use");
                self.push(Modal::Form(form));
            }
            S::RemovePicture => self.update_own_profile(|own| own.image = None),
            S::ShareAddress(share) => self.ask(move |app, inbox| {
                app.update_own_profile().share_address(share)?;
                inbox.notice(if share { "Your address is part of your profile now." } else { "Your address was taken out of your profile." });
                load_page(app, inbox, SettingsPage::OwnProfile)
            }),

            S::ConfirmStopChat => self.push(Modal::Confirm(
                Confirm::new(
                    "Stop chat?",
                    "You will not receive or send messages until the chat is started again.",
                    "Stop",
                    Intent::Settings(S::StopChat),
                )
                .cautious(),
            )),
            S::StopChat => {
                self.close_layers();
                let app = Arc::clone(&self.app);
                self.app.run(move |_| app.stop_chat().execute());
            }
            S::StartChat => self.start_chat(),
            S::ShowPassphraseForm => {
                let fields = vec![
                    Field::new("Current passphrase (empty if there is none)").secret(),
                    Field::new("New passphrase (empty removes the encryption)").secret(),
                    Field::new("Repeat the new passphrase").secret(),
                ];
                let form = Form::new("Database passphrase", FormPurpose::ChangePassphrase, fields)
                    .note(
                        "The passphrase is stored nowhere: if you forget it, the chats cannot be opened by anyone. \
                         The classic app asks for the same passphrase. Changing it stops the chat for a moment.",
                    )
                    .submit("Change");
                self.push(Modal::Form(form));
            }
            S::ShowExportForm => {
                let name = format!("~/simplex-chat-{}.zip", self.clock.today);
                let form = Form::new("Export the chat data", FormPurpose::ExportArchive, vec![Field::new("Archive file").with_text(name)])
                    .note(
                        "Databases and files are written into one zip archive. It is NOT encrypted beyond the \
                         database's own passphrase: keep it safe. The chat stops while it is written.",
                    )
                    .submit("Export");
                self.push(Modal::Form(form));
            }
            S::ShowImportForm => {
                let form = Form::new("Import chat data", FormPurpose::ImportArchive, vec![Field::new("Archive file").starting_with("~/")])
                    .note("An archive made by \"Export\" here or in the classic app. You are asked once more before anything is replaced.")
                    .submit("Continue");
                self.push(Modal::Form(form));
            }
            S::Import(path) => {
                self.close_layers();
                self.composer.clear_drafts();
                let app = Arc::clone(&self.app);
                self.ask(move |_, inbox| {
                    let problems = app.import_archive().execute(&PathBuf::from(&path))?;
                    inbox.notice(match problems.len() {
                        0 => "The archive was imported. Enter its passphrase to open it.".to_owned(),
                        count => format!("Imported, with {count} problems: {}", problems.join("; ")),
                    });
                    Ok(())
                });
            }
            S::ConfirmDeleteFiles => self.push(Modal::Confirm(
                Confirm::new(
                    "Delete files and media?",
                    "Every received and sent file is deleted from this device. Messages stay; low resolution pictures remain. This cannot be undone.",
                    "Delete files",
                    Intent::Settings(S::DeleteFiles),
                )
                .danger(),
            )),
            S::DeleteFiles => {
                let app = Arc::clone(&self.app);
                self.ask(move |job, inbox| {
                    let freed = app.delete_files().execute()?;
                    inbox.notice(format!("{} files deleted, {} freed.", freed.files, crate::format::size_label(freed.bytes)));
                    load_page(job, inbox, SettingsPage::Database)
                });
            }
            // The question of the classic app, word for word.
            S::ConfirmDeleteAllData => self.push(Modal::Confirm(
                Confirm::new(
                    "Delete chat profile?",
                    "This action cannot be undone - your profile, contacts, messages and files will be irreversibly lost.",
                    "Delete",
                    Intent::Settings(S::DeleteAllData),
                )
                .danger(),
            )),
            S::DeleteAllData => {
                self.close_layers();
                self.composer.clear_drafts();
                let app = Arc::clone(&self.app);
                self.ask(move |_, inbox| {
                    app.delete_all_data().execute()?;
                    inbox.post(Reply::NewDatabase);
                    inbox.notice("Chat database deleted. Create a new chat profile to start again.");
                    Ok(())
                });
            }
            S::ShowProfileLifetimeMenu => {
                let mut items = vec![MenuItem::new("Keep for ever", Intent::Settings(S::SetProfileLifetime(None)))];
                for seconds in LIFETIMES {
                    let label = format!("Delete after {}…", long_span(seconds));
                    items.push(MenuItem::new(label, Intent::Settings(S::ConfirmProfileLifetime(seconds))).danger());
                }
                self.push(Modal::Menu(Menu::new("Messages of this profile on this device", items)));
            }
            S::ConfirmProfileLifetime(seconds) => self.push(Modal::Confirm(
                Confirm::new(
                    format!("Delete messages older than {}?", long_span(seconds)),
                    "Messages of every chat of this profile older than that are deleted from this device now and from then on, \
                     except in chats with their own setting. This cannot be undone.",
                    "Delete old messages",
                    Intent::Settings(S::SetProfileLifetime(Some(seconds))),
                )
                .danger(),
            )),
            S::SetProfileLifetime(lifetime) => {
                self.ask(move |app, inbox| {
                    app.set_profile_lifetime().execute(lifetime)?;
                    load_page(app, inbox, SettingsPage::Database)
                });
            }

            S::SetConsoleRecording(on) => self.ask(move |app, inbox| {
                app.console().record(on)?;
                load_page(app, inbox, SettingsPage::Console)
            }),
            S::ShowConsoleLog => self.ask(|app, inbox| {
                let lines: Vec<String> = app
                    .queries()
                    .console_log()
                    .into_iter()
                    .map(|entry| {
                        let mark = match entry.kind {
                            ConsoleKind::Command => ">",
                            ConsoleKind::Response => "<",
                            ConsoleKind::Event => "*",
                        };
                        format!("{mark} {}{}", entry.text, if entry.truncated { " …" } else { "" })
                    })
                    .collect();
                fill(inbox, move |kind| {
                    if let SheetKind::Console { output, .. } = kind {
                        output.clone_from(&lines);
                        if output.is_empty() {
                            output.push("The log is empty. Switch recording on to keep commands and events.".to_owned());
                        }
                    }
                });
                Ok(())
            }),
            S::ClearConsole => {
                self.ask(|app, inbox| {
                    app.console().clear();
                    fill(inbox, |kind| {
                        if let SheetKind::Console { output, .. } = kind {
                            output.clear();
                        }
                    });
                    Ok(())
                });
            }
        }
    }

    fn show_settings_page(&mut self, page: SettingsPage) {
        let sheet = match page {
            SettingsPage::Network => Sheet::new(SheetKind::Network { settings: None }),
            SettingsPage::NetworkStatistics => Sheet::new(SheetKind::NetworkStatistics { statistics: None }),
            SettingsPage::Servers => Sheet::new(SheetKind::Servers { operators: None, servers: None, conditions: None }),
            SettingsPage::Conditions => Sheet::new(SheetKind::Conditions { conditions: None }),
            SettingsPage::Privacy => Sheet::new(SheetKind::Privacy { settings: None, preview: None }),
            SettingsPage::OwnProfile => Sheet::new(SheetKind::OwnProfile { profile: None, has_address: None }),
            SettingsPage::Database => Sheet::new(SheetKind::Database { usage: None, lifetime: None }),
            SettingsPage::Console => Sheet::new(SheetKind::Console { output: Vec::new(), recording: false }).with_filter(),
        };
        self.push(Modal::Sheet(sheet));
        self.ask(move |app, inbox| load_page(app, inbox, page));
    }

    /// A menu of the values of one setting.
    fn choice_menu<T>(&mut self, title: &str, choices: &[T], name: fn(T) -> &'static str, intent: impl Fn(&T) -> SettingsIntent)
    where
        T: Copy,
    {
        let items = choices.iter().map(|choice| MenuItem::new(name(*choice), Intent::Settings(intent(choice)))).collect();
        self.push(Modal::Menu(Menu::new(title, items)));
    }

    fn network(&self) -> Option<NetworkSettings> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::Network { settings }, .. }) => settings.clone(),
            _ => None,
        })
    }

    /// Changes the network settings shown in the sheet and applies them.
    pub(crate) fn change_network(&mut self, change: impl FnOnce(&mut NetworkSettings)) {
        let Some(mut settings) = self.network() else {
            return;
        };
        change(&mut settings);
        if let Some(problem) = settings.problem() {
            return self.say(problem);
        }
        self.ask(move |app, inbox| {
            app.change_network().execute(&settings)?;
            inbox.notice("Network settings applied.");
            load_page(app, inbox, SettingsPage::Network)
        });
    }

    fn servers_data(&self) -> Option<(Vec<sx_application::ports::Operator>, Vec<UserServer>)> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::Servers { operators: Some(operators), servers: Some(servers), .. }, .. }) => {
                Some((operators.clone(), servers.clone()))
            }
            _ => None,
        })
    }

    fn server(&self, index: usize) -> Option<UserServer> {
        self.servers_data()?.1.get(index).cloned()
    }

    /// Changes the list of servers, lets the core check it, and saves it.
    fn change_servers(&mut self, change: impl FnOnce(&mut Vec<UserServer>)) {
        let Some((_, mut servers)) = self.servers_data() else {
            return;
        };
        change(&mut servers);
        self.ask(move |app, inbox| {
            app.change_servers().save(&servers)?;
            load_page(app, inbox, SettingsPage::Servers)
        });
    }

    fn own_profile(&self) -> Option<OwnProfile> {
        self.modals.iter().find_map(|modal| match modal {
            Modal::Sheet(Sheet { kind: SheetKind::OwnProfile { profile, .. }, .. }) => profile.clone(),
            _ => None,
        })
    }

    fn update_own_profile(&mut self, change: impl FnOnce(&mut OwnProfile)) {
        let Some(mut own) = self.own_profile() else {
            return;
        };
        change(&mut own);
        self.ask(move |app, inbox| {
            app.update_own_profile().execute(&own)?;
            inbox.notice("Your profile was updated.");
            load_page(app, inbox, SettingsPage::OwnProfile)
        });
    }

    pub(crate) fn start_chat(&mut self) {
        let app = Arc::clone(&self.app);
        self.app.run(move |_| app.start_chat().execute());
    }

    /// A raw command typed into the console.
    pub(crate) fn console_command(&mut self, command: String) {
        let command = command.trim().to_owned();
        if command.is_empty() {
            return;
        }
        self.ask(move |app, inbox| {
            let answer = app.console().send(&command)?;
            fill(inbox, move |kind| {
                if let SheetKind::Console { output, .. } = kind {
                    output.push(format!("> {command}"));
                    output.extend(answer.lines().map(str::to_owned));
                    // The console is for looking at the latest answers, not for keeping them.
                    let extra = output.len().saturating_sub(400);
                    output.drain(..extra);
                }
            });
            Ok(())
        });
    }

    /// The forms of this file. Returns the form when it is not one of them.
    pub(crate) fn submit_detail_form(&mut self, form: Form) -> Option<Form> {
        let first = form.value(0);
        match form.purpose.clone() {
            FormPurpose::VerifyMember(group, member) => self.verify_member(group, member, Some(first)),
            FormPurpose::MessageMember(group, member) => self.send_to_member(group, member, first),
            FormPurpose::RenameTag(tag) => {
                let emoji = form.value(1);
                self.app.run(move |app| app.edit_tags().rename(tag, Some(emoji.as_str()), &first));
            }
            FormPurpose::FirstMessage(chat) => self.set_first_message(chat, first),
            FormPurpose::Proxy => self.change_network(move |settings| settings.socks_proxy = (!first.is_empty()).then_some(first)),
            FormPurpose::Timeouts => {
                let values: Vec<Option<Duration>> = (0..5).map(|index| seconds(&form.value(index))).collect();
                let pings = form.value(5).parse::<u32>().ok();
                let (Some(pings), [Some(connect), Some(connect_bg), Some(response), Some(response_bg), Some(ping)]) = (pings, &values[..]) else {
                    self.say("Type whole numbers of seconds, 3600 at most.");
                    self.push(Modal::Form(form));
                    return None;
                };
                let (connect, connect_bg, response, response_bg, ping) = (*connect, *connect_bg, *response, *response_bg, *ping);
                self.change_network(move |settings| {
                    settings.connect_timeout = (connect, connect_bg);
                    settings.response_timeout = (response, response_bg);
                    settings.ping_interval = ping;
                    settings.ping_count = pings;
                });
            }
            FormPurpose::OwnProfile => {
                let (full_name, bio) = (form.value(1), form.value(2));
                self.update_own_profile(move |own| {
                    own.display_name = first;
                    own.full_name = full_name;
                    own.bio = bio;
                });
            }
            FormPurpose::ProfilePicture => {
                let mut own = self.own_profile()?;
                let path = expand_path(&first, &self.folders.home());
                self.ask(move |app, inbox| {
                    own.image = Some(app.queries().avatar(&path)?);
                    app.update_own_profile().execute(&own)?;
                    inbox.notice("Your profile picture was changed.");
                    load_page(app, inbox, SettingsPage::OwnProfile)
                });
            }
            FormPurpose::ChangePassphrase => {
                // The plain copy taken for the other forms goes at once.
                let mut first = first;
                sx_domain::wipe(&mut first);
                let mut form = form;
                // Compared in place, so a typing mistake keeps the fields.
                let typed = |form: &Form, index: usize| form.fields.get(index).map(|field| field.input.text() == form.fields[2].input.text());
                if typed(&form, 1) != Some(true) {
                    self.say("The two new passphrases differ.");
                    self.push(Modal::Form(form));
                    return None;
                }
                // Not trimmed: a passphrase is what was typed.
                let (current, new) = (form.take_secret(0), form.take_secret(1));
                drop(form);
                let app = Arc::clone(&self.app);
                self.say("Changing the passphrase…");
                self.ask(move |job, inbox| {
                    app.change_passphrase().execute(current.expose(), new.expose())?;
                    inbox.notice(if new.is_empty() { "The database is no longer encrypted." } else { "The passphrase was changed. Remember it: it is stored nowhere." });
                    load_page(job, inbox, SettingsPage::Database)
                });
            }
            FormPurpose::ExportArchive => {
                if first.is_empty() {
                    self.say("Type where to write the archive.");
                    self.push(Modal::Form(form));
                    return None;
                }
                let (app, path) = (Arc::clone(&self.app), expand_path(&first, &self.folders.home()));
                self.say("Exporting…");
                self.ask(move |_, inbox| {
                    let problems = app.export_archive().execute(&path)?;
                    inbox.notice(match problems.len() {
                        0 => format!("Exported to {}", path.display()),
                        count => format!("Exported to {} with {count} problems: {}", path.display(), problems.join("; ")),
                    });
                    Ok(())
                });
            }
            FormPurpose::ImportArchive => {
                let path = expand_path(&first, &self.folders.home());
                if !self.folders.is_file(&path) {
                    self.say("There is no such file.");
                    self.push(Modal::Form(form));
                    return None;
                }
                self.push(Modal::Confirm(
                    Confirm::new(
                        "Import chat database?",
                        "Your current chat database will be DELETED and REPLACED with the imported one. \
                         This action cannot be undone - your profile, contacts, messages and files will be irreversibly lost.",
                        "Import",
                        Intent::Settings(SettingsIntent::Import(path.to_string_lossy().into_owned())),
                    )
                    .danger(),
                ));
            }
            FormPurpose::AddServer(kind) => {
                if first.is_empty() {
                    self.say("Type the address of the server.");
                    self.push(Modal::Form(form));
                    return None;
                }
                self.change_servers(move |servers| {
                    servers.push(UserServer { id: None, kind, address: first, preset: false, enabled: true, tested: None, operator: None });
                });
            }
            _ => return Some(form),
        }
        None
    }
}

/// The host that names a server, from its address taken apart by the
/// application layer (a server may list several hosts).
pub(crate) fn server_host(address: &str) -> String {
    sx_application::ports::ServerAddress::parse(address).host().to_owned()
}

fn capitalised(words: &str) -> String {
    let mut chars = words.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

impl Presenter {
    /// Keeps what closing the window does (only with a tray).
    fn set_close_behavior(&mut self, choice: crate::presenter::CloseBehavior) {
        if self.close_behavior.is_some() {
            self.close_behavior = Some(choice);
            self.ask(move |app, _| app.save_setting().execute(crate::presenter::PREF_CLOSE_TO_TRAY, choice.word()));
        }
    }

    /// Changes the style, key mode or colours (only where the front end
    /// offers them) and keeps the choice in `key`. The front end sees the
    /// change in [`Presenter::appearance`] at its next sync, as it sees
    /// every other change.
    fn change_appearance(&mut self, key: &'static str, word: &'static str, change: impl FnOnce(&mut crate::appearance::Appearance)) {
        let Some(appearance) = &mut self.appearance else {
            return;
        };
        change(appearance);
        self.refresh_sheets();
        self.ask(move |app, _| app.save_setting().execute(key, word));
    }
}
