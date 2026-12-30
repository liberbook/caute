//! What the user asks for, as values (the Command pattern).
//!
//! A front end turns keys, clicks and menu picks into [`Intent`]s and hands
//! them to [`crate::Presenter::handle`]. Which key means what is the front
//! end's business; what an intent does is decided here, once, for all of them.

use caute_application::usecases::chats::Removal;
use caute_application::usecases::groups::MemberAction;
use caute_application::usecases::messages::Deleting;
use caute_application::ports::{ChatLifetime, HostMode, PrivacyChange, PrivateRouting, RoutingFallback, ServerKind, SessionMode};
use caute_domain::{
    Allow, ChatRef, ContactFeature, ContactId, GroupFeature, GroupId, MemberId, MessageId, NotificationMode, ProfileId,
    Role, TagId,
};

use crate::chat_list::ChatFilter;
use crate::text::TextEdit;

/// The part of the main screen that takes keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Focus {
    ChatList,
    Conversation,
    Composer,
}

/// Something that can be done with a message (or with the marked messages).
/// Which of them a message offers is worked out from the domain rules, see
/// [`crate::conversation::message_actions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageAction {
    Reply,
    Edit,
    Copy,
    Forward,
    React,
    DeleteForMe,
    DeleteForEveryone,
    /// Remove a member's message for the whole group.
    Moderate,
    Info,
    /// Start marking several messages.
    Select,
    ReceiveFile,
    CancelFile,
    OpenFile,
    SaveFile,
    /// Show the message this one replies to.
    ShowQuoted,
    /// Open the link of the message; with several links, choose one first.
    OpenLink,
    /// Show (or hide again) the hidden parts of the message's text.
    Reveal,
    /// Report a group member's message to the moderators.
    Report,
    /// Show who added the reactions of a message.
    WhoReacted,
    /// Send a message that could not be sent once more.
    Retry,
}

/// A page of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    OwnProfile,
    Network,
    NetworkStatistics,
    Servers,
    Conditions,
    Privacy,
    Database,
    Console,
}

/// A change to how the window looks and reads keys: the interface style,
/// the key mode and the colours. Only front ends that offer them act on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppearanceIntent {
    /// "Interface style": normal or minimal.
    ShowStyleMenu,
    SetStyle(crate::appearance::UiStyle),
    /// "Keys": standard or vim.
    ShowKeyModeMenu,
    SetKeyMode(crate::appearance::KeyMode),
    /// Light or dark colours.
    SetTheme { dark: bool },
    ToggleTheme,
}

/// Something about the spelling of the message being written. Places are
/// byte positions in the composer's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellingIntent {
    /// Suggestions for the marked word at this place (a click on it).
    SuggestAt(usize),
    /// Suggestions for the marked word at the caret, else for the next one.
    Suggest,
    /// The same, but going on to the next word when the menu of the one at
    /// the caret was closed again; so one key walks through them all.
    SuggestNext,
    SuggestPrevious,
    /// The caret goes to the next or previous marked word.
    Step { forward: bool },
    /// The marked word at the caret becomes one of the user's own.
    AddHere,
    /// Puts `with` in the place of `word`, if it still stands there.
    Replace { at: std::ops::Range<usize>, word: String, with: String },
    /// A word is right from now on: kept, or for this run only.
    Add(String),
    Ignore(String),

    /// The settings page.
    ShowPage,
    SetOn(bool),
    SetLanguage { tag: String, on: bool },
}

/// Something about the user's own scripts for the message being written.
/// These come from the user's hands only, never from a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptIntent {
    /// The list of scripts, or the folder's page when there is none.
    ShowList,
    /// Runs a file of the scripts folder on the selected text, or on all of
    /// it; `name` is what the list called it.
    Run { file: std::ffi::OsString, name: String },
    /// The result that could not be put in goes in now.
    TakeResult,
    /// Takes back what the last script changed.
    Undo,
    /// The page about the scripts folder.
    ShowFolder,
    /// Shows the folder in the file manager, making it when it is missing.
    OpenFolder,
}

