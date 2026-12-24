//! Planning for `--insert`: split containing entries and compact later entries.

use super::Result;
use crate::{
    clockify::types::{TimeEntry, UpdateTimeEntry},
    date,
};

#[derive(Debug)]
pub(super) struct PlannedUpdate {
    pub(super) previous: TimeEntry,
    pub(super) entry: UpdateTimeEntry,
}

#[derive(Debug, Default)]
pub(super) struct InsertionPlan {
    pub(super) updates: Vec<PlannedUpdate>,
    pub(super) creates: Vec<UpdateTimeEntry>,
    pub(super) has_conflicts: bool,
}

fn secs_to_iso(secs: i64) -> Result<String> {
    chrono::DateTime::from_timestamp(secs, 0)
        .map(date::to_iso)
        .ok_or_else(|| "Timestamp out of range".into())
}

fn update_body(
    previous: &TimeEntry,
    start: i64,
    end: i64,
    description: Option<String>,
) -> Result<UpdateTimeEntry> {
    if end < start {
        return Err(format!("Entry '{}' has a negative duration", previous.id).into());
    }
    Ok(UpdateTimeEntry {
        start: secs_to_iso(start)?,
        end: secs_to_iso(end)?,
        project_id: previous.project_id.clone(),
        description,
        billable: previous.billable,
        entry_type: previous.entry_type.clone(),
    })
}

fn planned_update(
    previous: &TimeEntry,
    start: i64,
    end: i64,
    description: Option<String>,
) -> Result<PlannedUpdate> {
    Ok(PlannedUpdate {
        previous: previous.clone(),
        entry: update_body(previous, start, end, description)?,
    })
}

fn split_description(description: &Option<String>, part: u8) -> String {
    let suffix = format!("({part}/2)");
    let base = description.as_deref().unwrap_or("").trim();
    if base.is_empty() {
        suffix
    } else {
        format!("{base} {suffix}")
    }
}

