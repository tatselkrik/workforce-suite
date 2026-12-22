use super::*;
use crate::services;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Target {
    Documents,
    Load,
    Task(Uuid),
    Request(Uuid),
}

pub(super) struct Visit {
    employee: Uuid,
    page: Page,
    origin: Option<employee_finder::RecordOrigin>,
    target: Target,
}

#[derive(Default, Debug, PartialEq)]
struct Files {
    filed: usize,
    past: usize,
    upcoming: usize,
    pending: usize,
}

impl Files {
    fn count(
        &mut self,
        state: DocumentState,
        expiry: Option<NaiveDate>,
        end: Option<NaiveDate>,
        today: NaiveDate,
    ) {
        match state {
            DocumentState::Discarded => return,
            DocumentState::Pending => self.pending += 1,
            DocumentState::Ready => {
                self.filed += 1;
                // One file can have both a contract end and an expiry date.
                if let Some(date) = expiry.into_iter().chain(end).min() {
                    if date < today {
                        self.past += 1;
                    } else if (date - today).num_days() <= 30 {
                        self.upcoming += 1;
                    }
                }
            }
        }
    }
    fn label(&self) -> String {
        let mut text = format!("Documents · {} filed", self.filed);
        for (n, label) in [
            (self.past, "past date"),
            (self.upcoming, "within 30 days"),
            (self.pending, "incomplete"),
        ] {
            if n > 0 {
                text.push_str(&format!(" · {n} {label}"));
            }
        }
        text
    }
}

struct Item<'a> {
    target: Target,
    due: Option<NaiveDate>,
    title: &'a str,
    status: &'static str,
}

struct Summary<'a> {
    files: Option<Files>,
    tasks: Option<Vec<Item<'a>>>,
    requests: Option<Vec<Item<'a>>>,
    can_load: bool,
}

fn file_counts(data: &Snapshot, employee: Uuid, today: NaiveDate) -> Option<Files> {
    (data
            .access
            .allows(crate::staff_roles::Capability::Personnel)
            && documents::authorize(data, employee).is_ok())
        .then(|| {
            let mut files = Files::default();
            for d in data.documents.iter().filter(|d| {
                d.company_id == data.company.id && d.employee_id == employee && !d.archived
            }) {
                files.count(d.state, d.details.expires_on, d.details.contract_end, today);
            }
            files
        })
}

pub(super) fn file_label(data: &Snapshot, employee: Uuid) -> Option<String> {
    file_counts(data, employee, data.company.today()).map(|files| files.label())
}

fn summary<'a>(
    data: &'a Snapshot,
    state: &'a services_view::State,
    employee: Uuid,
    today: NaiveDate,
) -> Option<Summary<'a>> {
    if !search_index::permitted(data, search_index::Target::Employee(employee)) {
        return None;
    }
    let files = file_counts(data, employee, today);
    let tasks = workspaces::hiring(data).then(|| {
        data.onboarding
            .tasks
            .iter()
            .filter(|t| {
                t.employee_id == employee
                    && t.visible_to(data)
                    && t.status == "open"
                    && t.case_status == "open"
            })
            .map(|t| Item {
                target: Target::Task(t.id),
                due: t.due_on,
                title: &t.title,
                status: if t.required { "Required" } else { "Optional" },
            })
            .collect()
    });
    let can_load = services::admitted(&data.access, services::Audience::Staff);
    let requests = state
        .overview_context(data)
        .filter(|c| {
            can_load
                && c.audience == services::Audience::Staff
                && c.company_id == data.company.id
                && c.user_id == data.access.user_id
                && Some(c.employee_id) == data.access.employee_id
        })
        .map(|c| {
            c.requests
                .iter()
                .filter(|t| {
                    t.employee_id == employee && t.status.active() && c.visible(t, &data.access)
                })
                .map(|t| Item {
                    target: Target::Request(t.id),
                    due: t.due_on,
                    title: &t.title,
                    status: t.status.label(),
                })
                .collect()
        });
    Some(Summary {
        files,
        tasks,
        requests,
        can_load,
    })
}

