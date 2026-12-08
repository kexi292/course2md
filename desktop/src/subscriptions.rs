//! Followed channels: once a day, while the app is open, list a channel's videos
//! and queue only those that were not there before. Records live in the workspace
//! with the tasks, so a restored workspace keeps both together.

use crate::{ConversionOptions, workspace::Draft};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// How long after a check the next one becomes due.
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// A channel listing under YouTube's request pacing takes close to a minute, so
/// the workbench's 45-second preview deadline is too short here.
pub const CHECK_TIMEOUT_SECS: u64 = 180;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Subscription {
    pub id: String,
    /// The channel or playlist link as the user entered it.
    pub input: String,
    pub name: String,
    pub library_id: String,
    pub folder: Option<u64>,
    /// Captured when the user subscribed; later default changes do not rewrite it.
    pub options: ConversionOptions,
    /// Every video identity already listed or queued for this channel.
    #[serde(default)]
    pub seen: BTreeSet<String>,
    pub created: u64,
    #[serde(default)]
    pub last_checked: Option<u64>,
    /// The most recent check's failure; cleared by the next successful check.
    #[serde(default)]
    pub last_error: Option<String>,
    /// Videos queued by the most recent successful check.
    #[serde(default)]
    pub last_added: usize,
}

impl Subscription {
    pub fn new(draft: &Draft, name: String, folder: Option<u64>, seen: BTreeSet<String>) -> Self {
        Self {
            id: crate::workspace::new_id("subscription"),
            input: draft.input.trim().to_owned(),
            name,
            library_id: draft.library_id.clone(),
            folder,
            options: draft.options.clone(),
            seen,
            created: crate::workspace::now(),
            last_checked: None,
            last_error: None,
            last_added: 0,
        }
    }

    /// A never-checked subscription waits a full interval: subscribing already
    /// recorded every video the channel listed at that moment.
    pub fn due(&self, now: u64) -> bool {
        now >= self.last_checked.unwrap_or(self.created) + CHECK_INTERVAL_SECS
    }

    /// Candidates the channel lists now but did not list before, in listing order.
    /// Candidates without a confirmed identity cannot be deduplicated and are skipped.
    pub fn new_candidates(
        &self,
        candidates: &[crate::source::SourceCandidate],
    ) -> Vec<crate::source::SourceCandidate> {
        let mut found = BTreeSet::new();
        candidates
            .iter()
            .filter(|candidate| {
                course2md::fetch::candidate_identity(candidate)
                    .is_some_and(|id| !self.seen.contains(&id) && found.insert(id))
            })
            .cloned()
            .collect()
    }

    /// One sentence describing the last check, shared by Settings and the workbench.
    pub fn status_text(&self, checking: bool) -> String {
        if checking {
            return "正在检查…".into();
        }
        match (self.last_checked, &self.last_error) {
            (None, _) => "尚未检查；订阅时已有的视频都视为已处理".into(),
            (Some(at), Some(_)) => format!("{} 检查失败，明天会再试", checked_at(at)),
            (Some(at), None) if self.last_added > 0 => {
                format!("{} 检查，新加入 {} 个视频", checked_at(at), self.last_added)
            }
            (Some(at), None) => format!("{} 检查，没有新视频", checked_at(at)),
        }
    }
}

fn checked_at(seconds: u64) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|at| {
            at.with_timezone(&chrono::Local)
                .format("%m月%d日 %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn identities(candidates: &[crate::source::SourceCandidate]) -> BTreeSet<String> {
    candidates
        .iter()
        .filter_map(course2md::fetch::candidate_identity)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceCandidate;

    fn video(id: &str) -> SourceCandidate {
        SourceCandidate {
            input: format!("https://www.youtube.com/watch?v={id}"),
            title: id.into(),
            identity: Some(format!("online:youtube:11:{id}")),
            duration: None,
            thumbnail: None,
        }
    }

    fn subscription(seen: &[SourceCandidate]) -> Subscription {
        let draft = Draft::new(true, "library".into(), ConversionOptions::default());
        Subscription::new(&draft, "频道".into(), Some(3), identities(seen))
    }

    #[test]
    fn only_videos_missing_from_the_subscribed_listing_are_new() {
        let old = [video("aaaaaaaaaaa"), video("bbbbbbbbbbb")];
        let sub = subscription(&old);
        let mut unconfirmed = video("ccccccccccc");
        unconfirmed.identity = None;
        unconfirmed.input = "https://example.invalid/unknown".into();
        let listed = [
            video("ddddddddddd"),
            old[0].clone(),
            video("ddddddddddd"),
            unconfirmed,
            old[1].clone(),
        ];
        let titles: Vec<_> = sub
            .new_candidates(&listed)
            .into_iter()
            .map(|c| c.title)
            .collect();
        assert_eq!(titles, ["ddddddddddd"]);
    }

    #[test]
    fn checks_are_due_a_day_after_subscribing_or_the_last_check() {
        let mut sub = subscription(&[]);
        assert!(!sub.due(sub.created));
        assert!(sub.due(sub.created + CHECK_INTERVAL_SECS));
        sub.last_checked = Some(sub.created + CHECK_INTERVAL_SECS);
        assert!(!sub.due(sub.created + CHECK_INTERVAL_SECS + 60));
        assert!(sub.due(sub.created + 2 * CHECK_INTERVAL_SECS));
    }

    #[test]
    fn status_sentences_describe_the_last_check() {
        let mut sub = subscription(&[]);
        assert_eq!(
            sub.status_text(false),
            "尚未检查；订阅时已有的视频都视为已处理"
        );
        assert_eq!(sub.status_text(true), "正在检查…");
        sub.last_checked = Some(1_700_000_000);
        assert!(sub.status_text(false).contains("没有新视频"));
        sub.last_added = 2;
        assert!(sub.status_text(false).contains("新加入 2 个视频"));
        sub.last_error = Some("网络错误".into());
        assert!(sub.status_text(false).contains("检查失败"));
    }

    #[test]
    fn old_workspaces_without_subscriptions_still_load() {
        let sub = subscription(&[video("aaaaaaaaaaa")]);
        let mut value = serde_json::to_value(&sub).unwrap();
        for field in ["seen", "last_checked", "last_error", "last_added"] {
            value.as_object_mut().unwrap().remove(field);
        }
        let restored: Subscription = serde_json::from_value(value).unwrap();
        assert!(restored.seen.is_empty() && restored.last_checked.is_none());
    }
}
