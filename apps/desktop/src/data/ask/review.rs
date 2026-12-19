//! What Ask is given of my own pending review, and the fixed questions the review's buttons ask.
//! My held comments are private until I send them, so they travel only as an attachment I can
//! read in the composer and remove, and only with a question I send.

use super::Attachment;

/// The most held comments one attachment carries, and the most characters of each.
pub const MAX_COMMENTS: usize = 40;
pub const MAX_CHARS: usize = 2_000;

/// What the hunk's "Explain this hunk" sends with the hunk attached.
pub const EXPLAIN_HUNK: &str = "Explain this hunk: what does the change do, and what should I check before approving it?";

/// What "Check my review" puts in the composer with my held comments attached.
pub const CHECK_REVIEW: &str = "Check my review. The attachment holds the comments I have drafted but not sent. For each one, tell me whether it is contradicted by another changed file, an existing test, or the author's reply in its thread. Then tell me whether the change has important behaviour that none of my comments cover. Give at most five findings, each citing the file and lines it rests on. If you find nothing, say \"nothing found\".";

/// One comment held in my review, as the agent reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The file it was left on; none for a comment on the whole request.
    pub path: Option<String>,
    /// Where in the file, as a path reads it: ":28" or ":12–18".
    pub line: Option<String>,
    /// The author of the thread it replies in, for a reply held in my review.
    pub reply_to: Option<String>,
    pub body: String,
}

impl Held {
    fn place(&self) -> String {
        match (&self.path, &self.line) {
            (Some(path), Some(line)) => format!("{path}{line}"),
            (Some(path), None) => path.clone(),
            _ => "On the whole request".to_string(),
        }
    }
}

/// The attachment of my held comments, or none when nothing is held. Comments past
/// `MAX_COMMENTS` are left out, and each is cut at `MAX_CHARS`; the text says so either way.
pub fn attachment(held: &[Held]) -> Option<Attachment> {
    if held.is_empty() {
        return None;
    }
    let plural = |n: usize| format!("{n} comment{}", if n == 1 { "" } else { "s" });
    let mut excerpt = format!(
        "These are the {} I have drafted in my pending review. They are private and not yet sent; the diff, the description and the threads of the request are in the conversation.\n",
        plural(held.len())
    );
    let mut cut = 0;
    for (n, comment) in held.iter().take(MAX_COMMENTS).enumerate() {
        let mut body = comment.body.trim().to_string();
        if body.chars().count() > MAX_CHARS {
            body = body.chars().take(MAX_CHARS).collect::<String>() + " …";
            cut += 1;
        }
        let reply = comment.reply_to.as_ref().map(|who| format!(" (a reply in @{who}'s thread)")).unwrap_or_default();
        excerpt += &format!("\n{}. {}{reply}\n    {}\n", n + 1, comment.place(), body.replace('\n', "\n    "));
    }
    if held.len() > MAX_COMMENTS {
        excerpt += &format!("\nNot attached: {} more held comments, past the first {MAX_COMMENTS}.\n", held.len() - MAX_COMMENTS);
    }
    if cut > 0 {
        excerpt += &format!("\n{} cut at {MAX_CHARS} characters.\n", plural(cut));
    }
    Some(Attachment { label: format!("Your review · {}", plural(held.len().min(MAX_COMMENTS))), excerpt })
}
