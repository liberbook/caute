//! How the rows of the conversation changed between two views, as the few
//! operations the virtual list knows: so that a new message appends one
//! row, older messages go in above what is on screen without moving it,
//! and a changed tick rebuilds one row.

use caute_domain::MessageId;
use caute_presentation::conversation::Row;

/// What identifies a row whatever its content is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key<'a> {
    Day(&'a str),
    Unread,
    Message(MessageId),
}

fn key(row: &Row) -> Key<'_> {
    match row {
        Row::Day(rule) => Key::Day(&rule.label),
        Row::Unread(_) => Key::Unread,
        Row::Message(message) => Key::Message(message.id),
    }
}

/// One change of the list's rows. Indices are those at the time the
/// operation is applied, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Everything is new.
    Reset(usize),
    Append(usize),
    /// Rows put in before `at`; what follows keeps its place on screen.
    Insert { at: usize, count: usize },
    Remove { at: usize, count: usize },
    /// The row is the same row with other content.
    Rebuild(usize),
}

/// The operations that turn the list showing `old` into one showing `new`.
pub fn diff(old: &[Row], new: &[Row]) -> Vec<Op> {
    if old.is_empty() || new.is_empty() {
        return if old.len() == new.len() { Vec::new() } else { vec![Op::Reset(new.len())] };
    }
    let least = old.len().min(new.len());
    let prefix = old.iter().zip(new).take_while(|(a, b)| key(a) == key(b)).count();
    let suffix = old.iter().rev().zip(new.iter().rev()).take(least - prefix).take_while(|(a, b)| key(a) == key(b)).count();
    if prefix + suffix == 0 {
        return vec![Op::Reset(new.len())];
    }
    let (gone, come) = (old.len() - prefix - suffix, new.len() - prefix - suffix);
    let mut ops = Vec::new();
    if gone > 0 {
        ops.push(Op::Remove { at: prefix, count: gone });
    }
    if come > 0 {
        ops.push(if suffix == 0 { Op::Append(come) } else { Op::Insert { at: prefix, count: come } });
    }
    let kept_before = (0..prefix).filter(|i| old[*i] != new[*i]);
    let kept_after = (0..suffix).filter(|j| old[old.len() - 1 - j] != new[new.len() - 1 - j]).map(|j| new.len() - 1 - j);
    ops.extend(kept_before.chain(kept_after).map(Op::Rebuild));
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use caute_domain::FormattedText;
    use caute_presentation::conversation::{DeliveryMark, MessageRow, RunPosition};

    fn message(id: i64, text: &str) -> Row {
        Row::Message(MessageRow {
            id: MessageId(id),
            mine: false,
            author: "bob".to_owned(),
            run: RunPosition::Single,
            show_time: true,
            member: false,
            avatar: None,
            sender: None,
            time: String::new(),
            event: false,
            text: FormattedText::plain(text),
            link: None,
            report: None,
            quote: None,
            file: None,
            reactions: Vec::new(),
            delivery: DeliveryMark::None,
            edited: false,
            deleted: None,
            forwarded: false,
            timed: None,
            mentions_me: false,
            unread: false,
            revealed: false,
            selected: false,
            marked: false,
            found: false,
            matches: Vec::new(),
            picture: None,
            actions: Vec::new(),
            grid_name: String::new(),
            name_cells: 6,
            colour: 0,
        })
    }

    fn in_run(id: i64, run: RunPosition) -> Row {
        match message(id, "x") {
            Row::Message(row) => Row::Message(MessageRow { run, ..row }),
            other => other,
        }
    }

    fn day(label: &str) -> Row {
        Row::Day(caute_presentation::conversation::DayRule { label: label.to_owned(), short: label.to_owned(), idle: None })
    }

    #[test]
    fn a_new_message_appends_one_row() {
        let old = vec![day("Mon"), message(1, "a"), message(2, "b")];
        let mut new = old.clone();
        new.push(message(3, "c"));
        assert_eq!(diff(&old, &new), [Op::Append(1)]);
        // On a new day the date line comes with it.
        new.insert(3, day("Tue"));
        assert_eq!(diff(&old, &new), [Op::Append(2)]);
        assert!(diff(&old, &old).is_empty());
    }

    #[test]
    fn older_messages_go_in_under_the_first_date_line_or_above_it() {
        let old = vec![day("Mon"), message(5, "e"), message(6, "f")];
        let same_day = vec![day("Mon"), message(3, "c"), message(4, "d"), message(5, "e"), message(6, "f")];
        assert_eq!(diff(&old, &same_day), [Op::Insert { at: 1, count: 2 }]);
        let earlier = vec![day("Sun"), message(4, "d"), day("Mon"), message(5, "e"), message(6, "f")];
        assert_eq!(diff(&old, &earlier), [Op::Insert { at: 0, count: 2 }]);
    }

    #[test]
    fn a_change_rebuilds_its_row_and_a_deletion_removes_it() {
        let old = vec![day("Mon"), message(1, "a"), message(2, "b"), message(3, "c")];
        let edited = vec![day("Mon"), message(1, "a"), message(2, "B"), message(3, "c")];
        assert_eq!(diff(&old, &edited), [Op::Rebuild(2)]);
        let removed = vec![day("Mon"), message(1, "a"), message(3, "c!")];
        assert_eq!(diff(&old, &removed), [Op::Remove { at: 2, count: 1 }, Op::Rebuild(2)]);
        let other = vec![day("Fri"), message(9, "z")];
        assert_eq!(diff(&old, &other), [Op::Reset(2)]);
        assert_eq!(diff(&[], &old), [Op::Reset(4)]);
    }

    /// A row's look depends on its neighbours (its place in a run), and
    /// the presenter puts that place into the row, so the plain equality
    /// diff rebuilds exactly the neighbours whose place changed.
    #[test]
    fn a_neighbour_joining_or_leaving_a_run_rebuilds_the_row_beside_it() {
        use RunPosition::{First, Last, Middle, Single};
        let old = vec![day("Mon"), in_run(1, Single), in_run(2, Single)];
        // 3 continues 2's run: 2 changes from Single to First.
        let new = vec![day("Mon"), in_run(1, Single), in_run(2, First), in_run(3, Last)];
        assert_eq!(diff(&old, &new), [Op::Append(1), Op::Rebuild(2)]);
        // An older message of the same run comes in above: the old first
        // row becomes a middle one and is rebuilt; nothing else is.
        let old = vec![day("Mon"), in_run(5, First), in_run(6, Last), in_run(7, Single)];
        let new = vec![day("Mon"), in_run(4, First), in_run(5, Middle), in_run(6, Last), in_run(7, Single)];
        assert_eq!(diff(&old, &new), [Op::Insert { at: 1, count: 1 }, Op::Rebuild(2)]);
        // Deleting the middle of a run of three leaves First, Last: no
        // neighbour changes. Deleting the last turns the middle into Last.
        let old = vec![day("Mon"), in_run(1, First), in_run(2, Middle), in_run(3, Last)];
        let new = vec![day("Mon"), in_run(1, First), in_run(3, Last)];
        assert_eq!(diff(&old, &new), [Op::Remove { at: 2, count: 1 }]);
        let new = vec![day("Mon"), in_run(1, First), in_run(2, Last)];
        assert_eq!(diff(&old, &new), [Op::Remove { at: 3, count: 1 }, Op::Rebuild(2)]);
    }
}
