//! Search discovers existing routes; every selected target is authorized again.
use crate::{
    domain::{EmployeeStatus, Mode, Snapshot},
    hiring,
    staff_roles::Capability,
    workspaces::{self, Module, Page},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Employee(Uuid),
    Applicant(Uuid),
    Page(Page),
    AddEmployee,
    AddApplicant,
}

#[derive(Debug)]
pub(super) struct Match {
    pub target: Target,
    pub label: String,
    pub detail: String,
    pub kind: &'static str,
}

pub(super) fn available(data: &Snapshot) -> bool {
    data.mode != Mode::SignedOut
        && data.access.company_id == data.company.id
        && data.access.uses_desktop()
}

fn applicants_visible(data: &Snapshot) -> bool {
    available(data)
        && data.workspaces.available(Module::Hiring)
        && hiring::authorize(&data.access, data).is_ok()
}

pub(super) fn employee_visible(data: &Snapshot, employee: &crate::domain::Employee) -> bool {
    workspaces::people_directory(&data.access)
        && employee.company_id == data.company.id
        && data.access.can_read_operational_employee(employee)
}

pub(super) fn permitted(data: &Snapshot, target: Target) -> bool {
    if !available(data) {
        return false;
    }
    match target {
        Target::Employee(id) => data
            .employees
            .iter()
            .any(|e| e.id == id && employee_visible(data, e)),
        Target::Applicant(id) => {
            applicants_visible(data)
                && data
                    .hiring
                    .records
                    .iter()
                    .any(|a| a.id == id && a.company_id == data.company.id)
        }
        Target::Page(page) => workspaces::visible(page, data),
        Target::AddEmployee => {
            data.access.allows(Capability::Personnel) && workspaces::visible(Page::Employees, data)
        }
        Target::AddApplicant => applicants_visible(data),
    }
}

