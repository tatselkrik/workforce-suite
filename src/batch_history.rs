use super::*;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Deserialize)]
pub struct Change {
    pub id: Uuid,
    pub person: String,
    pub before: String,
    pub after: String,
    pub history: i64,
    pub schedule: Option<i64>,
    prior: Value,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Entry {
    pub company_id: Uuid,
    pub actor_id: Uuid,
    pub request_id: Uuid,
    pub actor_name: Option<String>,
    pub saved_at: DateTime<Utc>,
    pub field: Field,
    pub effective_on: Option<NaiveDate>,
    pub reason: String,
    pub total: usize,
    pub changes: Option<Vec<Change>>,
    pub reversed_name: Option<String>,
    pub reversed_at: Option<DateTime<Utc>>,
    pub reversal_reason: Option<String>,
    #[serde(skip)]
    retry: Option<Undo>,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Undo {
    pub company_id: Uuid,
    pub actor_id: Uuid,
    pub request_id: Uuid,
    pub user_id: Uuid,
    pub retry_id: Uuid,
    pub reason: String,
}
pub const PAGE: usize = 10;

fn scoped(data: &Snapshot, field: Field) -> bool {
    allowed(data)
        && (field != Field::Shift || data.access.allows(Capability::AttendanceAdministration))
}
impl Entry {
    pub fn validate(&self, data: &Snapshot) -> Result<()> {
        ensure!(
            self.company_id == data.company.id
                && scoped(data, self.field)
                && (1..=LIMIT).contains(&self.total),
            "Batch outside your current access."
        );
        if let Some(rows) = &self.changes {
            ensure!(
                rows.len() == self.total
                    && rows.iter().map(|r| r.id).collect::<BTreeSet<_>>().len() == self.total,
                "Incomplete batch evidence."
            );
            for r in rows {
                ensure!(
                    data.employees
                        .iter()
                        .any(|e| e.company_id == self.company_id && e.id == r.id),
                    "Batch employee unavailable. Refresh records."
                );
            }
        }
        Ok(())
    }
    pub fn eligible(&self, data: &Snapshot) -> Result<()> {
        self.validate(data)?;
        ensure!(
            self.reversed_at.is_none(),
            "This batch has already been reversed."
        );
        for r in self
            .changes
            .as_ref()
            .context("Earlier batch · original values were not verified. History only.")?
        {
            let e = active(data, r.id).with_context(|| {
                format!(
                    "{} is no longer active. This batch cannot be reversed.",
                    r.person
                )
            })?;
            ensure!(
                history(data, r.id)? == r.history,
                "{} has a later employment change. Review individually.",
                r.person
            );
            match self.field {
                Field::Shift => {
                    ensure!(
                        Some(data.shifts.sequence(e.id)) == r.schedule,
                        "{} has a later schedule change.",
                        r.person
                    );
                    if let Some(p) = r.plan()? {
                        ensure!(
                            data.shifts
                                .templates
                                .iter()
                                .any(|t| t.company_id == self.company_id
                                    && t.active
                                    && t.id == p.template_id
                                    && ShiftPlan::capture(t, &data.company.timezone) == p),
                            "The earlier shift has changed or is inactive."
                        );
                    }
                }
                Field::ReportsTo => {
                    if let Some(id) = r.reference()? {
                        ensure!(
                            active(data, id)
                                .context("The previous supervisor is no longer active.")?
                                .full_name
                                == r.before,
                            "Previous supervisor changed."
                        );
                    }
                }
                Field::EmploymentType | Field::WorkLocation => {
                    let k = if self.field == Field::EmploymentType {
                        EmploymentKind::EmploymentType
                    } else {
                        EmploymentKind::WorkLocation
                    };
                    if let Some(id) = r.reference()? {
                        ensure!(
                            k.choices(data).iter().any(|v| v.id == id
                                && v.company_id == self.company_id
                                && v.active
                                && v.name == r.before),
                            "Previous option changed or is inactive."
                        );
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn request(&self, data: &Snapshot, reason: &str) -> Result<Undo> {
        self.eligible(data)?;
        let reason = reason.trim();
        ensure!(
            (1..=500).contains(&reason.chars().count()) && !reason.chars().any(char::is_control),
            "Enter a one-line reason of 1–500 characters."
        );
        Ok(Undo {
            company_id: self.company_id,
            actor_id: self.actor_id,
            request_id: self.request_id,
            user_id: data.access.user_id,
            retry_id: Uuid::new_v4(),
            reason: reason.into(),
        })
    }
    pub fn demo(b: &Batch, before: &Snapshot, after: &Snapshot) -> Result<Self> {
        let mut rows = Vec::new();
        for row in &b.rows {
            let e = active(before, row.id)?;
            let prior = match b.field {
                Field::Department => serde_json::json!(e.department),
                Field::JobTitle => serde_json::json!(e.job_title),
                Field::EmploymentType => serde_json::json!(e.employment_type_id),
                Field::WorkLocation => serde_json::json!(e.work_location_id),
                Field::ReportsTo => serde_json::json!(e.reports_to),
                Field::Shift => {
                    serde_json::json!(before.shifts.plan(row.id, b.effective_on.unwrap()))
                }
            };
            let label = if b.field == Field::ReportsTo {
                e.reports_to
                    .map(|id| before.employee_name(id).to_owned())
                    .unwrap_or_else(|| "Not set".into())
            } else {
                row.before.clone()
            };
            rows.push(Change {
                id: row.id,
                person: row.label.clone(),
                before: label,
                after: b.after.clone(),
                history: history(after, row.id)?,
                schedule: b.effective_on.map(|_| after.shifts.sequence(row.id)),
                prior,
            });
        }
        Ok(Self {
            company_id: b.company_id,
            actor_id: b.actor,
            request_id: b.id,
            actor_name: Some(actor(before)),
            saved_at: Utc::now(),
            field: b.field,
            effective_on: b.effective_on,
            reason: b.reason.clone(),
            total: rows.len(),
            changes: Some(rows),
            reversed_at: None,
            reversed_name: None,
            reversal_reason: None,
            retry: None,
        })
    }
    pub fn restore_demo(&mut self, db: &mut DemoStore, u: &Undo) -> Result<()> {
        let data = &db.data;
        ensure!(
            data.mode == Mode::Demo
                && u.company_id == data.company.id
                && u.user_id == data.access.user_id
                && u.actor_id == self.actor_id
                && u.request_id == self.request_id,
            "Invalid demo request."
        );
        self.validate(data)?;
        if self.retry.as_ref() == Some(u) {
            return Ok(());
        }
        self.request(data, &u.reason)?;
        let mut next = DemoStore { data: data.clone() };
        for r in self.changes.as_ref().unwrap() {
            let mut e = active(data, r.id)?.clone();
            match self.field {
                Field::Department => e.department = serde_json::from_value(r.prior.clone())?,
                Field::JobTitle => e.job_title = serde_json::from_value(r.prior.clone())?,
                Field::ReportsTo => e.reports_to = r.reference()?,
                Field::EmploymentType => e.employment_type_id = r.reference()?,
                Field::WorkLocation => e.work_location_id = r.reference()?,
                Field::Shift => {
                    let p = r.plan()?;
                    let mut d = ShiftAssignmentDraft::new(
                        data,
                        e.id,
                        self.effective_on.context("Missing date")?,
                    );
                    d.template_id = p.as_ref().map(|s| s.template_id);
                    d.expected_template_revision = p.as_ref().map(|s| s.template_revision);
                    d.reason = u.reason.clone();
                    let a = d.assignment(&next.data)?;
                    next.data.shifts.assignments.push(a);
                    continue;
                }
            }
            next.validate_reporting(&e)?;
            *next
                .data
                .employees
                .iter_mut()
                .find(|v| v.id == r.id)
                .unwrap() = e;
        }
        let before = data
            .employees
            .iter()
            .map(|e| crate::history::EmploymentState::capture(data, e))
            .collect();
        crate::history::record_demo_changes(&mut next.data, before);
        self.retry = Some(u.clone());
        self.reversed_at = Some(Utc::now());
        self.reversed_name = Some(actor(data));
        self.reversal_reason = Some(u.reason.clone());
        db.data = next.data;
        Ok(())
    }
}
fn actor(data: &Snapshot) -> String {
    data.own_employee()
        .map_or_else(|| "HR staff".into(), |e| e.full_name.clone())
}
impl Change {
    fn plan(&self) -> Result<Option<ShiftPlan>> {
        Ok(serde_json::from_value(self.prior.clone())?)
    }
    fn reference(&self) -> Result<Option<Uuid>> {
        Ok(serde_json::from_value(self.prior.clone())?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Action;
    fn sample() -> (DemoStore, Entry) {
        let mut db = DemoStore::new();
        let before = db.data.clone();
        let b = Draft {
            selected: [100, 101].map(Uuid::from_u128).into(),
            text: "Support".into(),
            reason: "Move".into(),
            ..Default::default()
        }
        .preview(&before)
        .unwrap();
        db.execute(Action::Bulk(b.clone())).unwrap();
        let log = Entry::demo(&b, &before, &db.data).unwrap();
        (db, log)
    }
    #[test]
    fn reversal_preserves_events_and_supports_exact_retry() {
        let (mut db, mut log) = sample();
        let n = db.data.employment_history.len();
        let undo = log.request(&db.data, "Correction").unwrap();
        db.data.contacts[0].phone = "New phone".into();
        log.restore_demo(&mut db, &undo).unwrap();
        log.restore_demo(&mut db, &undo).unwrap();
        assert_eq!(db.data.employment_history.len(), n + 2);
        assert_eq!(db.data.employees[0].department, "People Operations");
        assert_eq!(db.data.employees[1].department, "Engineering");
        assert_eq!(db.data.contacts[0].phone, "New phone");
        assert!(log.request(&db.data, "Again").is_err());
    }
    #[test]
    fn later_edit_rejects_entire_reversal() {
        let (mut db, mut log) = sample();
        let undo = log.request(&db.data, "Correction").unwrap();
        let b = Draft {
            selected: [Uuid::from_u128(101)].into(),
            text: "Marketing".into(),
            reason: "Move".into(),
            ..Default::default()
        }
        .preview(&db.data)
        .unwrap();
        db.execute(Action::Bulk(b)).unwrap();
        assert!(log.restore_demo(&mut db, &undo).is_err());
        assert_eq!(db.data.employees[0].department, "Support");
        assert!(log.reversed_at.is_none());
    }
    #[test]
    fn receipt_requires_scope_evidence_and_reason() {
        let (mut db, mut log) = sample();
        assert!(log.request(&db.data, " ").is_err());
        db.data.access.role = crate::access::Role::Manager;
        assert!(log.validate(&db.data).is_err());
        db.data.access.role = crate::access::Role::Administrator;
        log.changes = None;
        assert!(log.validate(&db.data).is_ok());
        assert!(log.eligible(&db.data).is_err());
        log.company_id = Uuid::new_v4();
        assert!(log.validate(&db.data).is_err());
    }
}
