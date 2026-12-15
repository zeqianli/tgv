use crate::input_macros::commands;
use crate::message::{Action, InputAction, SessionAction, TrackAction};
use gv_core::{message::AlignmentDisplayOption, reference::Reference, settings::expand_tilde};

commands! {
    Quit("q") {
        description: "Quit. This is blocked if there is unsaved track edits. ",
        handler: Simple(SessionAction::Quit),
    }
    ForceQuit("q!") {
        description: "Quit and discard unsaved track changes.",
        handler: Simple(SessionAction::ForceQuit),
    }
    Write("w") {
        description: "Save the editted BED track in focus to a local path.",
        examples: [":w ./peaks.bed"],
        handler: OptionalPath(SessionAction::WriteTrack),
    }
    WriteAndQuit("wq") {
        description: "Write the focused track as with `:w`, then quit if no changes remain unsaved.",
        handler: OptionalPath(SessionAction::WriteAndQuit),
    }
    SaveSession("ws") {
        description: "Save the session by name or path. Omit the argument to update the active session.",
        examples: [":ws brca", ":ws ./brca.toml"],
        handler: OptionalSession(SessionAction::SaveSession),
    }
    SaveAndQuit("wsq") {
        description: "Save the session as with `:ws`, then quit if no track changes remain unsaved.",
        examples: [":wsq brca"],
        handler: OptionalSession(SessionAction::SaveAndQuit),
    }
    New("new") {
        description: "Create an untitled BED track below the focused track and focus it.",
        handler: Simple(TrackAction::NewBedTrack),
    }
    Open("open", "e") {
        description: "Open one or more files as tracks. Quote paths that contain spaces.",
        examples: [":e reads.bam 'my peaks.bed'"],
        handler: Paths(TrackAction::OpenFiles),
    }
    Contigs("ls") {
        description: "Open the contig list.",
        handler: Simple(InputAction::OpenContigList),
    }
    ChangeReference("change-reference") {
        description: "Close all tracks and load a new reference. Save track changes first.",
        examples: [":change-reference hg19"],
        handler: Reference(|reference| SessionAction::ChangeReference { reference, force: false }),
    }
    ForceChangeReference("change-reference!") {
        description: "Close all tracks, discard unsaved changes, and load a new reference.",
        handler: Reference(|reference| SessionAction::ChangeReference { reference, force: true }),
    }
    Paired("paired") {
        ignore_case: true,
        description: "Show read pairs in all alignment tracks and clear their sorting and filters.",
        handler: Simple(TrackAction::SetAlignmentOption(vec![AlignmentDisplayOption::ViewAsPairs])),
    }
    Clear("clear") {
        ignore_case: true,
        description: "Restore the default display for all alignment tracks.",
        handler: Simple(TrackAction::SetAlignmentOption(vec![])),
    }
}

enum Handler {
    Simple(fn() -> Action),
    OptionalPath(fn(Option<String>) -> Action),
    OptionalSession(fn(Option<String>) -> Action),
    Paths(fn(Vec<String>) -> Action),
    Reference(fn(Reference) -> Action),
}

pub struct CommandSpec {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub ignore_case: bool,
    pub description: &'static str,
    pub examples: &'static [&'static str],
    handler: Handler,
}

impl CommandSpec {
    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.name).chain(self.aliases.iter().copied())
    }

    pub fn matches(&self, name: &str) -> bool {
        self.names().any(|candidate| {
            if self.ignore_case {
                candidate.eq_ignore_ascii_case(name)
            } else {
                candidate == name
            }
        })
    }

    pub fn syntax(&self) -> String {
        let arguments = match self.handler {
            Handler::Simple(_) => "",
            Handler::OptionalPath(_) => " [path]",
            Handler::OptionalSession(_) => " [name-or-path]",
            Handler::Paths(_) => " <path>…",
            Handler::Reference(_) => " <reference>",
        };
        format!(":{}{arguments}", self.name)
    }
}

