use super::*;
use crate::onboarding::{self, HireDraft, HiringAction, OfferDraft, OfferStatus, TaskDraft};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TaskStatus {
    #[default]
    Open,
    Overdue,
    DueToday,
    All,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TaskAssignee {
    #[default]
    Anyone,
    Unassigned,
    Me,
}

#[derive(Default)]
struct TaskFilters {
    status: TaskStatus,
    assignee: TaskAssignee,
    query: String,
}

fn open_task(task: &onboarding::Task) -> bool {
    task.status == "open" && task.case_status == "open"
}

impl TaskFilters {
    fn saved(&self)->crate::queue_views::Filters {
        crate::queue_views::Filters::Onboarding{query:self.query.clone(),status:match self.status{
            TaskStatus::Open=>"open",TaskStatus::Overdue=>"overdue",TaskStatus::DueToday=>"today",TaskStatus::All=>"all"}.into(),
            assignee:match self.assignee{TaskAssignee::Anyone=>"any",TaskAssignee::Unassigned=>"unassigned",TaskAssignee::Me=>"mine"}.into()}
    }
    fn apply_saved(&mut self,f:crate::queue_views::Filters) {
        if let crate::queue_views::Filters::Onboarding{query,status,assignee}=f {
            self.query=query;self.status=match status.as_str(){"overdue"=>TaskStatus::Overdue,"today"=>TaskStatus::DueToday,"all"=>TaskStatus::All,_=>TaskStatus::Open};
            self.assignee=match assignee.as_str(){"mine"=>TaskAssignee::Me,"unassigned"=>TaskAssignee::Unassigned,_=>TaskAssignee::Anyone};
        }
    }
    fn rows<'a>(&self, data: &'a Snapshot, today: NaiveDate) -> Vec<&'a onboarding::Task> {
        let query = self.query.trim().to_lowercase();
        let mut rows = data
            .onboarding
            .tasks
            .iter()
            .filter(|task| task.visible_to(data))
            .filter(|task| match self.status {
                TaskStatus::Open => open_task(task),
                TaskStatus::Overdue => open_task(task) && task.due_on.is_some_and(|d| d < today),
                TaskStatus::DueToday => open_task(task) && task.due_on == Some(today),
                TaskStatus::All => true,
            })
            .filter(|task| match self.assignee {
                TaskAssignee::Anyone => true,
                TaskAssignee::Unassigned => task.assigned_employee_id.is_none(),
                TaskAssignee::Me => data
                    .access
                    .employee_id
                    .is_some_and(|id| task.assigned_employee_id == Some(id)),
            })
            .filter(|task| {
                query.is_empty()
                    || [&task.employee_name, &task.employee_code, &task.title]
                        .iter()
                        .any(|label| label.to_lowercase().contains(&query))
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|task| (!open_task(task), task.due_on.is_none(), task.due_on, task.id));
        rows
    }

    fn controls(&mut self, ui: &mut Ui, hr: bool) {
        ui.horizontal_wrapped(|ui| {
            for (status, label) in [
                (TaskStatus::Open, "Open"),
                (TaskStatus::Overdue, "Overdue"),
                (TaskStatus::DueToday, "Due today"),
                (TaskStatus::All, "All statuses"),
            ] {
                ui.selectable_value(&mut self.status, status, label);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id_salt("onboarding-task-search")
                    .hint_text("Name, code or task")
                    .desired_width(185.0),
            );
            if hr {
                let options = [
                    (TaskAssignee::Anyone, "Any assignee"),
                    (TaskAssignee::Unassigned, "Unassigned"),
                    (TaskAssignee::Me, "Assigned to me"),
                ];
                let label = options
                    .iter()
                    .find(|(owner, _)| *owner == self.assignee)
                    .map_or("Any assignee", |(_, label)| *label);
                egui::ComboBox::from_id_salt("onboarding-task-assignee")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (owner, label) in options {
                            ui.selectable_value(&mut self.assignee, owner, label);
                        }
                    });
            }
            if (self.status != TaskStatus::Open || self.assignee != TaskAssignee::Anyone
                || !self.query.is_empty()) && ui.button("Clear filters").clicked()
            {
                *self = Self::default();
            }
        });
    }
}