pub(super) fn matches(data: &Snapshot, query: &str) -> Vec<Match> {
    if !available(data) {
        return Vec::new();
    }
    let needle = query.trim().to_lowercase();
    let mut rows = Vec::new();
    if !needle.is_empty() {
        for employee in &data.employees {
            let target = Target::Employee(employee.id);
            if employee_visible(data, employee)
                && format!(
                    "{} {} {}",
                    employee.full_name, employee.employee_code, employee.job_title
                )
                .to_lowercase()
                .contains(&needle)
            {
                rows.push(Match {
                    target,
                    label: format!("{} · {}", employee.full_name, employee.employee_code),
                    detail: if employee.status == EmployeeStatus::Archived {
                        "Archived employee".into()
                    } else {
                        employee.job_title.clone()
                    },
                    kind: "Employee",
                });
            }
        }
        if applicants_visible(data) {
            for applicant in &data.hiring.records {
                let target = Target::Applicant(applicant.id);
                if applicant.company_id == data.company.id
                    && format!("{} {}", applicant.full_name, applicant.position)
                        .to_lowercase()
                        .contains(&needle)
                {
                    rows.push(Match {
                        target,
                        label: applicant.full_name.clone(),
                        detail: format!(
                            "{} · {}{}",
                            applicant.position,
                            applicant.stage.label(),
                            if applicant.archived {
                                " · Archived"
                            } else {
                                ""
                            }
                        ),
                        kind: "Applicant",
                    });
                }
            }
        }
    }
    for page in Page::ALL
        .into_iter()
        .chain([Page::Profile, Page::Notifications])
    {
        let label = if page == Page::Payroll {
            "My payslips"
        } else {
            workspaces::label(page, data)
        };
        let aliases = match page {
            Page::Calendar => "calendar agenda schedule holidays anniversaries",
            Page::Hiring => "recruitment applicants interviews onboarding",
            Page::Employees => "people directory",
            Page::Services => "requests help service",
            Page::Leave => "time off vacation",
            Page::Accounts => "roles permissions access",
            Page::Settings => "theme company preferences",
            Page::Profile => "contact password picture",
            _ => "",
        };
        if permitted(data, Target::Page(page))
            && format!("{label} {aliases}")
                .to_lowercase()
                .contains(&needle)
        {
            rows.push(Match {
                target: Target::Page(page),
                label: label.into(),
                detail: "Open workspace".into(),
                kind: "Page",
            });
        }
    }
    for (target, label, aliases) in [
        (
            Target::AddEmployee,
            "Add employee",
            "new employee personnel",
        ),
        (
            Target::AddApplicant,
            "Add applicant",
            "new candidate recruitment",
        ),
    ] {
        if permitted(data, target)
            && format!("{label} {aliases}")
                .to_lowercase()
                .contains(&needle)
        {
            rows.push(Match {
                target,
                label: label.into(),
                detail: "Start a new draft".into(),
                kind: "Action",
            });
        }
    }
    rows.sort_by(|a, b| {
        let rank = |r: &Match| {
            (
                if r.label.to_lowercase() == needle {
                    0
                } else if r.label.to_lowercase().starts_with(&needle) {
                    1
                } else {
                    2
                },
                match r.kind {
                    "Employee" => 0,
                    "Applicant" => 1,
                    "Page" => 2,
                    _ => 3,
                },
            )
        };
        rank(a)
            .cmp(&rank(b))
            .then(a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        access::Role,
        domain::DemoStore,
        staff_roles::{Context, StaffRole, StaffRoles},
    };

    fn with_applicant() -> Snapshot {
        let mut data = DemoStore::new().data;
        data.hiring.records.push(hiring::Applicant {
            id: Uuid::from_u128(92601),
            company_id: data.company.id,
            full_name: "Morgan Fictional Candidate".into(),
            email: "".into(),
            phone: "".into(),
            position: "Support Specialist".into(),
            source: "Fictional fixture".into(),
            applied_on: data.company.today(),
            notes: "".into(),
            stage: hiring::Stage::Applied,
            archived: false,
            revision: 1,
        });
        data
    }
    fn recruiter(data: &mut Snapshot) {
        let roles = StaffRoles::new(vec![StaffRole::Recruiter]).unwrap();
        data.access.user_id = Uuid::from_u128(92602);
        data.access.role = roles.compatible_base_role();
        data.access.staff_contract_version = 1;
        data.access
            .bind_staff_context(Context {
                schema_version: 1,
                company_id: data.company.id,
                user_id: data.access.user_id,
                employee_id: data.access.employee_id.unwrap(),
                base_role: data.access.role,
                revision: 1,
                runtime_ready: true,
                roles,
            })
            .unwrap();
    }

    #[test]
    fn search_distinguishes_records_pages_and_actions_without_private_contact_fields() {
        let data = with_applicant();
        assert_eq!(
            matches(&data, " Morgan Fictional ")[0].target,
            Target::Applicant(Uuid::from_u128(92601))
        );
        assert!(
            matches(&data, "Support Specialist")
                .iter()
                .any(|r| matches!(r.target, Target::Applicant(_)))
        );
        assert_eq!(
            matches(&data, "Settings")[0].target,
            Target::Page(Page::Settings)
        );
        assert!(
            matches(&data, "new employee")
                .iter()
                .any(|r| r.target == Target::AddEmployee)
        );
        assert!(
            matches(&data, "new candidate")
                .iter()
                .any(|r| r.target == Target::AddApplicant)
        );
        assert!(
            matches(&data, "")
                .iter()
                .all(|r| !matches!(r.target, Target::Employee(_) | Target::Applicant(_)))
        );
        assert!(matches(&data, "Fictional fixture").is_empty());
    }

    #[test]
    fn recruiter_can_search_hiring_without_personnel_or_admin_authority() {
        let mut data = with_applicant();
        recruiter(&mut data);
        assert!(!workspaces::people_directory(&data.access));
        assert!(
            matches(&data, "Morgan Fictional")
                .iter()
                .any(|r| matches!(r.target, Target::Applicant(_)))
        );
        assert!(permitted(&data, Target::AddApplicant));
        assert!(!permitted(&data, Target::AddEmployee));
        assert!(!permitted(&data, Target::Page(Page::Accounts)));
        assert!(matches(&data, "NS-002").is_empty());
        data.workspaces.enabled.retain(|m| *m != Module::Hiring);
        assert!(matches(&data, "Morgan Fictional").is_empty());
        assert!(!permitted(&data, Target::Applicant(Uuid::from_u128(92601))));
        assert!(!permitted(&data, Target::AddApplicant));
    }

    #[test]
    fn manager_cannot_search_stale_applicants_or_archived_and_foreign_team_records() {
        let mut data = with_applicant();
        data.access.role = Role::Manager;
        data.access.employee_id = Some(data.employees[3].id);
        data.access.direct_reports = vec![data.employees[1].id];
        assert!(matches(&data, "Morgan Fictional").is_empty());
        assert!(!permitted(&data, Target::AddApplicant));
        assert!(permitted(&data, Target::Employee(data.employees[1].id)));
        data.employees[1].status = EmployeeStatus::Archived;
        assert!(!permitted(&data, Target::Employee(data.employees[1].id)));
        data.employees[1].status = EmployeeStatus::Active;
        data.employees[1].company_id = Uuid::from_u128(92603);
        assert!(!permitted(&data, Target::Employee(data.employees[1].id)));
    }

    #[test]
    fn selected_targets_are_rechecked_after_removal_role_or_company_changes() {
        let mut data = with_applicant();
        let target = matches(&data, "Morgan Fictional")[0].target;
        data.hiring.records[0].company_id = Uuid::from_u128(92604);
        assert!(!permitted(&data, target));
        data.hiring.records.clear();
        assert!(!permitted(&data, target));
        data.access.role = Role::Employee;
        assert!(matches(&data, "").is_empty());
        assert!(!permitted(&data, Target::Page(Page::Settings)));
        data.access.role = Role::Administrator;
        data.mode = Mode::SignedOut;
        assert!(matches(&data, "settings").is_empty());
        data.mode = Mode::Demo;
        data.access.company_id = Uuid::from_u128(92605);
        assert!(matches(&data, "settings").is_empty());
    }
}
