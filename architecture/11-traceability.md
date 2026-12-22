# 11. Traceability (*tracciabilità*)

Book: traceability is "the ability to put each requirement in correspondence with the
corresponding parts of analysis, design and implementation", forward (requirement →
implementation) and backward (p. 105). It rests on *seamless* models: each object of one model
has its counterparts in the next (p. 101). The book's example matrix has one row per
requirement, columns for the design operations that realise it, and a last column "Validated
by" naming the unit test (p. 105).

The matrix below follows that form. Paths are under `crates/`, and test names are functions on
`master`. Abbreviations: `app/` = `sx-application/src/`, `pres/` = `sx-presentation/src/`,
`gw/` = `sx-gateway/src/`, `plat/` = `sx-platform/src/`.

## 11.1 Functional requirements

| Req | Use case | Domain / state elements | Use cases and ports (control) | Presentation | Adaptation | Validated by |
|---|---|---|---|---|---|---|
| R1 unlock, new database, upgrade | UC1 | `passphrase_problem`, `Secret`, `Phase` | `Unlock` (`app/usecases/session.rs`); `Session`, `PassphraseSource`, `InstanceGuard`, `Database::exists` | `UnlockStage`, `Screen::Unlock`, `Presenter::start`, `handle_unlock` | `gw/session.rs` (`open`, `verdict`), `ClassicSettings` | `usecases.rs::unlock_opens_loads_and_starts`, `::a_wrong_passphrase_asks_again_and_releases_the_data`, `::an_upgrade_happens_only_after_the_user_agreed`, `settings_and_details.rs::a_new_database_can_be_given_a_passphrase`, `presenter.rs::a_new_database_gets_a_passphrase_typed_twice`, e2e |
| R2 data in use | UC1 4b | `Phase::Failed` | `InstanceGuard` | unlock view | `DataLock` (`plat/lock.rs`), `ClassicProbes` (`plat/classic_probe.rs`), `SharedDataGuard` (`sx-wiring/src/guard.rs`), `RecordLock` (`sx-ffi`) | `usecases.rs::a_database_that_cannot_be_opened_or_is_in_use_fails_with_the_reason`, unit tests in `plat/lock.rs`, `sx-wiring/src/guard.rs` |
| R3 chat list | UC2 | `Chat`, `ChatKind`, `ChatStats`, `PresetFilter`, `Tag`, `Chat::list_order` | `LoadChatList`, `ChangeChat`, `RemoveChat`, `EditTags`; `ChatRepository`, `TagEditor` | `ChatListVm`, `ChatListView`, `ChatFilter`, `presenter/chats.rs` | `gw/chats.rs`, `gw/map/chat.rs` | `reducer.rs::chat_list_is_sorted_and_closes_a_conversation_that_is_gone`, `usecases.rs::chat_settings_change_in_the_core_and_in_the_state`, `presenter.rs::search_filters_and_tags_narrow_the_list`, `::rows_show_every_kind_of_chat_as_the_classic_app_does` |
| R4 open and read | UC2 | `OpenChat`, `Message::order_key`, `Message::is_unread` | `OpenChat`, `LoadOlder`, `LoadNewer`, `OpenLatest`, `JumpToMessage`, `MarkShownRead`; `ChatOpening`, `ChatRepository` | `ConversationVm`, `Presenter::rows_shown`, `messages_shown` | `gw/chats.rs` (`ChatOpening`) | `usecases.rs::opening_a_chat_loads_the_page_at_the_first_unread_message_and_reads_it_once_shown`, `reports_and_reading.rs` (both crates) |
| R5 messages | UC3 | `Message::can_edit`, `delete_modes`, `can_moderate`, `can_reply`, `with_my_reaction`, `Chat::can_send` | `SendMessage`, `EditMessage`, `DeleteMessages`, `React`, `Forward`, `ReportMessage`, `CopyText`; `Messaging`, `Markdown`, `Groups` | `ComposerVm`, `ComposerMode`, `presenter/messages.rs` | `gw/messaging.rs`, `sx-wire/src/commands.rs` (`send_messages`) | `usecases.rs::sending_appends_the_message_everywhere`, `::deleting_for_me_removes_and_for_everyone_marks`, `::moderation_needs_rank_over_the_author`, `::reactions_are_added_and_removed_on_live_messages`, `::forwarding_copies_live_messages_to_a_chat_the_user_can_write_to`, `presenter.rs::sending_replying_and_editing_go_through_the_composer_modes` |
| R6 files | UC4, UC5 | `FileTransfer`, `TransferState`, `can_receive`, `can_cancel`, `progressed` | `SendMessage` (attachment), `ReceiveFile`, `CancelFile`, `OpenFile`, `SaveFile`, `StagePicture`; `FileTransfers`, `LocalFiles`, `Opener` | `FileBrowser`, `FileLine`, `FileStage`, `FileReader` | `gw/files.rs`, `gw/messaging.rs` (`store_outgoing`, `store_picture`), `gw/media.rs`, `gw/map/file.rs` | `usecases.rs::a_file_is_sent_and_its_transfer_completes_by_events`, `::an_offered_file_is_received_step_by_step`, `::a_running_transfer_can_be_cancelled_and_stays_cancelled`, `reducer.rs::file_progress_moves_the_transfer_of_a_loaded_message`, `presenter.rs::a_file_is_received_opened_and_saved`, e2e `transfer` |
| R7 connecting | UC6, UC7 | `PendingConnection`, `ConnectionStage`, `classify_link`, `link_text_differs` | `CreateInvitation`, `Connect`, `PrepareConnection`, `ConnectPrepared`, `AnswerRequest`, `ManageAddress`, `SetAlias`, `VerifyContact`, `OpenLink`; `Connections`, `PreparedConnections`, `Contacts` | `presenter/people.rs`, forms | `gw/people.rs`, `gw/linking.rs`, `gw/map/people.rs` | `usecases.rs::a_link_is_planned_before_it_is_used`, `::a_contact_request_is_accepted_or_rejected`, `links.rs` (3 tests), `settings_and_details.rs::a_link_with_a_profile_is_prepared_shown_and_then_connected`, e2e `befriend` |
| R8 groups | UC8 | `Role` rules, `Member`, `MemberStatus`, `GroupPreferences` | `CreateGroup`, `InviteMember`, `ManageMembers`, `GroupMembership`, `ManageGroupLink`, `UpdateGroup`, `BlockMember`, `MessageMember`, `VerifyMember`, `SetGroupPreferences`, `LoadReports`, `ArchiveReports`, `DeleteReports`; `Groups`, `GroupMembers`, `GroupLinks`, `Reports` | `presenter/groups.rs`, `presenter/reports.rs` | `gw/groups.rs`, `gw/members.rs`, `gw/reports.rs` | `usecases.rs::an_admin_manages_members_below_the_owner`, `::inviting_a_member_follows_the_role_rules`, `settings_and_details.rs::only_owners_change_group_preferences`, `reports_and_reading.rs::a_moderator_reads_archives_and_deletes_the_reports_of_members` |
| R9 profiles | UC9 | `Profile` | `SwitchProfile`, `CreateProfile`, `ChangeProfile`, `HideProfile`, `DeleteProfile`; `Profiles`, `ProfileControl`. Isolation: `App::handle` (`taken_for`), gateway `Memory::active_user` / `pop` | `presenter/people.rs` | `gw/profiles.rs`, `gw/gateway.rs` (`set_active_user`) | `usecases.rs::switching_profile_shows_its_chats_and_closes_the_conversation`, `isolation.rs::an_event_of_the_previous_profile_is_not_applied_after_a_switch`, `reports_and_reading.rs::deleting_the_active_profile_switches_to_another_visible_one_first` |
| R10 settings, database | UC10 | `ContactPreferences`, `passphrase_problem` | `ChangeNetwork`, `ChangeServers`, `ChangePrivacy`, `UpdateOwnProfile`, `SaveSetting`, `DeveloperConsole`, `SetContactPreferences`, `SetChatLifetime`, `SetProfileLifetime`, `StopChat`, `StartChat`, `ChangePassphrase`, `ExportArchive`, `ImportArchive`, `DeleteFiles`, `DeleteAllData`; `NetworkControl`, `Servers`, `Privacy`, `ProfileEditor`, `Console`, `Database`, `CoreControl`, `DataReset` | `presenter/settings.rs`, `SettingsPage`, `SettingsIntent` | `gw/settings.rs`, `gw/database.rs`, `gw/console.rs`, `gw/network.rs`, `SavedNetwork`, `LayeredPreferences` | `settings_and_details.rs` (26 tests), e2e `passphrase_reopening_and_refused_network_settings`, `settings_database_and_life_cycle_through_the_use_cases` |
| R11 notifications | UC11 | `Chat::notifies`, `NotificationMode`, `Message::mentions_me` | `App::handle`, `App::notify`, `Notification::compose`, `NotificationPreview` (`app/notifications.rs`); `Notifier` | `Presenter::set_attended` | `DesktopNotifier`, `NotifySend` (`plat/notifier*`), `sx-dbus` | `usecases.rs::errors_of_a_job_become_the_notice_and_unattended_messages_notify`, `isolation.rs::other_profiles_notify_by_the_preview_setting_and_hidden_ones_never`, `plat/notifier.rs` unit tests on `FakeBus` |
| R12 calls later | — | — | `CallHandler`, `NoCalls`, `DomainEvent::IncomingCall`, `App::handle` | notice line | `gw/map/event.rs` (`CallInvitation`) | `reducer.rs::network_call_and_problem` |
| R13 two front ends, tray | UC13 | — | — | `Presenter` (shared), `close_decision`, `CloseBehavior`, `Density` | `simplex-tui`, `simplex-lite`, `sx-ui`, `sx-draw`, `sx-tray` | `simplex-tui/src/ui/tests.rs`, `simplex-lite/src/tests.rs`, `presenter.rs::closing_the_window_asks_once_and_the_settings_offer_three_choices` |
| R14 clean shutdown | UC12 | — | `App::shutdown`, `Worker::finish`, `Session::stop`, `InstanceGuard::release` | `Presenter::should_quit` | `gw/session.rs::stop`, `Core::close_store` | `worker.rs::jobs_run_in_order_and_finish_waits_for_them`, `presenter.rs::quitting_by_a_plain_key_asks_first_and_stopping_a_transfer_too` |

