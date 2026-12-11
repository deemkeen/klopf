//! The daily summary in Klopf's own conversation (SPEC-UI, N2): once a day, from yesterday,
//! how often each contact looked at this computer, what was changed and how many files were
//! fetched. It is made at the first sweep after 6 in the morning, local time, and stored, so
//! it stays what it said.

use std::collections::BTreeMap;

use anyhow::Result;
use chrono::{Local, NaiveDate, NaiveTime, TimeZone};

use super::Shared;
use crate::{
    http::text,
    store::{ContactState, ReceiptDirection},
    tasks::{call::CallAnswer, toolbox::Kind},
};

/// The hour from which the summary of yesterday is made.
const FROM_HOUR: u32 = 6;

/// What one contact did on one day.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Day {
    pub looked: u32,
    pub changed: u32,
    /// Files fetched, by the label of the share.
    pub fetched: BTreeMap<String, u32>,
}

impl Day {
    fn is_empty(&self) -> bool {
        self.looked == 0 && self.changed == 0 && self.fetched.is_empty()
    }
}

fn utc(day: NaiveDate) -> String {
    let start = Local
        .from_local_datetime(&day.and_time(NaiveTime::MIN))
        .earliest()
        .unwrap_or_else(|| Local.from_utc_datetime(&day.and_time(NaiveTime::MIN)));
    start.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// What each contact did on a local day, by name, in the order of the contacts.
pub fn day(shared: &Shared, day: NaiveDate) -> Result<Vec<(String, Day)>> {
    let (from, to) = (utc(day), utc(day.succ_opt().unwrap_or(day)));
    let store = &shared.store;
    let contacts: Vec<_> = store.contacts()?.into_iter().filter(|c| c.state == ContactState::Accepted).collect();
    let mut days: BTreeMap<String, Day> = BTreeMap::new();
    for (contact, op, answer) in store.calls_finished_between(&from, &to)? {
        if !answer.as_deref().and_then(CallAnswer::of).is_some_and(|a| a.ok) {
            continue;
        }
        let d = days.entry(contact.clone()).or_default();
        match store.approved_tool(&contact, &op)?.map(|t| t.tool.kind) {
            Some(Kind::Read) => d.looked += 1,
            Some(_) => d.changed += 1,
            None => {}
        }
    }
    for c in &contacts {
        for r in store.receipts(ReceiptDirection::Issued, Some(&c.device_id), 10_000)? {
            if r.created_at.as_str() < from.as_str() || r.created_at.as_str() >= to.as_str() {
                continue;
            }
            let label = store.given_grant(&r.grant_id)?.map(|g| g.label).unwrap_or_default();
            *days.entry(c.device_id.clone()).or_default().fetched.entry(label).or_default() += 1;
        }
    }
    Ok(contacts
        .iter()
        .filter_map(|c| days.remove(&c.device_id).filter(|d| !d.is_empty()).map(|d| (c.display_name(), d)))
        .collect())
}

/// The summary's sentences, one per line.
pub fn sentences(name: &str, days: &[(String, Day)]) -> Vec<String> {
    let mut lines = vec![text::summary_greeting(name)];
    if days.is_empty() {
        lines.push(text::SUMMARY_NOBODY.to_owned());
        return lines;
    }
    for (who, d) in days {
        if d.looked > 0 || d.changed > 0 {
            if d.looked > 0 {
                lines.push(text::summary_looked(who, d.looked));
            }
            lines.push(text::summary_changed(who, d.changed));
        }
        for (label, n) in &d.fetched {
            lines.push(text::summary_fetched(who, *n, label));
        }
    }
    lines.push(text::SUMMARY_DETAILS.to_owned());
    lines
}

/// Makes the summary of yesterday, once, from 6 in the morning, if anyone is linked.
pub fn make_due(shared: &Shared) -> Result<bool> {
    make_due_at(shared, Local::now())
}

/// As [`make_due`], at `now`: for a test that sets the clock.
pub fn make_due_at(shared: &Shared, now: chrono::DateTime<Local>) -> Result<bool> {
    let today = now.date_naive();
    let key = today.format("%Y-%m-%d").to_string();
    if now.time() < NaiveTime::from_hms_opt(FROM_HOUR, 0, 0).unwrap_or(NaiveTime::MIN)
        || shared.store.has_summary(&key)?
        || shared.store.count_contacts(ContactState::Accepted)? == 0
    {
        return Ok(false);
    }
    let settings = crate::daemon::settings::read(shared)?;
    let name = settings.name.unwrap_or_default();
    let yesterday = today.pred_opt().unwrap_or(today);
    let body = sentences(&name, &day(shared, yesterday)?).join("\n");
    let made = shared.store.add_summary(&key, &body)?;
    if made {
        shared.bump();
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_says_what_each_contact_did() {
        let ben = Day { looked: 4, changed: 0, fetched: BTreeMap::new() };
        let carla = Day { looked: 0, changed: 0, fetched: BTreeMap::from([("Receipts 2026".to_owned(), 2)]) };
        let lines = sentences("Anna", &[("Ben".into(), ben), ("Carla".into(), carla)]);
        assert_eq!(
            lines,
            [
                "Good morning, Anna. Yesterday in short:",
                "Ben looked at this computer 4 times.",
                "Ben changed nothing.",
                "Carla fetched 2 files from \u{201c}Receipts 2026\u{201d}.",
                "The details are in each conversation.",
            ]
        );
        assert_eq!(sentences("Anna", &[]), ["Good morning, Anna. Yesterday in short:", text::SUMMARY_NOBODY]);
        let once = Day { looked: 1, changed: 1, fetched: BTreeMap::from([("Tax".to_owned(), 1)]) };
        assert_eq!(
            sentences("", &[("Ben".into(), once)])[1..4],
            [
                "Ben looked at this computer once.",
                "Ben changed something once.",
                "Ben fetched 1 file from \u{201c}Tax\u{201d}."
            ]
        );
    }
}
