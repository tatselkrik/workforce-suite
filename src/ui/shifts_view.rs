use super::*;
use crate::shifts::{self, ShiftAssignmentDraft, ShiftTemplateDraft};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Daily,
    Shifts,
    Assignments,
    History,
    Calculations,
    Requests,
    Overtime,
    WorkPolicies,
    DailyWork,
    Stations,
}

const ATTENDANCE_GROUPS: &[(&str, &[(Tab, &str)])] = &[
    (
        "Daily attendance",
        &[(Tab::Daily, "Attendance log"), (Tab::Calculations, "Time calculations")],
    ),
    (
        "Requests & approvals",
        &[(Tab::Requests, "Correction requests"), (Tab::Overtime, "Overtime approvals")],
    ),
    ("Daily reports", &[(Tab::DailyWork, "Daily reports")]),
    (
        "Setup",
        &[
            (Tab::Shifts, "Shift schedules"),
            (Tab::Assignments, "Assignments"),
            (Tab::History, "Schedule history"),
            (Tab::WorkPolicies, "Work arrangements"),
            (Tab::Stations, "Office stations"),
        ],
    ),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum RosterFilter {
    #[default]
    All,
    Open,
    Completed,
    Missing,
    OnLeave,
}

impl RosterFilter {
    pub(super) fn matches(self, row: &crate::attendance::DailyRow) -> bool {
        match self {
            Self::All => true,
            Self::Open => row.attendance.as_ref().is_some_and(|a| a.checked_out_at.is_none()),
            Self::Completed => row.attendance.as_ref().is_some_and(|a| a.checked_out_at.is_some()),
            Self::Missing => {
                row.attendance.is_none() && row.scheduled_workday && row.approved_leave_units < 2
            }
            Self::OnLeave => row.approved_leave.is_some(),
        }
    }
}

#[derive(Default)]
pub(super) struct RosterSearch {
    query: String,
    department: Option<String>,
}

impl RosterSearch {
    pub(super) fn saved(&self,status:RosterFilter,date:NaiveDate,today:NaiveDate)->crate::queue_views::Filters {
        use crate::queue_views::{Day,DayBasis,Filters};
        let basis=if date==today{DayBasis::Today}else if date==today-Duration::days(1){DayBasis::Yesterday}else{DayBasis::Fixed};
        Filters::Attendance {query:self.query.clone(),department:self.department.clone(),
            status:match status{RosterFilter::All=>"all",RosterFilter::Open=>"open",RosterFilter::Completed=>"completed",RosterFilter::Missing=>"missing",RosterFilter::OnLeave=>"on_leave"}.into(),
            day:Day{basis,date:if basis==DayBasis::Fixed{Some(date)}else{None}}}
    }
    pub(super) fn apply_saved(&mut self,f:crate::queue_views::Filters)->Option<(RosterFilter,NaiveDate)> {
        let crate::queue_views::Filters::Attendance{query,department,status,day}=f else{return None};
        let status=match status.as_str(){"all"=>RosterFilter::All,"open"=>RosterFilter::Open,"completed"=>RosterFilter::Completed,"missing"=>RosterFilter::Missing,"on_leave"=>RosterFilter::OnLeave,_=>return None};
        let date=day.date?;self.query=query;self.department=department;Some((status,date))
    }
    pub(super) fn controls(&mut self, ui: &mut Ui, rows: &[crate::attendance::DailyRow]) -> bool {
        let departments = rows
            .iter()
            .map(|row| row.employee.department.trim())
            .collect::<std::collections::BTreeSet<_>>();
        let department_label = |name: &str| {
            if name.is_empty() { "No department".to_owned() } else { name.to_owned() }
        };
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed |= queue_search(ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id_salt("attendance-roster-search")
                    .hint_text("Name or code")
                    .desired_width(180.0),
            ))
            .changed();
            let selected = self.department.as_deref().map_or_else(
                || "All departments".to_owned(),
                department_label,
            );
            egui::ComboBox::from_id_salt("attendance-roster-department")
                .width(160.0)
                .truncate()
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut self.department, None, "All departments")
                        .changed();
                    for name in departments {
                        changed |= ui
                            .selectable_value(
                                &mut self.department,
                                Some(name.to_owned()),
                                department_label(name),
                            )
                            .changed();
                    }
                });
            if (!self.query.is_empty() || self.department.is_some())
                && ui.button("Clear search").clicked()
            {
                *self = Self::default();
                changed = true;
            }
        });
        changed
    }

    pub(super) fn apply(&self, rows: &mut Vec<crate::attendance::DailyRow>) {
        let query = self.query.trim().to_lowercase();
        rows.retain(|row| {
            self.department.as_deref().is_none_or(|name| name == row.employee.department.trim())
                && employee_identity_matches(&row.employee, &query)
        });
    }
}

