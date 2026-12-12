//! Personal queue preferences. A saved filter never grants access to a record.
use crate::{
    access::Access,
    domain::{Mode, Snapshot},
    report_views::Period,
};
use anyhow::{Result, ensure};
use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

pub const MAX_VIEWS: usize = 20;
pub const DEMO_USER: Uuid = Uuid::from_u128(820001);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Queue {
    Attendance,
    Leave,
    Onboarding,
    Services,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DayBasis {
    #[default]
    Today,
    Yesterday,
    Fixed,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Day {
    pub basis: DayBasis,
    pub date: Option<NaiveDate>,
}
impl Day {
    pub fn resolve(&self, today: NaiveDate) -> Result<NaiveDate> {
        self.validate()?;
        Ok(match self.basis {
            DayBasis::Today => today,
            DayBasis::Yesterday => today
                .checked_sub_signed(Duration::days(1))
                .ok_or_else(|| anyhow::anyhow!("The saved date is out of range."))?,
            DayBasis::Fixed => self.date.unwrap(),
        })
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            (self.basis == DayBasis::Fixed) == self.date.is_some(),
            "Choose a saved date or a relative day."
        );
        if let Some(d) = self.date {
            valid_date(d)?;
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "queue", rename_all = "snake_case", deny_unknown_fields)]
pub enum Filters {
    Attendance {
        query: String,
        department: Option<String>,
        status: String,
        day: Day,
    },
    Leave {
        query: String,
        status: String,
        from: Option<NaiveDate>,
        through: Option<NaiveDate>,
        period: Period,
    },
    Onboarding {
        query: String,
        status: String,
        assignee: String,
    },
    Services {
        query: String,
        status: String,
        assignee: String,
    },
}
fn text(s: &str, max: usize) -> bool {
    s.chars().count() <= max && !s.chars().any(char::is_control)
}
fn valid_date(d: NaiveDate) -> Result<()> {
    ensure!(
        (1..=9999).contains(&d.year()),
        "Use a date with a four-digit positive year."
    );
    Ok(())
}
impl Filters {
    pub fn queue(&self) -> Queue {
        match self {
            Self::Attendance { .. } => Queue::Attendance,
            Self::Leave { .. } => Queue::Leave,
            Self::Onboarding { .. } => Queue::Onboarding,
            Self::Services { .. } => Queue::Services,
        }
    }
    pub fn validate(&self) -> Result<()> {
        let (query, status, allowed): (&str, &str, &[&str]) = match self {
            Self::Attendance {
                query,
                department,
                status,
                day,
            } => {
                ensure!(
                    department.as_ref().is_none_or(|d| text(d, 80)),
                    "The saved department is invalid."
                );
                day.validate()?;
                (
                    query,
                    status,
                    &["all", "open", "completed", "missing", "on_leave"],
                )
            }
            Self::Leave {
                query,
                status,
                from,
                through,
                ..
            } => {
                for d in [from, through].into_iter().flatten() {
                    valid_date(*d)?;
                }
                ensure!(
                    from.zip(*through).is_none_or(|(a, b)| a <= b),
                    "The saved date range is reversed."
                );
                (
                    query,
                    status,
                    &[
                        "all",
                        "needs_my_review",
                        "pending",
                        "approved",
                        "rejected",
                        "cancelled",
                    ],
                )
            }
            Self::Onboarding {
                query,
                status,
                assignee,
            } => {
                ensure!(
                    ["any", "mine", "unassigned"].contains(&assignee.as_str()),
                    "Choose a valid assignment filter."
                );
                (query, status, &["open", "overdue", "today", "all"])
            }
            Self::Services {
                query,
                status,
                assignee,
            } => {
                ensure!(
                    ["any", "mine", "unassigned"].contains(&assignee.as_str()),
                    "Choose a valid assignment filter."
                );
                (
                    query,
                    status,
                    &[
                        "all",
                        "active",
                        "overdue",
                        "today",
                        "submitted",
                        "in_progress",
                        "waiting_on_employee",
                        "completed",
                        "cancelled",
                    ],
                )
            }
        };
        ensure!(
            text(query, 160) && allowed.contains(&status),
            "The saved search or status is invalid."
        );
        Ok(())
    }
    pub fn resolve(&self, data: &Snapshot, today: NaiveDate) -> Result<Self> {
        self.validate()?;
        ensure!(
            data.mode != Mode::SignedOut
                && data.access.company_id == data.company.id
                && data.access.uses_desktop(),
            "Sign in with your current staff account."
        );
        if matches!(self, Self::Onboarding { .. }) {
            ensure!(
                crate::workspaces::hiring(data),
                "Hiring is hidden or outside your current workspace."
            );
        }
        let mut result = self.clone();
        if let Self::Attendance { day, .. } = &mut result {
            *day = Day {
                basis: DayBasis::Fixed,
                date: Some(day.resolve(today)?),
            };
        }
        if let Self::Leave {
            from,
            through,
            period,
            ..
        } = &mut result
        {
            if *period != Period::Fixed {
                *from = Some(
                    match period {
                        Period::Last7 => today.checked_sub_signed(Duration::days(6)),
                        Period::Last30 => today.checked_sub_signed(Duration::days(29)),
                        Period::ThisMonth => today.with_day(1),
                        Period::Fixed => unreachable!(),
                    }
                    .ok_or_else(|| anyhow::anyhow!("The saved period is out of range."))?,
                );
                *through = Some(today);
            }
        }
        Ok(result)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub id: Uuid,
    pub company_id: Uuid,
    pub name: String,
    pub filters: Filters,
}
pub fn validate_collection(company: Uuid, views: &[View]) -> Result<()> {
    ensure!(
        !company.is_nil() && views.len() <= MAX_VIEWS,
        "Save at most 20 queue filters."
    );
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for v in views {
        ensure!(
            !v.id.is_nil()
                && v.company_id == company
                && v.name == v.name.trim()
                && !v.name.is_empty()
                && text(&v.name, 80),
            "Name each filter using 1–80 characters."
        );
        ensure!(
            ids.insert(v.id) && names.insert((v.filters.queue(), v.name.to_lowercase())),
            "Use distinct filter names within a queue."
        );
        v.filters.validate()?;
    }
    ensure!(
        serde_json::to_vec(views)?.len() <= 65536,
        "Saved filters exceed their size limit."
    );
    Ok(())
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub schema_version: u16,
    pub company_id: Uuid,
    pub user_id: Uuid,
    pub revision: i64,
    pub last_request_id: Option<Uuid>,
    pub views: Vec<View>,
}
impl Preferences {
    pub fn empty(a: &Access) -> Self {
        Self {
            schema_version: 1,
            company_id: a.company_id,
            user_id: a.user_id,
            revision: 0,
            last_request_id: None,
            views: vec![],
        }
    }
    pub fn validate(&self, a: &Access) -> Result<()> {
        ensure!(
            self.schema_version == 1
                && self.company_id == a.company_id
                && self.user_id == a.user_id
                && !a.user_id.is_nil()
                && a.uses_desktop()
                && self.revision >= 0
                && self.last_request_id.is_none_or(|id| !id.is_nil()),
            "Saved filters do not match your current account/company."
        );
        validate_collection(self.company_id, &self.views)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: Uuid,
    pub source: Preferences,
    pub views: Vec<View>,
}
impl Request {
    pub fn new(source: &Preferences, views: Vec<View>, a: &Access) -> Result<Self> {
        source.validate(a)?;
        validate_collection(source.company_id, &views)?;
        ensure!(
            source.revision < i64::MAX,
            "Reload saved filters before saving."
        );
        Ok(Self {
            id: Uuid::new_v4(),
            source: source.clone(),
            views,
        })
    }
    pub fn validate(&self, a: &Access) -> Result<()> {
        self.source.validate(a)?;
        validate_collection(a.company_id, &self.views)?;
        ensure!(
            !self.id.is_nil() && self.source.revision < i64::MAX,
            "Invalid save identity/revision."
        );
        Ok(())
    }
    pub fn accept(&self, next: &Preferences, a: &Access) -> Result<()> {
        self.validate(a)?;
        next.validate(a)?;
        ensure!(
            next.revision == self.source.revision + 1
                && next.last_request_id == Some(self.id)
                && next.views == self.views,
            "The saved-filter response does not confirm this exact change. Reload before retrying."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DemoStore;
    fn setup() -> (Snapshot, View) {
        let mut data = DemoStore::new().data;
        data.access.user_id = Uuid::from_u128(8801);
        let view = View {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            name: "My requests".into(),
            filters: Filters::Services {
                query: "Fictional".into(),
                status: "overdue".into(),
                assignee: "mine".into(),
            },
        };
        (data, view)
    }
    #[test]
    fn relative_days_and_leave_periods_move_with_the_company_date() {
        let (data, _) = setup();
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        for basis in [DayBasis::Today, DayBasis::Yesterday] {
            let f = Filters::Attendance {
                query: "".into(),
                department: Some("".into()),
                status: "missing".into(),
                day: Day { basis, date: None },
            };
            for offset in [0, 1] {
                let current = today + Duration::days(offset);
                let Filters::Attendance { day, .. } = f.resolve(&data, current).unwrap() else {
                    panic!()
                };
                assert_eq!(
                    day.date,
                    Some(current - Duration::days(i64::from(basis == DayBasis::Yesterday)))
                );
            }
        }
        let f = Filters::Leave {
            query: "".into(),
            status: "needs_my_review".into(),
            from: None,
            through: None,
            period: Period::ThisMonth,
        };
        let Filters::Leave { from, through, .. } = f.resolve(&data, today).unwrap() else {
            panic!()
        };
        assert_eq!(from, NaiveDate::from_ymd_opt(2026, 12, 1));
        assert_eq!(through, Some(today));
        let next = today + Duration::days(1);
        let Filters::Leave { from, through, .. } = f.resolve(&data, next).unwrap() else {
            panic!()
        };
        assert_eq!(from, Some(next));
        assert_eq!(through, Some(next));
    }
    #[test]
    fn fixed_optional_dates_and_empty_department_keep_their_meaning() {
        let (data, _) = setup();
        let fixed = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        let f = Filters::Attendance {
            query: "".into(),
            department: Some("".into()),
            status: "all".into(),
            day: Day {
                basis: DayBasis::Fixed,
                date: Some(fixed),
            },
        };
        assert_eq!(f.resolve(&data, fixed + Duration::days(300)).unwrap(), f);
        let f = Filters::Leave {
            query: "".into(),
            status: "all".into(),
            from: None,
            through: Some(fixed),
            period: Period::Fixed,
        };
        assert_eq!(f.resolve(&data, fixed).unwrap(), f);
        assert!(
            Day {
                basis: DayBasis::Today,
                date: Some(fixed)
            }
            .validate()
            .is_err()
        );
        assert!(
            Day {
                basis: DayBasis::Fixed,
                date: None
            }
            .validate()
            .is_err()
        );
    }
    #[test]
    fn collection_bounds_names_and_company_ids_are_checked() {
        let (data, view) = setup();
        assert!(validate_collection(data.company.id, &[view.clone()]).is_ok());
        let mut duplicate = view.clone();
        duplicate.id = Uuid::new_v4();
        duplicate.name = view.name.to_uppercase();
        assert!(validate_collection(data.company.id, &[view.clone(), duplicate.clone()]).is_err());
        duplicate.filters = Filters::Onboarding {
            query: "".into(),
            status: "open".into(),
            assignee: "mine".into(),
        };
        assert!(validate_collection(data.company.id, &[view.clone(), duplicate]).is_ok());
        let mut foreign = view.clone();
        foreign.company_id = Uuid::new_v4();
        assert!(validate_collection(data.company.id, &[foreign]).is_err());
        let many = (0..21)
            .map(|n| View {
                id: Uuid::new_v4(),
                name: format!("Filter {n}"),
                ..view.clone()
            })
            .collect::<Vec<_>>();
        assert!(validate_collection(data.company.id, &many).is_err());
    }
    #[test]
    fn malformed_unknown_fields_and_unsupported_statuses_fail_closed() {
        let (_, mut view) = setup();
        let mut raw = serde_json::to_value(&view).unwrap();
        raw["permission"] = serde_json::json!("administrator");
        assert!(serde_json::from_value::<View>(raw).is_err());
        if let Filters::Services { query, status, .. } = &mut view.filters {
            *status = "administrator".into();
            query.push('\n');
        }
        assert!(view.filters.validate().is_err());
        let raw = serde_json::json!({"queue":"leave","query":"","status":"all","from":"2026-02-30","through":null,"period":"fixed"});
        assert!(serde_json::from_value::<Filters>(raw).is_err());
    }
    #[test]
    fn exact_confirmation_requires_actor_revision_request_and_payload() {
        let (data, view) = setup();
        let source = Preferences::empty(&data.access);
        let r = Request::new(&source, vec![view], &data.access).unwrap();
        let next = Preferences {
            revision: 1,
            last_request_id: Some(r.id),
            views: r.views.clone(),
            ..source
        };
        r.accept(&next, &data.access).unwrap();
        let mut wrong = next.clone();
        wrong.user_id = Uuid::new_v4();
        assert!(r.accept(&wrong, &data.access).is_err());
        wrong = next.clone();
        wrong.company_id = Uuid::new_v4();
        assert!(r.accept(&wrong, &data.access).is_err());
        let mut wrong = next.clone();
        wrong.revision = 2;
        assert!(r.accept(&wrong, &data.access).is_err());
        wrong = next.clone();
        wrong.last_request_id = Some(Uuid::new_v4());
        assert!(r.accept(&wrong, &data.access).is_err());
        wrong = next;
        wrong.views.clear();
        assert!(r.accept(&wrong, &data.access).is_err());
    }
    #[test]
    fn presets_never_grant_desktop_or_hidden_hiring_access() {
        let (mut data, view) = setup();
        let p = Preferences::empty(&data.access);
        data.access.user_id = Uuid::new_v4();
        assert!(p.validate(&data.access).is_err());
        data.access.role = crate::access::Role::Employee;
        data.access.staff_context = None;
        assert!(view.filters.resolve(&data, data.company.today()).is_err());
        let (mut data, _) = setup();
        data.workspaces
            .enabled
            .retain(|m| *m != crate::workspaces::Module::Hiring);
        let f = Filters::Onboarding {
            query: "".into(),
            status: "overdue".into(),
            assignee: "mine".into(),
        };
        assert!(f.resolve(&data, data.company.today()).is_err());
    }
}
