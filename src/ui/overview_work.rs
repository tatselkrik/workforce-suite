use super::*;
use crate::{learning, performance, recruiting, services};
use chrono::{DateTime, Utc};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Target {
    Interview(Uuid),
    Onboarding(Uuid),
    Service(Uuid),
    Appraisal(Uuid),
    Training { id: Uuid, employee: Uuid },
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
enum Category {
    #[default]
    All,
    Interviews,
    Onboarding,
    Services,
    Appraisals,
    Training,
}
impl Category {
    const ALL: [Self; 6] = [
        Self::All,
        Self::Interviews,
        Self::Onboarding,
        Self::Services,
        Self::Appraisals,
        Self::Training,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Interviews => "Interview feedback",
            Self::Onboarding => "Onboarding",
            Self::Services => "Services",
            Self::Appraisals => "Appraisals",
            Self::Training => "Training",
        }
    }
    fn matches(self, target: Target) -> bool {
        self == Self::All
            || self
                == match target {
                    Target::Interview(_) => Self::Interviews,
                    Target::Onboarding(_) => Self::Onboarding,
                    Target::Service(_) => Self::Services,
                    Target::Appraisal(_) => Self::Appraisals,
                    Target::Training { .. } => Self::Training,
                }
    }
}

#[derive(Default)]
pub(super) struct State {
    actor: Option<crate::access::Access>,
    services_requested: bool,
    category: Category,
    pager: ListPager,
    pub visit: Option<Target>,
}
impl State {
    fn reconcile(&mut self, access: &crate::access::Access) {
        if self.actor.as_ref() != Some(access) {
            *self = Self {
                actor: Some(access.clone()),
                ..Self::default()
            };
        }
    }
}
struct Item {
    target: Target,
    title: String,
    person: String,
    status: String,
    date: Option<NaiveDate>,
    interview: bool,
}
impl Item {
    fn overdue(&self, today: NaiveDate) -> bool {
        !self.interview && self.date.is_some_and(|date| date < today)
    }
    fn date_label(&self, today: NaiveDate) -> String {
        match self.date {
            Some(date) if self.interview => format!("Interview {date}"),
            Some(date) if date < today => format!("Overdue · {date}"),
            Some(date) if date == today => format!("Due today · {date}"),
            Some(date) => format!("Due {date}"),
            None => "No due date".into(),
        }
    }
}

pub(super) fn assigned_services<'a>(
    data: &'a Snapshot,
    context: Option<&'a services::Context>,
) -> impl Iterator<Item = &'a services::Ticket> {
    context
        .filter(|c| {
            c.company_id == data.company.id
                && c.user_id == data.access.user_id
                && Some(c.employee_id) == data.access.employee_id
                && c.audience == services::Audience::Staff
                && services::admitted(&data.access, c.audience)
        })
        .into_iter()
        .flat_map(move |c| {
            c.requests.iter().filter(move |t| {
                t.company_id == data.company.id
                    && t.assignee_user_id == Some(data.access.user_id)
                    && t.status.active()
                    && c.visible(t, &data.access)
            })
        })
}