pub fn parse(input: &str) -> Result<Vec<Action>, crate::Error> {
    let input = input.trim();
    let (name, arguments) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    let unknown = || crate::Error::UnknownCommand(input.to_owned());
    let spec = Command::ALL
        .iter()
        .map(|command| command.spec())
        .find(|spec| spec.matches(name))
        .ok_or_else(unknown)?;
    let optional = || {
        if input == name {
            Ok(None)
        } else if input[name.len()..].starts_with(' ') {
            Ok(Some(arguments.trim().to_owned()))
        } else {
            Err(unknown())
        }
    };
    let split = || {
        shlex::split(arguments).ok_or_else(|| crate::Error::UnmatchedQuote(arguments.to_owned()))
    };
    let action = match spec.handler {
        Handler::Simple(make) if input == name => make(),
        Handler::Simple(_) => return Err(unknown()),
        Handler::OptionalPath(make) => {
            make(optional()?.map(|path| expand_tilde(&path).into_owned()))
        }
        Handler::OptionalSession(make) => make(optional()?),
        Handler::Paths(make) => {
            let paths = split()?;
            if paths.is_empty() {
                return Err(crate::Error::MissingPaths {
                    command: name.to_owned(),
                });
            }
            make(
                paths
                    .iter()
                    .map(|path| expand_tilde(path).into_owned())
                    .collect(),
            )
        }
        Handler::Reference(make) => {
            let paths = split()?;
            let invalid = || crate::Error::InvalidReferenceArguments {
                command: name.to_owned(),
            };
            let [path] = paths.as_slice() else {
                return Err(invalid());
            };
            let reference = path.parse::<Reference>()?;
            if path.trim().is_empty() || !reference.needs_sequence() {
                return Err(invalid());
            }
            make(reference)
        }
    };
    Ok(vec![action])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("q", Some(vec![Action::Session(SessionAction::Quit)]))]
    #[case("q!", Some(vec![Action::Session(SessionAction::ForceQuit)]))]
    #[case("w", Some(vec![Action::Session(SessionAction::WriteTrack(None))]))]
    #[case("w /tmp/peaks.bed", Some(vec![Action::Session(SessionAction::WriteTrack(Some("/tmp/peaks.bed".to_string())))]))]
    #[case("wa", None)]
    #[case("wq", Some(vec![Action::Session(SessionAction::WriteAndQuit(None))]))]
    #[case("wqa", None)]
    #[case("xa", None)]
    #[case("ws", Some(vec![Action::Session(SessionAction::SaveSession(None))]))]
    #[case("ws session-name", Some(vec![Action::Session(SessionAction::SaveSession(Some("session-name".to_string())))]))]
    #[case("ws /tmp/test.toml", Some(vec![Action::Session(SessionAction::SaveSession(Some("/tmp/test.toml".to_string())))]))]
    #[case("wsq", Some(vec![Action::Session(SessionAction::SaveAndQuit(None))]))]
    #[case("wsq session-name", Some(vec![Action::Session(SessionAction::SaveAndQuit(Some("session-name".to_string())))]))]
    #[case("new", Some(vec![Action::Track(TrackAction::NewBedTrack)]))]
    #[case("paired", Some(vec![Action::Track(TrackAction::SetAlignmentOption(vec![AlignmentDisplayOption::ViewAsPairs]))]))]
    #[case("CLEAR", Some(vec![Action::Track(TrackAction::SetAlignmentOption(vec![]))]))]
    #[case("1234", None)]
    #[case("chr1:1000", None)]
    #[case("TP53", None)]
    #[case("sort base", None)]
    #[case("wfoo", None)]
    #[case("e a.bam", Some(vec![Action::Track(TrackAction::OpenFiles(vec!["a.bam".to_string()]))]))]
    #[case("open a.bam  b.vcf", Some(vec![Action::Track(TrackAction::OpenFiles(vec!["a.bam".to_string(), "b.vcf".to_string()]))]))]
    #[case("e 'my file.bed'", Some(vec![Action::Track(TrackAction::OpenFiles(vec!["my file.bed".to_string()]))]))]
    #[case(r"e my\ file.bed", Some(vec![Action::Track(TrackAction::OpenFiles(vec!["my file.bed".to_string()]))]))]
    #[case("e", None)]
    #[case("open", None)]
    #[case("e 'a.bam", None)]
    #[case("efoo", None)]
    #[case("opena.bam", None)]
    fn test_command_parse(#[case] input: &str, #[case] expected: Option<Vec<Action>>) {
        assert_eq!(parse(input).ok(), expected);
    }
}
