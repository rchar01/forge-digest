use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};
use notify_rust::{Notification, Urgency};

use crate::activity::{Activity, Kind};
use crate::config::GroupBy;

fn groups(items: &[Activity], by: GroupBy) -> BTreeMap<String, Vec<&Activity>> {
    let mut groups = BTreeMap::new();
    for item in items {
        let label = if by == GroupBy::Repository && !item.repository.is_empty() {
            format!("{} · {}", item.account, item.repository)
        } else {
            item.account.clone()
        };
        groups.entry(label).or_insert_with(Vec::new).push(item);
    }
    groups
}

fn describe(items: &[&Activity]) -> String {
    let mut parts = Vec::new();
    for (kind, singular, plural) in [
        (Kind::Mention, "mention", "mentions"),
        (Kind::Review, "review request", "review requests"),
        (Kind::Notification, "notification", "notifications"),
        (Kind::Issue, "new issue", "new issues"),
        (Kind::Merge, "merged", "merged"),
        (Kind::Commit, "branch commit", "branch commits"),
        (Kind::Release, "release", "releases"),
    ] {
        let count = items.iter().filter(|i| i.kind == kind).count();
        if count == 0 {
            continue;
        }
        let label = if count == 1 { singular } else { plural };
        let mut part = format!("{count} {label}");
        if kind == Kind::Merge {
            let mut ids = BTreeSet::new();
            let mut truncated = false;
            for item in items.iter().filter(|i| i.kind == Kind::Merge) {
                for id in &item.commits {
                    ids.insert((&item.repository, id));
                }
                truncated |= item.truncated;
            }
            let n = ids.len();
            let bound = if truncated { "+" } else { "" };
            if n == 0 && truncated {
                part.push_str(" (commit count unavailable)");
            } else {
                let noun = if n == 1 && !truncated {
                    "commit"
                } else {
                    "commits"
                };
                part.push_str(&format!(" ({n}{bound} {noun})"));
            }
        }
        parts.push(part);
    }
    parts.join(" · ")
}

pub fn summary(items: &[Activity], by: GroupBy) -> String {
    groups(items, by)
        .into_iter()
        .map(|(name, group)| format!("{name}\n{}", describe(&group)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn list(items: &[Activity], by: GroupBy) -> String {
    let mut lines = Vec::new();
    for (name, group) in groups(items, by) {
        lines.push(format!("{name} — {}", describe(&group)));
        for item in group {
            lines.push(format!(
                "  {}: {}\n    {}",
                item.kind.label(),
                item.title,
                item.url
            ));
        }
    }
    if lines.is_empty() {
        return "No unread activity.".into();
    }
    lines.join("\n")
}

fn popup_body(items: &[Activity], by: GroupBy) -> String {
    let groups = groups(items, by);
    let mut lines = Vec::new();
    for (label, group) in groups.iter().take(3) {
        let mut name: String = label.chars().take(60).collect();
        if name != *label {
            name.push('…');
        }
        // Desktop notification bodies may be interpreted as markup.
        lines.push(
            name.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;"),
        );
        lines.push(describe(group));
    }
    if groups.len() > 3 {
        lines.push(format!("… and {} more", groups.len() - 3));
    }
    lines.join("\n")
}

pub fn notify(items: &[Activity], by: GroupBy) -> Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    Notification::new()
        .appname("Forge Digest")
        .summary("Forge activity")
        .body(&popup_body(items, by))
        .urgency(Urgency::Normal)
        .show()
        .map_err(|_| {
            anyhow!("desktop notification failed; check the session bus or use --no-notify")
        })?;
    Ok(())
}

pub fn demo() -> Vec<Activity> {
    let merges = [(1, 1..=12), (2, 12..=20), (3, 21..=34)];
    let mut items: Vec<_> = merges
        .into_iter()
        .map(|(number, range)| Activity {
            account: "codeberg.org".into(),
            repository: "team/editor".into(),
            kind: Kind::Merge,
            id: number.to_string(),
            title: format!("Example pull request {number}"),
            url: format!("https://codeberg.org/team/editor/pulls/{number}"),
            commits: range.map(|n| format!("{n:040x}")).collect(),
            truncated: false,
        })
        .collect();
    items.push(Activity {
        account: "github.com".into(),
        repository: "team/docs".into(),
        kind: Kind::Review,
        id: "4".into(),
        title: "Update the setup guide".into(),
        url: "https://github.com/team/docs/pull/4".into(),
        commits: Vec::new(),
        truncated: false,
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_requests_count_each_commit_once_per_repository() {
        let mut items = demo();
        assert_eq!(
            summary(&items, GroupBy::Repository),
            "codeberg.org · team/editor\n3 merged (34 commits)\n\ngithub.com · team/docs\n1 review request"
        );
        items[0].truncated = true;
        items[0].repository = "fork/editor".into();
        assert!(summary(&items, GroupBy::Account).contains("3 merged (35+ commits)"));
    }

    #[test]
    fn popups_bound_groups_and_omit_remote_titles() {
        let mut items = demo();
        for (i, item) in items.iter_mut().enumerate() {
            item.repository = format!("<thing>/{i}");
        }
        let body = popup_body(&items, GroupBy::Repository);
        assert!(body.contains("&lt;thing&gt;"));
        assert!(!body.contains("Example pull request"));
        assert!(body.ends_with("… and 1 more"));
    }
}
