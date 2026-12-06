//! Tasks, priorities and statuses.

use serde::{Deserialize, Serialize};

keyed_enum! {
    /// How important a task is. Ordered Low < Medium < High.
    #[derive(
        Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
    )]
    pub enum Priority {
        #[default]
        Low = "low",
        Medium = "medium",
        High = "high",
    }
}

impl Priority {
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
}

keyed_enum! {
    /// Where a task is in its lifecycle. Any status can change to any other.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    pub enum Status {
        #[default]
        New = "new",
        Pending = "pending",
        InProgress = "in_progress",
        Complete = "complete",
    }
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Pending => "Pending",
            Self::InProgress => "In Progress",
            Self::Complete => "Complete",
        }
    }

    /// The demo's CSS class suffix (`task-status-<suffix>`).
    pub fn css(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Pending => "pending",
            Self::InProgress => "inprogress",
            Self::Complete => "complete",
        }
    }
}

/// A task as shown in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    /// The permanent task number, shown as `#id`.
    pub id: i64,
    pub name: String,
    pub priority: Priority,
    pub status: Status,
    /// A calendar day, `YYYY-MM-DD`.
    pub due_date: Option<String>,
    /// Not Complete and due before today. Worked out when loaded, never stored.
    pub overdue: bool,
    /// Ordered by username.
    pub assignees: Vec<crate::shared::Member>,
    /// How many artifacts are attached.
    pub artifact_count: usize,
}

/// A task with everything the detail panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDetail {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub priority: Priority,
    pub status: Status,
    /// A calendar day, `YYYY-MM-DD`.
    pub due_date: Option<String>,
    /// Not Complete and due before today. Worked out when loaded, never stored.
    pub overdue: bool,
    /// Ordered by username.
    pub assignees: Vec<crate::shared::Member>,
    pub creator: crate::shared::Member,
    /// UTC timestamp, `YYYY-MM-DDTHH:MM:SSZ`.
    pub created_at: String,
    /// How many artifacts are attached.
    pub artifact_count: usize,
}

/// What a member fills in when creating or editing a task. New tasks default to
/// New, Low priority and no due date.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskInput {
    pub name: String,
    pub description: String,
    pub priority: Priority,
    pub status: Status,
    /// A calendar day, `YYYY-MM-DD`; `None` (or empty) for no due date.
    pub due_date: Option<String>,
    /// Members responsible for the task; duplicates are ignored.
    #[serde(default)]
    pub assignee_ids: Vec<i64>,
}

impl From<&TaskDetail> for TaskInput {
    fn from(task: &TaskDetail) -> Self {
        Self {
            name: task.name.clone(),
            description: task.description.clone(),
            priority: task.priority,
            status: task.status,
            due_date: task.due_date.clone(),
            assignee_ids: task.assignees.iter().map(|m| m.id).collect(),
        }
    }
}

/// Overdue: not Complete and due before `today` (all days are `YYYY-MM-DD`, which
/// compare correctly as text). A task due today is not overdue yet.
pub fn is_overdue(due_date: Option<&str>, status: Status, today: &str) -> bool {
    status != Status::Complete && due_date.is_some_and(|due| due < today)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `2025-07-08` as the demo shows dates: `8 Jul 2025`. Anything else is returned as is.
pub fn format_day(day: &str) -> String {
    let mut parts = day.splitn(3, '-');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return day.to_string();
    };
    match (m.parse::<usize>(), d.parse::<u32>()) {
        (Ok(m @ 1..=12), Ok(d @ 1..=31)) if y.len() == 4 => format!("{d} {} {y}", MONTHS[m - 1]),
        _ => day.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_values_round_trip() {
        for p in Priority::ALL {
            assert_eq!(Priority::parse(p.as_str()), Some(p));
        }
        for s in Status::ALL {
            assert_eq!(Status::parse(s.as_str()), Some(s));
        }
        assert_eq!(Status::parse("done"), None);
    }

    #[test]
    fn overdue_means_past_due_and_not_complete() {
        let today = "2026-03-10";
        assert!(is_overdue(Some("2026-03-09"), Status::New, today));
        assert!(is_overdue(Some("2025-12-31"), Status::InProgress, today));
        assert!(is_overdue(Some("2026-03-09"), Status::Pending, today));
        assert!(!is_overdue(Some("2026-03-09"), Status::Complete, today));
        assert!(!is_overdue(Some("2026-03-10"), Status::New, today));
        assert!(!is_overdue(Some("2026-03-11"), Status::New, today));
        assert!(!is_overdue(None, Status::New, today));
    }

    #[test]
    fn days_use_the_demo_format() {
        assert_eq!(format_day("2025-07-08"), "8 Jul 2025");
        assert_eq!(format_day("2025-12-31"), "31 Dec 2025");
        assert_eq!(format_day("garbage"), "garbage");
    }
}

// ---------- Filters and sort (kept in the page address) ----------

/// How the list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortBy {
    /// Newest first.
    #[default]
    Created,
    /// Earliest due date first; tasks without one last.
    DueDate,
    /// High first.
    Priority,
}

