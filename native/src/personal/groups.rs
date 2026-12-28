use super::{pattern, Movie, Source};
use regex::Regex;
use std::{path::Path, sync::OnceLock};

pub(super) fn folder(i: usize, src: &Source, m: &Movie) -> Option<(String, String)> {
    static EP: OnceLock<Regex> = OnceLock::new();
    if let Some(hit) = pattern(
        &EP,
        r"(?i)\b(?:s\d{1,2}\s*e\d{1,3}|folge\s*\d+|episode\s*\d+)\b",
    )
    .find(&m.title)
    {
        let name = m.title[..hit.start()].trim_end_matches([' ', '-', ':']);
        if !name.is_empty() {
            return Some((format!("{i}:serie:{}", name.to_lowercase()), name.into()));
        }
    }
    let root = match src {
        Source::Folder(p) => p.as_path(),
        Source::Drive(s) | Source::Mega(s) => Path::new(s),
    };
    let parent = Path::new(&m.path).parent()?;
    if parent == root || !parent.starts_with(root) {
        return None;
    }
    let title = parent.file_name()?.to_str()?.replace(['.', '_'], " ");
    Some((format!("{i}:dir:{}", parent.display()), title))
}
pub(super) fn order(title: &str) -> String {
    static NUM: OnceLock<Regex> = OnceLock::new();
    pattern(&NUM, r"[0-9]+")
        .replace_all(&title.to_lowercase(), |m: &regex::Captures| {
            format!("{:0>10}", &m[0])
        })
        .into_owned()
}
#[cfg(test)]
mod tests {
    use super::super::identify;
    use super::*;
    #[test]
    fn groups_without_moving_files() {
        let s = Source::Mega("/Movies".into());
        let f = |p| folder(0, &s, &identify(p, String::new(), 0));
        assert_eq!(
            f("/Movies/Example/Special.mp4"),
            f("/Movies/Example/Other.mp4")
        );
        assert!(f("/Movies/Film.mp4").is_none());
        assert_eq!(f("/Movies/Test.S01E02.mp4"), f("/Movies/Test.S02E10.mp4"));
        assert!(order("Teil 2") < order("Teil 10"));
    }
}
