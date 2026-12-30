//! The user's own scripts, worded: the list to choose from, what the
//! folder's page says, and how a run ended. What is offered and what a
//! result becomes is [`caute_application::scripts`]' business.

use caute_application::ports::{FolderState, ScriptListing, ScriptProblem};
use caute_application::scripts::{offered, Script, ScriptFailure};

use crate::intent::{Intent, ScriptIntent as S};
use crate::modal::{Menu, MenuItem, SheetLine};

/// How many files that cannot be run the list names; the page names all.
const PROBLEMS_LISTED: usize = 3;

/// Something of an earlier run that the list offers before the scripts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leftover {
    /// The text of this script could not be put in. `in_place`: it can be
    /// now, where it belongs; otherwise it goes in at the cursor.
    Result { name: String, in_place: bool },
    /// This script's change can be taken back (for a front end whose text
    /// field has no undo of its own).
    Undo { name: String },
}

fn found(listing: &ScriptListing) -> Vec<Script> {
    match &listing.state {
        FolderState::Files(files) => offered(files.clone()),
        FolderState::Missing | FolderState::Refused(_) => Vec::new(),
    }
}

/// The list of scripts, or `None` when there is nothing in it to choose:
/// the page of the folder then says what to do.
pub fn menu(listing: &ScriptListing, leftovers: &[Leftover]) -> Option<Menu> {
    let (usable, refused): (Vec<Script>, Vec<Script>) = found(listing).into_iter().partition(|script| script.problem.is_none());
    if usable.is_empty() && leftovers.is_empty() {
        return None;
    }
    let mut items: Vec<MenuItem> = leftovers
        .iter()
        .map(|leftover| match leftover {
            Leftover::Result { name, in_place: true } => MenuItem::new(format!("Put in the result of “{name}”"), Intent::Scripts(S::TakeResult)),
            Leftover::Result { name, in_place: false } => {
                MenuItem::new(format!("Insert the result of “{name}” at the cursor"), Intent::Scripts(S::TakeResult))
            }
            Leftover::Undo { name } => MenuItem::new(format!("Undo “{name}”"), Intent::Scripts(S::Undo)),
        })
        .collect();
    items.extend(usable.into_iter().map(|script| MenuItem::new(script.name.clone(), Intent::Scripts(S::Run { file: script.file, name: script.name }))));
    for (at, item) in items.iter_mut().take(9).enumerate() {
        item.hint = (at + 1).to_string();
    }
    for script in refused.iter().take(PROBLEMS_LISTED) {
        if let Some(problem) = &script.problem {
            let (what, remedy) = problem_words(problem);
            items.push(MenuItem::new(format!("{} {what}", file_name(script)), Intent::Scripts(S::ShowFolder)).hint(remedy));
        }
    }
    if refused.len() > PROBLEMS_LISTED {
        items.push(MenuItem::new(format!("{} more cannot be run", refused.len() - PROBLEMS_LISTED), Intent::Scripts(S::ShowFolder)));
    }
    items.push(MenuItem::new("Scripts folder…", Intent::Scripts(S::ShowFolder)));
    Some(Menu::new("Run a script", items))
}

fn file_name(script: &Script) -> String {
    caute_application::scripts::shown_name(&script.file)
}

/// What is wrong with a file, as the end of a sentence, and the command
/// that puts it right (without the file's name), when there is one.
fn problem_words(problem: &ScriptProblem) -> (String, &'static str) {
    match problem {
        ScriptProblem::NotExecutable => ("is not executable".to_owned(), "chmod 700"),
        ScriptProblem::WritableByOthers => ("can be changed by other users".to_owned(), "chmod go-w"),
        ScriptProblem::NotYours => ("belongs to another user".to_owned(), ""),
        ScriptProblem::Unreadable(why) => (format!("cannot be used: {why}"), ""),
    }
}

