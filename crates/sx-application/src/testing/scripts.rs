//! The script ports in memory: scripts that are functions, run on a thread
//! as a real one would be. No file is read and no program is started.
//! Without [`FakeBackend::with_script`] the folder does not exist.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use super::FakeBackend;
use crate::ports::{
    FolderState, RunningScript, ScriptDone, ScriptEnd, ScriptFile, ScriptFolder, ScriptLimits, ScriptListing, ScriptProblem, ScriptRunner,
};
use crate::Result;

type Body = Arc<dyn Fn(&str) -> ScriptEnd + Send + Sync>;

#[derive(Default)]
pub(crate) struct ScriptData {
    /// `None`: there is no folder.
    files: Option<Vec<(ScriptFile, Body)>>,
    refused: Option<ScriptProblem>,
    /// Runs wait for [`FakeBackend::release_scripts`].
    held: bool,
    waiting: Vec<mpsc::Sender<bool>>,
    /// What each run was given: the file and the text.
    runs: Vec<(String, String)>,
    cancelled: usize,
    shown: usize,
}

const FOLDER: &str = "/home/sam/.config/simplex-lite/scripts";

/// A run: `true` through the channel lets it end, `false` cancels it.
struct Run(FakeBackend, mpsc::Sender<bool>);

impl RunningScript for Run {
    fn cancel(&self) {
        self.0.world().scripts.cancelled += 1;
        let _ = self.1.send(false);
    }
}

impl ScriptFolder for FakeBackend {
    fn list(&self) -> ScriptListing {
        let world = self.world();
        let state = match (&world.scripts.refused, &world.scripts.files) {
            (Some(problem), _) => FolderState::Refused(problem.clone()),
            (None, Some(files)) => FolderState::Files(files.iter().map(|(file, _)| file.clone()).collect()),
            (None, None) => FolderState::Missing,
        };
        ScriptListing { folder: PathBuf::from(FOLDER), state }
    }

    fn show(&self) -> Result<()> {
        let mut world = self.world();
        world.check()?;
        world.scripts.shown += 1;
        world.scripts.files.get_or_insert_default();
        Ok(())
    }
}

impl ScriptRunner for FakeBackend {
    fn start(&self, file: &OsStr, text: String, _limits: ScriptLimits, done: ScriptDone) -> Box<dyn RunningScript> {
        let (sender, receiver) = mpsc::channel();
        let mut world = self.world();
        world.scripts.runs.push((file.to_string_lossy().into_owned(), text.clone()));
        let body = world.scripts.files.iter().flatten().find(|(found, _)| found.file == file).map(|(_, body)| Arc::clone(body));
        if world.scripts.held {
            world.scripts.waiting.push(sender.clone());
        } else {
            let _ = sender.send(true);
        }
        std::thread::spawn(move || {
            let end = match (receiver.recv(), body) {
                (Ok(true), Some(body)) => body(&text),
                (Ok(true), None) => ScriptEnd::NotStarted("The file is gone.".to_owned()),
                _ => ScriptEnd::Cancelled,
            };
            done(end);
        });
        Box::new(Run(self.clone(), sender))
    }
}

/// A run that succeeded and printed this.
fn printed(text: impl Into<Vec<u8>>) -> ScriptEnd {
    ScriptEnd::Exited { code: Some(0), output: text.into(), errors: Vec::new() }
}

impl FakeBackend {
    /// A script that can be run: `body` gets the text and says how it ended.
    #[must_use]
    pub fn with_script(self, file: &str, body: impl Fn(&str) -> ScriptEnd + Send + Sync + 'static) -> Self {
        self.with_script_file(file, None, Arc::new(body))
    }

    /// A script that prints what `change` makes of the text.
    #[must_use]
    pub fn with_text_script(self, file: &str, change: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        self.with_script(file, move |text| printed(format!("{}\n", change(text))))
    }

    /// A file of the scripts folder that must not be run, and why.
    #[must_use]
    pub fn with_unusable_script(self, file: &str, problem: ScriptProblem) -> Self {
        self.with_script_file(file, Some(problem), Arc::new(|text: &str| printed(text)))
    }

    fn with_script_file(self, file: &str, problem: Option<ScriptProblem>, body: Body) -> Self {
        let found = ScriptFile { file: OsString::from(file), problem };
        self.world().scripts.files.get_or_insert_default().push((found, body));
        self
    }

    /// Nothing in the scripts folder may be run.
    #[must_use]
    pub fn with_refused_scripts(self, problem: ScriptProblem) -> Self {
        self.world().scripts.refused = Some(problem);
        self
    }

    /// The two scripts of the demo.
    #[must_use]
    pub(super) fn with_sample_scripts(self) -> Self {
        self.with_text_script("fix-typos", |text| text.replace("teh ", "the ").replace("adn ", "and ").replace("recieve", "receive"))
            .with_text_script("upper", str::to_uppercase)
    }

    /// From now on a script runs until it is released or cancelled.
    pub fn hold_scripts(&self) {
        self.world().scripts.held = true;
    }

    /// Lets the held scripts end, and those started later run through.
    pub fn release_scripts(&self) {
        let mut world = self.world();
        world.scripts.held = false;
        for run in world.scripts.waiting.drain(..) {
            let _ = run.send(true);
        }
    }

    /// Every run so far: the file and the text it was given.
    pub fn script_runs(&self) -> Vec<(String, String)> {
        self.world().scripts.runs.clone()
    }

    pub fn cancelled_scripts(&self) -> usize {
        self.world().scripts.cancelled
    }

    /// How often the scripts folder was shown to the user.
    pub fn shown_script_folder(&self) -> usize {
        self.world().scripts.shown
    }
}
