use crate::domain::{DemoStore, Employee, Mode, Snapshot, parse_date};
use crate::employment::EmploymentKind;
use crate::shifts::{ShiftAssignmentDraft, ShiftPlan};
use crate::staff_roles::Capability;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
#[path="batch_history.rs"]
pub mod log;
use std::collections::BTreeSet;
use uuid::Uuid;

pub const LIMIT: usize = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    #[default]
    Department,
    JobTitle,
    ReportsTo,
    EmploymentType,
    WorkLocation,
    Shift,
}
impl Field {
    pub const ALL: [Self; 6] = [
        Self::Department,
        Self::JobTitle,
        Self::ReportsTo,
        Self::EmploymentType,
        Self::WorkLocation,
        Self::Shift,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Department => "Department",
            Self::JobTitle => "Job title",
            Self::ReportsTo => "Reports to",
            Self::EmploymentType => "Employment type",
            Self::WorkLocation => "Work location",
            Self::Shift => "Shift",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub selected: BTreeSet<Uuid>,
    pub field: Field,
    pub text: String,
    pub reference: Option<Uuid>,
    pub date: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
struct Row {
    id: Uuid,
    history: i64,
    schedule: Option<i64>,
    #[serde(skip)]
    label: String,
    #[serde(skip)]
    before: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Batch {
    pub id: Uuid,
    company_id: Uuid,
    actor: Uuid,
    field: Field,
    value: String,
    revision: Option<i64>,
    reason: String,
    effective_on: Option<chrono::NaiveDate>,
    timezone: Option<String>,
    rows: Vec<Row>,
    #[serde(skip)]
    pub after: String,
    #[serde(skip)]
    pub unchanged: usize,
}

pub fn allowed(data: &Snapshot) -> bool {
    data.mode != Mode::SignedOut
        && data.access.company_id == data.company.id
        && data.access.uses_desktop()
        && data.access.allows(Capability::Personnel)
        && (data.mode == Mode::Demo || !data.access.user_id.is_nil())
}

fn active(data: &Snapshot, id: Uuid) -> Result<&Employee> {
    data.active()
        .find(|e| e.company_id == data.company.id && e.id == id)
        .context("An employee is no longer available. Clear the selection and choose again.")
}
fn history(data: &Snapshot, id: Uuid) -> Result<i64> {
    data.employment_history
        .iter()
        .filter(|h| h.employee_id == id && h.company_id == data.company.id)
        .map(|h| h.sequence)
        .max()
        .context("Employment history is unavailable. Refresh the directory.")
}
pub fn person(e: &Employee) -> String {
    format!("{} · {}", e.full_name, e.employee_code)
}
pub fn plan_label(p: &ShiftPlan) -> String {
    format!("{} · {} · v{}", p.name, p.hours(), p.template_revision + 1)
}
fn shift(
    data: &Snapshot,
    id: Uuid,
    template: Uuid,
    date: chrono::NaiveDate,
    revision: i64,
    reason: &str,
) -> ShiftAssignmentDraft {
    let mut draft = ShiftAssignmentDraft::new(data, id, date);
    draft.template_id = Some(template);
    draft.expected_template_revision = Some(revision);
    draft.reason = reason.into();
    draft
}

impl Draft {
    pub fn preview(&self, data: &Snapshot) -> Result<Batch> {
        ensure!(allowed(data), "Current HR access is required.");
        ensure!(
            (1..=LIMIT).contains(&self.selected.len()),
            "Select 1 to {LIMIT} active employees."
        );
        let reason = self.reason.trim();
        ensure!(
            (1..=500).contains(&reason.chars().count()) && !reason.chars().any(char::is_control),
            "Enter a reason of 1–500 characters on one line."
        );
        let reference = || self.reference.context("Choose a new value.");
        let mut revision = None;
        let mut date = None;
        let mut plan = None;
        let (value, after) = match self.field {
            Field::Department | Field::JobTitle => {
                let v = self.text.trim();
                let max = if self.field == Field::Department {
                    80
                } else {
                    100
                };
                ensure!(
                    (1..=max).contains(&v.chars().count()) && !v.chars().any(char::is_control),
                    "Enter a value of 1–{max} characters."
                );
                (v.to_owned(), v.to_owned())
            }
            Field::ReportsTo => {
                let manager = active(data, reference()?)?;
                revision = Some(history(data, manager.id)?);
                let mut seen = BTreeSet::new();
                let mut link = Some(manager.id);
                while let Some(id) = link {
                    ensure!(
                        seen.insert(id) && !self.selected.contains(&id),
                        "The new supervisor or someone above them is selected. Remove them to avoid a reporting cycle."
                    );
                    link = active(data, id)?.reports_to;
                }
                (manager.id.to_string(), person(manager))
            }
            Field::EmploymentType | Field::WorkLocation => {
                let kind = if self.field == Field::EmploymentType {
                    EmploymentKind::EmploymentType
                } else {
                    EmploymentKind::WorkLocation
                };
                let id = reference()?;
                let option = kind
                    .choices(data)
                    .iter()
                    .find(|o| o.company_id == data.company.id && o.id == id && o.active)
                    .context("Choose an active employment option.")?;
                revision = Some(option.revision);
                (id.to_string(), option.name.clone())
            }
            Field::Shift => {
                ensure!(
                    data.access.allows(Capability::AttendanceAdministration),
                    "Shift administration access is required."
                );
                let day = parse_date(&self.date)?;
                ensure!(
                    (1900..=2200).contains(&chrono::Datelike::year(&day)),
                    "Choose a date from 1900 to 2200."
                );
                date = Some(day);
                let id = reference()?;
                let t = data
                    .shifts
                    .templates
                    .iter()
                    .find(|t| t.company_id == data.company.id && t.id == id && t.active)
                    .context("Choose an active shift.")?;
                revision = Some(t.revision);
                let p = ShiftPlan::capture(t, &data.company.timezone);
                let label = format!(
                    "{} · from {day} ({})",
                    plan_label(&p),
                    data.company.timezone
                );
                plan = Some(p);
                (id.to_string(), label)
            }
        };
        let mut rows = Vec::new();
        for &id in &self.selected {
            let e = active(data, id)?;
            let (before, same) = match self.field {
                Field::Department => (e.department.clone(), e.department == value),
                Field::JobTitle => (e.job_title.clone(), e.job_title == value),
                Field::ReportsTo => (
                    e.reports_to
                        .map(|r| active(data, r).map(person))
                        .transpose()?
                        .unwrap_or_default(),
                    e.reports_to == self.reference,
                ),
                Field::EmploymentType => (
                    EmploymentKind::EmploymentType.display(data, e.employment_type_id),
                    e.employment_type_id == self.reference,
                ),
                Field::WorkLocation => (
                    EmploymentKind::WorkLocation.display(data, e.work_location_id),
                    e.work_location_id == self.reference,
                ),
                Field::Shift => {
                    let day = date.unwrap();
                    let old = data.shifts.plan(id, day);
                    let same = old == plan.as_ref();
                    if !same {
                        shift(data, id, reference()?, day, revision.unwrap(), reason)
                            .assignment(data)
                            .map_err(|err| anyhow::anyhow!("{}: {err}", person(e)))?;
                    }
                    (
                        old.map(plan_label)
                            .unwrap_or_else(|| "Company calendar".into()),
                        same,
                    )
                }
            };
            if same {
                continue;
            }
            rows.push(Row {
                id,
                history: history(data, id)?,
                schedule: date.map(|_| data.shifts.sequence(id)),
                label: person(e),
                before: if before.is_empty() {
                    "Not set".into()
                } else {
                    before
                },
            });
        }
        ensure!(
            !rows.is_empty(),
            "Everyone selected already has this value. Nothing to save."
        );
        rows.sort_by(|a, b| a.label.cmp(&b.label));
        Ok(Batch {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            actor: data.access.user_id,
            field: self.field,
            value,
            revision,
            reason: reason.into(),
            effective_on: date,
            timezone: date.map(|_| data.company.timezone.clone()),
            after,
            unchanged: self.selected.len() - rows.len(),
            rows,
        })
    }
}
impl Batch {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn details(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rows
            .iter()
            .map(|r| (r.label.as_str(), r.before.as_str()))
    }
    pub fn permitted(&self, data: &Snapshot) -> bool {
        allowed(data)
            && data.company.id == self.company_id
            && data.access.user_id == self.actor
            && (self.field != Field::Shift
                || data.access.allows(Capability::AttendanceAdministration))
    }
    pub fn apply_demo(&self, store: &mut DemoStore) -> Result<()> {
        ensure!(
            self.permitted(&store.data) && store.data.mode == Mode::Demo,
            "Invalid demo scope."
        );
        let is_text = matches!(self.field, Field::Department | Field::JobTitle);
        let draft = Draft {
            selected: self.rows.iter().map(|r| r.id).collect(),
            field: self.field,
            text: self.value.clone(),
            reference: if is_text {
                None
            } else {
                Some(self.value.parse()?)
            },
            date: self.effective_on.map(|v| v.to_string()).unwrap_or_default(),
            reason: self.reason.clone(),
        };
        let mut current = draft.preview(&store.data)?;
        current.id = self.id;
        current.unchanged = self.unchanged;
        ensure!(
            &current == self,
            "The records changed. Refresh and review again."
        );
        let mut next = DemoStore {
            data: store.data.clone(),
        };
        for row in &self.rows {
            if let Some(day) = self.effective_on {
                let assignment = shift(
                    &next.data,
                    row.id,
                    draft.reference.unwrap(),
                    day,
                    self.revision.unwrap(),
                    &self.reason,
                )
                .assignment(&next.data)?;
                next.data.shifts.assignments.push(assignment);
            } else {
                let mut e = active(&next.data, row.id)?.clone();
                match self.field {
                    Field::Department => e.department = self.value.clone(),
                    Field::JobTitle => e.job_title = self.value.clone(),
                    Field::ReportsTo => e.reports_to = draft.reference,
                    Field::EmploymentType => e.employment_type_id = draft.reference,
                    Field::WorkLocation => e.work_location_id = draft.reference,
                    Field::Shift => unreachable!(),
                }
                next.validate_reporting(&e)?;
                *next
                    .data
                    .employees
                    .iter_mut()
                    .find(|p| p.id == row.id)
                    .unwrap() = e;
            }
        }
        store.data = next.data;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Action;
    fn draft() -> Draft {
        Draft {
            selected: [100, 101].map(Uuid::from_u128).into(),
            text: "Engineering".into(),
            reason: "Team change".into(),
            ..Default::default()
        }
    }
    #[test]
    fn skips_unchanged_and_preserves_other_fields() {
        let mut db = DemoStore::new();
        let b = draft().preview(&db.data).unwrap();
        assert_eq!((b.len(), b.unchanged), (1, 1));
        let body = serde_json::to_value(&b).unwrap();
        assert_eq!(body["field"], "department");
        assert_eq!(body["rows"][0].as_object().unwrap().len(), 3);
        assert!(body.get("after").is_none());
        let n = db.data.employment_history.len();
        db.execute(Action::Bulk(b)).unwrap();
        assert_eq!(db.data.employment_history.len(), n + 1);
        assert_eq!(db.data.employees[0].job_title, "HR lead");
        assert!(draft().preview(&db.data).is_err());
    }
    #[test]
    fn stale_second_record_blocks_first_record() {
        let mut db = DemoStore::new();
        let mut d = draft();
        d.field = Field::JobTitle;
        let b = d.preview(&db.data).unwrap();
        d.text = "Lead".into();
        d.selected.remove(&Uuid::from_u128(100));
        db.execute(Action::Bulk(d.preview(&db.data).unwrap()))
            .unwrap();
        assert!(db.execute(Action::Bulk(b)).is_err());
        assert_eq!(db.data.employees[0].job_title, "HR lead");
        assert_eq!(db.data.employees[1].job_title, "Lead");
    }
    #[test]
    fn rejects_manager_archived_over_limit_and_empty_reason() {
        let mut db = DemoStore::new();
        let d = draft();
        let b = d.preview(&db.data).unwrap();
        let mut invalid = d.clone();
        invalid.selected.insert(Uuid::from_u128(107));
        assert!(invalid.preview(&db.data).is_err());
        invalid.selected = (0..101).map(Uuid::from_u128).collect();
        assert!(
            invalid
                .preview(&db.data)
                .unwrap_err()
                .to_string()
                .contains("100")
        );
        invalid = d.clone();
        invalid.reason.clear();
        assert!(invalid.preview(&db.data).is_err());
        db.data.access.role = crate::access::Role::Manager;
        assert!(!allowed(&db.data));
        assert!(db.execute(Action::Bulk(b)).is_err());
    }
    #[test]
    fn checks_reporting_chain_and_active_options() {
        let mut db = DemoStore::new();
        let mut d = draft();
        d.field = Field::ReportsTo;
        d.selected = [Uuid::from_u128(103)].into();
        d.reference = Some(Uuid::from_u128(101));
        assert!(d.preview(&db.data).is_err());
        for (field, id) in [
            (Field::ReportsTo, 100),
            (Field::EmploymentType, 1003),
            (Field::WorkLocation, 2000),
        ] {
            d.field = field;
            d.reference = Some(Uuid::from_u128(id));
            db.execute(Action::Bulk(d.preview(&db.data).unwrap()))
                .unwrap();
            assert!(d.preview(&db.data).is_err());
        }
    }
    #[test]
    fn shift_dates_and_revision_are_frozen() {
        let mut db = DemoStore::new();
        let mut d = draft();
        d.field = Field::Shift;
        d.reference = Some(Uuid::from_u128(25000));
        d.date = (db.data.company.today() + chrono::Duration::days(1)).to_string();
        db.data.shifts.templates.push(crate::shifts::ShiftTemplate {
            id: d.reference.unwrap(),
            company_id: db.data.company.id,
            name: "Morning".into(),
            days: vec![1, 2, 3, 4, 5],
            start_minute: 480,
            end_minute: 1020,
            works_on_holidays: false,
            active: true,
            revision: 0,
            break_rules: vec![],
        });
        let b = d.preview(&db.data).unwrap();
        db.data.shifts.templates.last_mut().unwrap().revision += 1;
        assert!(db.execute(Action::Bulk(b)).is_err());
        let n = db.data.shifts.assignments.len();
        db.execute(Action::Bulk(d.preview(&db.data).unwrap()))
            .unwrap();
        assert_eq!(db.data.shifts.assignments.len(), n + 2);
        assert!(d.preview(&db.data).is_err());
    }
}
