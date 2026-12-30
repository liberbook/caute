//! Links, addresses, and the facts shown about contacts and messages.

use serde_json::Value;
use caute_application::ports::{Address, ContactDetails, LinkPlan, MessageDetails};
use caute_domain::{ChatRef, ContactId, GroupId, Timestamp};
use caute_wire::model as wire;


fn name(text: &str) -> Option<String> {
    let text = caute_domain::sanitize::display_name(text);
    (!text.is_empty()).then_some(text)
}

/// What using a link would do, in the application's terms.
pub fn link_plan(plan: &wire::ConnectionPlan) -> LinkPlan {
    use wire::{ContactAddressPlan as A, GroupLinkPlan as G, InvitationLinkPlan as I};
    let contact = |contact: &wire::Contact| LinkPlan::Known(ChatRef::Direct(ContactId(contact.contact_id)));
    let group = |group: &wire::GroupInfo| LinkPlan::Known(ChatRef::Group(GroupId(group.group_id)));
    let connecting = || LinkPlan::Invalid("You are already connecting through this link.".to_owned());
    let newer = |what: &str| LinkPlan::Invalid(format!("This {what} link needs a newer version of the app."));
    match plan {
        wire::ConnectionPlan::InvitationLink { invitation_link_plan } => match invitation_link_plan {
            I::Ok { contact_link_data } => {
                LinkPlan::NewContact { name: contact_link_data.as_ref().and_then(|data| name(&data.profile.display_name)) }
            }
            I::OwnLink => LinkPlan::Own,
            I::Connecting { contact: Some(existing) } => contact(existing),
            I::Connecting { contact: None } => connecting(),
            I::Known { contact: existing } => contact(existing),
            I::Unknown(_) => newer("invitation"),
        },
        wire::ConnectionPlan::ContactAddress { contact_address_plan } => match contact_address_plan {
            A::Ok { contact_link_data } => {
                LinkPlan::NewContact { name: contact_link_data.as_ref().and_then(|data| name(&data.profile.display_name)) }
            }
            A::OwnLink => LinkPlan::Own,
            // A request was sent before and not answered: sending another is allowed.
            A::ConnectingConfirmReconnect => LinkPlan::NewContact { name: None },
            A::ConnectingProhibit { contact: existing }
            | A::Known { contact: existing }
            | A::ContactViaAddress { contact: existing } => contact(existing),
            A::Unknown(_) => newer("address"),
        },
        wire::ConnectionPlan::GroupLink { group_link_plan } => match group_link_plan {
            G::Ok { group_link_data } => {
                LinkPlan::NewGroup { name: group_link_data.as_ref().and_then(|data| name(&data.group_profile.display_name)) }
            }
            G::OwnLink { .. } => LinkPlan::Own,
            G::ConnectingConfirmReconnect => LinkPlan::NewGroup { name: None },
            G::ConnectingProhibit { group_info: Some(existing) } => group(existing),
            G::ConnectingProhibit { group_info: None } => connecting(),
            G::Known { group_info: existing } => group(existing),
            G::NoRelays => LinkPlan::Invalid("This channel has no active relays; try again later.".to_owned()),
            G::UpdateRequired | G::Unknown(_) => newer("group"),
        },
        wire::ConnectionPlan::Error { chat_error } => {
            let error = caute_wire::ChatError::from_raw(chat_error.clone());
            LinkPlan::Invalid(crate::errors::describe(&error))
        }
        wire::ConnectionPlan::Unknown(_) => newer("kind of"),
    }
}

pub fn address(link: &wire::UserContactLink) -> Address {
    Address {
        link: link.conn_link_contact.preferred().to_owned(),
        auto_accept: link.address_settings.auto_accept.is_some(),
    }
}

/// The settings with automatic acceptance switched; the rest is kept.
pub fn with_auto_accept(mut settings: wire::AddressSettings, auto_accept: bool) -> wire::AddressSettings {
    settings.auto_accept = match (auto_accept, settings.auto_accept) {
        (false, _) => None,
        (true, Some(existing)) => Some(existing),
        (true, None) => Some(wire::AutoAccept { accept_incognito: false }),
    };
    settings
}

/// The host of a server address `smp://fingerprint@host[,host...]`.
fn server_host(address: &str) -> &str {
    let hosts = address.rsplit_once('@').map_or(address, |(_, hosts)| hosts);
    hosts.split(',').next().unwrap_or(hosts)
}