fn rows(data: &Snapshot, context: Option<&services::Context>, now: DateTime<Utc>) -> Vec<Item> {
    if data.mode == Mode::SignedOut
        || data.company.id != data.access.company_id
        || !data.access.uses_desktop()
    {
        return Vec::new();
    }
    let mut items = Vec::new();
    let own = data.access.employee_id;
    if workspaces::hiring(data) {
        let feedback: HashSet<_> = data
            .recruiting
            .feedback
            .iter()
            .filter(|f| f.company_id == data.company.id && f.author_id == data.access.user_id)
            .map(|f| f.interview_id)
            .collect();
        for i in &data.recruiting.interviews {
            if i.company_id == data.company.id
                && i.can_record_feedback(own, now)
                && !feedback.contains(&i.id)
                && recruiting::interview(data, i.id).is_ok()
            {
                items.push(Item {
                    target: Target::Interview(i.id),
                    title: i.title.clone(),
                    person: i.applicant_name.clone(),
                    status: "Feedback pending".into(),
                    date: Some(i.starts_at.with_timezone(&data.company.tz()).date_naive()),
                    interview: true,
                });
            }
        }
        for t in &data.onboarding.tasks {
            if own.is_some()
                && t.assigned_employee_id == own
                && t.visible_to(data)
                && t.status == "open"
                && t.case_status == "open"
            {
                items.push(Item {
                    target: Target::Onboarding(t.id),
                    title: t.title.clone(),
                    person: t.employee_name.clone(),
                    status: "Onboarding task".into(),
                    date: t.due_on,
                    interview: false,
                });
            }
        }
    }
    for t in assigned_services(data, context) {
        items.push(Item {
            target: Target::Service(t.id),
            title: t.title.clone(),
            person: t.requester_name.clone(),
            status: format!("Service · {}", t.status.label()),
            date: t.due_on,
            interview: false,
        });
    }
    let active = |id| {
        data.employees.iter().any(|e| {
            e.id == id && e.company_id == data.company.id && e.status == EmployeeStatus::Active
        })
    };
    if workspaces::development(data) {
        for r in &data.performance.reviews {
            if !active(r.employee_id) || performance::review(data, r.id).is_err() {
                continue;
            }
            let assessment = r.status == "draft"
                && performance::can_assess(data, r)
                && data.performance.cycles.iter().any(|c| {
                    c.id == r.cycle_id && c.company_id == data.company.id && c.status == "open"
                });
            let publication = r.status == "submitted"
                && performance::PerformanceAction::ReviewStatus {
                    id: r.id,
                    revision: r.revision,
                    status: "published".into(),
                    reason: "Check available follow-up".into(),
                }
                .payload(data)
                .is_ok();
            if assessment || publication {
                items.push(Item {
                    target: Target::Appraisal(r.id),
                    title: r.cycle_name.clone(),
                    person: r.employee_name.clone(),
                    status: if publication {
                        "Awaiting publication"
                    } else {
                        "Appraisal assessment"
                    }
                    .into(),
                    date: Some(r.due_on),
                    interview: false,
                });
            }
        }
        for t in &data.learning.training {
            if t.company_id == data.company.id
                && active(t.employee_id)
                && ["assigned", "in_progress"].contains(&t.status.as_str())
                && learning::training(data, t.id).is_ok()
            {
                items.push(Item {
                    target: Target::Training {
                        id: t.id,
                        employee: t.employee_id,
                    },
                    title: t.title.clone(),
                    person: t.employee_name.clone(),
                    status: format!("Training · {}", t.status.replace('_', " ")),
                    date: t.due_on,
                    interview: false,
                });
            }
        }
    }
    let today = now.with_timezone(&data.company.tz()).date_naive();
    items.sort_by(|a, b| {
        (
            !a.overdue(today),
            a.date.unwrap_or(NaiveDate::MAX),
            &a.title,
            a.target,
        )
            .cmp(&(
                !b.overdue(today),
                b.date.unwrap_or(NaiveDate::MAX),
                &b.title,
                b.target,
            ))
    });
    items
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    pub(in crate::ui) fn fixture() -> (Snapshot, DateTime<Utc>) {
        let mut data = DemoStore::new().data;
        data.access.user_id = Uuid::from_u128(24001);
        data.accounts[0].user_id = data.access.user_id;
        let now: DateTime<Utc> = "2026-12-10T02:00:00Z".parse().unwrap();
        let company = data.company.id;
        let own = data.access.employee_id.unwrap();
        if !data
            .recruiting
            .interviewers
            .iter()
            .any(|i| i.employee_id == own)
        {
            data.recruiting.interviewers.push(recruiting::Interviewer {
                employee_id: own,
                full_name: "Fictional reviewer".into(),
                role: Role::Administrator,
                roles: None,
            });
        }
        let employee = data.employees.iter().find(|e| e.id != own).unwrap().id;
        data.employees
            .iter_mut()
            .find(|e| e.id == employee)
            .unwrap()
            .reports_to = Some(own);
        let task = json!({"id":Uuid::from_u128(24002), "company_id":company,
            "case_id":Uuid::from_u128(24003),"employee_id":employee,
            "employee_name":"Fictional colleague","employee_code":"EMP-TEST",
            "starts_on":"2026-12-10","case_status":"open","assigned_employee_id":own,
            "title":"Prepare welcome checklist","instructions":"Fictional task",
            "due_on":"2026-12-09","required":true,"status":"open","revision":1,
            "created_by":data.access.user_id,"created_at":now,"updated_at":now});
        data.onboarding
            .tasks
            .push(serde_json::from_value(task).unwrap());
        data.recruiting.interviews.push(recruiting::Interview {
            id: Uuid::from_u128(24004),
            company_id: company,
            applicant_id: Uuid::new_v4(),
            interviewer_employee_id: own,
            applicant_name: "Fictional applicant".into(),
            position: "Support associate".into(),
            title: "Interview follow-up".into(),
            starts_at: now - Duration::hours(20),
            ends_at: now - Duration::hours(19),
            timezone: "Asia/Manila".into(),
            location: String::new(),
            brief: String::new(),
            status: recruiting::InterviewStatus::Scheduled,
            revision: 1,
            created_by: data.access.user_id,
            created_at: now,
            updated_at: now,
        });
        let training = json!({"id":Uuid::from_u128(24005),"company_id":company,
            "employee_id":employee,"employee_name":"Fictional colleague","employee_code":"EMP-TEST",
            "title":"Service training","provider":"Internal","starts_on":null,"ends_on":null,
            "due_on":"2026-12-10","required":true,"status":"assigned","progress_note":"",
            "completed_on":null,"learning_minutes":null,"outcome":"","revision":1,
            "created_by":data.access.user_id,"created_at":now,"updated_at":now});
        data.learning
            .training
            .push(serde_json::from_value(training).unwrap());
        (data, now)
    }
    fn targets(data: &Snapshot, now: DateTime<Utc>) -> Vec<Target> {
        rows(data, None, now)
            .into_iter()
            .map(|i| i.target)
            .collect()
    }
    pub(in crate::ui) fn add_appraisal(data: &mut Snapshot, now: DateTime<Utc>) -> Uuid {
        let person = data.learning.training[0].employee_id;
        let cycle_id = Uuid::from_u128(24006);
        data.performance.cycles.push(
            serde_json::from_value(json!({
            "id":cycle_id,"company_id":data.company.id,"name":"Fictional review cycle",
            "starts_on":"2026-10-01","ends_on":"2026-11-30","due_on":"2026-12-08",
            "status":"open","revision":1,"created_by":data.access.user_id,
            "created_at":now,"updated_at":now}))
            .unwrap(),
        );
        let id = Uuid::from_u128(24007);
        data.performance.reviews.push(
            serde_json::from_value(json!({
            "id":id,"company_id":data.company.id,"cycle_id":cycle_id,"employee_id":person,
            "employee_name":"Fictional colleague","employee_code":"EMP-TEST",
            "cycle_name":"Fictional review cycle","starts_on":"2026-10-01",
            "ends_on":"2026-11-30","due_on":"2026-12-08",
            "reviewer_employee_id":data.access.employee_id,"reviewer_name":"Fictional reviewer",
            "rating":3,"assessment":"Fictional assessment","strengths":"","development":"",
            "goals_snapshot":[],"status":"draft","submitted_at":null,"published_at":null,
            "published_by":null,"revision":1,"created_by":data.access.user_id,
            "created_at":now,"updated_at":now}))
            .unwrap(),
        );
        id
    }
    fn manager(data: &mut Snapshot) {
        data.access.role = Role::Manager;
        data.access.staff_contract_version = 0;
        data.access.staff_context = None;
    }

    #[test]
    fn own_work_orders_deadlines_and_labels_interview_dates_without_inventing_due_dates() {
        let (mut data, now) = fixture();
        let items = rows(&data, None, now);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].target, Target::Onboarding(Uuid::from_u128(24002)));
        assert!(items[0].date_label(now.date_naive()).starts_with("Overdue"));
        let interview = items
            .iter()
            .find(|i| matches!(i.target, Target::Interview(_)))
            .unwrap();
        assert!(!interview.overdue(now.date_naive()));
        assert!(
            interview
                .date_label(now.date_naive())
                .starts_with("Interview ")
        );
        data.onboarding.tasks[0].due_on = None;
        let items = rows(&data, None, now);
        assert_eq!(
            items.last().unwrap().date_label(now.date_naive()),
            "No due date"
        );
    }
    #[test]
    fn interviews_require_current_assignment_started_time_and_own_feedback_absence() {
        let (mut data, now) = fixture();
        let id = data.recruiting.interviews[0].id;
        data.recruiting.interviews[0].starts_at = now + Duration::seconds(1);
        assert!(!targets(&data, now).contains(&Target::Interview(id)));
        data.recruiting.interviews[0].starts_at = now;
        data.recruiting.interviews[0].status = recruiting::InterviewStatus::Completed;
        assert!(targets(&data, now).contains(&Target::Interview(id)));
        data.recruiting.feedback.push(recruiting::Feedback {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            interview_id: id,
            author_id: Uuid::new_v4(),
            author_name: "Fictional reviewer".into(),
            author_role: Role::Manager,
            rating: 3,
            recommendation: Default::default(),
            assessment: "Fictional feedback".into(),
            revision: 1,
            submitted_at: now,
            updated_at: now,
        });
        assert!(targets(&data, now).contains(&Target::Interview(id)));
        data.recruiting.feedback[0].author_id = data.access.user_id;
        data.recruiting.feedback[0].company_id = Uuid::new_v4();
        assert!(targets(&data, now).contains(&Target::Interview(id)));
        data.recruiting.feedback[0].company_id = data.company.id;
        assert!(!targets(&data, now).contains(&Target::Interview(id)));
        data.recruiting.feedback.clear();
        data.recruiting.interviews[0].interviewer_employee_id = Uuid::new_v4();
        assert!(!targets(&data, now).contains(&Target::Interview(id)));
    }
    #[test]
    fn onboarding_is_assigned_only_even_for_hr_and_can_cross_team_without_loading_hire_details() {
        let (mut data, now) = fixture();
        manager(&mut data);
        let target = Target::Onboarding(data.onboarding.tasks[0].id);
        data.employees.clear();
        assert!(targets(&data, now).contains(&target));
        data.onboarding.tasks[0].assigned_employee_id = Some(Uuid::new_v4());
        data.access.role = Role::Administrator;
        assert!(!targets(&data, now).contains(&target));
        data.onboarding.tasks[0].assigned_employee_id = data.access.employee_id;
        for (status, case) in [("completed", "open"), ("open", "completed")] {
            data.onboarding.tasks[0].status = status.into();
            data.onboarding.tasks[0].case_status = case.into();
            assert!(!targets(&data, now).contains(&target));
        }
    }
    #[test]
    fn training_rechecks_current_team_archive_status_and_terminal_state() {
        let (mut data, now) = fixture();
        manager(&mut data);
        let id = data.learning.training[0].id;
        let person = data.learning.training[0].employee_id;
        let target = Target::Training {
            id,
            employee: person,
        };
        assert!(targets(&data, now).contains(&target));
        data.employees
            .iter_mut()
            .find(|e| e.id == person)
            .unwrap()
            .reports_to = None;
        assert!(!targets(&data, now).contains(&target));
        data.employees
            .iter_mut()
            .find(|e| e.id == person)
            .unwrap()
            .reports_to = data.access.employee_id;
        data.employees
            .iter_mut()
            .find(|e| e.id == person)
            .unwrap()
            .status = EmployeeStatus::Archived;
        assert!(!targets(&data, now).contains(&target));
        data.employees
            .iter_mut()
            .find(|e| e.id == person)
            .unwrap()
            .status = EmployeeStatus::Active;
        for status in ["completed", "cancelled"] {
            data.learning.training[0].status = status.into();
            assert!(!targets(&data, now).contains(&target));
        }
    }
    #[test]
    fn hidden_modules_signed_out_and_wrong_company_do_not_leave_followups() {
        let (mut data, now) = fixture();
        data.workspaces
            .enabled
            .retain(|m| ![Module::Hiring, Module::Development].contains(m));
        assert!(rows(&data, None, now).is_empty());
        let (mut data, now) = fixture();
        data.access.company_id = Uuid::new_v4();
        assert!(rows(&data, None, now).is_empty());
        let (mut data, now) = fixture();
        data.mode = Mode::SignedOut;
        assert!(rows(&data, None, now).is_empty());
        data.mode = Mode::Demo;
        data.access.role = Role::Employee;
        data.access.staff_context = None;
        assert!(rows(&data, None, now).is_empty());
    }
    #[test]
    fn services_use_current_handler_not_requester_or_line_manager_and_reject_other_contexts() {
        let (data, now) = fixture();
        let mut context = services::Demo::default()
            .context(&data, services::Audience::Staff)
            .unwrap();
        context.requests.push(services::Ticket {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            employee_id: data.access.employee_id.unwrap(),
            requester_code: "EMP-TEST".into(),
            requester_name: "Fictional employee".into(),
            created_by: data.access.user_id,
            assignee_user_id: None,
            assignee_name: None,
            code: "SR-TEST".into(),
            title: "Fictional request".into(),
            category: services::Category::GeneralSupport,
            priority: services::Priority::Normal,
            status: services::Status::Submitted,
            due_on: Some(now.date_naive()),
            revision: 1,
            created_at: now,
            updated_at: now,
        });
        let service_count = |c: &services::Context| {
            let count = rows(&data, Some(c), now)
                .iter()
                .filter(|i| matches!(i.target, Target::Service(_)))
                .count();
            assert_eq!(
                count,
                super::super::hr_calendar::service_count_for_test(&data, c, now.date_naive())
            );
            count
        };
        assert_eq!(service_count(&context), 0);
        context.requests[0].assignee_user_id = Some(data.access.user_id);
        assert_eq!(service_count(&context), 1);
        context.requests[0].status = services::Status::Completed;
        assert_eq!(service_count(&context), 0);
        context.requests[0].status = services::Status::WaitingOnEmployee;
        assert_eq!(service_count(&context), 1);
        context.user_id = Uuid::new_v4();
        assert_eq!(service_count(&context), 0);
        context.user_id = data.access.user_id;
        context.requests[0].company_id = Uuid::new_v4();
        assert_eq!(service_count(&context), 0);
    }
    #[test]
    fn changed_actor_or_permissions_reset_queue_navigation_and_one_shot_load_state() {
        let (mut data, _) = fixture();
        let mut state = State::default();
        state.reconcile(&data.access);
        state.category = Category::Training;
        state.pager.page = 3;
        state.services_requested = true;
        state.visit = Some(Target::Interview(Uuid::new_v4()));
        state.reconcile(&data.access);
        assert_eq!(state.category, Category::Training);
        assert!(state.visit.is_some());
        data.access.role = Role::Manager;
        state.reconcile(&data.access);
        assert_eq!(state.category, Category::All);
        assert_eq!(state.pager.page, 0);
        assert!(!state.services_requested && state.visit.is_none());
    }
    #[test]
    fn appraisal_assignments_recheck_current_team_cycle_and_independent_publication() {
        let (mut data, now) = fixture();
        let target = Target::Appraisal(add_appraisal(&mut data, now));
        manager(&mut data);
        assert!(targets(&data, now).contains(&target));
        data.performance.reviews[0].reviewer_employee_id = Uuid::new_v4();
        assert!(!targets(&data, now).contains(&target));
        data.performance.reviews[0].reviewer_employee_id = data.access.employee_id.unwrap();
        let person = data.performance.reviews[0].employee_id;
        data.employees
            .iter_mut()
            .find(|e| e.id == person)
            .unwrap()
            .reports_to = None;
        assert!(!targets(&data, now).contains(&target));
        data.employees
            .iter_mut()
            .find(|e| e.id == person)
            .unwrap()
            .reports_to = data.access.employee_id;
        data.performance.cycles[0].status = "closed".into();
        assert!(!targets(&data, now).contains(&target));
        data.performance.cycles[0].status = "open".into();
        data.performance.reviews[0].status = "submitted".into();
        assert!(!targets(&data, now).contains(&target));
        data.access.role = Role::Administrator;
        assert!(targets(&data, now).contains(&target));
        data.performance.reviews[0].employee_id = data.access.employee_id.unwrap();
        assert!(!targets(&data, now).contains(&target));
        data.performance.reviews[0].employee_id = person;
        data.performance.reviews[0].status = "published".into();
        assert!(!targets(&data, now).contains(&target));
    }
    #[test]
    fn service_snapshot_binding_expires_on_permission_or_identity_change() {
        let (mut data, _) = fixture();
        let context = services::Demo::default()
            .context(&data, services::Audience::Staff)
            .unwrap();
        let mut state = services_view::State::default();
        state
            .accept(
                services::Response {
                    context,
                    receipt: None,
                },
                &data,
            )
            .unwrap();
        assert!(state.overview_context(&data).is_some());
        data.access.role = Role::Manager;
        assert!(state.overview_context(&data).is_none());
        assert!(!state.open_assigned(&data, Uuid::new_v4()));
        state.clear_context();
        assert!(state.overview_context(&data).is_none());
    }
}