/// A name as it is typed in a shell.
fn quoted(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || "._-/+@".contains(ch)) {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "'\\''"))
    }
}

fn problem_line(name: &str, problem: &ScriptProblem) -> SheetLine {
    let (what, remedy) = problem_words(problem);
    SheetLine::Text(if remedy.is_empty() { format!("{name} {what}") } else { format!("{name} {what}: {remedy} {}", quoted(name)) })
}

/// The page of the scripts folder: what a script is, where the folder is,
/// and why files in it are not offered.
pub fn folder_lines(listing: &ScriptListing) -> Vec<SheetLine> {
    let folder = listing.folder.display().to_string();
    let scripts = found(listing);
    let mut lines = vec![SheetLine::Text(
        "Any program in the scripts folder can work on the message you are writing: it reads the text (the selected part, or all of it) and prints the new one.".to_owned(),
    )];
    lines.push(SheetLine::fact("Folder", folder.clone()));
    if let FolderState::Refused(problem) = &listing.state {
        lines.push(SheetLine::Text(format!("Nothing in it is run. {}", {
            let (what, remedy) = problem_words(problem);
            if remedy.is_empty() { format!("The folder {what}.") } else { format!("The folder {what}: {remedy} {}", quoted(&folder)) }
        })));
    }
    let refused: Vec<&Script> = scripts.iter().filter(|script| script.problem.is_some()).collect();
    if !refused.is_empty() {
        lines.push(SheetLine::Header("Not offered".to_owned()));
        lines.extend(refused.iter().filter_map(|script| Some(problem_line(&file_name(script), script.problem.as_ref()?))));
    }
    if scripts.iter().all(|script| script.problem.is_some()) {
        lines.push(SheetLine::Header("An example".to_owned()));
        lines.push(SheetLine::Text("#!/bin/sh\ntr a-z A-Z".to_owned()));
        lines.push(SheetLine::Text("Save it as upper in the folder, then: chmod 700 upper".to_owned()));
    }
    let open = if listing.state == FolderState::Missing { "Make the folder and open it" } else { "Open the folder" };
    lines.push(SheetLine::action(open, Intent::Scripts(S::OpenFolder)));
    lines.push(SheetLine::action("Look again", Intent::Scripts(S::ShowList)));
    lines
}

/// Shown while a script runs.
pub fn running(name: &str) -> String {
    format!("running “{name}”… Esc cancels")
}

/// Why the text is as it was.
pub fn failure(name: &str, failure: &ScriptFailure) -> String {
    match failure {
        ScriptFailure::Failed { said, .. } if !said.is_empty() => format!("“{name}” failed: {said}"),
        ScriptFailure::Failed { code: Some(code), .. } => format!("“{name}” failed (exit code {code})."),
        ScriptFailure::Failed { code: None, .. } => format!("“{name}” was ended by the system."),
        ScriptFailure::NotStarted(why) => format!("“{name}” cannot be run: {why}"),
        ScriptFailure::TimedOut => format!("“{name}” took more than 30 seconds and was stopped."),
        ScriptFailure::TooMuchOutput => format!("“{name}” printed too much and was stopped."),
        ScriptFailure::NotText => format!("“{name}” printed something that is not text."),
        ScriptFailure::Nothing => format!("“{name}” printed nothing. Your text was kept."),
        ScriptFailure::Cancelled => format!("“{name}” was cancelled."),
    }
}

#[cfg(test)]
mod tests {
    use caute_application::ports::ScriptFile;

    use super::*;

    fn listing(files: &[(&str, Option<ScriptProblem>)]) -> ScriptListing {
        let files = files.iter().map(|(file, problem)| ScriptFile { file: (*file).into(), problem: problem.clone() }).collect();
        ScriptListing { folder: "/home/sam/my scripts".into(), state: FolderState::Files(files) }
    }

    fn labels(menu: &Menu) -> Vec<(&str, &str)> {
        menu.items.iter().map(|item| (item.label.as_str(), item.hint.as_str())).collect()
    }

