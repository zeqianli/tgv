use crate::input_macros::search_forms;
use crate::message::{Action, NavigationAction};
use gv_core::message::{Movement, Zoom};

search_forms! {
    Position("<position>", "Go to a position on the current contig.", "1000"),
    ContigPosition("<contig>:<position>", "Go to a position on another contig.", "17:7572659"),
    Region("<start>-<end>", "Fit a region on the current contig.", "1000-2000"),
    ContigRegion("<contig>:<start>-<end>", "Fit a region on a named contig.", "chr1:1,000-2,000"),
    Gene("<gene>", "Go to a gene.", "KRAS"),
    Hgvs("<accession>:<expression>", "Find an HGVS expression using local annotation data.", "NM_004985.5:c.35G>A"),
}

pub struct SearchSpec {
    pub form: SearchForm,
    pub syntax: &'static str,
    pub description: &'static str,
    pub example: &'static str,
}

pub fn parse(input: &str) -> Result<Vec<Action>, crate::Error> {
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
        assert_eq!(parse(input).ok(), expected);
    }
}