fn roster_status(row: &crate::attendance::DailyRow) -> (&'static str, bool) {
    match &row.attendance {
        Some(record) if record.checked_out_at.is_some() => ("Completed", true),
        Some(_) => ("Checked in", true),
        None if row.approved_leave_units >= 2 => ("Approved leave (full day)", false),
        None if row.approved_leave_units == 1 => ("Approved leave (half-day)", false),
        None if !row.scheduled_workday => ("Holiday / non-workday", false),
        None => ("No check-in", false),
    }
}

fn roster_shift(ui: &mut Ui, row: &crate::attendance::DailyRow) {
    let text = match &row.planned_shift {
        Some(plan) => format!("{} · {} · {}", plan.name, plan.hours(), plan.timezone),
        None if row.attendance.is_some() => "No saved shift hours".into(),
        None => "Company calendar".into(),
    };
    ui.add(egui::Label::new(RichText::new(text).small().color(muted(ui))).wrap());
}

impl HrisApp {
    pub(super) fn attendance_roster_rows(
        &mut self,
        ui: &mut Ui,
        rows: &[crate::attendance::DailyRow],
        date: NaiveDate,
    ) {
        if ui.available_width() < 900.0 {
            for row in rows {
                ui.push_id(row.employee.id, |ui| {
                    ui.separator();
                    ui.add(egui::Label::new(RichText::new(&row.employee.full_name).strong()).wrap());
                    ui.horizontal_wrapped(|ui| {
                        ui.small(&row.employee.employee_code);
                        let (label, positive) = roster_status(row);
                        badge(ui, label, positive);
                    });
                    roster_shift(ui, row);
                    if let Some(record) = &row.attendance {
                        let [check_in, check_out, elapsed] = self.roster_times(record);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!("In {check_in}"));
                            ui.label(format!("Out {check_out}"));
                            ui.label(format!("Elapsed · {elapsed}"));
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        self.roster_breaks(ui, row.attendance.as_ref());
                        self.roster_actions(ui, row, date);
                    });
                });
            }
        } else {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                egui::Grid::new("attendance_table")
                    .striped(true)
                    .spacing([28.0, 16.0])
                    .show(ui, |ui| {
                        headers(
                            ui,
                            &["EMPLOYEE / PLANNED SHIFT", "CHECK-IN", "CHECK-OUT", "ELAPSED", "STATUS", ""],
                        );
                        for row in rows {
                            ui.vertical(|ui| {
                                ui.set_width(230.0);
                                ui.label(RichText::new(&row.employee.full_name).strong())
                                    .on_hover_text(&row.employee.employee_code);
                                roster_shift(ui, row);
                                self.roster_breaks(ui, row.attendance.as_ref());
                            });
                            if let Some(record) = &row.attendance {
                                for value in self.roster_times(record) {
                                    ui.label(value);
                                }
                            } else {
                                for _ in 0..3 {
                                    ui.label("—");
                                }
                            }
                            let (label, positive) = roster_status(row);
                            badge(ui, label, positive);
                            ui.horizontal(|ui| self.roster_actions(ui, row, date));
                            ui.end_row();
                        }
                    });
            });
        }
    }

    fn roster_times(&self, record: &Attendance) -> [String; 3] {
        let tz = self.data.company.tz();
        let format = self.time_format();
        [
            record.checked_in_at.with_timezone(&tz).format(format).to_string(),
            record.checked_out_at
                .map(|time| time.with_timezone(&tz).format(format).to_string())
                .unwrap_or_else(|| "—".into()),
            record.checked_out_at
                .map(|time| {
                    let minutes = (time - record.checked_in_at).num_minutes();
                    format!("{:.1} h", minutes as f64 / 60.0)
                })
                .unwrap_or_else(|| "In progress".into()),
        ]
    }

    fn roster_breaks(&mut self, ui: &mut Ui, record: Option<&Attendance>) {
        if let Some(record) = record {
            let count = self.data.breaks.for_attendance(record.id).count();
            if ui.button(format!("Breaks ({count})")).clicked() {
                self.break_state.detail = Some(record.id);
            }
        }
    }

    fn roster_actions(&mut self, ui: &mut Ui, row: &crate::attendance::DailyRow, date: NaiveDate) {
        use crate::staff_roles::Capability;

        let personnel = self.data.access.allows(Capability::Personnel);
        let Some(record) = &row.attendance else {
            if personnel && ui.button("Record").clicked() {
                self.open_correction(row.employee.id, date);
            }
            return;
        };
        if record.checked_out_at.is_none() && self.data.access.can_record(record.employee_id) {
            let break_open=self.data.breaks.open(record.id).is_some();
            let label=if break_open {"Check out now\nEnd break first"} else {"Check out now"};
            if ui.add_enabled(!break_open,egui::Button::new(label))
                .on_hover_text("Records the current server time. Use Correct for a missed past check-out.")
                .on_disabled_hover_text(if self.busy {"Wait for the current request to finish."} else {"End the open break before checking out."}).clicked()
            { self.send(Command::Change(Action::CheckOut(record.id))); }
        }
        if personnel {
            if ui.button("Correct").clicked() {
                self.open_correction(record.employee_id, date);
            }
            let count = self.data.corrections.iter().filter(|c| c.attendance_id == record.id).count();
            if ui.button(format!("History ({count})")).clicked() {
                self.correction_history = Some(record.id);
            }
            if self.data.access.allows(Capability::AttendanceAdministration) && ui.button("Photos").clicked() {
                self.work_state.evidence_target = Some(record.id);
                self.send(Command::WorkActivity(Some(serde_json::json!({
                    "operation": "evidence",
                    "id": record.id,
                }))));
            }
        }
    }
}