impl HrisApp {
    pub(super) fn overview_my_work(&mut self, ui: &mut Ui) {
        self.overview_work.reconcile(&self.data.access);
        let pending = self.services_state.overview_context(&self.data).is_none();
        if pending
            && !self.overview_work.services_requested
            && !self.busy
            && !self.has_unsaved_edits()
            && services::admitted(&self.data.access, services::Audience::Staff)
        {
            self.overview_work.services_requested = true;
            self.send(Command::Services(services::Operation::Refresh));
        }
        let items = rows(
            &self.data,
            self.services_state.overview_context(&self.data),
            Utc::now(),
        );
        let today = self.data.company.today();
        let can_open = !self.busy && !self.has_unsaved_edits();
        let mut open = None;
        card(ui, |ui| {
            ui.heading("My work today");
            ui.label(
                RichText::new(
                    "Your assignments and training follow-ups. Overdue deadlines appear first.",
                )
                .small()
                .color(muted(ui)),
            );
            let before = self.overview_work.category;
            ui.horizontal_wrapped(|ui| {
                for category in Category::ALL {
                    let count = items.iter().filter(|i| category.matches(i.target)).count();
                    let count_label =
                        if pending && matches!(category, Category::All | Category::Services) {
                            format!("{} ({count}+)", category.label())
                        } else {
                            format!("{} ({count})", category.label())
                        };
                    ui.selectable_value(&mut self.overview_work.category, category, count_label);
                }
            });
            if before != self.overview_work.category {
                self.overview_work.pager = ListPager::default();
            }
            if pending {
                if self.busy {
                    ui.label("Loading assigned service requests…");
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Service assignments have not been loaded.");
                        if ui
                            .add_enabled(can_open, egui::Button::new("Load service assignments"))
                            .clicked()
                        {
                            self.overview_work.services_requested = true;
                            self.send(Command::Services(services::Operation::Refresh));
                        }
                    });
                }
            }
            let visible: Vec<_> = items
                .iter()
                .filter(|i| self.overview_work.category.matches(i.target))
                .collect();
            self.overview_work
                .pager
                .controls(ui, visible.len(), "follow-ups");
            if visible.is_empty() {
                if !pending
                    || !matches!(
                        self.overview_work.category,
                        Category::All | Category::Services
                    )
                {
                    empty(ui, "No open follow-ups in this category.");
                }
            } else {
                egui::ScrollArea::vertical()
                    .id_salt(("overview-work", self.overview_work.category))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .min_scrolled_height(190.0)
                    .max_height(245.0)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for item in &visible[self.overview_work.pager.range(visible.len())] {
                            ui.push_id(item.target, |ui| {
                                let label = format!("{} · {}", item.title, item.person);
                                if ui
                                    .add_enabled(
                                        can_open,
                                        egui::Button::new(&label)
                                            .wrap_mode(egui::TextWrapMode::Truncate),
                                    )
                                    .on_hover_text(&label)
                                    .clicked()
                                {
                                    open = Some(item.target);
                                }
                                let detail =
                                    format!("{} · {}", item.status, item.date_label(today));
                                ui.add(
                                    egui::Label::new(RichText::new(&detail).small().color(
                                        if item.overdue(today) {
                                            design::palette(ui).warning
                                        } else {
                                            muted(ui)
                                        },
                                    ))
                                    .truncate(),
                                )
                                .on_hover_text(detail);
                                ui.add_space(4.0);
                            });
                        }
                    });
            }
        });
        if let Some(target) = open {
            self.open_my_work(target, ui.ctx());
        }
    }

    fn open_my_work(&mut self, target: Target, ctx: &egui::Context) {
        if self.busy
            || self.has_unsaved_edits()
            || !rows(
                &self.data,
                self.services_state.overview_context(&self.data),
                Utc::now(),
            )
            .iter()
            .any(|item| item.target == target)
        {
            return;
        }
        if self.open_work_record(target, ctx) {
            self.overview_work.visit = Some(target);
        }
    }

    pub(super) fn open_work_record(&mut self, target: Target, ctx: &egui::Context) -> bool {
        let page = match target {
            Target::Interview(_) | Target::Onboarding(_) => Page::Hiring,
            Target::Service(_) => Page::Services,
            Target::Appraisal(_) | Target::Training { .. } => Page::Employees,
        };
        self.navigate(page, ctx);
        if self.page != page {
            return false;
        }
        match target {
            Target::Interview(id) => {
                self.onboarding_state.active = false;
                self.recruiting_state.agenda = true;
                self.recruiting_state.detail = Some(id);
            }
            Target::Onboarding(id) => {
                self.onboarding_state.active = true;
                self.onboarding_state.focused_task = Some(id);
            }
            Target::Service(id) => {
                if !self.services_state.open_assigned(&self.data, id) {
                    return false;
                }
            }
            Target::Appraisal(id) => {
                self.employee_view = EmployeeView::Development;
                self.performance_state.open_notice(id);
            }
            Target::Training { id, employee } => {
                self.employee_view = EmployeeView::Development;
                self.performance_state.open_learning_notice(false);
                self.learning_state.open_notice(employee, id, false);
            }
        }
        true
    }

    fn my_work_target_open(&self, target: Target) -> bool {
        match target {
            Target::Interview(id) => {
                self.page == Page::Hiring
                    && !self.onboarding_state.active
                    && self.recruiting_state.detail == Some(id)
            }
            Target::Onboarding(id) => {
                self.page == Page::Hiring
                    && self.onboarding_state.active
                    && self.onboarding_state.focused_task == Some(id)
            }
            Target::Service(id) => self.page == Page::Services && self.services_state.showing(id),
            Target::Appraisal(id) => {
                self.page == Page::Employees
                    && self.employee_view == EmployeeView::Development
                    && self.performance_state.showing_review(id)
            }
            Target::Training { id, .. } => {
                self.page == Page::Employees
                    && self.employee_view == EmployeeView::Development
                    && self.performance_state.showing_training()
                    && self.learning_state.showing_training(id)
            }
        }
    }
    pub(super) fn my_work_has_draft(&self) -> bool {
        self.overview_work
            .visit
            .is_some_and(|target| self.my_work_target_open(target))
            && self.has_unsaved_edits()
    }
    pub(super) fn my_work_navigation(&mut self, ui: &mut Ui) -> bool {
        self.overview_work.reconcile(&self.data.access);
        let Some(target) = self.overview_work.visit else {
            return false;
        };
        if !self.my_work_target_open(target) {
            self.overview_work.visit = None;
            return false;
        }
        let draft = self.my_work_has_draft();
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            back = ui
                .add_enabled(!self.busy && !draft, egui::Button::new("Back to Overview"))
                .clicked();
            if draft {
                ui.label("Save or cancel your edits before returning.");
            }
        });
        ui.add_space(8.0);
        if back {
            self.navigate(Page::Overview, ui.ctx());
            ui.ctx().request_repaint();
        }
        back
    }
}
