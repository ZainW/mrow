use std::ops::Range;

/// An added line read as an edit of the removed one in its place. Only its spacing changed when
/// both are empty.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub inserted: Vec<Range<usize>>,
    /// Where the added line's text is cut, and the words of the removed line that go there:
    /// before what replaced them.
    pub cuts: Vec<(usize, Range<usize>)>,
}

/// `None` when the two share too little, or a removed word has no place in the new text.
pub fn edit(old: &str, new: &str) -> Option<Edit> {
    let (removed, inserted) = changed_ranges(old, new)?;
    place(old, new, &removed, &inserted)
}

/// As [`edit`], of two texts whose `changed_ranges` are known.
pub fn place(old: &str, new: &str, removed: &[Range<usize>], inserted: &[Range<usize>]) -> Option<Edit> {
    let blank = |text: &str, r: &Range<usize>| text[r.clone()].trim().is_empty();
    if removed.iter().all(|r| blank(old, r)) && inserted.iter().all(|r| blank(new, r)) {
        return Some(Edit { inserted: Vec::new(), cuts: Vec::new() });
    }
    let mut cuts = Vec::new();
    let mut last = 0;
    let mut gone = 0;
    for r in removed {
        let kept = r.start - gone;
        gone += r.len();
        if blank(old, r) {
            continue;
        }
        let mut added = 0;
        for i in inserted {
            if kept <= i.start - added {
                break;
            }
            added += i.len();
        }
        let at = (kept + added).min(new.len());
        if at < last || !new.is_char_boundary(at) {
            return None;
        }
        last = at;
        cuts.push((at, r.clone()));
    }
    Some(Edit { inserted: inserted.to_vec(), cuts })
}

impl Edit {
    /// The words of the removed line `old` that are struck, each as it's drawn.
    pub fn struck(&self, old: &str) -> Vec<String> {
        self.cuts.iter().map(|(_, r)| old[r.clone()].replace('\t', "    ")).collect()
    }
}

struct Word<'a> {
    text: &'a [u8],
    start: usize,
}

fn words(text: &str) -> Vec<Word<'_>> {
    fn kind(u: u8) -> u8 {
        match u {
            b' ' | b'\t' => 1,
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'_' => 2,
            128.. => 2,
            _ => 0,
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let k = kind(bytes[index]);
        let mut end = index + 1;
        if k != 0 {
            while end < bytes.len() && kind(bytes[end]) == k {
                end += 1;
            }
        }
        out.push(Word { text: &bytes[index..end], start: index });
        index = end;
    }
    out
}

pub fn changed_ranges(a: &str, b: &str) -> Option<(Vec<Range<usize>>, Vec<Range<usize>>)> {
    if a == b || a.is_empty() || b.is_empty() || a.len() > 1000 || b.len() > 1000 {
        return None;
    }
    let wa = words(a);
    let wb = words(b);
    let mut head = 0;
    while head < wa.len() && head < wb.len() && wa[head].text == wb[head].text {
        head += 1;
    }
    let mut tail = 0;
    while tail < wa.len() - head && tail < wb.len() - head && wa[wa.len() - 1 - tail].text == wb[wb.len() - 1 - tail].text {
        tail += 1;
    }
    let mid_a = &wa[head..wa.len() - tail];
    let mid_b = &wb[head..wb.len() - tail];
    let mut keep_a = vec![false; mid_a.len()];
    let mut keep_b = vec![false; mid_b.len()];
    let (n, m) = (mid_a.len(), mid_b.len());
    let mut pairs = Vec::new();
    if n > 0 && m > 0 && n * m <= 40_000 {
        let mut table = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i * (m + 1) + j] = if mid_a[i].text == mid_b[j].text {
                    table[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    table[(i + 1) * (m + 1) + j].max(table[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if mid_a[i].text == mid_b[j].text {
                keep_a[i] = true;
                keep_b[j] = true;
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if table[(i + 1) * (m + 1) + j] >= table[i * (m + 1) + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    let changed = |keep: &[bool], i: usize| i > 0 && i + 1 < keep.len() && !keep[i - 1] && !keep[i + 1];
    let joins: Vec<_> = pairs.into_iter().filter(|&(i, j)| mid_a[i].text == b" " && changed(&keep_a, i) && changed(&keep_b, j)).collect();
    for (i, j) in joins {
        keep_a[i] = false;
        keep_b[j] = false;
    }
    let ranges_a = merge(mid_a, &keep_a);
    let ranges_b = merge(mid_b, &keep_b);
    let kept_a = a.len() - ranges_a.iter().map(|r| r.len()).sum::<usize>();
    let kept_b = b.len() - ranges_b.iter().map(|r| r.len()).sum::<usize>();
    if (kept_a.min(kept_b) as f64) < (a.len().min(b.len()) as f64) * 0.4 {
        return None;
    }
    let spoken = |word: &&Word<'_>| !word.text.iter().all(u8::is_ascii_whitespace);
    let kept_mid = mid_a.iter().zip(&keep_a).filter(|(_, kept)| **kept).map(|(word, _)| word);
    let kept = wa[..head].iter().chain(&wa[wa.len() - tail..]).chain(kept_mid).filter(spoken).count();
    if kept * 2 < wa.iter().filter(spoken).count().min(wb.iter().filter(spoken).count()) {
        return None;
    }
    Some((ranges_a, ranges_b))
}

fn merge(words: &[Word<'_>], keep: &[bool]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (word, _) in words.iter().zip(keep).filter(|(_, kept)| !**kept) {
        let range = word.start..word.start + word.text.len();
        match ranges.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => ranges.push(range),
        }
    }
    ranges
}
