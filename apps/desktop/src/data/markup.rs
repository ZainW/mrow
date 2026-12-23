//! What descriptions and comments are written in: GitLab- and GitHub-flavoured markdown with
//! bits of HTML. This turns the HTML the markdown parser doesn't read into markdown (`<br>`,
//! `<b>`, `<li>`, `<img>`, `<a>`), drops comments and wrappers, and splits out `<details>`
//! sections, which get their own folding view. Code fences keep their text untouched.

/// A run of markdown, or a `<details>` section with its summary and body.
#[derive(Clone, Debug, PartialEq)]
pub enum Section {
    Markdown(String),
    Details { summary: String, open: bool, body: String },
}

// Anyone who can comment picks what these read, up to a megabyte of it. So nothing here looks for
// the same thing twice, however many tags there are that never close.

/// How many `<details>` fold inside one another. Each is drawn 22 points further in, so past this
/// there's no room for a word, and a few hundred overflow the stack they're drawn on.
pub const NESTED: usize = 32;

pub fn parse(source: &str) -> Vec<Section> {
    parse_inside(source, 0)
}

/// `parse`, for a body that's inside `depth` sections already. In the deepest, the words of
/// further ones stay and their tags go.
pub fn parse_inside(source: &str, depth: usize) -> Vec<Section> {
    let text = clean(source);
    sections(&if depth < NESTED { text } else { without_sections(&text) })
}

/// Where the next `needle` in `text` is, for a reader going front to back: what it finds, or that
/// there's nothing more, holds until the reader is past it.
struct Ahead<'a> {
    text: &'a str,
    needle: &'static str,
    at: usize,
}

impl<'a> Ahead<'a> {
    fn new(text: &'a str, needle: &'static str) -> Self {
        Ahead { text, needle, at: find_ci(text, needle).unwrap_or(text.len()) }
    }

    fn from(&mut self, from: usize) -> Option<usize> {
        if self.at < from {
            self.at = find_ci(&self.text[from..], self.needle).map_or(self.text.len(), |at| from + at);
        }
        (self.at < self.text.len()).then_some(self.at)
    }
}

/// `text` with a blank line in place of each tag of a `<details>` or its summary.
fn without_sections(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut ends = Ahead::new(text, ">");
    let mut from = 0;
    for (at, _) in text.match_indices('<') {
        let name = &text.as_bytes()[at + 1..];
        let name = name.strip_prefix(b"/").unwrap_or(name);
        let ours = name.get(..7).is_some_and(|name| name.eq_ignore_ascii_case(b"details") || name.eq_ignore_ascii_case(b"summary"));
        if at >= from
            && ours
            && let Some(end) = ends.from(at)
        {
            out.push_str(&text[from..at]);
            out.push_str("\n\n");
            from = end + 1;
        }
    }
    out + &text[from..]
}

/// Splits out top-level `<details>` elements, matching nested ones, and leaves the rest.
fn sections(text: &str) -> Vec<Section> {
    let mut out = Vec::new();
    let push = |s: &str, out: &mut Vec<Section>| {
        if !s.trim().is_empty() {
            out.push(Section::Markdown(s.to_string()));
        }
    };
    let (mut opens, mut closes) = (Ahead::new(text, "<details"), Ahead::new(text, "</details>"));
    let mut from = 0;
    while let Some(open) = opens.from(from) {
        let Some(tag_len) = text[open..].find('>') else { break };
        let tag_end = open + tag_len;
        push(&text[from..open], &mut out);
        let is_open = text[open + "<details".len()..tag_end].contains("open");
        let mut depth = 1;
        let mut cursor = tag_end + 1;
        let (mut body_end, mut after) = (text.len(), text.len());
        // An unclosed section runs to the end, as in a browser.
        while depth > 0 {
            let Some(close) = closes.from(cursor) else { break };
            if let Some(nested) = opens.from(cursor).filter(|nested| *nested < close) {
                depth += 1;
                cursor = nested + "<details".len();
            } else {
                depth -= 1;
                cursor = close + "</details>".len();
                if depth == 0 {
                    body_end = close;
                    after = cursor;
                }
            }
        }
        let mut body = &text[tag_end + 1..body_end];
        let mut summary = "Details".to_string();
        if let Some(start) = find_ci(body, "<summary") {
            if let Some(end) = body[start..].find('>').map(|e| e + start) {
                if let Some(close) = find_ci(&body[end..], "</summary>").map(|c| c + end) {
                    summary = body[end + 1..close].trim().to_string();
                    body = &body[close + "</summary>".len()..];
                }
            }
        }
        out.push(Section::Details { summary: html(&summary).trim().to_string(), open: is_open, body: body.to_string() });
        from = after;
    }
    push(&text[from..], &mut out);
    out
}

fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.len() > h.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Line endings, comments and HTML outside code fences.
pub fn clean(source: &str) -> String {
    let mut text = if source.contains("\r\n") { source.replace("\r\n", "\n") } else { source.to_string() };
    if !text.contains('<') {
        return text;
    }
    if text.contains(COMMENT) {
        text = without_comments(&text).0;
    }
    if !text.contains("```") && !text.contains("~~~") {
        return html(&text);
    }
    let mut output: Vec<String> = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in text.split('\n') {
        let trimmed = line.trim();
        if let Some(open) = fence {
            output.push(line.to_string());
            if trimmed.starts_with(open) {
                fence = None;
            }
        } else if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if !prose.is_empty() {
                output.push(html(&prose.join("\n")));
            }
            prose.clear();
            fence = Some(if trimmed.starts_with("```") { "```" } else { "~~~" });
            output.push(line.to_string());
        } else {
            prose.push(line);
        }
    }
    if !prose.is_empty() {
        output.push(html(&prose.join("\n")));
    }
    output.join("\n")
}

pub const COMMENT: &str = "<!--";

/// `text` with its comments taken out, up to one that never closes, and what that one says.
pub fn without_comments(text: &str) -> (String, Option<&str>) {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        // A comment taken out can bring the two halves of another's start together.
        if let Some(n) = (1..COMMENT.len()).find(|&n| out.ends_with(&COMMENT[..n]) && rest.starts_with(&COMMENT[n..])) {
            out.truncate(out.len() - n);
            rest = &rest[COMMENT.len() - n..];
        } else {
            let at = rest.find(COMMENT).unwrap_or(rest.len());
            out.push_str(&rest[..at]);
            if at == rest.len() {
                return (out, None);
            }
            rest = &rest[at + COMMENT.len()..];
        }
        // The end can share the start's dashes, as in `<!-->`.
        let end = if rest.starts_with('>') {
            1
        } else if rest.starts_with("->") {
            2
        } else if let Some(end) = rest.find("-->") {
            end + 3
        } else {
            return (out, Some(rest));
        };
        rest = &rest[end..];
    }
}

const TAGS: [&str; 17] = ["br", "strong", "b", "em", "i", "code", "li", "ul", "ol", "p", "div", "span", "blockquote", "sub", "sup", "picture", "source"];

/// One pass over the tags: inline ones become markdown, wrappers are dropped.
pub fn html(text: &str) -> String {
    if !text.contains('<') {
        return text.to_string();
    }
    let mut output = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut ends = Ahead::new(text, ">");
    let mut line = Line::default();
    let mut cursor = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let closing = bytes.get(i + 1) == Some(&b'/');
        let name_start = i + 1 + closing as usize;
        let mut name_end = name_start;
        while name_end < bytes.len() && bytes[name_end].is_ascii_alphanumeric() {
            name_end += 1;
        }
        let name = text[name_start..name_end].to_ascii_lowercase();
        // A word boundary after the name, then anything up to '>'.
        let boundary = matches!(bytes.get(name_end), Some(b'>' | b' ' | b'/' | b'\t' | b'\n'));
        let Some(close) = (boundary && TAGS.contains(&name.as_str())).then(|| ends.from(name_end)).flatten() else {
            i += 1;
            continue;
        };
        output.push_str(&text[cursor..i]);
        match name.as_str() {
            "br" => output.push_str(if line.is_table_row(text, i) { "\u{2028}" } else { "\n" }),
            "strong" | "b" => output.push_str("**"),
            "em" | "i" => output.push('_'),
            "code" => output.push('`'),
            "li" => {
                if !closing {
                    output.push_str("\n- ")
                }
            }
            "ul" | "ol" => output.push('\n'),
            _ => {}
        }
        i = close + 1;
        cursor = i;
    }
    output.push_str(&text[cursor..]);
    let output = markdown_for_images(&output);
    links(&output)
}

/// The line being read, from one `<br>` to the next: a long one can have many.
#[derive(Default)]
struct Line {
    read: usize,
    /// What it starts with, past its indent.
    first: Option<char>,
}

impl Line {
    /// A `<br>` in a table row breaks the line inside its cell rather than ending the row.
    fn is_table_row(&mut self, text: &str, at: usize) -> bool {
        let mut more = &text[self.read..at];
        self.read = at;
        if let Some(end) = more.rfind('\n') {
            more = &more[end + 1..];
            self.first = None;
        }
        self.first = self.first.or_else(|| more.trim_start().chars().next());
        self.first == Some('|')
    }
}