    fn texts(lines: &[SheetLine]) -> String {
        lines.iter().map(|line| match line {
            SheetLine::Header(text) | SheetLine::Text(text) => format!("{text}\n"),
            SheetLine::Fact { label, value } => format!("{label}: {value}\n"),
            SheetLine::Action { label, .. } => format!("[{label}]\n"),
            _ => String::new(),
        }).collect()
    }

    #[test]
    fn the_list_has_the_scripts_then_what_is_wrong_then_the_folder() {
        let menu = menu(&listing(&[("up.sh", None), ("fix.sh", Some(ScriptProblem::NotExecutable)), ("open", Some(ScriptProblem::WritableByOthers))]), &[]).unwrap();
        assert_eq!(labels(&menu), [
            ("up", "1"),
            ("fix.sh is not executable", "chmod 700"),
            ("open can be changed by other users", "chmod go-w"),
            ("Scripts folder…", ""),
        ]);
    }

    #[test]
    fn what_was_left_over_comes_first() {
        let leftovers = [Leftover::Result { name: "fix".into(), in_place: false }, Leftover::Undo { name: "up".into() }];
        let menu = menu(&listing(&[("up", None)]), &leftovers).unwrap();
        assert_eq!(labels(&menu)[..3], [("Insert the result of “fix” at the cursor", "1"), ("Undo “up”", "2"), ("up", "3")]);
    }

    #[test]
    fn many_problems_are_summed_up_and_keys_end_at_nine() {
        let names: Vec<String> = (0..12).map(|n| format!("s{n:02}")).collect();
        let mut files: Vec<(&str, Option<ScriptProblem>)> = names.iter().map(|name| (name.as_str(), None)).collect();
        files.extend(["w", "x", "y", "z"].map(|name| (name, Some(ScriptProblem::NotYours))));
        let menu = menu(&listing(&files), &[]).unwrap();
        assert_eq!((menu.items[8].hint.as_str(), menu.items[9].hint.as_str()), ("9", ""));
        assert_eq!(menu.items[15].label, "1 more cannot be run");
    }

    #[test]
    fn without_a_script_the_page_explains() {
        let empty = listing(&[]);
        assert_eq!(menu(&empty, &[]), None);
        let page = texts(&folder_lines(&empty));
        assert!(page.contains("Folder: /home/sam/my scripts") && page.contains("tr a-z A-Z") && page.contains("[Open the folder]"), "{page}");
        let missing = ScriptListing { state: FolderState::Missing, ..empty };
        assert!(texts(&folder_lines(&missing)).contains("[Make the folder and open it]"));
    }

    #[test]
    fn the_page_says_how_to_put_things_right() {
        let page = texts(&folder_lines(&listing(&[("my fix.sh", Some(ScriptProblem::NotExecutable)), ("up", None)])));
        assert!(page.contains("my fix.sh is not executable: chmod 700 'my fix.sh'"), "{page}");
        assert!(!page.contains("tr a-z"), "no example for who has a script");
        let refused = ScriptListing { folder: "/home/sam/my scripts".into(), state: FolderState::Refused(ScriptProblem::WritableByOthers) };
        assert!(texts(&folder_lines(&refused)).contains("The folder can be changed by other users: chmod go-w '/home/sam/my scripts'"));
        assert_eq!(quoted("it's"), "'it'\\''s'");
    }

    #[test]
    fn a_failure_is_told_with_the_scripts_own_words_if_it_has_any() {
        let failed = |code, said: &str| failure("fix", &ScriptFailure::Failed { code, said: said.into() });
        assert_eq!(failed(Some(3), "no word list"), "“fix” failed: no word list");
        assert_eq!(failed(Some(3), ""), "“fix” failed (exit code 3).");
        assert_eq!(failed(None, ""), "“fix” was ended by the system.");
    }
}
