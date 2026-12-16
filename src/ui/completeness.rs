use super::*;
use crate::staff_roles::Capability;

#[derive(Default)]
pub(super) struct State {
    pub(super) search: String,
    pub(super) category: usize,
    pager: ListPager,
}
const NAMES: [&str; 5] = ["All gaps", "Employment", "Contact", "Emergency", "Contract"];
struct Gaps<'a> {
    employee: &'a Employee,
    groups: Vec<(usize, ContactSection, Vec<&'static str>)>,
}
fn gaps(data: &Snapshot) -> Vec<Gaps<'_>> {
    if !crate::bulk::allowed(data) {
        return Vec::new();
    }
    let company = data.company.id;
    let contacts = data
        .contacts
        .iter()
        .filter(|v| v.company_id == company)
        .map(|v| (v.employee_id, v))
        .collect::<std::collections::HashMap<_, _>>();
    let documents = data.access.allows(Capability::PersonnelDocuments);
    let contracts = data
        .documents
        .iter()
        .filter(|d| {
            documents
                && d.company_id == company
                && !d.archived
                && d.state == DocumentState::Ready
                && d.details.category == DocumentCategory::Contract
        })
        .map(|d| d.employee_id)
        .collect::<std::collections::HashSet<_>>();
    let mut result = Vec::new();
    for e in data.active().filter(|e| e.company_id == company) {
        let mut groups = Vec::new();
        let mut add = |index, section, items: &[(bool, &'static str)]| {
            let labels = items
                .iter()
                .filter_map(|(missing, label)| missing.then_some(*label))
                .collect::<Vec<_>>();
            if !labels.is_empty() {
                groups.push((index, section, labels));
            }
        };
        add(
            1,
            ContactSection::Employment,
            &[
                (e.department.trim().is_empty(), "department"),
                (e.job_title.trim().is_empty(), "job title"),
                (e.joined_on.is_none(), "date joined"),
                (e.employment_type_id.is_none(), "employment type"),
                (e.work_location_id.is_none(), "work location"),
            ],
        );
        if data.access.can_read_contacts(e.id) {
            let c = contacts.get(&e.id);
            add(
                2,
                ContactSection::Contact,
                &[
                    (c.is_none_or(|c| c.phone.trim().is_empty()), "phone"),
                    (
                        c.is_none_or(|c| c.personal_email.trim().is_empty()),
                        "personal email",
                    ),
                    (c.is_none_or(|c| c.address.trim().is_empty()), "address"),
                ],
            );
            add(
                3,
                ContactSection::Emergency,
                &[
                    (c.is_none_or(|c| c.emergency_name.trim().is_empty()), "name"),
                    (
                        c.is_none_or(|c| c.emergency_relationship.trim().is_empty()),
                        "relationship",
                    ),
                    (
                        c.is_none_or(|c| {
                            c.emergency_phone.trim().is_empty()
                                && c.emergency_alternate_phone.trim().is_empty()
                        }),
                        "phone",
                    ),
                ],
            );
        }
        if documents {
            add(
                4,
                ContactSection::Documents,
                &[(!contracts.contains(&e.id), "no filed contract")],
            );
        }
        if !groups.is_empty() {
            result.push(Gaps {
                employee: e,
                groups,
            });
        }
    }
    result.sort_by_key(|g| (&g.employee.full_name, &g.employee.employee_code));
    result
}
impl HrisApp {
    pub(super) fn completeness_panel(&mut self, ui: &mut Ui) {
        let Some(mut state) = self.completeness.take() else {
            return;
        };
        if !crate::bulk::allowed(&self.data) {
            return;
        }
        let mut back = false;
        let mut open = None;
        let mut rows = gaps(&self.data);
        let total = self
            .data
            .active()
            .filter(|e| e.company_id == self.data.company.id)
            .count();
        ui.horizontal_wrapped(|ui| {
            ui.heading("Missing details");
            if ui.button("Directory").clicked() {
                back = true;
            }
        });
        ui.label(format!(
            "{} of {total} active employees have gaps. These checks are optional.",
            rows.len()
        ));
        let docs = self.data.access.allows(Capability::PersonnelDocuments);
        if docs {
            ui.weak("A filed contract means a completed, unarchived upload. Dates and contents are not assessed.");
        }
        let previous = (state.search.clone(), state.category);
        ui.horizontal_wrapped(|ui| {
            for (i, name) in NAMES.iter().enumerate() {
                if i == 4 && !docs {
                    continue;
                }
                let n = rows
                    .iter()
                    .filter(|g| i == 0 || g.groups.iter().any(|(k, _, _)| *k == i))
                    .count();
                ui.selectable_value(&mut state.category, i, format!("{name} · {n}"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.search)
                    .hint_text("Name, code or department")
                    .desired_width(270.0),
            );
            if ui.button("Clear filters").clicked() {
                state.category = 0;
                state.search.clear();
            }
        });
        if previous != (state.search.clone(), state.category) {
            state.pager.page = 0;
        }
        let q = state.search.trim().to_lowercase();
        rows.retain(|g| {
            (employee_identity_matches(g.employee, &q)
                || g.employee.department.to_lowercase().contains(&q))
                && (state.category == 0 || g.groups.iter().any(|(k, _, _)| *k == state.category))
        });
        state.pager.controls(ui, rows.len(), "employees");
        if rows.is_empty() {
            ui.label("No missing details match this view.");
        }
        for g in &rows[state.pager.range(rows.len())] {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong(crate::bulk::person(g.employee));
                ui.weak(&g.employee.department);
            });
            for (k, tab, labels) in &g.groups {
                if state.category != 0 && state.category != *k {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button(format!("{} →", NAMES[*k])).clicked() {
                        open = Some((g.employee.id, *tab));
                    }
                    ui.label(labels.join(", "));
                });
            }
        }
        if !back {
            self.completeness = Some(state);
        }
        if let Some((id, tab)) = open {
            self.open_employee(id);
            self.contacts_section = tab;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_and_missing_fields() {
        let mut data = DemoStore::new().data;
        let rows = gaps(&data);
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().any(|g| {
            g.employee.id == Uuid::from_u128(106)
                && g.groups
                    .iter()
                    .any(|(i, _, v)| *i == 1 && v.contains(&"employment type"))
        }));
        data.employees[0].company_id = Uuid::new_v4();
        assert_eq!(gaps(&data).len(), 6);
        data.access.role = Role::Manager;
        assert!(gaps(&data).is_empty());
    }
    #[test]
    fn checks_empty_values_and_alternate_phone() {
        let mut data = DemoStore::new().data;
        let id = data.contacts[0].employee_id;
        let has = |s: &Snapshot, k| {
            gaps(s)
                .iter()
                .any(|g| g.employee.id == id && g.groups.iter().any(|(i, _, _)| *i == k))
        };
        data.contacts[0].emergency_phone.clear();
        data.contacts[0].emergency_alternate_phone = "0000".into();
        assert!(!has(&data, 3));
        data.contacts[0].emergency_name = "  ".into();
        assert!(has(&data, 3));
        data.contacts[0].company_id = Uuid::new_v4();
        assert!(has(&data, 2));
    }
    #[test]
    fn only_filed_current_company_contract_counts() {
        let mut data = DemoStore::new().data;
        let id = data.contacts[0].employee_id;
        let missing = |s: &Snapshot| {
            gaps(s)
                .iter()
                .any(|g| g.employee.id == id && g.groups.iter().any(|(i, _, _)| *i == 4))
        };
        let now = chrono::Utc::now();
        data.documents.push(documents::EmployeeDocument {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            employee_id: id,
            details: documents::DocumentDetails {
                category: DocumentCategory::Contract,
                title: "Sample".into(),
                notes: String::new(),
                issued_on: None,
                expires_on: None,
                contract_start: None,
                contract_end: None,
            },
            original_filename: "test.pdf".into(),
            mime_type: "application/pdf".into(),
            byte_size: 10,
            sha256: String::new(),
            object_name: String::new(),
            state: DocumentState::Pending,
            archived: false,
            revision: 1,
            created_by: data.access.user_id,
            created_by_name: "HR".into(),
            created_at: now,
            updated_at: now,
        });
        assert!(missing(&data));
        data.documents[0].state = DocumentState::Ready;
        assert!(!missing(&data));
        data.documents[0].archived = true;
        assert!(missing(&data));
        data.documents[0].archived = false;
        data.documents[0].company_id = Uuid::new_v4();
        assert!(missing(&data));
    }
}
