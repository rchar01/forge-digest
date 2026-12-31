use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Notification,
    Mention,
    Review,
    Issue,
    Merge,
    Release,
    Tag,
    Commit,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Notification => "Notification",
            Self::Mention => "Mention",
            Self::Review => "Review request",
            Self::Issue => "New issue",
            Self::Merge => "Merged",
            Self::Release => "Release",
            Self::Tag => "Tag",
            Self::Commit => "Commit",
        }
    }

    pub fn is_inbox(self) -> bool {
        matches!(self, Self::Notification | Self::Mention | Self::Review)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Activity {
    pub account: String,
    pub repository: String,
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commits: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

impl Activity {
    pub fn replaces(&self, old: &Self) -> bool {
        if self.account != old.account || self.id != old.id {
            return false;
        }
        // A thread can change reason or move between repositories. A
        // published release supersedes its previously announced Git tag.
        (self.kind.is_inbox() && old.kind.is_inbox())
            || (self.repository == old.repository
                && (self.kind == old.kind || (self.kind == Kind::Release && old.kind == Kind::Tag)))
    }
}

pub fn unsafe_text_char(c: char) -> bool {
    // Include Unicode line separators and bidirectional formatting controls.
    c.is_control()
        || matches!(
            c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Keep forge-supplied text on one line, including in terminal and menu output.
pub fn plain_text(input: &str) -> String {
    input
        .chars()
        .take(512)
        .map(|c| if unsafe_text_char(c) { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_owned()
}