impl SortBy {
    pub const ALL: [SortBy; 3] = [SortBy::Created, SortBy::DueDate, SortBy::Priority];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::DueDate => "due",
            Self::Priority => "priority",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == value)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "Newest first",
            Self::DueDate => "Due date",
            Self::Priority => "Priority",
        }
    }
}

/// Whose tasks to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssigneeFilter {
    /// The signed-in member.
    Me,
    Member(i64),
}

impl AssigneeFilter {
    pub fn as_param(self) -> String {
        match self {
            Self::Me => "me".to_string(),
            Self::Member(id) => id.to_string(),
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "me" => Some(Self::Me),
            id => id.parse().ok().filter(|id: &i64| *id > 0).map(Self::Member),
        }
    }
}

/// The list's filters and sort. In the address as `?status=new,in_progress&assignee=me&sort=due`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskQuery {
    /// Show only these statuses; empty means all.
    pub statuses: Vec<Status>,
    pub assignee: Option<AssigneeFilter>,
    pub sort: SortBy,
}

impl TaskQuery {
    /// Read from query parameters; unknown values are ignored.
    pub fn from_params(get: impl Fn(&str) -> Option<String>) -> Self {
        let mut statuses: Vec<Status> = get("status")
            .unwrap_or_default()
            .split(',')
            .filter_map(Status::parse)
            .collect();
        statuses.sort_by_key(|s| Status::ALL.iter().position(|x| x == s));
        statuses.dedup();
        Self {
            statuses,
            assignee: get("assignee").as_deref().and_then(AssigneeFilter::parse),
            sort: get("sort")
                .as_deref()
                .and_then(SortBy::parse)
                .unwrap_or_default(),
        }
    }

    /// The query string (without `?`); empty for the default view.
    pub fn to_query_string(&self) -> String {
        let mut parts = Vec::new();
        if !self.statuses.is_empty() {
            let list: Vec<&str> = self.statuses.iter().map(|s| s.as_str()).collect();
            parts.push(format!("status={}", list.join(",")));
        }
        if let Some(assignee) = self.assignee {
            parts.push(format!("assignee={}", assignee.as_param()));
        }
        if self.sort != SortBy::Created {
            parts.push(format!("sort={}", self.sort.as_str()));
        }
        parts.join("&")
    }

    /// True if any filter (not just a sort) narrows the list.
    pub fn is_filtered(&self) -> bool {
        !self.statuses.is_empty() || self.assignee.is_some()
    }

    pub fn toggle_status(&mut self, status: Status) {
        if let Some(pos) = self.statuses.iter().position(|s| *s == status) {
            self.statuses.remove(pos);
        } else {
            self.statuses.push(status);
            self.statuses
                .sort_by_key(|s| Status::ALL.iter().position(|x| x == s));
        }
    }
}

#[cfg(test)]
mod query_tests {
    use super::*;

    fn params<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn the_default_view_has_an_empty_query() {
        let query = TaskQuery::from_params(params(&[]));
        assert_eq!(query, TaskQuery::default());
        assert_eq!(query.to_query_string(), "");
        assert!(!query.is_filtered());
    }

    #[test]
    fn queries_round_trip_in_a_stable_order() {
        let query = TaskQuery::from_params(params(&[
            ("status", "complete,new,bogus,new"),
            ("assignee", "me"),
            ("sort", "due"),
        ]));
        assert_eq!(query.statuses, [Status::New, Status::Complete]);
        assert_eq!(query.assignee, Some(AssigneeFilter::Me));
        assert_eq!(query.sort, SortBy::DueDate);
        assert_eq!(
            query.to_query_string(),
            "status=new,complete&assignee=me&sort=due"
        );

        let member = TaskQuery::from_params(params(&[("assignee", "7"), ("sort", "priority")]));
        assert_eq!(member.assignee, Some(AssigneeFilter::Member(7)));
        assert_eq!(member.to_query_string(), "assignee=7&sort=priority");
    }

    #[test]
    fn unknown_values_are_ignored() {
        let query = TaskQuery::from_params(params(&[
            ("assignee", "-3"),
            ("sort", "random"),
            ("status", ""),
        ]));
        assert_eq!(query, TaskQuery::default());
    }

    #[test]
    fn toggling_statuses() {
        let mut query = TaskQuery::default();
        query.toggle_status(Status::Complete);
        query.toggle_status(Status::New);
        assert_eq!(query.statuses, [Status::New, Status::Complete]);
        query.toggle_status(Status::Complete);
        assert_eq!(query.statuses, [Status::New]);
    }
}