pub(super) fn roster_filters(
    ui: &mut Ui,
    rows: &[crate::attendance::DailyRow],
    selected: &mut RosterFilter,
) {
    ui.horizontal_wrapped(|ui| {
        for (filter, label) in [
            (RosterFilter::All, "All"),
            (RosterFilter::Open, "Open shifts"),
            (RosterFilter::Completed, "Completed"),
            (RosterFilter::Missing, "No check-in"),
            (RosterFilter::OnLeave, "On leave"),
        ] {
            let count = rows.iter().filter(|row| filter.matches(row)).count();
            let button = egui::Button::selectable(*selected == filter, format!("{label} ({count})"))
                .wrap_mode(egui::TextWrapMode::Extend);
            let response = ui.add(button);
            let response = match filter {
                RosterFilter::Missing => response.on_hover_text(
                    "Scheduled employees due to work with no check-in.",
                ),
                RosterFilter::OnLeave => response.on_hover_text("Includes approved half-days."),
                _ => response,
            };
            if response.clicked() {
                *selected = filter;
            }
        }
    });
}

#[derive(Default)]
pub(super) struct State {
    pub tab: Tab,
    pub roster_employee: Option<Uuid>,
    pub roster_filter: RosterFilter,
    pub roster_search: RosterSearch,
    pub roster_pager: ListPager,
    roster_context: Option<(NaiveDate, Option<Uuid>)>,
    pub template: Option<ShiftTemplateDraft>,
    pub assignment: Option<ShiftAssignmentDraft>,
    pub show_inactive: bool,
    pub search: String,
    pub history_employee: Option<Uuid>,
    pub history_template: Option<Uuid>,
    pub saving: bool,
}

impl State {
    pub(super) fn set_roster_context(&mut self, date: NaiveDate, filters_changed: bool) {
        let context = Some((date, self.roster_employee));
        if self.roster_context != context || filters_changed {
            self.roster_pager = ListPager::default();
        }
        self.roster_context = context;
    }
}

