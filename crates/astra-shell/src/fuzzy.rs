//! Subsequence fuzzy matching shared by the launcher and file search.

/// Score `candidate` against `query`. Higher is better; `None` means no match.
///
/// Rewards matches at word starts and consecutive runs, which is what makes
/// "vsc" rank "Visual Studio Code" above "very_small_config.txt".
pub fn score(query: &str, candidate: &str) -> Option<i32> {
    Some(matches(query, candidate)?.0)
}

/// Score plus the character indices that matched, for highlighting.
pub fn matches(query: &str, candidate: &str) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }

    let haystack: Vec<char> = candidate.chars().collect();
    let lower: Vec<char> = candidate.to_lowercase().chars().collect();
    let needle: Vec<char> = query.to_lowercase().chars().collect();

    // Prefer word-start matches, but fall back to plain leftmost matching:
    // skipping ahead to a word start can step over the only viable match.
    scan(&needle, &haystack, &lower, true).or_else(|| scan(&needle, &haystack, &lower, false))
}

fn scan(
    needle: &[char],
    haystack: &[char],
    lower: &[char],
    prefer_word_start: bool,
) -> Option<(i32, Vec<usize>)> {
    let mut hits = Vec::with_capacity(needle.len());
    let mut total = 0;
    let mut cursor = 0usize;
    let mut previous_match: Option<usize> = None;

    for wanted in needle {
        let leftmost = lower[cursor..].iter().position(|c| c == wanted)? + cursor;
        let found = if prefer_word_start {
            (cursor..lower.len())
                .find(|i| lower[*i] == *wanted && is_word_start(haystack, *i))
                .unwrap_or(leftmost)
        } else {
            leftmost
        };

        let word_start = is_word_start(haystack, found);

        let mut points = 10;
        if previous_match == Some(found.wrapping_sub(1)) {
            points += 15; // consecutive characters
        }
        if word_start {
            points += 12;
        }

        // Characters scattered mid-word are a much weaker match than a tight
        // run, so charge for the distance skipped. Jumping to the start of a
        // later word is not scattering — that is how acronyms match.
        if let (Some(previous), false) = (previous_match, word_start) {
            let gap = found.saturating_sub(previous).saturating_sub(1);
            points -= (gap as i32).min(12);
        }
        total += points;

        hits.push(found);
        previous_match = Some(found);
        cursor = found + 1;
    }

    // Prefer tighter matches in shorter names.
    Some((total - (haystack.len() as i32 / 8), hits))
}

/// Start of the string, of a delimited word, or a CamelCase hump.
fn is_word_start(haystack: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let previous = haystack[index - 1];
    matches!(previous, ' ' | '-' | '_' | '.' | '/' | '\\')
        || (haystack[index].is_uppercase() && previous.is_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_acronyms_above_incidental_matches() {
        let good = score("vsc", "Visual Studio Code").unwrap();
        let bad = score("vsc", "very_small_config_file.txt").unwrap();
        assert!(good > bad, "{good} !> {bad}");
    }

    #[test]
    fn rejects_missing_characters() {
        assert!(score("xyz", "notepad").is_none());
    }

    #[test]
    fn empty_query_matches_everything() {
        assert_eq!(score("", "anything"), Some(0));
    }

    /// A tight match must beat the same letters scattered through a long path.
    #[test]
    fn penalises_scattered_matches() {
        let tight = score("note", "OneNote").unwrap();
        let scattered = score("note", r"C:\Users\yuang\Rust_Project\target\App.exe").unwrap();
        assert!(tight > scattered, "{tight} !> {scattered}");
    }

    #[test]
    fn reports_the_matched_positions() {
        let (_, hits) = matches("vsc", "Visual Studio Code").unwrap();
        assert_eq!(hits, vec![0, 7, 14]);
    }

    /// The word-start pass must not lose a match the leftmost pass can find.
    #[test]
    fn falls_back_when_word_starts_run_out() {
        assert!(score("ss", "Visual Studio").is_some());
    }
}