#[derive(Default)]
pub(super) struct State {
    pub active: bool,
    pub offer_form: Option<OfferDraft>,
    pub hire_form: Option<HireDraft>,
    pub task_form: Option<TaskDraft>,
    pub decision: Option<HiringAction>,
    pub pending: Option<HiringAction>,
    pub case_id: Option<Uuid>,
    pub focused_task: Option<Uuid>,
    pub show_completed: bool,
    pub search: String,
    follow_ups: bool,
    task_filters: TaskFilters,
}
impl State {
    pub fn editing(&self) -> bool {
        self.offer_form.is_some()
            || self.hire_form.is_some()
            || self.task_form.is_some()
            || self.decision.is_some()
    }
    pub fn accept(&mut self, data: &Snapshot) -> bool {
        let Some(a) = self.pending.take() else {
            return true;
        };
        if !a.saved(data) {
            return false;
        }
        if let HiringAction::Hire(d) = &a {
            self.case_id = Some(d.id);
        }
        self.offer_form = None;
        self.hire_form = None;
        self.task_form = None;
        self.decision = None;
        true
    }
}
fn reason_mut(a: &mut HiringAction) -> &mut String {
    match a {
        HiringAction::OfferSave(d) => &mut d.reason,
        HiringAction::Hire(d) => &mut d.reason,
        HiringAction::TaskSave(d) => &mut d.reason,
        HiringAction::OfferStatus { reason, .. }
        | HiringAction::TaskStatus { reason, .. }
        | HiringAction::CaseStatus { reason, .. } => reason,
    }
}
fn decision_title(a: &HiringAction) -> String {
    match a {
        HiringAction::OfferStatus { status, .. } => match status {
            OfferStatus::Approved => "Approve and lock these offer terms",
            OfferStatus::Sent => "Record external offer delivery",
            OfferStatus::Accepted => "Record candidate acceptance",
            OfferStatus::Declined => "Record candidate decline",
            OfferStatus::Withdrawn => "Withdraw this offer",
            _ => "Update offer",
        }
        .into(),
        HiringAction::TaskStatus { status, .. } => format!("Set task to {status}"),
        HiringAction::CaseStatus { status, .. } => format!("Set onboarding to {status}"),
        _ => "Save hiring change".into(),
    }
}
impl HrisApp {
    fn send_onboarding(&mut self, a: HiringAction) {
        self.onboarding_state.pending = Some(a.clone());
        self.send(Command::Change(Action::Onboarding(a)));
    }
    fn hiring_decision(&mut self, ui: &mut Ui) -> bool {
        let Some(mut a) = self.onboarding_state.decision.take() else {
            return false;
        };
        let mut discard = false;
        let mut save = false;
        card(ui, |ui| {
            ui.label(RichText::new(decision_title(&a)).strong().size(18.0));
            if matches!(
                a,
                HiringAction::OfferStatus {
                    status: OfferStatus::Sent,
                    ..
                }
            ) {
                ui.label("Record delivery after sending the offer through your company’s chosen channel.");
            }
            if matches!(
                a,
                HiringAction::OfferStatus {
                    status: OfferStatus::Accepted,
                    ..
                }
            ) {
                ui.label("Record acceptance only after receiving the candidate’s confirmation. Hiring is a separate step.");
            }
            field(
                ui,
                "Reason / evidence reference *",
                reason_mut(&mut a),
                "Keep the reason specific; original history is retained",
            );
            let valid = a.payload(&self.data);
            if let Err(e) = &valid {
                ui.label(RichText::new(e.to_string()).color(muted(ui)));
            }
            ui.horizontal_wrapped(|ui| {
                save = ui
                    .add_enabled(valid.is_ok(), egui::Button::new("Confirm and save"))
                    .clicked();
                discard = ui.button("Cancel change").clicked();
            });
        });
        if !discard {
            self.onboarding_state.decision = Some(a.clone());
        }
        if save {
            self.send_onboarding(a);
        }
        true
    }
    pub(super) fn applicant_offers(&mut self, ui: &mut Ui, applicant: Uuid) {
        if !self
            .data
            .access
            .allows(crate::staff_roles::Capability::Recruiting)
        {
            return;
        }
        if self.hiring_decision(ui) {
            return;
        }
        if self.onboarding_state.offer_form.is_some() {
            self.offer_form(ui);
            return;
        }
        if self.onboarding_state.hire_form.is_some() {
            self.hire_form(ui);
            return;
        }
        let converted = self
            .data
            .onboarding
            .conversions
            .iter()
            .find(|c| c.applicant_id == applicant)
            .cloned();
        let offers: Vec<_> = self
            .data
            .onboarding
            .offers
            .iter()
            .filter(|r| r.applicant_id == applicant)
            .cloned()
            .collect();
        card(ui, |ui| {
            ui.label(
                RichText::new("Offers and approved hiring")
                    .strong()
                    .size(19.0),
            );
            ui.label("HR prepares terms. An Administrator approves them before delivery. Record delivery and the candidate’s response, then create the employee and onboarding checklist.");
            let available = converted.is_none()
                && offers.iter().all(|r| !r.status.active())
                && self
                    .data
                    .hiring
                    .records
                    .iter()
                    .any(|a| a.id == applicant && !a.archived && !a.stage.terminal());
            if ui
                .add_enabled(available, egui::Button::new("Prepare offer"))
                .on_disabled_hover_text(if self.busy {"Wait for the current request to finish."} else {"Review the prerequisite shown below before preparing another offer."})
                .clicked()
            {
                self.onboarding_state.offer_form = Some(OfferDraft::new(&self.data, applicant));
            }
            if !available {
                let applicant_record=self.data.hiring.records.iter().find(|a|a.id==applicant);
                let why=if converted.is_some() { "This applicant is already hired. Open the existing onboarding checklist below." }
                    else if offers.iter().any(|r|r.status.active()) { "An active offer already exists. Review or resolve it before preparing another." }
                    else if applicant_record.is_some_and(|a|a.archived) { "Restore the archived application before preparing an offer." }
                    else if applicant_record.is_some_and(|a|a.stage.terminal()) { "Reopen the closed application before preparing an offer." }
                    else { "Refresh and open the current application before preparing an offer." };
                forms::hint(ui,why);
            }
            if let Some(c) = &converted {
                ui.label(format!(
                    "Hired · {}",
                    self.data.employee_name(c.employee_id)
                ));
                if ui.button("Open onboarding checklist").clicked() {
                    self.onboarding_state.case_id = Some(c.id);
                    self.hiring_state.tab = super::hiring_view::Tab::Onboarding;
                }
            }
        });
        ui.add_space(10.0);
        if offers.is_empty() {
            empty(ui, "No offer has been prepared for this application.");
        }
        for r in offers.iter().rev() {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&r.job_title).strong().size(18.0));
                    badge(ui, r.status.label(), r.status.active());
                    ui.label(format!("Revision {}", r.revision));
                });
                egui::Grid::new(("offer_summary", r.id))
                    .num_columns(2)
                    .spacing([25.0, 10.0])
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("Department", r.department.clone()),
                            ("Start date", r.starts_on.to_string()),
                            (
                                "Base amount",
                                format!(
                                    "{} {} / {}",
                                    r.currency,
                                    onboarding::money(r.amount_minor),
                                    r.pay_period
                                ),
                            ),
                            (
                                "Expires",
                                r.expires_on
                                    .map(|d| d.to_string())
                                    .unwrap_or_else(|| "Not set".into()),
                            ),
                            (
                                "Approved",
                                r.approved_at
                                    .map(|d| {
                                        d.with_timezone(&self.data.company.tz())
                                            .format("%b %d, %Y %H:%M")
                                            .to_string()
                                    })
                                    .unwrap_or_else(|| "Awaiting Administrator".into()),
                            ),
                        ] {
                            ui.label(label);
                            ui.label(value);
                            ui.end_row();
                        }
                    });
                if !r.terms.is_empty() {
                    ui.label(RichText::new("Terms and benefits").strong());
                    ui.label(&r.terms);
                }
                if converted.is_none() {
                    ui.horizontal_wrapped(|ui| {
                        if r.status == OfferStatus::Draft && ui.button("Edit draft").clicked() {
                            self.onboarding_state.offer_form = Some(OfferDraft::existing(r));
                        }
                        for (status, label) in [
                            (OfferStatus::Approved, "Approve terms"),
                            (OfferStatus::Sent, "Record delivery"),
                            (OfferStatus::Accepted, "Record acceptance"),
                            (OfferStatus::Declined, "Record decline"),
                            (OfferStatus::Withdrawn, "Withdraw offer"),
                        ] {
                            let a = HiringAction::OfferStatus {
                                id: r.id,
                                revision: r.revision,
                                status,
                                reason: "Preview availability".into(),
                            };
                            if a.payload(&self.data).is_ok() && ui.button(label).clicked() {
                                self.onboarding_state.decision = Some(HiringAction::OfferStatus {
                                    id: r.id,
                                    revision: r.revision,
                                    status,
                                    reason: String::new(),
                                });
                            }
                        }
                        if r.status == OfferStatus::Accepted
                            && ui.button("Hire and start onboarding").clicked()
                        {
                            self.onboarding_state.hire_form = Some(HireDraft::new(r));
                        }
                    });
                }
                let events: Vec<_> = self
                    .data
                    .onboarding
                    .offer_events
                    .iter()
                    .filter(|e| e.offer_id == Some(r.id))
                    .cloned()
                    .collect();
                egui::CollapsingHeader::new(format!("Offer history ({})", events.len()))
                    .id_salt((r.id, "offer_history"))
                    .default_open(history_preview())
                    .show(ui, |ui| {
                        self.hiring_events(ui, &events);
                    });
            });
            ui.add_space(10.0);
        }
    }
    fn offer_form(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.onboarding_state.offer_form.take() else {
            return;
        };
        let mut save = false;
        let mut discard = false;
        card(ui, |ui| {
            ui.label(
                RichText::new(if d.original.is_some() {
                    "Edit draft offer"
                } else {
                    "Prepare offer"
                })
                .strong()
                .size(19.0),
            );
            ui.label("Amounts use the selected currency and pay period. Payroll calculations and statutory deductions are separate.");
            field(ui, "Job title *", &mut d.job_title, "");
            field(ui, "Department", &mut d.department, "");
            ui.columns(2, |c| {
                forms::date(&mut c[0], "Start date *", &mut d.starts_on, true, self.data.company.today());
                forms::date(&mut c[1], "Expiry date (optional)", &mut d.expires_on, false, self.data.company.today());
            });
            ui.columns(2, |c| {
                field(&mut c[0], "Base amount *", &mut d.amount, "25000.00");
                field(&mut c[1], "Currency *", &mut d.currency, "PHP");
            });
            ui.label("Pay period");
            egui::ComboBox::from_id_salt("offer_pay_period")
                .selected_text(&d.pay_period)
                .show_ui(ui, |ui| {
                    for period in ["monthly", "annual", "hourly"] {
                        ui.selectable_value(&mut d.pay_period, period.into(), period);
                    }
                });
            ui.label("Terms and benefits (up to 4,000 characters)");
            ui.add(
                egui::TextEdit::multiline(&mut d.terms)
                    .desired_width(f32::INFINITY)
                    .desired_rows(4),
            );
            field(ui, "Save reason *", &mut d.reason, "");
            let valid = HiringAction::OfferSave(d.clone()).payload(&self.data);
            if let Err(e) = &valid {
                ui.label(RichText::new(e.to_string()).color(muted(ui)));
            }
            ui.horizontal_wrapped(|ui| {
                save = ui
                    .add_enabled(valid.is_ok(), egui::Button::new("Save offer draft"))
                    .clicked();
                discard = ui.button("Discard offer draft").clicked();
            });
        });
        if !discard {
            self.onboarding_state.offer_form = Some(d.clone());
        }
        if save {
            self.send_onboarding(HiringAction::OfferSave(d));
        }
    }
    fn hire_form(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.onboarding_state.hire_form.take() else {
            return;
        };
        let mut save = false;
        let mut discard = false;
        card(ui, |ui| {
            ui.label(
                RichText::new("Hire and start onboarding")
                    .strong()
                    .size(19.0),
            );
            if let Ok(r) = onboarding::offer(&self.data, d.offer_id) {
                ui.label(format!(
                    "{} · {} · Starts {}",
                    r.applicant_name, r.job_title, r.starts_on
                ));
            }
            ui.label("Creates one employee with the approved job, department and start date, copies applicant contact details and starts the checklist. Desktop/portal access can be provisioned later through Account Manager.");
            field(
                ui,
                "Employee code *",
                &mut d.employee_code,
                "e.g. EMP-00050",
            );
            ui.label("Reports to");
            egui::ComboBox::from_id_salt("hire_reports_to")
                .width(260.0)
                .selected_text(
                    d.reports_to
                        .map(|id| self.data.employee_name(id))
                        .unwrap_or("Not set"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.reports_to, None, "Not set");
                    for e in self.data.active() {
                        ui.selectable_value(&mut d.reports_to, Some(e.id), &e.full_name);
                    }
                });
            employment_assignment(
                ui,
                EmploymentKind::EmploymentType,
                &self.data,
                &mut d.employment_type_id,
                None,
            );
            employment_assignment(
                ui,
                EmploymentKind::WorkLocation,
                &self.data,
                &mut d.work_location_id,
                None,
            );
            field(ui, "Hiring reason *", &mut d.reason, "");
            let valid = HiringAction::Hire(d.clone()).payload(&self.data);
            if let Err(e) = &valid {
                ui.label(RichText::new(e.to_string()).color(muted(ui)));
            }
            ui.horizontal_wrapped(|ui| {
                save = ui
                    .add_enabled(
                        valid.is_ok(),
                        egui::Button::new("Create employee and onboarding"),
                    )
                    .clicked();
                discard = ui.button("Cancel hiring draft").clicked();
            });
        });
        if !discard {
            self.onboarding_state.hire_form = Some(d.clone());
        }
        if save {
            self.send_onboarding(HiringAction::Hire(d));
        }
    }
    pub(super) fn onboarding(&mut self, ui: &mut Ui, applicant: Option<Uuid>) {
        if self.hiring_decision(ui) {
            return;
        }
        if self.onboarding_state.task_form.is_some() {
            self.onboarding_task_form(ui);
            return;
        }
        if let Some(id) = self.onboarding_state.focused_task {
            if ui.button("Back to onboarding tasks").clicked() {
                self.onboarding_state.focused_task = None;
            }
            if let Some(task) = self.data.onboarding.tasks.iter()
                .find(|task| task.id == id && task.visible_to(&self.data)).cloned() {
                if self.data.access.allows(crate::staff_roles::Capability::Recruiting) {
                    ui.label(format!("{} · {}", task.employee_code, task.employee_name));
                }
                self.onboarding_task_card(ui, &task);
            } else {
                empty(ui, "This task is no longer available in your current assignment.");
            }
            return;
        }
        let hr = self
            .data
            .access
            .allows(crate::staff_roles::Capability::Recruiting);
        if !hr {
            self.onboarding_tasks(ui, false);
            return;
        }
        let app_case = applicant.and_then(|id| {
            self.data
                .onboarding
                .conversions
                .iter()
                .find(|c| c.applicant_id == id)
                .map(|c| c.id)
        });
        if applicant.is_some() && app_case.is_none() {
            empty(
                ui,
                "Onboarding starts after an accepted offer is hired from Offers.",
            );
            return;
        }
        let selected = app_case.or(self.onboarding_state.case_id);
        if let Some(id) = selected {
            if let Some(c) = self
                .data
                .onboarding
                .cases
                .iter()
                .find(|c| c.id == id && c.company_id == self.data.company.id)
                .cloned()
            {
                card(ui, |ui| {
                    let back = if self.onboarding_state.follow_ups {
                        "Back to task follow-ups"
                    } else {
                        "Back to onboarding cases"
                    };
                    if applicant.is_none() && ui.button(back).clicked() {
                        self.onboarding_state.case_id = None;
                    }
                    ui.label(
                        RichText::new(format!("{} · {}", c.employee_code, c.employee_name))
                            .strong()
                            .size(20.0),
                    );
                    badge(ui, &c.status, c.status == "open");
                    ui.label(format!("Start date {}", c.starts_on));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(c.status == "open", egui::Button::new("Add task"))
                            .clicked()
                        {
                            self.onboarding_state.task_form = Some(TaskDraft::new(c.id));
                        }
                        let status = if c.status == "open" {
                            "completed"
                        } else {
                            "open"
                        };
                        let a = HiringAction::CaseStatus {
                            id: c.id,
                            revision: c.revision,
                            status: status.into(),
                            reason: "Preview availability".into(),
                        };
                        if ui
                            .add_enabled(
                                a.payload(&self.data).is_ok(),
                                egui::Button::new(if status == "completed" {
                                    "Complete onboarding"
                                } else {
                                    "Reopen onboarding"
                                }),
                            )
                            .clicked()
                        {
                            self.onboarding_state.decision = Some(HiringAction::CaseStatus {
                                id: c.id,
                                revision: c.revision,
                                status: status.into(),
                                reason: String::new(),
                            });
                        }
                    });
                    let all = self
                        .data
                        .onboarding
                        .tasks
                        .iter()
                        .filter(|t| t.case_id == id && t.visible_to(&self.data));
                    let required = all.clone().filter(|t| t.required).count();
                    let done = all.filter(|t| t.required && t.status != "open").count();
                    ui.label(format!("{done} / {required} required tasks resolved"));
                });
                let tasks: Vec<_> = self
                    .data
                    .onboarding
                    .tasks
                    .iter()
                    .filter(|t| t.case_id == id && t.visible_to(&self.data))
                    .cloned()
                    .collect();
                for t in tasks {
                    ui.add_space(10.0);
                    self.onboarding_task_card(ui, &t);
                }
                let events: Vec<_> = self
                    .data
                    .onboarding
                    .events
                    .iter()
                    .filter(|e| e.case_id == Some(id))
                    .cloned()
                    .collect();
                ui.add_space(10.0);
                card(ui, |ui| {
                    egui::CollapsingHeader::new("Onboarding history")
                        .default_open(history_preview())
                        .show(ui, |ui| {
                            self.hiring_events(ui, &events);
                        });
                });
                return;
            }
        }
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("< Applicants").clicked() {
                    self.onboarding_state.active = false;
                }
                ui.label(RichText::new("Onboarding").strong().size(20.0));
            });
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.onboarding_state.follow_ups, false, "Cases");
                ui.selectable_value(&mut self.onboarding_state.follow_ups, true, "Task follow-ups");
            });
            if !self.onboarding_state.follow_ups {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.onboarding_state.search)
                            .hint_text("Name or code")
                            .desired_width(185.0),
                    );
                    ui.checkbox(&mut self.onboarding_state.show_completed, "Include completed");
                });
            }
        });
        if self.onboarding_state.follow_ups {
            ui.add_space(10.0);
            self.onboarding_tasks(ui, true);
            return;
        }
        let query = self.onboarding_state.search.trim().to_lowercase();
        let cases: Vec<_> = self
            .data
            .onboarding
            .cases
            .iter()
            .filter(|c| {
                c.company_id == self.data.company.id
                    && (self.onboarding_state.show_completed || c.status == "open")
                    && format!("{} {}", c.employee_code, c.employee_name)
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect();
        if cases.is_empty() {
            empty(ui, "No matching onboarding cases.");
        }
        for c in cases {
            ui.add_space(10.0);
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(format!("{} · {}", c.employee_code, c.employee_name))
                        .clicked()
                    {
                        self.onboarding_state.case_id = Some(c.id);
                    }
                    badge(ui, &c.status, c.status == "open");
                    ui.label(format!("Starts {}", c.starts_on));
                });
            });
        }
    }
    fn onboarding_tasks(&mut self, ui: &mut Ui, hr: bool) {
        if let Some(filters)=self.saved_queue_filters(ui,self.onboarding_state.task_filters.saved()) {
            self.onboarding_state.task_filters.apply_saved(filters);
        }
        card(ui, |ui| {
            if !hr {
                ui.label(RichText::new("Your onboarding tasks").strong().size(20.0));
                ui.label("Complete assigned tasks and record a reason. HR manages assignments, waivers and overall completion.");
            }
            self.onboarding_state.task_filters.controls(ui, hr);
        });
        let today = self.data.company.today();
        let tasks = self.onboarding_state.task_filters.rows(&self.data, today);
        if tasks.is_empty() {
            empty(ui, "No onboarding tasks match these filters.");
        } else {
            ui.label(format!("{} matching tasks", tasks.len()));
        }
        if hr {
            let mut open = None;
            for task in tasks {
                ui.add_space(8.0);
                card(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(&task.title);
                        let status = match task.status.as_str() {
                            "done" => "Done",
                            "waived" => "Waived",
                            _ if task.case_status != "open" => "Checklist closed",
                            _ => "Open",
                        };
                        badge(ui, status, task.status == "done");
                        if task.required {
                            ui.label("Required");
                        }
                    });
                    ui.label(format!("{} · {}", task.employee_code, task.employee_name));
                    self.onboarding_task_due(ui, task, today);
                    let case_available = self.data.onboarding.cases.iter().any(|case| {
                        case.id == task.case_id && case.company_id == self.data.company.id
                    });
                    if ui.add_enabled(case_available, egui::Button::new("Open checklist"))
                        .on_disabled_hover_text("Refresh to check whether this checklist is available.")
                        .clicked()
                    {
                        open = Some(task.case_id);
                    }
                });
            }
            if let Some(case) = open {
                self.onboarding_state.case_id = Some(case);
            }
        } else {
            let tasks = tasks.into_iter().cloned().collect::<Vec<_>>();
            for task in tasks {
                ui.add_space(10.0);
                self.onboarding_task_card(ui, &task);
            }
        }
    }

    fn onboarding_task_due(&self, ui: &mut Ui, task: &onboarding::Task, today: NaiveDate) {
        ui.horizontal_wrapped(|ui| {
            let assignee = task.assigned_employee_id
                .map(|id| self.data.employee_name(id))
                .unwrap_or("Unassigned");
            let due = task.due_on.map_or_else(|| "No due date".into(), |d| format!("Due {d}"));
            ui.label(format!("{assignee} · {due}"));
            if open_task(task) {
                match task.due_on {
                    Some(date) if date < today => badge(ui, "Overdue", false),
                    Some(date) if date == today => badge(ui, "Due today", false),
                    _ => {}
                }
            }
        });
    }
    fn onboarding_task_card(&mut self, ui: &mut Ui, t: &onboarding::Task) {
        let hr = self
            .data
            .access
            .allows(crate::staff_roles::Capability::Recruiting);
        card(ui, |ui| {
            ui.label(RichText::new(&t.title).strong().size(17.0));
            ui.horizontal_wrapped(|ui| {
                badge(ui, &t.status, t.status == "done");
                if t.required {
                    ui.label("Required");
                } else {
                    ui.label("Optional");
                }
            });
            if !hr {
                ui.label(format!(
                    "{} · {} · Starts {}",
                    t.employee_code, t.employee_name, t.starts_on
                ));
            }
            self.onboarding_task_due(ui, t, self.data.company.today());
            if !t.instructions.is_empty() {
                ui.label(&t.instructions);
            }
            if t.case_status == "open" {
                ui.horizontal_wrapped(|ui| {
                    if hr && t.status == "open" && ui.button("Edit / assign").clicked() {
                        self.onboarding_state.task_form = Some(TaskDraft::existing(t));
                    }
                    for (status, label) in [
                        ("done", "Mark done"),
                        ("open", "Reopen task"),
                        ("waived", "Waive task"),
                    ] {
                        let a = HiringAction::TaskStatus {
                            id: t.id,
                            revision: t.revision,
                            status: status.into(),
                            reason: "Preview availability".into(),
                        };
                        if a.payload(&self.data).is_ok() && ui.button(label).clicked() {
                            self.onboarding_state.decision = Some(HiringAction::TaskStatus {
                                id: t.id,
                                revision: t.revision,
                                status: status.into(),
                                reason: String::new(),
                            });
                        }
                    }
                });
            } else {
                ui.label("HR has completed this onboarding checklist.");
            }
            let events: Vec<_> = self
                .data
                .onboarding
                .events
                .iter()
                .filter(|e| e.task_id == Some(t.id))
                .cloned()
                .collect();
            egui::CollapsingHeader::new(format!("Task history ({})", events.len()))
                .id_salt((t.id, "history"))
                .show(ui, |ui| {
                    self.hiring_events(ui, &events);
                });
        });
    }
    fn onboarding_task_form(&mut self, ui: &mut Ui) {
        let Some(mut d) = self.onboarding_state.task_form.take() else {
            return;
        };
        let mut save = false;
        let mut discard = false;
        card(ui, |ui| {
            ui.label(RichText::new("Onboarding task").strong().size(19.0));
            field(ui, "Task title *", &mut d.title, "");
            ui.label("Instructions visible to assigned staff");
            ui.add(
                egui::TextEdit::multiline(&mut d.instructions)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            ui.label("Responsible staff");
            egui::ComboBox::from_id_salt("onboarding_assignee")
                .width(320.0)
                .selected_text(
                    d.assigned_employee_id
                        .and_then(|id| {
                            self.data
                                .recruiting
                                .interviewers
                                .iter()
                                .find(|s| s.employee_id == id)
                                .map(|s| s.full_name.as_str())
                        })
                        .unwrap_or("Unassigned"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.assigned_employee_id, None, "Unassigned");
                    for s in &self.data.recruiting.interviewers {
                        ui.selectable_value(
                            &mut d.assigned_employee_id,
                            Some(s.employee_id),
                            &s.full_name,
                        );
                    }
                });
            forms::date(ui, "Due date (optional)", &mut d.due_on, false, self.data.company.today());
            ui.checkbox(
                &mut d.required,
                "Required before onboarding can be completed",
            );
            field(ui, "Save reason *", &mut d.reason, "");
            let valid = HiringAction::TaskSave(d.clone()).payload(&self.data);
            if let Err(e) = &valid {
                ui.label(RichText::new(e.to_string()).color(muted(ui)));
            }
            ui.horizontal_wrapped(|ui| {
                save = ui
                    .add_enabled(valid.is_ok(), egui::Button::new("Save task"))
                    .clicked();
                discard = ui.button("Discard task draft").clicked();
            });
        });
        if !discard {
            self.onboarding_state.task_form = Some(d.clone());
        }
        if save {
            self.send_onboarding(HiringAction::TaskSave(d));
        }
    }
    pub(super) fn hiring_events(&self, ui: &mut Ui, events: &[onboarding::Event]) {
        if events.is_empty() {
            ui.label("No recorded changes.");
        }
        for e in events.iter().rev() {
            ui.label(
                RichText::new(format!(
                    "{} · {} · {}",
                    e.kind.replace('_', " "),
                    e.actor_name,
                    e.recorded_at
                        .with_timezone(&self.data.company.tz())
                        .format("%b %d, %Y %H:%M")
                ))
                .strong(),
            );
            ui.label(&e.reason);
            egui::CollapsingHeader::new("Saved change details")
                .id_salt(e.id)
                .default_open(history_preview())
                .show(ui, |ui| {
                    change_fields(ui, e);
                });
            ui.separator();
        }
    }
}
fn change_fields(ui: &mut Ui, e: &onboarding::Event) -> egui::Rect {
    record_change_fields(ui, e.id, e.before_record.as_ref(), &e.after_record)
}
pub(super) fn record_change_fields(
    ui: &mut Ui,
    id: Uuid,
    before: Option<&serde_json::Value>,
    after_value: &serde_json::Value,
) -> egui::Rect {
    let after = after_value.as_object();
    if let Some(after) = after {
        let width = if before.is_some() {
            (ui.available_width() - 180.0) / 2.0
        } else {
            ui.available_width() - 170.0
        }
        .clamp(85.0, 320.0);
        return egui::Grid::new(id)
            .num_columns(if before.is_some() { 3 } else { 2 })
            .max_col_width(width)
            .spacing([20.0, 8.0])
            .show(ui, |ui| {
                ui.strong("Field");
                if before.is_some() {
                    ui.strong("Before");
                }
                ui.strong("Saved value");
                ui.end_row();
                for (key, value) in after.iter().filter(|(k, _)| {
                    ![
                        "id",
                        "company_id",
                        "created_by",
                        "created_at",
                        "updated_at",
                        "birth_payload",
                        "approved_by",
                        "assigned_employee_id",
                        "employee_id",
                        "case_id",
                        "applicant_id",
                        "offer_id",
                        "conversion_id",
                        "reviewer_employee_id",
                        "published_by",
                        "cycle_id",
                        "review_id",
                        "note_id",
                        "goal_id",
                        "training_id",
                        "certificate_id",
                        "evidence_id",
                        "plan_id",
                        "milestone_id",
                        "completed_by",
                        "reviewed_by",
                        "document_id",
                    ]
                    .contains(&k.as_str())
                }) {
                    let old = before.and_then(|b| b.get(key));
                    if before.is_some() && old == Some(value) {
                        continue;
                    }
                    ui.vertical(|ui| {
                        ui.set_width(135.0);
                        ui.label(if key == "amount_minor" {
                            "Base amount".into()
                        } else {
                            let label = key.replace('_', " ");
                            let mut chars = label.chars();
                            chars
                                .next()
                                .map(|c| c.to_uppercase().to_string() + chars.as_str())
                                .unwrap_or_default()
                        });
                    });
                    if before.is_some() {
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.add(
                                egui::Label::new(history_value(
                                    key,
                                    old.unwrap_or(&serde_json::Value::Null),
                                ))
                                .wrap(),
                            );
                        });
                    }
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        ui.add(egui::Label::new(history_value(key, value)).wrap());
                    });
                    ui.end_row();
                }
            })
            .response
            .rect;
    }
    egui::Rect::NOTHING
}
fn history_preview() -> bool {
    #[cfg(feature = "qa-screenshot")]
    {
        return std::env::var("HRIS_PREVIEW_FORM").is_ok_and(|s| s.contains("history"));
    }
    #[cfg(not(feature = "qa-screenshot"))]
    {
        false
    }
}
fn history_value(key: &str, v: &serde_json::Value) -> String {
    if key == "milestones_snapshot" {
        return format!(
            "{} milestones saved at completion",
            v.as_array().map_or(0, Vec::len)
        );
    }
    if key == "goals_snapshot" {
        return format!(
            "{} goals saved at submission",
            v.as_array().map_or(0, Vec::len)
        );
    }
    if key == "amount_minor" {
        if let Some(n) = v.as_i64() {
            return onboarding::money(n);
        }
    }
    json_text(v)
}
fn json_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => "Not set".into(),
        serde_json::Value::String(s) if s.is_empty() => "Not set".into(),
        serde_json::Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