/// Something asked for in the settings. One variant of [`Intent`] carries
/// them all, so the settings can grow without crowding the main list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsIntent {
    Show(SettingsPage),

    // ---- network
    ShowProxyForm,
    ShowHostModeMenu,
    SetHostMode(HostMode),
    SetRequiredHostMode(bool),
    ShowPrivateRoutingMenu,
    SetPrivateRouting(PrivateRouting),
    ShowRoutingFallbackMenu,
    SetRoutingFallback(RoutingFallback),
    ShowSessionModeMenu,
    SetSessionMode(SessionMode),
    ShowTimeoutsForm,
    Reconnect,
    ResetStatistics,

    // ---- servers and operators
    SetOperatorEnabled(i64, bool),
    AcceptConditions,
    /// What can be done with one server, by its place in the list.
    ShowServerMenu(usize),
    SetServerEnabled(usize, bool),
    TestServer(usize),
    ConfirmDeleteServer(usize),
    DeleteServer(usize),
    ShowAddServer(ServerKind),

    // ---- privacy
    Privacy(PrivacyChange),
    ShowNotificationPreviewMenu,
    SetNotificationPreview(caute_application::notifications::NotificationPreview),

    // ---- own profile
    ShowEditProfile,
    ShowPictureForm,
    RemovePicture,
    ShareAddress(bool),

    // ---- database and the life of the chat
    ConfirmStopChat,
    StopChat,
    StartChat,
    ShowPassphraseForm,
    ShowExportForm,
    /// Writes the archive to this path (after the user agreed, when a file is there).
    Export(String),
    ShowImportForm,
    /// Replaces everything with the archive at this path (after the user agreed).
    Import(String),
    ConfirmDeleteFiles,
    DeleteFiles,
    /// "Delete database" of the classic app: asks first, then deletes every
    /// profile, chat and file and returns to the first start.
    ConfirmDeleteAllData,
    DeleteAllData,
    ShowProfileLifetimeMenu,
    /// Seconds after which messages of the profile are deleted here; `None` keeps them.
    SetProfileLifetime(Option<u64>),
    /// Asks before a lifetime that deletes old messages is set.
    ConfirmProfileLifetime(u64),

    // ---- the window (front ends with a tray)
    /// "When the window is closed": ask, keep running in the tray, or quit.
    ShowCloseMenu,
    /// The tray menu's check item: `true` keeps running in the tray, `false` quits.
    SetCloseToTray(bool),
    SetCloseBehavior(crate::presenter::CloseBehavior),
    /// The window's close button was pressed while the choice is "ask".
    AskOnClose { remember: bool },
    /// The answer to that question.
    AnswerClose { keep: bool, remember: bool },

    // ---- console
    SetConsoleRecording(bool),
    ShowConsoleLog,
    ClearConsole,
}

/// Why a message is reported, as the chat core names the reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportReason {
    Spam,
    Illegal,
    Community,
    Profile,
    Other,
}

impl ReportReason {
    pub const ALL: [Self; 5] = [Self::Spam, Self::Illegal, Self::Community, Self::Profile, Self::Other];

    /// The words the classic app uses.
    pub fn label(self) -> &'static str {
        match self {
            Self::Spam => "Spam",
            Self::Illegal => "Inappropriate content",
            Self::Community => "Community guidelines violation",
            Self::Profile => "Inappropriate profile",
            Self::Other => "Another reason",
        }
    }

    /// The name the chat core knows the reason by.
    pub fn code(self) -> &'static str {
        match self {
            Self::Spam => "spam",
            Self::Illegal => "illegal",
            Self::Community => "community",
            Self::Profile => "profile",
            Self::Other => "other",
        }
    }
}

impl MessageAction {
    /// The short word of a file action and its vim letter, see
    /// [`crate::keymode::short_label`].
    pub fn short_label(self) -> Option<crate::keymode::ShortLabel> {
        crate::keymode::short_label(self)
    }

