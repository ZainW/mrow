//! Find in a review (experimental): where a query is in the texts a tab draws, and which match
//! comes next. Matching is `rune_kit::search`'s, which folds case, width and the accents a query
//! leaves out, as a browser's find does.

use std::ops::Range;

use rune_kit::search::Fold;

/// The most matches kept. A query of one letter over a huge diff would otherwise mark every line;
/// past this the count reads "5,000+" and the search stops there.
pub const LIMIT: usize = 5_000;

/// One match: the text it's in, by its place among those searched, and its bytes there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub cell: usize,
    pub range: Range<usize>,
}

/// What a search found, in the order the texts were given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hits {
    pub hits: Vec<Hit>,
    /// There were more than `limit`: the rest were left unread.
    pub more: bool,
}

/// The matches of `query` in `cells`, at most `limit` of them. An empty query matches nothing.
pub fn hits<'a>(cells: impl IntoIterator<Item = &'a str>, query: &str, limit: usize) -> Hits {
    let mut found = Hits::default();
    if query.is_empty() {
        return found;
    }
    let fold = Fold::default();
    for (cell, text) in cells.into_iter().enumerate() {
        for range in fold.find(text, query) {
            if found.hits.len() == limit {
                found.more = true;
                return found;
            }
            found.hits.push(Hit { cell, range });
        }
    }
    found
}

/// The match after `current` among `total`, or before it: past either end it goes round to the
/// other, as every find does. With none current, forward starts at the first and back at the last.
pub fn step(current: Option<usize>, total: usize, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (current, forward) {
        (Some(at), true) => (at + 1) % total,
        (Some(at), false) => (at.min(total) + total - 1) % total,
        (None, true) => 0,
        (None, false) => total - 1,
    })
}

/// "3 of 17", "No matches", or nothing for an empty query: what the bar says beside the field.
/// `more` writes the total as "5,000+".
pub fn status(query_is_empty: bool, current: Option<usize>, total: usize, more: bool) -> String {
    if query_is_empty {
        return String::new();
    }
    if total == 0 {
        return "No matches".into();
    }
    format!("{} of {}{}", current.map_or(0, |i| i + 1).min(total), grouped(total), if more { "+" } else { "" })
}

/// A count with its thousands apart.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(cells: &[&str], query: &str) -> Vec<(usize, Range<usize>)> {
        hits(cells.iter().copied(), query, LIMIT).hits.into_iter().map(|h| (h.cell, h.range)).collect()
    }

    #[test]
    fn matches_ignore_case_and_keep_the_order_of_the_lines() {
        let lines = ["    cursor: Cursor,", "fn advance(&mut self) {", "", "    self.CURSOR.next()"];
        assert_eq!(found(&lines, "cursor"), vec![(0, 4..10), (0, 12..18), (3, 9..15)]);
        assert_eq!(found(&lines, "CuRsOr").len(), 3);
        assert!(found(&lines, "").is_empty(), "an empty query finds nothing");
        assert!(found(&lines, "ledger").is_empty());
    }

    #[test]
    fn matches_fold_accents_the_query_leaves_out_and_stay_on_char_boundaries() {
        let lines = ["// Łódź, café", "naïve"];
        assert_eq!(found(&lines, "lodz"), vec![(0, 3..10)]);
        assert_eq!(found(&lines, "cafe"), vec![(0, 12..17)]);
        assert_eq!(found(&lines, "naive"), vec![(1, 0..6)]);
        // With the accent written, only the accented text matches.
        assert!(found(&["cafe"], "café").is_empty());
        for (cell, range) in found(&lines, "o") {
            assert!(lines[cell].is_char_boundary(range.start) && lines[cell].is_char_boundary(range.end));
        }
    }

    #[test]
    fn a_search_stops_at_its_limit_and_says_there_were_more() {
        let lines = vec!["aaaa"; 10];
        let some = hits(lines.iter().copied(), "a", 7);
        assert_eq!(some.hits.len(), 7);
        assert!(some.more);
        assert_eq!(some.hits.last(), Some(&Hit { cell: 1, range: 2..3 }));
        let all = hits(lines.iter().copied(), "a", 40);
        assert_eq!(all.hits.len(), 40);
        assert!(!all.more, "exactly the limit is all of them");
    }

    #[test]
    fn stepping_wraps_at_both_ends() {
        assert_eq!(step(Some(0), 3, true), Some(1));
        assert_eq!(step(Some(2), 3, true), Some(0), "past the last is the first");
        assert_eq!(step(Some(0), 3, false), Some(2), "before the first is the last");
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(0), 1, true), Some(0));
        assert_eq!(step(Some(4), 0, true), None, "nothing to step through");
        assert_eq!(step(Some(9), 3, false), Some(2), "a match that went is stepped back from the end");
    }

    #[test]
    fn the_status_counts_from_one_and_says_when_nothing_matches() {
        assert_eq!(status(true, None, 0, false), "");
        assert_eq!(status(false, None, 0, false), "No matches");
        assert_eq!(status(false, Some(2), 17, false), "3 of 17");
        assert_eq!(status(false, Some(0), 5000, true), "1 of 5,000+");
        assert_eq!(status(false, None, 1234567, false), "0 of 1,234,567");
    }
}
