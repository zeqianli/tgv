use crate::message::{Action, InputAction, NavigationAction, SessionAction, TrackAction};
use gv_core::{
    message::{AlignmentDisplayOption, Movement, Zoom},
    reference::Reference,
    settings::expand_tilde,
};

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

macro_rules! commands {
    (@handler Simple: $action:expr) => { Handler::Simple(|| Action::from($action)) };
    (@handler $args:ident: $make:expr) => { Handler::$args(|arg| Action::from(($make)(arg))) };
    (@case) => { false };
    (@case $ignore_case:literal) => { $ignore_case };
    ($(
        $variant:ident($name:literal $(, $alias:literal)*) {
            $(ignore_case: $ignore_case:literal,)?
            description: $description:literal,
            $(examples: [$($example:literal),*],)?
            handler: $kind:ident($make:expr),
        }
    )*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Command {
            $($variant),*
        }

        impl Command {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            pub const fn spec(self) -> CommandSpec {
                match self {
                    $(Self::$variant => CommandSpec {
                        name: $name,
                        aliases: &[$($alias),*],
                        ignore_case: commands!(@case $($ignore_case)?),
                        description: $description,
                        examples: &[$($($example),*)?],
                        handler: commands!(@handler $kind: $make),
                    }),*
                }
            }
        }
    };
}