/// The value of `name="…"` in a tag.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find(name).map(|a| a + from) {
        let before_ok = at == 0 || !lower.as_bytes()[at - 1].is_ascii_alphanumeric();
        let rest = tag[at + name.len()..].trim_start();
        if before_ok {
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('"') {
                    return rest.find('"').map(|end| rest[..end].to_string());
                }
            }
        }
        from = at + name.len();
    }
    None
}

/// `<img src alt width height>` as `![alt](src){width=… height=…}`.
pub fn markdown_for_images(text: &str) -> String {
    if find_ci(text, "<img").is_none() {
        return text.to_string();
    }
    let mut out = String::new();
    let (mut tags, mut ends) = (Ahead::new(text, "<img"), Ahead::new(text, ">"));
    let mut from = 0;
    while let Some(start) = tags.from(from) {
        let after = text.as_bytes().get(start + 4);
        let Some(end) = ends.from(start).filter(|_| matches!(after, Some(b' ' | b'>' | b'/' | b'\n'))) else {
            out.push_str(&text[from..start + 4]);
            from = start + 4;
            continue;
        };
        out.push_str(&text[from..start]);
        let tag = &text[start..=end];
        if let Some(src) = attribute(tag, "src").filter(|s| !s.is_empty()) {
            let alt = attribute(tag, "alt").unwrap_or_default();
            let size: Vec<String> = ["width", "height"].iter().filter_map(|n| attribute(tag, n).map(|v| format!("{n}={v}"))).collect();
            out.push_str(&format!("![{alt}]({src})"));
            if !size.is_empty() {
                out.push_str(&format!("{{{}}}", size.join(" ")));
            }
        }
        from = end + 1;
    }
    out.push_str(&text[from..]);
    out
}

/// `<a href="url">text</a>` as `[text](url)`, when the text has no tags of its own.
fn links(text: &str) -> String {
    if find_ci(text, "</a>").is_none() {
        return text.to_string();
    }
    let mut out = String::new();
    let (mut tags, mut ends, mut closes) = (Ahead::new(text, "<a"), Ahead::new(text, ">"), Ahead::new(text, "</a>"));
    let mut from = 0;
    // Where the last tag that made no link ends. Any other `<a` before there ends there too, with
    // the same text after it, and makes none either.
    let mut tried = None;
    while let Some(start) = tags.from(from) {
        let ok = matches!(text.as_bytes().get(start + 2), Some(b' ' | b'\n'));
        if ok
            && let (Some(tag_end), Some(close)) = (ends.from(start), closes.from(start))
            && tag_end < close
            && tried != Some(tag_end)
        {
            let inner = &text[tag_end + 1..close];
            if !inner.contains('<')
                && let Some(href) = attribute(&text[start..=tag_end], "href")
            {
                out.push_str(&text[from..start]);
                out.push_str(&format!("[{}]({href})", inner.trim()));
                from = close + 4;
                continue;
            }
            tried = Some(tag_end);
        }
        out.push_str(&text[from..start + 2]);
        from = start + 2;
    }
    out.push_str(&text[from..]);
    out
}

/// Image sizes written as `{width=… height=…}` after an image, removed so the markdown parser
/// doesn't print them, and kept per source for the image's frame.
pub fn strip_sizes(text: &str) -> (String, Vec<(String, Option<f32>, Option<f32>)>) {
    if !text.contains("){") {
        return (text.to_string(), Vec::new());
    }
    let mut out = String::new();
    let mut sizes = Vec::new();
    let mut ends = Ahead::new(text, "}");
    let mut from = 0;
    while let Some(at) = text[from..].find("){").map(|at| from + at) {
        let Some(end) = ends.from(at) else { break };
        let attrs = &text[at + 2..end];
        if let Some(other) = not_a_size(attrs) {
            // The word that isn't a size is one for every `){` before it, too.
            let last = at + text[at..at + 2 + other].rfind("){").unwrap_or(0) + 2;
            out.push_str(&text[from..last]);
            from = last;
            continue;
        }
        let src = text[from..at].rfind("](").map(|s| text[from + s + 2..at].to_string()).unwrap_or_default();
        let value = |n: &str| attrs.split_whitespace().find_map(|a| a.strip_prefix(n)).and_then(|v| v.trim_end_matches("px").parse::<f32>().ok());
        sizes.push((src, value("width="), value("height=")));
        out.push_str(&text[from..=at]);
        from = end + 1;
    }
    out.push_str(&text[from..]);
    (out, sizes)
}

/// Where the first word of `attrs` that isn't a size starts.
fn not_a_size(attrs: &str) -> Option<usize> {
    let mut rest = attrs.trim_start();
    while rest.starts_with("width=") || rest.starts_with("height=") {
        rest = rest[rest.find(char::is_whitespace).unwrap_or(rest.len())..].trim_start();
    }
    (!rest.is_empty()).then(|| attrs.len() - rest.len())
}
