//! Where cards spend their time and what a delivered card costs. The board
//! records the time as cards are saved ([`track`]); this only adds it up.

use serde::Serialize;

use crate::board::{Column, Kind, Task};

/// Every stage, in the order a card goes through them.
const STAGES: [&str; 9] = [
    "backlog",
    "question",
    "ready",
    "running",
    "needs_dev",
    "failed",
    "review",
    "pull_request",
    "ready_for_qa",
];

/// The stage a card is in: its column, except that a card waiting for an
/// answer is in `question`, and one whose pull request is open is in
/// `pull_request`. `None` once it is done.
pub fn stage(t: &Task) -> Option<&'static str> {
    Some(match t.column {
        Column::Done => return None,
        _ if t.questions.is_some() => "question",
        Column::Review if t.pr_url.is_some() => "pull_request",
        Column::Backlog => "backlog",
        Column::Ready => "ready",
        Column::Running => "running",
        Column::Review => "review",
        Column::ReadyForQa => "ready_for_qa",
        Column::NeedsDev => "needs_dev",
        Column::Failed => "failed",
    })
}

/// Closes the stage the card left, if it changed, and starts the new one. A
/// card saved for the first time by a version that tracks time starts at `now`.
pub fn track(t: &mut Task, now: u64) {
    let current = stage(t);
    if t.stage.as_deref() == current {
        return;
    }
    if let (Some(left), Some(at)) = (t.stage.take(), t.stage_at) {
        *t.stage_ms.entry(left).or_default() += now.saturating_sub(at);
    }
    t.stage = current.map(str::to_string);
    t.stage_at = current.map(|_| now);
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageTime {
    pub stage: &'static str,
    /// Cards that went through it.
    pub cards: usize,
    pub mean_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Flow {
    /// Cards that reached Done, merged here or through a pull request.
    pub delivered: usize,
    /// Every card's cost, failed ones included, over the delivered ones.
    pub cost_per_delivered: Option<f64>,
    pub stages: Vec<StageTime>,
    /// The stage with the highest mean, not counting Backlog, where a card
    /// waits by choice.
    pub slowest: Option<&'static str>,
}

/// Adds up `tasks`, counting the stage each open card is still in up to `now`.
pub fn flow(tasks: &[Task], now: u64) -> Flow {
    let cards: Vec<&Task> = tasks.iter().filter(|t| t.kind != Kind::Epic).collect();
    let delivered = cards.iter().filter(|t| t.column == Column::Done).count();
    let spent: f64 = cards.iter().map(|t| t.cost_usd).sum();
    let stages: Vec<StageTime> = STAGES
        .into_iter()
        .filter_map(|stage| {
            let times: Vec<u64> = cards
                .iter()
                .filter_map(|t| time_in(t, stage, now))
                .collect();
            (!times.is_empty()).then(|| StageTime {
                stage,
                cards: times.len(),
                mean_ms: times.iter().sum::<u64>() / times.len() as u64,
            })
        })
        .collect();
    let slowest = stages
        .iter()
        .filter(|s| s.stage != "backlog" && s.mean_ms > 0)
        .max_by_key(|s| s.mean_ms)
        .map(|s| s.stage);
    Flow {
        delivered,
        cost_per_delivered: (delivered > 0).then(|| spent / delivered as f64),
        stages,
        slowest,
    }
}

fn time_in(t: &Task, stage: &str, now: u64) -> Option<u64> {
    let closed = t.stage_ms.get(stage).copied();
    let open =
        (t.stage.as_deref() == Some(stage)).then(|| now.saturating_sub(t.stage_at.unwrap_or(now)));
    match (closed, open) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(column: Column, cost: f64) -> Task {
        let mut t = Task::new("p", "t", "", column, 1.0);
        t.cost_usd = cost;
        t
    }

    #[test]
    fn time_is_added_up_per_stage_and_stops_at_done() {
        let mut t = card(Column::Ready, 0.0);
        track(&mut t, 100);
        t.column = Column::Running;
        track(&mut t, 150);
        track(&mut t, 180); // saved again in the same stage
        t.column = Column::Review;
        track(&mut t, 250);
        t.column = Column::Running; // sent back
        track(&mut t, 300);
        t.column = Column::Review;
        t.pr_url = Some("https://github.com/o/r/pull/1".into());
        track(&mut t, 340);
        t.column = Column::Done;
        track(&mut t, 1340);
        assert_eq!(t.stage_ms["ready"], 50);
        assert_eq!(t.stage_ms["running"], 140);
        assert_eq!(t.stage_ms["review"], 50);
        assert_eq!(t.stage_ms["pull_request"], 1000);
        assert_eq!((t.stage, t.stage_at), (None, None));
    }

    #[test]
    fn a_card_waiting_for_an_answer_is_in_question() {
        let mut t = card(Column::Backlog, 0.0);
        t.questions = Some(Vec::new());
        assert_eq!(stage(&t), Some("question"));
    }

    #[test]
    fn a_failed_card_raises_the_cost_of_the_delivered_ones() {
        let done = card(Column::Done, 0.5);
        let failed = card(Column::Failed, 1.5);
        assert_eq!(flow(&[done, failed], 0).cost_per_delivered, Some(2.0));
        let none = flow(&[card(Column::Failed, 1.0)], 0);
        assert_eq!((none.delivered, none.cost_per_delivered), (0, None));
    }

    #[test]
    fn the_open_stage_counts_and_backlog_is_never_the_slowest() {
        let mut idle = card(Column::Backlog, 0.0);
        track(&mut idle, 0);
        let mut waiting = card(Column::Review, 0.0);
        track(&mut waiting, 600);
        let mut running = card(Column::Running, 0.0);
        track(&mut running, 900);
        let f = flow(&[idle, waiting, running], 1000);
        assert_eq!(f.slowest, Some("review"));
        let means: Vec<_> = f.stages.iter().map(|s| (s.stage, s.mean_ms)).collect();
        assert_eq!(
            means,
            [("backlog", 1000), ("running", 100), ("review", 400)]
        );
    }
}