pub fn contact_details(contact: &wire::Contact, connection_stats: Option<&Value>) -> ContactDetails {
    let mut facts = Vec::new();
    let mut fact = |label: &str, value: String| {
        if !value.is_empty() {
            facts.push((label.to_owned(), value));
        }
    };
    let state = match &contact.active_conn {
        _ if contact.contact_status == "deleted" => "deleted by the contact",
        _ if contact.contact_status == "deletedByUser" => "deleted",
        None => "not connected",
        Some(connection) => match connection.conn_status {
            wire::ConnStatus::Ready => "connected",
            wire::ConnStatus::SndReady => "connected, waiting for the contact",
            wire::ConnStatus::Deleted | wire::ConnStatus::Failed { .. } => "failed",
            _ => "connecting",
        },
    };
    fact("Connection", state.to_owned());
    if let Some(connection) = &contact.active_conn {
        // What the two sides agreed on is known once they are connected;
        // before that the core's flag is only what this side offers.
        if matches!(connection.conn_status, wire::ConnStatus::Ready | wire::ConnStatus::SndReady) {
            fact("Encryption", if connection.pq_encryption { "end-to-end, quantum resistant" } else { "end-to-end" }.to_owned());
        }
        fact("Incognito", if connection.custom_user_profile_id.is_some() { "yes" } else { "" }.to_owned());
    }
    fact("Address", contact.profile.contact_link.clone().unwrap_or_default());
    fact("About", contact.profile.short_descr.clone().unwrap_or_default());
    let queues = |list: &str, field: &str| -> String {
        let servers: Vec<&str> = connection_stats
            .and_then(|stats| stats.get(list))
            .and_then(Value::as_array)
            .map(|queues| queues.iter().filter_map(|queue| queue.get(field)?.as_str()).map(server_host).collect())
            .unwrap_or_default();
        servers.join(", ")
    };
    // The servers of the connection, which exist only with one. Nothing
    // says when a contact became connected (the record's creation time is
    // not that: a contact card or a prepared chat has one too), so no
    // "connected since" is claimed.
    fact("Receiving via", queues("rcvQueuesInfo", "rcvServer"));
    fact("Sending via", queues("sndQueuesInfo", "sndServer"));
    ContactDetails {
        display_name: caute_domain::sanitize::display_name(&contact.profile.display_name),
        full_name: caute_domain::sanitize::display_name(&contact.profile.full_name),
        alias: contact.profile.local_alias.clone(),
        verified: contact.active_conn.as_ref().is_some_and(|connection| connection.connection_code.is_some()),
        facts,
    }
}

/// History and delivery of one item. `member_name` resolves a group member id.
pub fn message_details(
    item: &wire::ChatItem,
    info: &wire::ChatItemInfo,
    member_name: &dyn Fn(i64) -> Option<String>,
) -> MessageDetails {
    let versions = info
        .item_versions
        .iter()
        .map(|version| (Timestamp(version.item_version_ts.clone()), version.msg_content.text().to_owned()))
        .collect();
    let deliveries = info
        .member_delivery_statuses
        .iter()
        .map(|delivery| {
            let name = member_name(delivery.group_member_id).unwrap_or_else(|| format!("member {}", delivery.group_member_id));
            (name, delivery_text(&delivery.member_delivery_status.tag).to_owned())
        })
        .collect();
    let meta = &item.meta;
    let mut facts = vec![(if item.chat_dir.is_sent() { "Sent at" } else { "Sent at (sender's clock)" }.to_owned(), meta.item_ts.clone())];
    if !item.chat_dir.is_sent() {
        facts.push(("Received at".to_owned(), meta.created_at.clone()));
    }
    if let Some(timed) = &meta.item_timed {
        facts.push(("Disappears after".to_owned(), format!("{} s", timed.ttl)));
        if let Some(at) = &timed.delete_at {
            facts.push(("Disappears at".to_owned(), at.clone()));
        }
    }
    if let Some(file) = &item.file {
        facts.push(("File".to_owned(), format!("{} ({} bytes, {})", caute_domain::sanitize::file_name(&file.file_name), file.file_size, file.file_protocol)));
    }
    MessageDetails { versions, deliveries, facts }
}