impl Summary<'_> {
    fn contains(&self, target: Target) -> bool {
        match target {
            Target::Documents => self.files.is_some(),
            Target::Load => self.can_load,
            Target::Task(_) | Target::Request(_) => self
                .tasks
                .iter()
                .chain(&self.requests)
                .flatten()
                .any(|row| row.target == target),
        }
    }
}

fn menu(
    ui: &mut Ui,
    label: &str,
    items: &mut [Item<'_>],
    today: NaiveDate,
    compact: bool,
    selected: &mut Option<Target>,
) {
    let overdue = items
        .iter()
        .filter(|item| item.due.is_some_and(|d| d < today))
        .count();
    let mut caption = format!("{label} · {} open", items.len());
    if overdue > 0 {
        caption.push_str(&format!(" · {overdue} overdue"));
    }
    let text = if compact {
        format!("{label} ({})", items.len())
    } else {
        caption.clone()
    };
    if items.is_empty() {
        ui.weak(text).on_hover_text(caption);
        return;
    }
    ui.menu_button(text, |ui| {
        ui.set_max_width(320.0);
        items.sort_by_key(|item| (item.due.is_none(), item.due));
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for item in items {
                    let when = match item.due {
                        Some(date) if date < today => format!("Overdue · {date}"),
                        Some(date) if date == today => "Due today".into(),
                        Some(date) => format!("Due {date}"),
                        None => "No due date".into(),
                    };
                    let text = format!("{}\n{} · {when}", item.title, item.status);
                    if ui.add(egui::Button::new(text).wrap()).clicked() {
                        *selected = Some(item.target);
                        ui.close();
                    }
                }
            });
    })
    .response
    .on_hover_text(caption);
}