    /// The words for menus and buttons.
    pub fn label(self) -> &'static str {
        match self {
            Self::Reply => "Reply",
            Self::Edit => "Edit",
            Self::Copy => "Copy text",
            Self::Forward => "Forward",
            Self::React => "React",
            Self::DeleteForMe => "Delete for me",
            Self::DeleteForEveryone => "Delete for everyone",
            Self::Moderate => "Moderate (delete for all members)",
            Self::Info => "Message info",
            Self::Select => "Select",
            Self::ReceiveFile => "Receive file",
            Self::CancelFile => "Cancel transfer",
            Self::OpenFile => "Open file",
            Self::SaveFile => "Save file as…",
            Self::ShowQuoted => "Go to quoted message",
            Self::OpenLink => "Open link",
            Self::Reveal => "Show or hide hidden text",
            Self::Report => "Report to moderators…",
            Self::Retry => "Send again",
            Self::WhoReacted => "Who reacted",
        }
    }
}

/// Which chat [`Intent::GoToChat`] opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChatJump {
    /// The one below the open chat in the list.
    Next,
    /// The one above it.
    Previous,
    /// The one with this number (1 is the first).
    Number(usize),
}

/// One request of the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    // ---- movement and editing, meant for whatever has the focus
    Up,
    Down,
    PageUp,
    PageDown,
    Top,
    Bottom,
    /// Enter: open the selected chat, send the message, confirm the dialog.
    Activate,
    /// Escape: close the top layer, cancel the mode, go back.
    Back,
    /// The next pane or form field; in a question, the other button.
    FocusNext,
    FocusPrev,
    Focus(Focus),
    /// An edit of the text field that has the focus.
    Edit(TextEdit),
    /// Text from the clipboard (or typed faster than a person types). It goes
    /// to the text field that has the focus, else to the composer of the open
    /// conversation, else nowhere - it is never read as commands.
    Paste(String),
    Quit,
    /// Asks before quitting; for a key that is easy to hit by accident.
    ConfirmQuit,

    // ---- layers
    /// Picks an item of the open menu, sheet or file browser (a click). In
    /// a question, 0 is the confirming button and 1 is "Cancel".
    Pick(usize),
    /// A typed "yes" or "no" to the open question. "Yes" counts only while
    /// the confirming button has the focus (see [`crate::modal::Confirm`]).
    Answer(bool),
    ShowHelp,
    ShowSettings,
    ShowMainMenu,

    // ---- chat list
    StartListSearch,
    ToggleUnreadFilter,
    ToggleFavoritesFilter,
    /// The next tag as the list filter, then none.
    CycleTagFilter,
    SetTagFilter(Option<TagId>),
    /// Only contacts, only groups or only notes; `None` shows every kind.
    SetChatFilter(Option<ChatFilter>),
    /// The next kind of chat, then each tag, then everything again.
    CycleFilter,
    /// Every tag of the profile: filter by one, add, delete.
    ShowTagList,
    /// Asks before deleting a tag.
    ConfirmDeleteTag(TagId),
    ClearFilters,
    SelectChat(ChatRef),
    OpenChat(ChatRef),
    /// Opens another chat by where it is in the list.
    GoToChat(ChatJump),
    /// The menu of a chat row; `None` is the selected row.
    ShowChatMenu(Option<ChatRef>),
    SetFavorite(ChatRef, bool),
    SetNotifications(ChatRef, NotificationMode),
    MarkChatRead(ChatRef),
    MarkChatUnread(ChatRef),
    ShowTags(ChatRef),
    ToggleChatTag(ChatRef, TagId),
    ShowNewTag,
    DeleteTag(TagId),
    /// Asks before clearing or deleting a chat.
    ConfirmRemoveChat(ChatRef, Removal),
    RemoveChat(ChatRef, Removal),
    AnswerRequest { chat: ChatRef, accept: bool, incognito: bool },
    /// Asks before rejecting a contact request.
    ConfirmRejectRequest(ChatRef),

    // ---- conversation
    SelectMessage(MessageId),
    /// No message is selected any more; what has the focus keeps it. For a
    /// front end that puts things in order, not for the user's hands.
    Deselect,
    /// The composer has the focus again after a message was acted on from
    /// it: `Focus(Composer)`, but by the front end, not by the user.
    BackToWriting,
    /// The menu of the selected message, or of the marked ones.
    ShowMessageMenu,
    /// Do something with exactly these messages of `chat`, whatever is
    /// selected by now (a menu's entries: it was opened for them).
    MessagesAction { chat: ChatRef, messages: Vec<MessageId>, action: MessageAction },
    /// Acts on the selected message, or on the marked ones.
    Message(MessageAction),
    /// The ways to delete the selection, as a menu.
    ShowDeleteMenu,
    DeleteMessages { ids: Vec<MessageId>, deleting: Deleting },
    ReactWith { message: MessageId, emoji: String },
    /// The pointer rests on this reaction of a message, or no longer on any
    /// (`None`). What to show there: [`crate::Presenter::reaction_tip`].
    HoverReaction(Option<(MessageId, String)>),
    /// Marks or unmarks the selected message (multi-select).
    ToggleMark,
    ClearMarks,
    /// The view came close to the oldest loaded message.
    LoadOlder,
    StartChatSearch,
    SearchNext,
    SearchPrev,
    JumpTo(MessageId),
    /// Opens a link of a message. `shown` is its visible text when that is
    /// not the target itself; a text that names another place is asked about.
    OpenLink { target: String, shown: Option<String> },
    /// Stops the transfer of a message's file (after the user agreed).
    CancelFile(MessageId),
    /// Saves the file of a message at a path (after the user chose it).
    SaveFileTo { message: MessageId, path: String },
    /// Sends a report about a message; the comment may be empty.
    ReportMessage { message: MessageId, reason: ReportReason, comment: String },
    /// The comment form of a report, once the reason was chosen.
    ShowReportForm { message: MessageId, reason: ReportReason },

    // ---- file browser
    ToggleHiddenFiles,
    /// The folder above the one shown.
    BrowseParent,
    /// The typed-path form, as the alternative to browsing.
    ShowPathForm,

    // ---- composer
    ShowAttach,
    /// A picture pasted from the clipboard (PNG or JPEG bytes): it becomes
    /// the attachment of the message being written.
    PasteImage(Vec<u8>),
    RemoveAttachment,
    ShowTimerMenu,
    /// Seconds after which the next message disappears; `None` is the chat's default.
    SetTimer(Option<u32>),
    /// Leaves reply, edit or forward mode.
    CancelComposerMode,

    // ---- people
    ShowNewChat,
    CreateInvitation,
    ToggleIncognito,
    ShowConnectForm,
    /// Connects through a link the user has seen the plan for.
    Connect { link: String, incognito: bool },
    /// A chat made from a link and not connected yet: the ways to connect, as a menu.
    ShowConnectPrepared(ChatRef),
    ConnectPrepared { chat: ChatRef, incognito: bool },
    ShowAddress,
    CreateAddress,
    ConfirmDeleteAddress,
    DeleteAddress,
    SetAutoAccept(bool),
    ShowNewGroup,
    CopyText(String),
    /// Contact or group details; `None` is the open or selected chat.
    ShowChatInfo(Option<ChatRef>),
    ShowAliasForm(ContactId),
    ShowVerifyForm(ContactId),
    /// Marks the contact verified (with the code they read out) or clears the mark.
    VerifyContact(ContactId, Option<String>),

    // ---- groups
    ShowMemberMenu(GroupId, MemberId),
    ShowRoleMenu(GroupId, MemberId),
    MemberAction(GroupId, MemberId, MemberAction),
    ConfirmRemoveMember(GroupId, MemberId),
    /// Asks which role people joining through the link get, then creates it.
    CreateGroupLink(GroupId),
    CreateGroupLinkAs(GroupId, Role),
    ConfirmDeleteGroupLink(GroupId),
    DeleteGroupLink(GroupId),
    ShowAddMember(GroupId),
    /// The roles a newly invited member can be given, as a menu.
    ShowInviteRoleMenu(GroupId),
    SetInviteRole(Role),
    /// The answer to an invitation to a group: join, or delete the invitation.
    ShowJoinGroup(GroupId),
    AddMember(GroupId, ContactId, Role),
    ShowEditGroup(GroupId),
    ConfirmLeaveGroup(GroupId),
    LeaveGroup(GroupId),
    JoinGroup(GroupId),

    // ---- profiles
    ShowProfiles,
    SwitchProfile(ProfileId),
    ShowNewProfile,
    ShowHiddenProfile,
    /// What can be done with one profile.
    ShowProfileMenu(ProfileId),
    ShowRenameProfile(ProfileId),
    SetProfileMuted(ProfileId, bool),
    ShowHideProfile(ProfileId),
    ShowUnhideProfile(ProfileId),
    /// Asks before deleting a profile (a hidden one asks for its password first).
    ConfirmDeleteProfile(ProfileId),
    DeleteProfile { profile: ProfileId, password: Option<String> },

    // ---- forwarding
    ForwardTo(ChatRef),

    // ---- what a chat allows, its timer and how long it keeps messages
    /// Preferences of a contact or a group; `None` is the open or selected chat.
    ShowChatPreferences(Option<ChatRef>),
    ShowContactFeatureMenu(ContactId, ContactFeature),
    /// The user's side of a feature; `None` follows the profile's default.
    SetContactFeature(ContactId, ContactFeature, Option<Allow>),
    SetGroupFeature(GroupId, GroupFeature, bool),
    ShowGroupFeatureRoleMenu(GroupId, GroupFeature),
    /// The least role a feature is for; `None` is every member.
    SetGroupFeatureRole(GroupId, GroupFeature, Option<Role>),
    /// The disappearing-messages timer of the chat, as a menu.
    ShowChatTimerMenu(ChatRef),
    SetChatTimer(ChatRef, Option<u32>),
    ShowChatLifetimeMenu(ChatRef),
    SetChatLifetime(ChatRef, ChatLifetime),
    /// Asks before a lifetime that deletes old messages is set.
    ConfirmChatLifetime(ChatRef, ChatLifetime),

    // ---- one member of a group
    ShowMemberInfo(GroupId, MemberId),
    BlockMemberForMe(GroupId, MemberId, bool),
    ShowVerifyMemberForm(GroupId, MemberId),
    VerifyMember(GroupId, MemberId, Option<String>),
    /// A direct chat with the member: the existing one opens, a new one asks for a first message.
    MessageMember(GroupId, MemberId),

    // ---- group link, tags, links with a preview
    ShowGroupLink(GroupId),
    ShowGroupLinkRoleMenu(GroupId),
    SetGroupLinkRole(GroupId, Role),
    ShowRenameTag(TagId),
    /// Moves a tag one place up or down in the user's order.
    MoveTag(TagId, bool),
    ShowFirstMessageForm(ChatRef),

    // ---- settings
    Settings(SettingsIntent),
    /// Style, keys and colours.
    Appearance(AppearanceIntent),
    /// Spell checking of the message being written, and its settings.
    Spelling(SpellingIntent),
    /// The user's own scripts for the message being written.
    Scripts(ScriptIntent),
    /// The menu of the message field.
    ShowComposerMenu,
    /// Start a slash command in the empty message field (vim's `:`).
    WriteCommand,
    /// Starts the chat again from the "stopped" screen.
    StartChat,

    // ---- deleting a profile, with or without its data on the servers
    /// After the question: "Profile and server connections" or "Local
    /// profile data only". (`DeleteProfile` is the first of the two.)
    ShowDeleteProfileChoice { profile: ProfileId, password: Option<String> },
    DeleteProfileLocally { profile: ProfileId, password: Option<String> },

    // ---- for front ends that act on a message under the pointer
    /// Does `action` with `message` (selecting it first), as a button on a
    /// message does: "receive", "open", "save" its file, and the rest.
    MessageActionOn { message: MessageId, action: MessageAction },
    /// The member at this place of the mention list goes into the text.
    PickMention(usize),
    /// A link in a message was clicked: look at it, as "Connect via link"
    /// would with the link pasted.
    ConnectVia(String),

    /// The view was scrolled to the end of the loaded messages: load the
    /// page after them, if the conversation does not reach its newest
    /// message (`Presenter::state().open.detached`). Moving the selection
    /// past the last message does the same.
    LoadNewer,

    // ---- reports of a group (moderators: the members'; others: their own)
    ShowReports(GroupId),
    /// What can be done with one report of the open reports sheet.
    ShowReportMenu(GroupId, MessageId),
    ArchiveReport { group: GroupId, report: MessageId, for_all_moderators: bool },
    ConfirmArchiveAllReports(GroupId),
    ArchiveAllReports(GroupId),
    ConfirmDeleteReport(GroupId, MessageId),
    DeleteReport(GroupId, MessageId),
    /// Opens the group at the message a report is about.
    ShowReportedMessage(GroupId, MessageId),
}