#[cfg(feature = "qa-screenshot")]
impl HrisApp {
    pub(super) fn prepare_onboarding_preview(&mut self) {
        let preview = std::env::var("HRIS_PREVIEW_FORM").unwrap_or_default();
        if !preview.starts_with("onboard-") || self.data.mode != Mode::Demo {
            return;
        }
        let access = self.data.access.clone();
        let mut data = self.data.clone();
        data.access.role = Role::Administrator;
        let own = access.employee_id.unwrap();
        data.recruiting.interviewers = vec![crate::recruiting::Interviewer {
            employee_id: own,
            full_name: data.employee_name(own).into(),
            role: access.role,
            roles: None,
        }];
        let mut a = crate::hiring::ApplicantDraft::new(data.company.today());
        a.full_name = "Fictional Onboarding Candidate".into();
        a.position = "Operations Associate".into();
        let app = a.id.unwrap();
        crate::hiring::apply_demo(
            &mut data,
            &crate::hiring::HiringAction::Create {
                draft: a,
                reason: "Fictional application received".into(),
            },
            chrono::Utc::now(),
        )
        .unwrap();
        let mut d = OfferDraft::new(&data, app);
        d.department = "Operations".into();
        d.amount = "25000.00".into();
        d.starts_on = (data.company.today() + Duration::days(7)).to_string();
        d.terms="Fictional offer: employment terms and company benefits are recorded here for Administrator review. Statutory payroll calculations are handled separately.".into();
        let id = d.id;
        onboarding::apply_demo(
            &mut data,
            &HiringAction::OfferSave(d.clone()),
            chrono::Utc::now(),
        )
        .unwrap();
        let final_status = if preview == "onboard-offer-form" {
            0
        } else if preview == "onboard-offer-approved" {
            1
        } else if preview == "onboard-offer-decision" {
            2
        } else {
            3
        };
        for (i, status) in [
            OfferStatus::Approved,
            OfferStatus::Sent,
            OfferStatus::Accepted,
        ]
        .into_iter()
        .enumerate()
        {
            if i < final_status {
                let revision = data.onboarding.offers[0].revision;
                onboarding::apply_demo(
                    &mut data,
                    &HiringAction::OfferStatus {
                        id,
                        revision,
                        status,
                        reason: "Fictional documented offer decision".into(),
                    },
                    chrono::Utc::now(),
                )
                .unwrap();
            }
        }
        let mut hire = HireDraft::new(&data.onboarding.offers[0]);
        hire.employee_code = "EMP-FICTIONAL".into();
        hire.reports_to = Some(own);
        if !preview.starts_with("onboard-offer") && preview != "onboard-hire-form" {
            onboarding::apply_demo(
                &mut data,
                &HiringAction::Hire(hire.clone()),
                chrono::Utc::now(),
            )
            .unwrap();
            let mut t = TaskDraft::existing(&data.onboarding.tasks[0]);
            let assigned = t.id;
            t.assigned_employee_id = Some(own);
            t.instructions="Review the employee’s submitted details, request any missing emergency information through HR, and record completion. Fictional test data only.".into();
            t.reason = "Fictional responsibility assigned".into();
            onboarding::apply_demo(&mut data, &HiringAction::TaskSave(t), chrono::Utc::now())
                .unwrap();
            if matches!(preview.as_str(), "onboard-follow-ups" | "onboard-overdue") {
                let today = data.company.today();
                for task in &mut data.onboarding.tasks {
                    if task.id == assigned {
                        task.due_on = Some(today - Duration::days(1));
                    } else if task.title == "Complete company orientation" {
                        task.due_on = Some(today);
                    }
                }
            }
        }
        data.access = access.clone();
        self.data = data;
        if preview.starts_with("onboard-offer") || preview == "onboard-hire-form" {
            self.hiring_state.open(
                self.data
                    .hiring
                    .records
                    .iter()
                    .find(|a| a.id == app)
                    .unwrap()
                    .clone(),
            );
            self.hiring_state.tab = super::hiring_view::Tab::Offers;
            if preview == "onboard-offer-form" {
                let mut edit = OfferDraft::existing(&self.data.onboarding.offers[0]);
                edit.reason = "Fictional terms revised".into();
                self.onboarding_state.offer_form = Some(edit);
            }
            if preview == "onboard-offer-decision" {
                self.onboarding_state.decision = Some(HiringAction::OfferStatus {
                    id,
                    revision: 2,
                    status: OfferStatus::Accepted,
                    reason: "Fictional candidate confirmation received".into(),
                });
            }
            if preview == "onboard-hire-form" {
                self.onboarding_state.hire_form = Some(hire);
            }
        } else {
            self.onboarding_state.active = true;
            self.onboarding_state.follow_ups =
                matches!(preview.as_str(), "onboard-follow-ups" | "onboard-overdue");
            if preview == "onboard-overdue" {
                self.onboarding_state.task_filters.status = TaskStatus::Overdue;
            }
            if preview != "onboard-list" && !self.onboarding_state.follow_ups {
                self.onboarding_state.case_id = Some(hire.id);
            }
            if preview == "onboard-task-form" {
                let mut t = TaskDraft::existing(&self.data.onboarding.tasks[0]);
                t.reason = "Fictional due date revised".into();
                self.onboarding_state.task_form = Some(t);
            }
            if preview == "onboard-task-decision" {
                let t = &self.data.onboarding.tasks[0];
                self.onboarding_state.decision = Some(HiringAction::TaskStatus {
                    id: t.id,
                    revision: t.revision,
                    status: "done".into(),
                    reason: "Fictional task completed and verified".into(),
                });
            }
        }
        if !access.allows(crate::staff_roles::Capability::Recruiting) {
            self.data.hiring = Default::default();
            self.data.onboarding.offers.clear();
            self.data.onboarding.offer_events.clear();
            self.data.onboarding.conversions.clear();
            self.data.onboarding.cases.clear();
            self.data
                .onboarding
                .tasks
                .retain(|t| t.assigned_employee_id == access.employee_id);
            self.data.onboarding.events.retain(|e| {
                e.task_id
                    .is_some_and(|id| self.data.onboarding.tasks.iter().any(|t| t.id == id))
            });
            self.data.recruiting.interviewers.clear();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_ups_combine_company_dates_assignment_and_current_access() {
        let mut data = DemoStore::new().data;
        let today = data.company.today();
        let now = chrono::Utc::now();
        let own = data.access.employee_id;
        let first = Uuid::from_u128(11);
        let due = Uuid::from_u128(12);
        let closed = Uuid::from_u128(13);
        let original = onboarding::Task {
            id: first,
            company_id: data.company.id,
            case_id: Uuid::from_u128(10),
            employee_id: data.employees[1].id,
            employee_name: "Sample employee".into(),
            employee_code: "DEMO-17".into(),
            starts_on: today,
            case_status: "open".into(),
            assigned_employee_id: own,
            title: "Equipment and access".into(),
            instructions: String::new(),
            due_on: Some(today - Duration::days(1)),
            required: true,
            status: "open".into(),
            revision: 1,
            created_by: data.access.user_id,
            created_at: now,
            updated_at: now,
        };
        data.onboarding.tasks = vec![
            onboarding::Task {
                id: due,
                assigned_employee_id: None,
                due_on: Some(today),
                ..original.clone()
            },
            onboarding::Task {
                id: closed,
                case_status: "completed".into(),
                ..original.clone()
            },
            onboarding::Task {
                id: Uuid::from_u128(14),
                company_id: Uuid::nil(),
                ..original.clone()
            },
            original,
        ];
        let ids = |filters: &TaskFilters, data: &Snapshot| {
            filters.rows(data, today).iter().map(|task| task.id).collect::<Vec<_>>()
        };
        let mut filters = TaskFilters {
            query: " demo-17 ".into(),
            ..Default::default()
        };
        assert_eq!(ids(&filters, &data), [first, due]);
        filters.status = TaskStatus::Overdue;
        assert_eq!(ids(&filters, &data), [first]);
        filters.assignee = TaskAssignee::Unassigned;
        assert!(ids(&filters, &data).is_empty());
        filters.status = TaskStatus::DueToday;
        assert_eq!(ids(&filters, &data), [due]);
        filters.status = TaskStatus::All;
        filters.assignee = TaskAssignee::Me;
        assert_eq!(ids(&filters, &data), [first, closed]);

        data.access.role = Role::Manager;
        filters.assignee = TaskAssignee::Anyone;
        assert_eq!(ids(&filters, &data), [first, closed]);
        data.onboarding.tasks.last_mut().unwrap().assigned_employee_id = Some(data.employees[2].id);
        assert_eq!(ids(&filters, &data), [closed]);
        data.access.employee_id = None;
        assert!(ids(&filters, &data).is_empty());
    }

    #[test]
    fn unrelated_saved_record_keeps_offer_and_decision_drafts() {
        let data = DemoStore::new().data;
        let d = OfferDraft::new(&data, Uuid::new_v4());
        let mut state = State {
            offer_form: Some(d.clone()),
            pending: Some(HiringAction::OfferSave(d)),
            ..Default::default()
        };
        assert!(!state.accept(&data));
        assert!(state.offer_form.is_some());
        let a = HiringAction::TaskStatus {
            id: Uuid::new_v4(),
            revision: 0,
            status: "done".into(),
            reason: "Completed".into(),
        };
        state.decision = Some(a.clone());
        state.pending = Some(a);
        assert!(!state.accept(&data));
        assert!(state.decision.is_some());
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]
    fn long_change_values_wrap_inside_narrow_history_columns() {
        for width in [420.0, 640.0, 950.0] {
            for previous in [false, true] {
                let ctx = egui::Context::default();
                let event = onboarding::Event {
                    id: Uuid::new_v4(),
                    company_id: Uuid::nil(),
                    offer_id: None,
                    case_id: None,
                    task_id: None,
                    kind: "edited".into(),
                    reason: "Synthetic layout check".into(),
                    actor_id: Uuid::nil(),
                    actor_name: "Fictional staff".into(),
                    actor_role: Role::Administrator,
                    before_record: previous.then(|| serde_json::json!({"terms":"Earlier terms"})),
                    after_record: serde_json::json!({"terms":"Fictional employment terms and benefits. ".repeat(30),"status":"approved"}),
                    recorded_at: chrono::Utc::now(),
                };
                let mut measured = egui::Rect::NOTHING;
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 1800.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            measured = change_fields(ui, &event);
                        });
                    },
                );
                output.textures_delta.clear();
                assert!(measured.right() <= width + 1.0, "{width}: {measured:?}");
                assert!(
                    measured.height() > 80.0,
                    "Long values must wrap to multiple lines"
                );
            }
        }
    }
}