## 11.2 Non-functional requirements

| Req | Realised by | Checked by |
|---|---|---|
| N1 efficiency | no toolkit (own `sx-ui`/`sx-draw`); `EventStream::next` and the UI loops sleep until woken; `Shell::reconcile` repaints only what changed | `--stats`, `--bench` of `simplex-lite` (manual). No automated measure |
| N2 interoperability | `sx-wire` tolerant decoding (`Unknown` variants); `ClassicSettings` read-only; same start-up order as the classic app (`Session::open`, `start`) | `sx-wire` fixture tests, `gw/session.rs` tests on `migrate_init.json`, e2e |
| N3 layering, SOLID | crate dependencies; `App::ports()` `pub(crate)`; workspace lint against `unsafe` | `cargo tree` (table 5.3); the compiler |
| N4 error handling, ordering | `App::run` turns `Err` into `Notice`; the `turn` mutex | `usecases.rs::errors_of_a_job_become_the_notice_and_unattended_messages_notify`; [07-design-interaction.md](07-design-interaction.md#71-threads-and-the-turn-ordering-concurrency-view) |
| N5 security | `Secret` (wipe on drop); `SystemOpener::with_allowed_folders`; notify-send without content; socket peer uid check | `sx-domain` secret tests, `plat/opener.rs`, `simplex-lite/src/instance.rs` tests |
| N6 portability | winit (X11/Wayland), `sx-tray` SNI + XEmbed, clipboard tools for Wayland and X11 | unit tests; manual runs |
| N7 inverse requirements | nothing writes `~/.config/simplex`; locks; `NoCalls` | `plat/classic_settings.rs` tests; R2 tests |

## 11.3 Backward traceability: code with no requirement

Every crate is traced above. Two code units trace to no requirement of the owner's text:

- `sx-probe` traces to the Phase 0 spike (risk analysis), not to a requirement.
- The developer console (`Console`, `DeveloperConsole`) traces to the classic app's
  parity, through R10.
