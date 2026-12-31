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
    // A thread can change from, for example, a review request to a mention.
    pub fn same_item(&self, other: &Self) -> bool {
        self.account == other.account
            && self.id == other.id
            && ((self.kind.is_inbox() && other.kind.is_inbox())
                || (self.kind == other.kind && self.repository == other.repository))
    }
}

/// Keep forge-supplied text on one line, including in terminal and menu output.
pub fn plain_text(input: &str) -> String {
    input
        .chars()
        .take(512)
        .map(|c| match c {
            '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect::<String>()
        .trim()
        .to_owned()
}