fn delivery_text(status: &str) -> &str {
    match status {
        "new" => "pending",
        "forwarded" => "forwarded",
        "inactive" => "member inactive",
        "sent" => "sent",
        "rcvd" => "delivered",
        "error" => "failed",
        "warning" => "retrying",
        "invalid" => "invalid",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::fixtures::{fixture, response};
    use caute_wire::responses::Response;

    fn plan(json: &str) -> LinkPlan {
        let Response::ConnectionPlan { connection_plan, .. } = response(json) else { panic!("not a plan") };
        link_plan(&connection_plan)
    }

    #[test]
    fn recorded_plans() {
        assert_eq!(plan(fixture!("response_connection_plan_invitation")), LinkPlan::NewContact { name: Some("a".into()) });
        assert_eq!(plan(fixture!("response_connection_plan_address")), LinkPlan::NewContact { name: Some("a".into()) });
        assert_eq!(plan(fixture!("response_connection_plan_known")), LinkPlan::Known(ChatRef::Direct(ContactId(6))));
        assert_eq!(plan(fixture!("response_connection_plan_own")), LinkPlan::Own);
    }

    #[test]
    fn other_plans() {
        let plan = |json: &str| link_plan(&serde_json::from_str(json).unwrap());
        assert_eq!(
            plan(r#"{"type":"groupLink","groupLinkPlan":{"type":"ok","groupSLinkData_":{"groupProfile":{"displayName":"team","fullName":""}}}}"#),
            LinkPlan::NewGroup { name: Some("team".into()) }
        );
        assert_eq!(plan(r#"{"type":"groupLink","groupLinkPlan":{"type":"ok"}}"#), LinkPlan::NewGroup { name: None });
        assert_eq!(plan(r#"{"type":"contactAddress","contactAddressPlan":{"type":"connectingConfirmReconnect"}}"#), LinkPlan::NewContact { name: None });
        assert!(matches!(plan(r#"{"type":"invitationLink","invitationLinkPlan":{"type":"connecting"}}"#), LinkPlan::Invalid(_)));
        assert!(matches!(plan(r#"{"type":"groupLink","groupLinkPlan":{"type":"updateRequired"}}"#), LinkPlan::Invalid(_)));
        assert_eq!(
            plan(r#"{"type":"error","chatError":{"type":"error","errorType":{"type":"invalidConnReq"}}}"#),
            LinkPlan::Invalid("This is not a valid SimpleX link.".into())
        );
        assert!(matches!(plan(r#"{"type":"relayLink"}"#), LinkPlan::Invalid(_)));
    }

    #[test]
    fn the_address_and_its_auto_accept_switch() {
        let Response::UserContactLink { contact_link } = response(fixture!("response_address")) else { panic!() };
        let shown = address(&contact_link);
        assert!(shown.link.starts_with("https://") && !shown.auto_accept);
        let on = with_auto_accept(contact_link.address_settings.clone(), true);
        assert_eq!(on.auto_accept, Some(wire::AutoAccept { accept_incognito: false }));
        let kept = with_auto_accept(
            wire::AddressSettings { auto_accept: Some(wire::AutoAccept { accept_incognito: true }), ..on.clone() },
            true,
        );
        assert_eq!(kept.auto_accept, Some(wire::AutoAccept { accept_incognito: true }));
        assert_eq!(with_auto_accept(on, false).auto_accept, None);
    }

    #[test]
    fn contact_facts() {
        let Response::ContactInfo { contact, connection_stats } = response(fixture!("response_contact_info")) else { panic!() };
        let details = contact_details(&contact, connection_stats.as_ref());
        assert_eq!((details.display_name.as_str(), details.verified), ("b", false));
        let fact = |label: &str| details.facts.iter().find(|(l, _)| l == label).map(|(_, value)| value.as_str());
        assert_eq!(fact("Connection"), Some("connected"));
        assert_eq!(fact("Encryption"), Some("end-to-end, quantum resistant"));
        assert!(fact("Receiving via").is_some_and(|host| host.ends_with(".simplex.im")));
        assert!(fact("Incognito").is_none());
        assert_eq!(server_host("smp://abc=@smp1.example,onion.onion"), "smp1.example");
        assert!(fact("Connected since").is_none(), "the core does not say when a contact connected");
    }

    #[test]
    fn a_contact_that_never_connected_has_no_connection_facts() {
        // The preset "Ask SimpleX Team" card of a fresh profile.
        let Response::ApiChats { chats } = response(fixture!("get_chats_after")) else { panic!() };
        let card = chats.iter().find_map(|chat| match &chat.chat_info {
            wire::ChatInfo::Direct { contact } if contact.active_conn.is_none() => Some(contact),
            _ => None,
        });
        let details = contact_details(card.expect("the card"), None);
        let labels: Vec<&str> = details.facts.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["Connection", "Address", "About"], "{:?}", details.facts);
        assert_eq!(details.facts[0].1, "not connected");
        assert!(!details.verified);
        // Connecting: no encryption is claimed before both sides agreed.
        let Response::ContactInfo { contact, .. } = response(fixture!("response_contact_info")) else { panic!() };
        let mut connecting = (*contact).clone();
        connecting.active_conn.as_mut().unwrap().conn_status = wire::ConnStatus::Joined;
        let details = contact_details(&connecting, None);
        let labels: Vec<&str> = details.facts.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(details.facts[0], ("Connection".to_owned(), "connecting".to_owned()));
        assert!(!labels.contains(&"Encryption") && !labels.contains(&"Receiving via"), "{labels:?}");
    }

    #[test]
    fn message_history() {
        let Response::ChatItemInfo { chat_item, chat_item_info } = response(fixture!("response_item_info")) else { panic!() };
        let details = message_details(&chat_item.chat_item, &chat_item_info, &|_| None);
        let texts: Vec<&str> = details.versions.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(texts, ["hello from A (edited)", "hello from A"]);
        assert_eq!(details.facts[0].0, "Sent at");
        assert!(details.deliveries.is_empty());

        let info: wire::ChatItemInfo = serde_json::from_str(
            r#"{"itemVersions":[],"memberDeliveryStatuses":[{"groupMemberId":2,"memberDeliveryStatus":{"type":"rcvd","msgRcptStatus":"ok"}},{"groupMemberId":9,"memberDeliveryStatus":"new"}]}"#,
        )
        .unwrap();
        let details = message_details(&chat_item.chat_item, &info, &|id| (id == 2).then(|| "bob".to_owned()));
        assert_eq!(details.deliveries, [("bob".to_owned(), "delivered".to_owned()), ("member 9".to_owned(), "pending".to_owned())]);
    }
}