impl HrisApp {
    pub(super) fn employee_summary(
        &self,
        ui: &mut Ui,
        employee: Uuid,
        ready: bool,
    ) -> Option<Target> {
        if self.desktop.product != crate::desktop::Product::Hris {
            return None;
        }
        let today = self.data.company.today();
        let mut s = summary(&self.data, &self.services_state, employee, today)?;
        let mut selected = None;
        let enabled = ready && !self.has_unsaved_edits();
        let compact = ui.available_width() < 580.0 || ui.available_height() < 180.0;
        ui.horizontal_wrapped(|ui| {
            ui.strong("At a glance");
            ui.small(if compact {
                "Visible items only"
            } else {
                "Only records you can access"
            });
            if s.can_load {
                let refresh = if s.requests.is_some() {
                    "Refresh requests"
                } else {
                    "Load requests"
                };
                if ui
                    .add_enabled(enabled, egui::Button::new(refresh).small())
                    .clicked()
                {
                    selected = Some(Target::Load);
                }
            }
        });
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                if let Some(files) = s.files {
                    let help = format!("{}\nOpen 201 files. Each filed document counts once, using its earlier expiry or contract end.", files.label());
                    let text = if compact { format!("Documents ({})", files.filed) } else { files.label() };
                    if ui.button(text).on_hover_text(help).clicked() {
                        selected = Some(Target::Documents);
                    }
                }
                if let Some(tasks) = &mut s.tasks {
                    menu(ui, "Onboarding", tasks, today, compact, &mut selected);
                }
                if let Some(requests) = &mut s.requests {
                    menu(ui, "Requests", requests, today, compact, &mut selected);
                }
            });
        });
        if !enabled && !self.busy {
            ui.small("Save or close your edits to open these records.");
        }
        ui.separator();
        selected
    }

    // Called while the employee form is taken out for rendering. The caller
    // checks the saved draft and contacts; guard other work and recheck scope.
    pub(super) fn open_employee_follow_up(
        &mut self,
        employee: Uuid,
        target: Target,
        ctx: &egui::Context,
    ) -> bool {
        if !self.employee_finder_available()
            || self.busy
            || self.has_unsaved_edits()
            || !summary(
                &self.data,
                &self.services_state,
                employee,
                self.data.company.today(),
            )
            .is_some_and(|s| s.contains(target))
        {
            return false;
        }
        let page = match target {
            Target::Documents => {
                self.document_search.clear();
                self.document_category = None;
                self.show_archived_documents = false;
                self.show_discarded_documents = false;
                if let Some(employee_finder::RecordOrigin::Document(id)) =
                    &mut self.employee_record_origin
                {
                    *id = None;
                }
                self.contacts_section = ContactSection::Documents;
                return false;
            }
            Target::Load => {
                self.send(Command::Services(services::Operation::Refresh));
                return false;
            }
            Target::Task(_) => Page::Hiring,
            Target::Request(_) => Page::Services,
        };
        let from = self.page;
        self.navigate(page, ctx);
        if self.page != page {
            return false;
        }
        match target {
            Target::Task(id) => {
                self.onboarding_state.active = true;
                self.onboarding_state.focused_task = Some(id);
            }
            Target::Request(id) => {
                if !self
                    .services_state
                    .open_for_employee(&self.data, employee, id)
                {
                    return false;
                }
            }
            _ => unreachable!(),
        }
        self.overview_work.visit = None;
        self.employee_visit = Some(Visit {
            employee,
            page: from,
            origin: self.employee_record_origin.take(),
            target,
        });
        self.notice = None;
        true
    }

    fn can_return_to_employee(&self, visit: &Visit) -> bool {
        self.employee_finder_available()
            && self.desktop.product.visible(visit.page, &self.data)
            && search_index::permitted(&self.data, search_index::Target::Employee(visit.employee))
            && match visit.target {
                Target::Task(id) => {
                    self.page == Page::Hiring
                        && self.onboarding_state.active
                        && self.onboarding_state.focused_task == Some(id)
                }
                Target::Request(id) => {
                    self.page == Page::Services && self.services_state.showing(id)
                }
                _ => false,
            }
    }

    fn return_from_follow_up(&mut self, ctx: &egui::Context) -> bool {
        if self.busy
            || self.has_unsaved_edits()
            || !self
                .employee_visit
                .as_ref()
                .is_some_and(|v| self.can_return_to_employee(v))
        {
            return false;
        }
        let visit = self.employee_visit.take().unwrap();
        self.navigate(visit.page, ctx);
        if self.page != visit.page {
            return false;
        }
        match visit.target {
            Target::Task(_) => self.onboarding_state.focused_task = None,
            Target::Request(_) => self.services_state.close_detail(),
            _ => unreachable!(),
        }
        self.open_employee(visit.employee);
        self.employee_record_origin = visit.origin;
        true
    }

    pub(super) fn employee_return(&mut self, ui: &mut Ui) -> bool {
        let Some(visit) = &self.employee_visit else {
            return false;
        };
        if !self.can_return_to_employee(visit) {
            self.employee_visit = None;
            return false;
        }
        let ready = !self.busy && !self.has_unsaved_edits();
        let back = ui
            .add_enabled(ready, egui::Button::new("Back to employee record"))
            .on_disabled_hover_text(
                "Finish the current request or save or cancel your edits first.",
            )
            .clicked();
        ui.add_space(6.0);
        back && self.return_from_follow_up(ui.ctx())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use services::{Audience, Category, Change, Priority, Request, Response};

    fn fixture() -> (Snapshot, Uuid) {
        let mut data = DemoStore::new().data;
        data.access.user_id = Uuid::from_u128(10);
        data.accounts[0].user_id = data.access.user_id;
        let id = data.employees[1].id;
        (data, id)
    }

    #[test]
    fn file_dates_count_each_ready_file_once_and_separate_incomplete_uploads() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let mut f = Files::default();
        for offset in [-1, 0, 30, 31] {
            f.count(
                DocumentState::Ready,
                Some(today + Duration::days(90)),
                Some(today + Duration::days(offset)),
                today,
            );
        }
        f.count(DocumentState::Ready, None, None, today);
        f.count(DocumentState::Pending, Some(today), None, today);
        f.count(DocumentState::Discarded, Some(today), None, today);
        assert_eq!(
            f,
            Files {
                filed: 5,
                past: 1,
                upcoming: 2,
                pending: 1
            }
        );
    }

    #[test]
    fn archived_foreign_and_other_employee_documents_do_not_contribute() {
        let (mut data, id) = fixture();
        let today = data.company.today();
        let now = chrono::Utc::now();
        let file = documents::EmployeeDocument {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            employee_id: id,
            details: documents::DocumentDetails {
                category: DocumentCategory::Contract,
                title: "Sample".into(),
                notes: String::new(),
                issued_on: None,
                expires_on: Some(today),
                contract_start: None,
                contract_end: Some(today),
            },
            original_filename: "sample.pdf".into(),
            mime_type: "application/pdf".into(),
            byte_size: 10,
            sha256: String::new(),
            object_name: String::new(),
            state: DocumentState::Ready,
            archived: false,
            revision: 1,
            created_by: data.access.user_id,
            created_by_name: "Fictional".into(),
            created_at: now,
            updated_at: now,
        };
        data.documents = vec![file.clone(), file.clone(), file.clone(), file];
        data.documents[1].archived = true;
        data.documents[2].employee_id = data.employees[0].id;
        data.documents[3].company_id = Uuid::new_v4();
        let state = services_view::State::default();
        let s = summary(&data, &state, id, today).unwrap();
        assert_eq!(
            s.files,
            Some(Files {
                filed: 1,
                upcoming: 1,
                ..Default::default()
            })
        );
        data.access.role = Role::Manager;
        data.access.employee_id = Some(data.employees[3].id);
        data.access.direct_reports = vec![id];
        assert!(summary(&data, &state, id, today).unwrap().files.is_none());
        data.employees[1].status = EmployeeStatus::Archived;
        assert!(summary(&data, &state, id, today).is_none());
    }

    #[test]
    fn onboarding_rechecks_assignment_open_case_module_and_team() {
        let (mut data, id) = fixture();
        let state = services_view::State::default();
        let today = data.company.today();
        let now = chrono::Utc::now();
        let target = Uuid::new_v4();
        data.onboarding.tasks = vec![crate::onboarding::Task {
            id: target,
            company_id: data.company.id,
            case_id: Uuid::new_v4(),
            employee_id: id,
            employee_name: "Example".into(),
            employee_code: "EMP".into(),
            starts_on: today,
            case_status: "open".into(),
            assigned_employee_id: None,
            title: "Welcome".into(),
            instructions: String::new(),
            due_on: None,
            required: true,
            status: "open".into(),
            revision: 1,
            created_by: data.access.user_id,
            created_at: now,
            updated_at: now,
        }];
        let allowed = |d: &Snapshot| {
            summary(d, &state, id, today).is_some_and(|s| s.contains(Target::Task(target)))
        };
        assert!(allowed(&data));
        data.onboarding.tasks[0].case_status = "closed".into();
        assert!(!allowed(&data));
        data.onboarding.tasks[0].case_status = "open".into();
        data.onboarding.tasks[0].status = "completed".into();
        assert!(!allowed(&data));
        data.onboarding.tasks[0].status = "open".into();
        data.access.role = Role::Manager;
        data.access.employee_id = Some(data.employees[3].id);
        data.access.direct_reports = vec![id];
        assert!(!allowed(&data));
        data.onboarding.tasks[0].assigned_employee_id = data.access.employee_id;
        assert!(allowed(&data));
        data.access.direct_reports.clear();
        assert!(!allowed(&data));
        data.access.direct_reports.push(id);
        data.workspaces.enabled.retain(|m| *m != Module::Hiring);
        assert!(summary(&data, &state, id, today).unwrap().tasks.is_none());
    }

    #[test]
    fn requests_distinguish_unloaded_empty_and_closed_and_recheck_employee() {
        let (data, id) = fixture();
        let today = data.company.today();
        let mut state = services_view::State::default();
        let mut repo = services::Demo::default();
        let mut c = repo.context(&data, Audience::Staff).unwrap();
        let ticket = Uuid::new_v4();
        assert!(
            summary(&data, &state, id, today)
                .unwrap()
                .requests
                .is_none()
        );
        for (change, visible) in [
            (
                Change::Submit {
                    employee_id: id,
                    title: "Example request".into(),
                    category: Category::GeneralSupport,
                    priority: Priority::Normal,
                    body: "Example details".into(),
                },
                true,
            ),
            (
                Change::Progress {
                    status: services::Status::InProgress,
                    body: "Being reviewed".into(),
                },
                true,
            ),
            (
                Change::Progress {
                    status: services::Status::Completed,
                    body: "Review complete".into(),
                },
                false,
            ),
        ] {
            let request = Request::new(&data.access, &c, ticket, change).unwrap();
            c = repo.save(&data, Audience::Staff, &request).unwrap().context;
            state
                .accept(
                    Response {
                        context: c.clone(),
                        receipt: None,
                    },
                    &data,
                )
                .unwrap();
            let other = data.employees[0].id;
            assert!(
                summary(&data, &state, other, today)
                    .unwrap()
                    .requests
                    .unwrap()
                    .is_empty()
            );
            assert!(!state.open_for_employee(&data, other, ticket));
            assert_eq!(
                summary(&data, &state, id, today)
                    .unwrap()
                    .contains(Target::Request(ticket)),
                visible
            );
            assert_eq!(state.open_for_employee(&data, id, ticket), visible);
            state.close_detail();
        }
        state.clear_context();
        assert!(
            summary(&data, &state, id, today)
                .unwrap()
                .requests
                .is_none()
        );
    }

    #[test]
    fn direct_reports_do_not_grant_request_access_and_changed_identity_invalidates_the_context() {
        let (mut data, id) = fixture();
        let mut repo = services::Demo::default();
        let mut state = services_view::State::default();
        let today = data.company.today();
        let c = repo.context(&data, Audience::Staff).unwrap();
        let ticket = Uuid::new_v4();
        let r = Request::new(
            &data.access,
            &c,
            ticket,
            Change::Submit {
                employee_id: id,
                title: "Private request".into(),
                category: Category::GeneralSupport,
                priority: Priority::Normal,
                body: "Example details".into(),
            },
        )
        .unwrap();
        let context = repo.save(&data, Audience::Staff, &r).unwrap().context;
        state
            .accept(
                Response {
                    context,
                    receipt: None,
                },
                &data,
            )
            .unwrap();
        data.access.role = Role::Manager;
        data.access.user_id = Uuid::from_u128(12);
        data.access.employee_id = Some(data.employees[3].id);
        data.access.direct_reports = vec![id];
        assert!(
            summary(&data, &state, id, today)
                .unwrap()
                .requests
                .is_none()
        );
        assert!(!state.open_for_employee(&data, id, ticket));
        let context = repo.context(&data, Audience::Staff).unwrap();
        state
            .accept(
                Response {
                    context,
                    receipt: None,
                },
                &data,
            )
            .unwrap();
        assert!(
            summary(&data, &state, id, today)
                .unwrap()
                .requests
                .unwrap()
                .is_empty()
        );
        data.mode = Mode::SignedOut;
        assert!(summary(&data, &state, id, today).is_none());
    }
}