/// Plans the compacting insertion of `[start, end)` into `existing`.
/// Entries before the first conflict stay untouched. From the conflict onward,
/// entry durations are preserved but gaps are removed.
pub(super) fn plan_insertion(
    start: i64,
    end: i64,
    existing: &[TimeEntry],
) -> Result<InsertionPlan> {
    if end <= start {
        return Err("Insertion end must be after its start".into());
    }

    let mut intervals = Vec::new();
    for ex in existing {
        let entry_start = date::parse_iso_to_secs(&ex.time_interval.start)
            .ok_or_else(|| format!("Invalid start timestamp for entry '{}'", ex.id))?;
        let entry_end = match ex.time_interval.end.as_deref() {
            Some(value) => Some(
                date::parse_iso_to_secs(value)
                    .ok_or_else(|| format!("Invalid end timestamp for entry '{}'", ex.id))?,
            ),
            None => None,
        };
        intervals.push((ex, entry_start, entry_end));
    }
    intervals.sort_by_key(|(_, entry_start, _)| *entry_start);

    let first = (0..intervals.len()).find(|&i| {
        let (_, entry_start, entry_end) = intervals[i];
        (entry_start < start && entry_end.is_some_and(|entry_end| entry_end > start))
            || (entry_start >= start && entry_start < end)
    });

    // A running entry has no duration to preserve or compact.
    if (0..intervals.len()).any(|i| {
        let (_, entry_start, entry_end) = intervals[i];
        entry_end.is_none() && (entry_start < end || first.is_some())
    }) {
        return Err("Cannot insert around a running time entry".into());
    }

    let Some(first) = first else {
        return Ok(InsertionPlan::default());
    };
    let (first_entry, entry_start, entry_end) = intervals[first];
    let mut plan = InsertionPlan {
        has_conflicts: true,
        ..InsertionPlan::default()
    };

    if entry_start < start {
        // The new entry starts strictly inside this entry. Keep the first part,
        // create the second part after the new entry, then compact everything after it.
        let original_end = entry_end.ok_or("Cannot split a running entry")?;
        plan.updates.push(planned_update(
            first_entry,
            entry_start,
            start,
            Some(split_description(&first_entry.description, 1)),
        )?);
        let after_end = end + (original_end - start);
        plan.creates.push(update_body(
            first_entry,
            end,
            after_end,
            Some(split_description(&first_entry.description, 2)),
        )?);
        let mut cursor = after_end;
        for (ex, ex_start, ex_end) in intervals.iter().copied().skip(first + 1) {
            let ex_end = ex_end.ok_or("Cannot move a running entry")?;
            let new_end = cursor + (ex_end - ex_start);
            plan.updates
                .push(planned_update(ex, cursor, new_end, ex.description.clone())?);
            cursor = new_end;
        }
    } else {
        // The first conflicting entry starts in the new interval. Put it exactly
        // at the new end and place every following entry immediately after it.
        let mut cursor = end;
        for (ex, ex_start, ex_end) in intervals.iter().copied().skip(first) {
            let ex_end = ex_end.ok_or("Cannot move a running entry")?;
            let new_end = cursor + (ex_end - ex_start);
            plan.updates
                .push(planned_update(ex, cursor, new_end, ex.description.clone())?);
            cursor = new_end;
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, start: &str, end: &str, description: &str) -> TimeEntry {
        TimeEntry {
            id: id.into(),
            description: Some(description.into()),
            project_id: Some("project".into()),
            time_interval: crate::clockify::types::TimeInterval {
                start: start.into(),
                end: Some(end.into()),
                duration: None,
            },
            billable: true,
            entry_type: Some("REGULAR".into()),
        }
    }

    fn insertion_plan(start: &str, end: &str, entries: &[TimeEntry]) -> InsertionPlan {
        plan_insertion(
            date::parse_iso_to_secs(start).unwrap(),
            date::parse_iso_to_secs(end).unwrap(),
            entries,
        )
        .unwrap()
    }

    fn assert_range(update: &PlannedUpdate, start: &str, end: &str) {
        assert_eq!(update.entry.start, start);
        assert_eq!(update.entry.end, end);
    }

    #[test]
    fn insert_without_conflict_leaves_entries_untouched() {
        let entries = vec![
            entry(
                "before",
                "2026-01-05T09:00:00Z",
                "2026-01-05T10:00:00Z",
                "A",
            ),
            entry("after", "2026-01-05T12:00:00Z", "2026-01-05T13:00:00Z", "B"),
        ];
        let plan = insertion_plan("2026-01-05T10:00:00Z", "2026-01-05T11:00:00Z", &entries);
        assert!(!plan.has_conflicts);
        assert!(plan.updates.is_empty());
        assert!(plan.creates.is_empty());
    }

    #[test]
    fn insert_at_start_compacts_all_following_entries() {
        let entries = vec![
            entry("a", "2026-01-05T09:00:00Z", "2026-01-05T10:00:00Z", "A"),
            entry("b", "2026-01-05T10:30:00Z", "2026-01-05T11:30:00Z", "B"),
            entry("c", "2026-01-05T12:00:00Z", "2026-01-05T13:00:00Z", "C"),
        ];
        let plan = insertion_plan("2026-01-05T09:00:00Z", "2026-01-05T10:00:00Z", &entries);
        assert!(plan.has_conflicts);
        assert_eq!(plan.updates.len(), 3);
        assert_range(
            &plan.updates[0],
            "2026-01-05T10:00:00Z",
            "2026-01-05T11:00:00Z",
        );
        assert_range(
            &plan.updates[1],
            "2026-01-05T11:00:00Z",
            "2026-01-05T12:00:00Z",
        );
        assert_range(
            &plan.updates[2],
            "2026-01-05T12:00:00Z",
            "2026-01-05T13:00:00Z",
        );
    }

    #[test]
    fn insert_inside_interval_moves_first_conflict_to_new_end() {
        let entries = vec![
            entry("a", "2026-01-05T09:00:00Z", "2026-01-05T09:15:00Z", "A"),
            entry("b", "2026-01-05T09:30:00Z", "2026-01-05T10:00:00Z", "B"),
            entry("c", "2026-01-05T10:30:00Z", "2026-01-05T11:00:00Z", "C"),
        ];
        let plan = insertion_plan("2026-01-05T09:15:00Z", "2026-01-05T10:15:00Z", &entries);
        assert_eq!(plan.updates.len(), 2);
        assert_range(
            &plan.updates[0],
            "2026-01-05T10:15:00Z",
            "2026-01-05T10:45:00Z",
        );
        assert_range(
            &plan.updates[1],
            "2026-01-05T10:45:00Z",
            "2026-01-05T11:15:00Z",
        );
    }

    #[test]
    fn insert_inside_entry_splits_and_compacts() {
        let mut entries = vec![
            entry(
                "whole",
                "2026-01-05T09:00:00Z",
                "2026-01-05T12:00:00Z",
                "Work",
            ),
            entry(
                "next",
                "2026-01-05T13:00:00Z",
                "2026-01-05T14:00:00Z",
                "Next",
            ),
        ];
        entries[0].entry_type = Some("BREAK".into());
        let plan = insertion_plan("2026-01-05T10:00:00Z", "2026-01-05T11:00:00Z", &entries);
        assert_eq!(plan.updates.len(), 2);
        assert_eq!(plan.creates.len(), 1);
        assert_range(
            &plan.updates[0],
            "2026-01-05T09:00:00Z",
            "2026-01-05T10:00:00Z",
        );
        assert_eq!(
            plan.updates[0].entry.description.as_deref(),
            Some("Work (1/2)")
        );
        assert_eq!(plan.creates[0].start, "2026-01-05T11:00:00Z");
        assert_eq!(plan.creates[0].end, "2026-01-05T13:00:00Z");
        assert_eq!(plan.creates[0].description.as_deref(), Some("Work (2/2)"));
        assert_eq!(plan.creates[0].entry_type.as_deref(), Some("BREAK"));
        assert_range(
            &plan.updates[1],
            "2026-01-05T13:00:00Z",
            "2026-01-05T14:00:00Z",
        );
    }

    #[test]
    fn split_suffixes_empty_descriptions() {
        let mut ex = entry("break", "2026-01-05T09:00:00Z", "2026-01-05T12:00:00Z", "");
        ex.description = None;
        let plan = insertion_plan("2026-01-05T10:00:00Z", "2026-01-05T11:00:00Z", &[ex]);
        assert_eq!(plan.updates[0].entry.description.as_deref(), Some("(1/2)"));
        assert_eq!(plan.creates[0].description.as_deref(), Some("(2/2)"));
    }

    #[test]
    fn insert_rejects_running_conflicts() {
        let mut ex = entry(
            "running",
            "2026-01-05T09:00:00Z",
            "2026-01-05T12:00:00Z",
            "Work",
        );
        ex.time_interval.end = None;
        assert!(
            plan_insertion(
                date::parse_iso_to_secs("2026-01-05T10:00:00Z").unwrap(),
                date::parse_iso_to_secs("2026-01-05T11:00:00Z").unwrap(),
                &[ex],
            )
            .is_err()
        );
    }
}