impl HrisApp {
    pub(super) fn attendance_navigation(&mut self, ui: &mut Ui) -> bool {
        let can_switch = self.shift_state.template.is_none()
            && self.shift_state.assignment.is_none()
            && self.break_state.form.is_none()
            && self.break_state.void_target.is_none()
            && !self.calculation_state.editing()
            && !self.request_state.editing()
            && !self.overtime_state.editing()
            && !self.work_state.editing();
        let switch_hint = if self.busy { "Wait for the current request to finish before switching attendance sections." }
            else if self.shift_state.template.is_some() { "Save or cancel the shift-template draft before switching attendance sections." }
            else if self.shift_state.assignment.is_some() { "Save or cancel the shift assignment before switching attendance sections." }
            else if self.break_state.form.is_some() || self.break_state.void_target.is_some() { "Finish or cancel the break change before switching attendance sections." }
            else if self.calculation_state.editing() { "Finish or cancel the time-calculation edit before switching attendance sections." }
            else if self.request_state.editing() { "Save, resolve or cancel the attendance-correction request before switching sections." }
            else if self.overtime_state.editing() { "Save, resolve or cancel the overtime request before switching sections." }
            else { "Save, resolve or cancel the open task or daily-report draft before switching sections." };
        ui.horizontal_wrapped(|ui| {
            for &(label, tabs) in ATTENDANCE_GROUPS {
                let selected = tabs.iter().any(|(tab, _)| *tab == self.shift_state.tab);
                let button = egui::Button::selectable(selected, label)
                    .wrap_mode(egui::TextWrapMode::Extend);
                if ui.add_enabled(can_switch, button).on_disabled_hover_text(switch_hint).clicked() {
                    self.shift_state.tab = tabs[0].0;
                    if self.shift_state.tab == Tab::DailyWork {
                        self.work_state.show_reports();
                    }
                }
            }
        });
        if let Some((_, tabs)) = ATTENDANCE_GROUPS.iter().find(|(_, tabs)| {
            tabs.len() > 1 && tabs.iter().any(|(tab, _)| *tab == self.shift_state.tab)
        }) {
            ui.horizontal_wrapped(|ui| {
                for &(tab, label) in *tabs {
                    let button = egui::Button::selectable(self.shift_state.tab == tab, label)
                        .wrap_mode(egui::TextWrapMode::Extend);
                    if ui.add_enabled(can_switch, button).on_disabled_hover_text(switch_hint).clicked() {
                        self.shift_state.tab = tab;
                    }
                }
            });
        }
        if !can_switch { forms::hint(ui,switch_hint); }
        ui.add_space(10.0);
        if matches!(self.shift_state.tab, Tab::Daily | Tab::DailyWork)
            && self.attendance_date > self.data.company.today()
        {
            self.attendance_date = self.data.company.today();
            self.calendar_month = month_start(self.attendance_date);
        }
        if self.shift_state.tab != Tab::Daily {
            self.break_state.detail = None;
        }
        if let Some(id) = self.break_state.detail {
            self.attendance_breaks(ui, id);
            return false;
        }
        if self.shift_state.template.is_some() {
            self.shift_template_editor(ui);
            return false;
        }
        if self.shift_state.assignment.is_some() {
            self.shift_assignment_editor(ui);
            return false;
        }
        match self.shift_state.tab {
            Tab::Stations => { self.office_stations(ui); false },
            Tab::WorkPolicies => { self.work_activity(ui,true); false },
            Tab::DailyWork => { self.work_activity(ui,false); false },
            Tab::Overtime => {
                self.overtime_approvals(ui);
                false
            }
            Tab::Requests => {
                self.attendance_requests(ui);
                false
            }
            Tab::Daily => true,
            Tab::Shifts => {
                self.shift_templates(ui);
                false
            }
            Tab::Assignments => {
                self.shift_assignments(ui);
                false
            }
            Tab::History => {
                self.shift_history(ui);
                false
            }
            Tab::Calculations => {
                self.time_calculations(ui);
                false
            }
        }
    }
    fn shift_templates(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if self
                .data
                .access
                .allows(crate::staff_roles::Capability::AttendanceAdministration)
                && primary(ui, "+ Add shift")
            {
                self.shift_state.template = Some(Default::default());
            }
            ui.checkbox(&mut self.shift_state.show_inactive, "Show inactive shifts");
        });
        ui.label(RichText::new("Create a shift, then assign it to employees from an effective date. Times use the company time zone when assigned.").color(muted(ui)));
        let rows: Vec<_> = self
            .data
            .shifts
            .templates
            .iter()
            .filter(|t| t.active || self.shift_state.show_inactive)
            .cloned()
            .collect();
        if rows.is_empty() {
            empty(
                ui,
                "No shift schedules yet. HR or an Administrator can add the first shift.",
            );
        }
        for t in rows {
            card(ui, |ui| {
                ui.label(RichText::new(&t.name).size(18.0).strong());
                ui.label(format!(
                    "{} · {}",
                    shifts::hours(t.start_minute, t.end_minute),
                    shifts::day_names(&t.days)
                ));
                breaks_view::rules_summary(ui, &t.break_rules);
                ui.horizontal_wrapped(|ui| {
                    badge(ui, if t.active { "Active" } else { "Inactive" }, t.active);
                    ui.label(if t.works_on_holidays {
                        "Scheduled on company holidays"
                    } else {
                        "Company holidays are days off"
                    });
                    if self
                        .data
                        .access
                        .allows(crate::staff_roles::Capability::AttendanceAdministration)
                    {
                        if ui.button("Edit shift").clicked() {
                            self.shift_state.template = Some(ShiftTemplateDraft::from(&t));
                        }
                        if ui.button("Version history").clicked() {
                            self.shift_state.history_template = Some(t.id);
                            self.shift_state.history_employee = None;
                            self.shift_state.tab = Tab::History;
                        }
                    }
                });
            });
            ui.add_space(8.0);
        }
        ui.label(RichText::new("Editing or deactivating a shift keeps existing assignment snapshots. Assign the revised shift to apply its new hours. Set break rules when editing the shift. Lateness, undertime and overtime calculations follow separately.").small().color(muted(ui)));
    }
    fn shift_template_editor(&mut self, ui: &mut Ui) {
        let Some(mut draft) = self.shift_state.template.take() else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        card(ui, |ui| {
            ui.heading(if draft.id.is_some() {
                "Edit shift schedule"
            } else {
                "New shift schedule"
            });
            ui.add_enabled_ui(!self.busy,|ui| {
                field(ui,"Shift name *",&mut draft.name,"For example, Day shift or Night shift");
                shift_hours_fields(ui, &mut draft.start, &mut draft.end);
                ui.label(RichText::new("24-hour time. An end before the start finishes the following day. Equal times are not a valid shift.").small().color(muted(ui)));
                ui.add_space(10.0);ui.label(RichText::new("Working days *").strong());
                ui.horizontal_wrapped(|ui| {for day in 1..=7 {let mut checked=draft.days.contains(&day);if ui.checkbox(&mut checked,shifts::DAY_NAMES[(day-1) as usize]).changed() {draft.days.retain(|d| *d!=day);if checked {draft.days.push(day);}}}});
                breaks_view::rules_editor(ui,&mut draft.break_rules);
                ui.checkbox(&mut draft.works_on_holidays,"Schedule work on company holidays");
                ui.checkbox(&mut draft.active,"Active — available for new assignments");
                ui.add_space(8.0);ui.label(format!("Assignment time zone: {}",self.data.company.timezone));
                ui.label(RichText::new("Existing assignments retain their saved name, days, hours and time zone. This save creates a retained template version.").color(muted(ui)).small());
                ui.separator();ui.horizontal_wrapped(|ui| {save=primary(ui,"Save shift");cancel=ui.button("Cancel").clicked();});
            });
        });
        if save {
            match draft.template(&self.data) {
                Ok(_) => {
                    self.shift_state.saving = true;
                    self.send(Command::Change(Action::SaveShiftTemplate(draft.clone())));
                }
                Err(e) => self.notice = Some((e.to_string(), true)),
            }
        }
        if !cancel {
            self.shift_state.template = Some(draft);
        }
    }
    fn shift_assignments(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Find employee");
            ui.add(
                egui::TextEdit::singleline(&mut self.shift_state.search)
                    .hint_text("Name or employee code")
                    .desired_width(250.0),
            );
        });

        ui.horizontal_wrapped(|ui| {
            ui.label("Schedule date");
            let response = ui.button(self.attendance_date.to_string());
            egui::Popup::menu(&response)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    if calendar_control(
                        ui,
                        &mut self.attendance_date,
                        &mut self.calendar_month,
                        self.data.company.today(),
                        NaiveDate::from_ymd_opt(2200, 12, 31).unwrap(),
                        &self.data,
                    ) {
                        ui.close();
                    }
                });
            if ui.button("Today").clicked() {
                self.attendance_date = self.data.company.today();
                self.calendar_month = month_start(self.attendance_date);
            }
        });

        let search = self.shift_state.search.trim().to_lowercase();
        let employees: Vec<_> = self
            .data
            .employees
            .iter()
            .filter(|e| {
                e.status == EmployeeStatus::Active
                    && (search.is_empty()
                        || e.full_name.to_lowercase().contains(&search)
                        || e.employee_code.to_lowercase().contains(&search))
            })
            .cloned()
            .collect();
        if employees.is_empty() {
            empty(ui, "No employees match your search.");
        }
        for e in employees {
            let assignment = self
                .data
                .shifts
                .assignment(e.id, self.attendance_date)
                .cloned();
            card(ui, |ui| {
                ui.label(RichText::new(format!("{} · {}", e.full_name, e.employee_code)).strong());
                if let Some(p) = assignment.as_ref().and_then(|a| a.plan.as_ref()) {
                    ui.label(format!("{} · {}", p.name, p.hours()));
                    ui.label(format!("{} · {}", shifts::day_names(&p.days), p.timezone));
                    ui.label(
                        RichText::new(if p.working(&self.data, self.attendance_date) {
                            "Scheduled workday"
                        } else {
                            "Day off / company holiday"
                        })
                        .color(muted(ui)),
                    );
                } else {
                    ui.label("Company calendar · no individual shift hours");
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(a) = &assignment {
                        ui.label(
                            RichText::new(format!(
                                "Effective {} · change #{}",
                                a.effective_on, a.sequence
                            ))
                            .small()
                            .color(muted(ui)),
                        );
                    }
                    if self
                        .data
                        .access
                        .allows(crate::staff_roles::Capability::AttendanceAdministration)
                        && ui.button("Assign / change").clicked()
                    {
                        self.shift_state.assignment = Some(ShiftAssignmentDraft::new(
                            &self.data,
                            e.id,
                            self.attendance_date,
                        ));
                    }
                    if ui.button("Assignment history").clicked() {
                        self.shift_state.history_employee = Some(e.id);
                        self.shift_state.history_template = None;
                        self.shift_state.tab = Tab::History;
                    }
                });
            });
            ui.add_space(8.0);
        }
    }
    fn shift_assignment_editor(&mut self, ui: &mut Ui) {
        let Some(mut draft) = self.shift_state.assignment.take() else {
            return;
        };
        let mut save = false;
        let mut cancel = false;
        card(ui, |ui| {
            ui.heading("Assign employee schedule");
            ui.label(RichText::new(self.data.employee_name(draft.employee_id)).strong());
            ui.add_enabled_ui(!self.busy,|ui| {
                ui.label("Shift schedule *");
                let previous_template=draft.template_id;
                egui::ComboBox::from_id_salt("assign_shift_template").width(320.0).selected_text(draft.template_id.and_then(|id|self.data.shifts.templates.iter().find(|t|t.id==id)).map(|t|t.name.as_str()).unwrap_or("Company calendar — no shift hours")).show_ui(ui,|ui| {
                    ui.selectable_value(&mut draft.template_id,None,"Company calendar — no shift hours");
                    for t in self.data.shifts.templates.iter().filter(|t|t.active){ui.selectable_value(&mut draft.template_id,Some(t.id),format!("{} · {}",t.name,shifts::hours(t.start_minute,t.end_minute)));}
                });
                if previous_template!=draft.template_id {draft.expected_template_revision=draft.template_id.and_then(|id|self.data.shifts.templates.iter().find(|t|t.id==id).map(|t|t.revision));}
                forms::date(ui, "Effective date *", &mut draft.effective_on, true, self.data.company.today());
                field(ui,"Reason *",&mut draft.reason,"Initial assignment, schedule change or correction (up to 500 characters)");
                if let Some(t)=draft.template_id.and_then(|id|self.data.shifts.templates.iter().find(|t|t.id==id)) {ui.label(format!("{} · {} · {}",shifts::hours(t.start_minute,t.end_minute),shifts::day_names(&t.days),self.data.company.timezone));}
                ui.add_space(10.0);ui.label(RichText::new("Applies from this date until the next dated assignment. A later save for the same date takes precedence; every earlier change stays in history. Past dates correct the schedule shown for that period. Recorded attendance and filed leave keep their saved snapshots.").color(muted(ui)));
                ui.separator();ui.horizontal_wrapped(|ui| {save=primary(ui,"Save assignment");cancel=ui.button("Cancel").clicked();});
            });
        });
        if save {
            match draft.assignment(&self.data) {
                Ok(_) => {
                    self.shift_state.saving = true;
                    self.send(Command::Change(Action::AssignShift(draft.clone())));
                }
                Err(e) => self.notice = Some((e.to_string(), true)),
            }
        }
        if !cancel {
            self.shift_state.assignment = Some(draft);
        }
    }
    fn shift_history(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if let Some(id) = self.shift_state.history_employee {
                ui.label(RichText::new(self.data.employee_name(id)).strong());
            }
            if self.shift_state.history_template.is_some() {
                ui.label(RichText::new("Shift template versions").strong());
            }
            if ui.button("Show all assignments").clicked() {
                self.shift_state.history_employee = None;
                self.shift_state.history_template = None;
            }
        });
        if let Some(id) = self.shift_state.history_template {
            let mut versions: Vec<_> = self
                .data
                .shifts
                .versions
                .iter()
                .filter(|v| v.template_id == id)
                .cloned()
                .collect();
            versions.sort_by_key(|v| std::cmp::Reverse(v.revision));
            for v in versions {
                card(ui, |ui| {
                    ui.label(
                        RichText::new(format!("{} · version {}", v.snapshot.name, v.revision + 1))
                            .strong(),
                    );
                    ui.label(format!(
                        "{} · {}",
                        shifts::hours(v.snapshot.start_minute, v.snapshot.end_minute),
                        shifts::day_names(&v.snapshot.days)
                    ));
                    ui.label(format!(
                        "{} · {} · {}",
                        if v.snapshot.active {
                            "Active"
                        } else {
                            "Inactive"
                        },
                        if v.snapshot.works_on_holidays {
                            "Works on holidays"
                        } else {
                            "Holidays off"
                        },
                        v.actor_name
                    ));
                    ui.label(
                        v.created_at
                            .with_timezone(&self.data.company.tz())
                            .format("%Y-%m-%d %H:%M:%S %Z")
                            .to_string(),
                    );
                });
                ui.add_space(8.0);
            }
            return;
        }
        let mut rows: Vec<_> = self
            .data
            .shifts
            .assignments
            .iter()
            .filter(|a| {
                self.shift_state
                    .history_employee
                    .is_none_or(|id| a.employee_id == id)
            })
            .cloned()
            .collect();
        rows.sort_by_key(|a| std::cmp::Reverse((a.created_at, a.sequence)));
        if rows.is_empty() {
            empty(
                ui,
                "No schedule assignments recorded. Earlier schedules were not reconstructed.",
            );
        }
        for a in rows {
            card(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} · effective {}",
                        self.data.employee_name(a.employee_id),
                        a.effective_on
                    ))
                    .strong(),
                );
                if let Some(p) = &a.plan {
                    ui.label(format!(
                        "{} · {} · {} · {}",
                        p.name,
                        p.hours(),
                        shifts::day_names(&p.days),
                        p.timezone
                    ));
                } else {
                    ui.label("Company calendar — no individual shift hours");
                }
                if self.data.shifts.assignments.iter().any(|other| {
                    other.employee_id == a.employee_id
                        && other.effective_on == a.effective_on
                        && other.sequence > a.sequence
                }) {
                    ui.label(
                        RichText::new("Replaced by a later change for this effective date")
                            .small()
                            .color(muted(ui)),
                    );
                }
                ui.label(&a.reason);
                ui.label(
                    RichText::new(format!(
                        "Change #{} · {} · {}",
                        a.sequence,
                        a.actor_name,
                        a.created_at
                            .with_timezone(&self.data.company.tz())
                            .format("%Y-%m-%d %H:%M:%S %Z")
                    ))
                    .small()
                    .color(muted(ui)),
                );
            });
            ui.add_space(8.0);
        }
    }
    #[cfg(feature = "qa-screenshot")]
    pub(super) fn prepare_shift_preview(&mut self) {
        let form = std::env::var("HRIS_PREVIEW_FORM").unwrap_or_default();
        if !form.starts_with("shift-") {
            return;
        }
        let role = self.data.access.role;
        self.data.access.role = Role::Administrator;
        let mut day = ShiftTemplateDraft::default();
        day.name = "Office day shift".into();
        let _ = shifts::save_demo_template(&mut self.data, day);
        let mut night = ShiftTemplateDraft::default();
        night.name = "Night operations — service and support".into();
        night.start = "22:00".into();
        night.end = "06:00".into();
        night.days = vec![1, 2, 3, 4, 5, 6];
        night.works_on_holidays = true;
        let _ = shifts::save_demo_template(&mut self.data, night);
        let employee = self.data.employees[0].id;
        let template = self
            .data
            .shifts
            .templates
            .iter()
            .find(|t| t.start_minute == 1320)
            .unwrap()
            .id;
        let date = self.data.company.today();
        let mut a = ShiftAssignmentDraft::new(&self.data, employee, date);
        a.template_id = Some(template);
        a.expected_template_revision = Some(0);
        a.reason = "Synthetic schedule preview".into();
        if let Ok(a) = a.assignment(&self.data) {
            self.data.shifts.assignments.push(a);
        }
        self.data.access.role = role;
        self.page = Page::Attendance;
        self.shift_state.tab = match form.as_str() {
            "shift-assignments" | "shift-assign-form" => Tab::Assignments,
            "shift-history" | "shift-version-history" => Tab::History,
            "shift-daily" => Tab::Daily,
            _ => Tab::Shifts,
        };
        match form.as_str() {
            "shift-template-form" => {
                self.shift_state.template = Some(ShiftTemplateDraft::from(
                    self.data
                        .shifts
                        .templates
                        .iter()
                        .find(|t| t.id == template)
                        .unwrap(),
                ))
            }
            "shift-assign-form" => {
                self.shift_state.assignment =
                    Some(ShiftAssignmentDraft::new(&self.data, employee, date))
            }
            "shift-history" => self.shift_state.history_employee = Some(employee),
            "shift-version-history" => self.shift_state.history_template = Some(template),
            "shift-empty" => self.data.shifts = Default::default(),
            _ => {}
        }
    }
}