commands! {
    Quit("q") {
        description: "Quit if all changes have been saved.",
        handler: Simple(SessionAction::Quit),
    }
    ForceQuit("q!") {
        description: "Quit and discard unsaved track changes.",
        handler: Simple(SessionAction::ForceQuit),
    }
    Write("w") {
        description: "Write the focused BED track. Supply a path to name an untitled track or write a copy of a named track.",
        examples: [":w ./peaks.bed"],
        handler: OptionalPath(SessionAction::WriteTrack),
    }
    WriteAll("wa") {
        description: "Write all modified BED tracks. Skip untitled tracks and list their names.",
        handler: Simple(SessionAction::WriteAll),
    }
    WriteAndQuit("wq") {
        description: "Write the focused track as with `:w`, then quit if no changes remain unsaved.",
        handler: OptionalPath(SessionAction::WriteAndQuit),
    }
    WriteAllAndQuit("wqa", "xa") {
        description: "Write all modified tracks as with `:wa`, then quit if no changes remain unsaved.",
        handler: Simple(SessionAction::WriteAllAndQuit),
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
    Contigs("ls", "contigs") {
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
    Clear("clear", "default") {
        ignore_case: true,
        description: "Restore the default display for all alignment tracks.",
        handler: Simple(TrackAction::SetAlignmentOption(vec![])),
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

pub struct SearchSpec {
    pub form: SearchForm,
    pub syntax: &'static str,
    pub description: &'static str,
    pub example: &'static str,
}

macro_rules! search_forms {
    ($($form:ident($syntax:literal, $description:literal, $example:literal),)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum SearchForm { $($form),* }

        impl SearchForm {
            pub const ALL: &'static [SearchSpec] = &[$(SearchSpec {
                form: Self::$form,
                syntax: $syntax,
                description: $description,
                example: $example,
            }),*];
        }
    };
}

search_forms! {
    Position("<position>", "Go to a position on the current contig.", "1000"),
    ContigPosition("<contig>:<position>", "Go to a position on another contig.", "17:7572659"),
    Region("<start>-<end>", "Fit a region on the current contig.", "1000-2000"),
    ContigRegion("<contig>:<start>-<end>", "Fit a region on a named contig.", "chr1:1,000-2,000"),
    Gene("<gene>", "Go to a gene.", "KRAS"),
    Hgvs("<accession>:<expression>", "Find an HGVS expression using local annotation data.", "NM_004985.5:c.35G>A"),
}

pub fn parse_search(input: &str) -> Result<Vec<Action>, crate::Error> {
    SearchForm::parse(input).map(|(_, actions)| actions)
}

impl SearchForm {
    pub fn parse(input: &str) -> Result<(Self, Vec<Action>), crate::Error> {
        let input = input.trim();
        if let Some((accession, description)) = gv_core::hgvs::split(input) {
            return Ok((
                Self::Hgvs,
                vec![Action::Navigate(NavigationAction::Hgvs {
                    accession: accession.to_string(),
                    description: description.to_string(),
                })],
            ));
        }
        let invalid = || crate::Error::InvalidSearch(input.to_string());
        if input.is_empty() {
            return Err(invalid());
        }

        // Contig names may contain colons, such as HLA alleles, so the position follows the last one.
        let (contig, locus) = match input.rsplit_once(':') {
            Some((contig, locus)) => (Some(contig), locus),
            None => (None, input),
        };
        let target = match parse_locus(locus) {
            Some(target) => target,
            None if contig.is_none() => {
                return Ok((
                    Self::Gene,
                    vec![Action::Navigate(NavigationAction::Move(Movement::Gene(
                        input.to_string(),
                    )))],
                ));
            }
            None => return Err(invalid()),
        };
        let (position, bases) = match target {
            SearchLocus::Position(position) => (position, None),
            SearchLocus::Region { start, end } => {
                if start == 0 || start > end {
                    return Err(invalid());
                }
                (start + (end - start) / 2, Some(end - start + 1))
            }
        };
        let movement = match contig {
            Some(contig) => Movement::ContigNamePosition(contig.to_string(), position),
            None => Movement::Position(position),
        };
        let mut messages = vec![Action::Navigate(NavigationAction::Move(movement))];
        if let Some(bases) = bases {
            messages.push(Zoom::Fit { bases }.into());
        }
        let form = match (contig, bases) {
            (None, None) => Self::Position,
            (Some(_), None) => Self::ContigPosition,
            (None, Some(_)) => Self::Region,
            (Some(_), Some(_)) => Self::ContigRegion,
        };
        Ok((form, messages))
    }
}

enum SearchLocus {
    Position(u64),
    /// 1-based, inclusive.
    Region {
        start: u64,
        end: u64,
    },
}

fn parse_locus(locus: &str) -> Option<SearchLocus> {
    let number = |text: &str| text.trim().replace(',', "").parse::<u64>().ok();
    match locus.split_once('-') {
        Some((start, end)) => Some(SearchLocus::Region {
            start: number(start)?,
            end: number(end)?,
        }),
        None => number(locus).map(SearchLocus::Position),
    }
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
    #[case("wa", Some(vec![Action::Session(SessionAction::WriteAll)]))]
    #[case("wq", Some(vec![Action::Session(SessionAction::WriteAndQuit(None))]))]
    #[case("wqa", Some(vec![Action::Session(SessionAction::WriteAllAndQuit)]))]
    #[case("xa", Some(vec![Action::Session(SessionAction::WriteAllAndQuit)]))]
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

    #[rstest]
    #[case("1234", Some(vec![Movement::Position(1234).into()]))]
    #[case("1,234", Some(vec![Movement::Position(1234).into()]))]
    #[case("chr1:1000", Some(vec![Movement::ContigNamePosition("chr1".to_string(), 1000).into()]))]
    #[case("17:7572659", Some(vec![Movement::ContigNamePosition("17".to_string(), 7572659).into()]))]
    #[case("chr1:1,000-2,000", Some(vec![
        Movement::ContigNamePosition("chr1".to_string(), 1500).into(),
        Zoom::Fit { bases: 1001 }.into(),
    ]))]
    #[case("100-199", Some(vec![Movement::Position(149).into(), Zoom::Fit { bases: 100 }.into()]))]
    #[case("HLA-A*01:01:01:01:100", Some(vec![
        Movement::ContigNamePosition("HLA-A*01:01:01:01".to_string(), 100).into(),
    ]))]
    #[case("TP53", Some(vec![Movement::Gene("TP53".to_string()).into()]))]
    #[case("HLA-A", Some(vec![Movement::Gene("HLA-A".to_string()).into()]))]
    #[case("", None)]
    #[case("NM_004985.5:c.35G>A", Some(vec![Action::Navigate(NavigationAction::Hgvs {
        accession: "NM_004985.5".to_string(),
        description: "c.35G>A".to_string(),
    })]))]
    #[case(" KRAS:p.12 ", Some(vec![Action::Navigate(NavigationAction::Hgvs {
        accession: "KRAS".to_string(),
        description: "p.12".to_string(),
    })]))]
    #[case("chr1:invalid", None)]
    #[case("chr1:200-100", None)]
    #[case("chr1:0-100", None)]
    fn test_search_parse(#[case] input: &str, #[case] expected: Option<Vec<Action>>) {
        assert_eq!(parse_search(input).ok(), expected);
    }
}
