//! Running scripts through the application: one at a time, cancelled by the
//! user or by the end of the program.

use std::ffi::OsStr;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use caute_application::ports::{FolderState, NoScripts, ScriptEnd};
use caute_application::scripts::{offered, ScriptFailure};
use caute_application::testing::FakeBackend;
use caute_application::{App, Ports};

type Results = mpsc::Receiver<Result<String, ScriptFailure>>;

fn run(app: &App, file: &str, text: &str) -> (bool, Results) {
    let (sender, results) = mpsc::channel();
    let started = app.scripts().run(OsStr::new(file), text.to_owned(), move |result| sender.send(result).unwrap());
    (started, results)
}

fn wait(results: &Results) -> Result<String, ScriptFailure> {
    results.recv_timeout(Duration::from_secs(10)).expect("an answer")
}

#[test]
fn a_script_gets_the_text_and_gives_the_new_one() {
    let backend = FakeBackend::new().with_text_script("upper", str::to_uppercase);
    let app = App::new(backend.ports());
    let (started, results) = run(&app, "upper", "hello");
    assert!(started);
    assert_eq!(wait(&results), Ok("HELLO".to_owned()));
    assert_eq!(backend.script_runs(), [("upper".to_owned(), "hello".to_owned())]);
}

#[test]
fn one_script_at_a_time_and_a_cancelled_one_makes_room() {
    let backend = FakeBackend::new().with_text_script("upper", str::to_uppercase);
    let app = App::new(backend.ports());
    assert!(!app.scripts().cancel(), "nothing runs");
    backend.hold_scripts();
    let (_, first) = run(&app, "upper", "one");
    assert!(!run(&app, "upper", "two").0);
    assert_eq!(backend.script_runs().len(), 1);
    assert!(app.scripts().cancel());
    let (started, second) = run(&app, "upper", "three");
    assert!(started);
    assert_eq!(wait(&first), Err(ScriptFailure::Cancelled));
    // The late end of the first run does not make room beside the second.
    assert!(!run(&app, "upper", "four").0);
    backend.release_scripts();
    assert_eq!(wait(&second), Ok("THREE".to_owned()));
    let (started, last) = run(&app, "upper", "five");
    assert!(started, "the end of a run makes room before its result is told");
    assert_eq!(wait(&last), Ok("FIVE".to_owned()));
}

#[test]
fn the_end_of_the_program_stops_the_script() {
    let backend = FakeBackend::new().with_text_script("upper", str::to_uppercase);
    let app = App::new(backend.ports());
    backend.hold_scripts();
    let (_, results) = run(&app, "upper", "hello");
    app.shutdown();
    assert_eq!(backend.cancelled_scripts(), 1);
    assert_eq!(wait(&results), Err(ScriptFailure::Cancelled));
}

#[test]
fn without_scripts_everything_says_so() {
    let none = Arc::new(NoScripts);
    let app = App::new(Ports { script_folder: none.clone(), script_runner: none, ..FakeBackend::new().ports() });
    assert_eq!(app.script_listing().state, FolderState::Missing);
    assert!(app.show_script_folder().is_err());
    let (_, results) = run(&app, "any", "hello");
    assert_eq!(wait(&results), Err(ScriptFailure::NotStarted("Running scripts is not supported".to_owned())));
}

#[test]
fn the_demo_offers_two_samples_that_run_in_this_process() {
    let app = App::new(FakeBackend::demo().ports());
    let FolderState::Files(files) = app.script_listing().state else { panic!("no files") };
    assert_eq!(offered(files).iter().map(|script| script.name.as_str()).collect::<Vec<_>>(), ["fix-typos", "upper"]);
    assert_eq!(wait(&run(&app, "fix-typos", "teh cat adn dog").1), Ok("the cat and dog".to_owned()));
}

#[test]
fn a_failing_script_gives_no_text() {
    let backend = FakeBackend::new()
        .with_script("bad", |_| ScriptEnd::Exited { code: Some(3), output: b"half".to_vec(), errors: b"no word list\n".to_vec() });
    let app = App::new(backend.ports());
    assert_eq!(wait(&run(&app, "bad", "x").1), Err(ScriptFailure::Failed { code: Some(3), said: "no word list".to_owned() }));
}