fn shift_hours_fields(ui: &mut Ui, start: &mut String, end: &mut String) -> [egui::Rect; 2] {
    ui.columns(2, |columns| {
        let left = columns[0]
            .vertical(|ui| field(ui, "Start time *", start, "08:00"))
            .response
            .rect;
        let right = columns[1]
            .vertical(|ui| field(ui, "End time *", end, "17:00"))
            .response
            .rect;
        [left, right]
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roster_page_resets_for_filters_and_clamps_after_a_refresh() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 6).unwrap();
        let mut state = State::default();
        state.set_roster_context(today, false);
        state.roster_pager.page = 4;
        assert_eq!(state.roster_pager.range(125), 100..125);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            state.roster_pager.controls(ui, 32, "employees");
            assert_eq!(state.roster_pager.range(32), 25..32);
        });
        output.textures_delta.clear();
        state.set_roster_context(today, true);
        assert_eq!(state.roster_pager.range(32), 0..25);
        state.roster_pager.page = 2;
        state.set_roster_context(today - Duration::days(1), false);
        assert_eq!(state.roster_pager.range(55), 0..25);
        state.roster_pager.page = 2;
        state.roster_employee = Some(Uuid::from_u128(100));
        state.set_roster_context(today - Duration::days(1), false);
        assert_eq!(state.roster_pager.range(1), 0..1);
    }

    #[test]
    fn attendance_search_composes_with_status_and_scoped_roster() {
        let mut data = DemoStore::new().data;
        let date = data.company.today();
        let manager = data.employees[0].id;
        let report = data.employees[1].id;
        data.access.role = Role::Manager;
        data.access.employee_id = Some(manager);
        data.access.direct_reports = vec![report];
        data.employees[1].reports_to = Some(manager);
        data.employees[1].employee_code = "TEAM-123".into();
        data.employees[1].department = "Operations".into();
        data.employees[2].employee_code = "TEAM-124".into();
        data.employees[2].department = "Operations".into();
        let mut rows = crate::attendance::daily_roster(&data, date);
        let search = RosterSearch {
            query: " team-12 ".into(),
            department: Some("Operations".into()),
        };
        search.apply(&mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].employee.id, report);
        assert!(RosterFilter::Open.matches(&rows[0]));
        assert!(!RosterFilter::Completed.matches(&rows[0]));
        RosterSearch { department: Some("Finance".into()), ..search }.apply(&mut rows);
        assert!(rows.is_empty());
    }

    #[test]
    fn attendance_filters_use_recorded_punches_schedule_and_approved_leave() {
        let data = DemoStore::new().data;
        let date = data.company.today();
        let mut row = crate::attendance::daily_roster(&data, date)
            .into_iter()
            .find(|row| row.attendance.is_some())
            .unwrap();
        let mut attendance = row.attendance.take().unwrap();
        row.approved_leave = None;
        row.approved_leave_units = 0;
        row.scheduled_workday = false;
        assert!(RosterFilter::All.matches(&row));
        assert!(!RosterFilter::Missing.matches(&row));
        assert_eq!(roster_status(&row), ("Holiday / non-workday", false));
        row.scheduled_workday = true;
        assert!(RosterFilter::Missing.matches(&row));
        assert_eq!(roster_status(&row), ("No check-in", false));
        row.approved_leave = Some(LeaveKind::Annual);
        row.approved_leave_units = 2;
        assert!(RosterFilter::OnLeave.matches(&row));
        assert!(!RosterFilter::Missing.matches(&row));
        assert_eq!(roster_status(&row), ("Approved leave (full day)", false));
        row.approved_leave_units = 1;
        assert!(RosterFilter::Missing.matches(&row));
        assert_eq!(roster_status(&row), ("Approved leave (half-day)", false));
        attendance.checked_out_at = None;
        row.attendance = Some(attendance);
        assert!(RosterFilter::Open.matches(&row));
        assert_eq!(roster_status(&row), ("Checked in", true));
        assert!(RosterFilter::OnLeave.matches(&row));
        assert!(!RosterFilter::Completed.matches(&row));
        assert!(!RosterFilter::Missing.matches(&row));
        let attendance = row.attendance.as_mut().unwrap();
        attendance.checked_out_at = Some(attendance.checked_in_at + Duration::hours(8));
        assert!(RosterFilter::Completed.matches(&row));
        assert_eq!(roster_status(&row), ("Completed", true));
        assert!(!RosterFilter::Open.matches(&row));
    }

    #[test]
    fn both_shift_time_fields_fit_and_align_at_normal_and_enlarged_display_sizes() {
        for width in [730.0, 520.0, 420.0] {
            let ctx = egui::Context::default();
            configure_theme(&ctx);
            let mut start = "22:00".to_owned();
            let mut end = "06:00".to_owned();
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(width, 600.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let outer = ui.available_rect_before_wrap();
                        let cells = shift_hours_fields(ui, &mut start, &mut end);
                        assert!(
                            (cells[0].top() - cells[1].top()).abs() < 1.0,
                            "Misaligned time fields: {cells:?}"
                        );
                        assert!(
                            cells[0].right() <= cells[1].left(),
                            "Time fields overlap: {cells:?}"
                        );
                        assert!(
                            cells[1].right() <= outer.right() + 1.0,
                            "End-time field exceeds viewport: {cells:?} / {outer:?}"
                        );
                    },
                );
                output.textures_delta.clear();
            }
        }
    }
}
