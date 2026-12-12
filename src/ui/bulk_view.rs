use super::*;
use crate::bulk::{self, Batch, Draft, Field};
use crate::staff_roles::Capability;

#[derive(Default)]
pub(super) struct State {
    draft: Draft,
    search: String,
    department: String,
    kind: EmploymentFilter,
    location: EmploymentFilter,
    selected_only: bool,
    pager: ListPager,
    editing: bool,
    review: Option<Batch>,
    sent: bool,
    error: String,
}

impl State {
    pub(super) fn new(app: &HrisApp) -> Self {
        Self {
            draft: Draft {
                date: app.data.company.today().to_string(),
                ..Default::default()
            },
            search: app.search.clone(),
            department: app.department.clone(),
            kind: app.employment_type_filter,
            location: app.work_location_filter,
            ..Default::default()
        }
    }
    pub(super) fn confirmed(&self, id: Uuid) -> bool {
        self.sent && self.review.as_ref().is_some_and(|b| b.id == id)
    }

    fn choose(&mut self, ui: &mut Ui, data: &Snapshot) {
        let selected = &mut self.draft.selected;
        let count = selected.len();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{count} of {} selected", bulk::LIMIT));
            if ui
                .add_enabled(count > 0, egui::Button::new("Choose change →"))
                .clicked()
            {
                self.editing = true;
                self.pager.page = 0;
            }
            if ui
                .add_enabled(count > 0, egui::Button::new("Clear selection"))
                .clicked()
            {
                selected.clear();
                self.selected_only = false;
            }
        });
        ui.weak("Active employees only. Selections stay checked across pages and filters.");
        let previous = (self.search.clone(), self.selected_only);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Name, code, department or title")
                    .desired_width(275.0),
            );
            ui.checkbox(&mut self.selected_only, "Selected only");
            if ui.button("Clear filters").clicked() {
                self.search.clear();
                self.department.clear();
                self.kind = EmploymentFilter::All;
                self.location = EmploymentFilter::All;
                self.selected_only = false;
                self.pager.page = 0;
            }
        });
        if previous != (self.search.clone(), self.selected_only) {
            self.pager.page = 0;
        }
        if !self.department.is_empty()
            || self.kind != EmploymentFilter::All
            || self.location != EmploymentFilter::All
        {
            ui.weak("Directory filters applied. Clear filters to see all active employees.");
        }
        let q = self.search.trim().to_lowercase();
        let mut rows = data
            .active()
            .filter(|e| {
                e.company_id == data.company.id
                    && (if self.selected_only {
                        selected.contains(&e.id)
                    } else {
                        (self.department.is_empty() || self.department == e.department)
                            && self.kind.matches(e.employment_type_id)
                            && self.location.matches(e.work_location_id)
                    })
                    && (employee_identity_matches(e, &q)
                        || e.department.to_lowercase().contains(&q)
                        || e.job_title.to_lowercase().contains(&q)
                        || EmploymentKind::EmploymentType
                            .display(data, e.employment_type_id)
                            .to_lowercase()
                            .contains(&q)
                        || EmploymentKind::WorkLocation
                            .display(data, e.work_location_id)
                            .to_lowercase()
                            .contains(&q))
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|e| (&e.full_name, &e.employee_code));
        self.pager.controls(ui, rows.len(), "employees");
        let page = &rows[self.pager.range(rows.len())];
        if rows.is_empty() {
            ui.label("No matches. Clear filters or change your search.");
            return;
        }
        let extra = page.iter().filter(|e| !selected.contains(&e.id)).count();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    extra > 0 && extra + selected.len() <= bulk::LIMIT,
                    egui::Button::new(format!("Select page ({})", page.len())),
                )
                .clicked()
            {
                selected.extend(page.iter().map(|e| e.id));
            }
            ui.weak(format!("{} matching", rows.len()));
        });
        for e in page {
            let mut on = selected.contains(&e.id);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        on || selected.len() < bulk::LIMIT,
                        egui::Checkbox::new(&mut on, bulk::person(e)),
                    )
                    .changed()
                {
                    if on {
                        selected.insert(e.id);
                    } else {
                        selected.remove(&e.id);
                    }
                }
                ui.weak(
                    [&e.department, &e.job_title]
                        .into_iter()
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                );
            });
        }
    }

    fn edit(&mut self, ui: &mut Ui, data: &Snapshot) {
        let d = &mut self.draft;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} selected", d.selected.len()));
            if ui.button("Change selection").clicked() {
                self.editing = false;
                self.error.clear();
            }
        });
        let was = d.field;
        egui::ComboBox::from_label("Field to update")
            .selected_text(d.field.label())
            .show_ui(ui, |ui| {
                for field in Field::ALL {
                    if field != Field::Shift
                        || data.access.allows(Capability::AttendanceAdministration)
                    {
                        ui.selectable_value(&mut d.field, field, field.label());
                    }
                }
            });
        if was != d.field {
            d.text.clear();
            d.reference = None;
            self.error.clear();
        }
        ui.add_space(6.0);
        match d.field {
            Field::Department | Field::JobTitle => {
                ui.label(format!("New {}", d.field.label().to_lowercase()));
                ui.horizontal_wrapped(|ui| {
                    ui.text_edit_singleline(&mut d.text);
                    egui::ComboBox::from_id_salt("bulk-existing")
                        .selected_text("Use existing")
                        .show_ui(ui, |ui| {
                            for value in data
                                .active()
                                .filter(|e| e.company_id == data.company.id)
                                .map(|e| {
                                    if d.field == Field::Department {
                                        &e.department
                                    } else {
                                        &e.job_title
                                    }
                                })
                                .filter(|v| !v.is_empty())
                                .collect::<std::collections::BTreeSet<_>>()
                            {
                                ui.selectable_value(&mut d.text, value.clone(), value);
                            }
                        });
                });
            }
            Field::ReportsTo | Field::EmploymentType | Field::WorkLocation | Field::Shift => {
                let choices: Vec<_> = match d.field {
                    Field::ReportsTo => data
                        .active()
                        .filter(|e| e.company_id == data.company.id && !d.selected.contains(&e.id))
                        .map(|e| (e.id, bulk::person(e)))
                        .collect(),
                    Field::Shift => data
                        .shifts
                        .templates
                        .iter()
                        .filter(|t| t.active && t.company_id == data.company.id)
                        .map(|t| {
                            (
                                t.id,
                                bulk::plan_label(&crate::shifts::ShiftPlan::capture(
                                    t,
                                    &data.company.timezone,
                                )),
                            )
                        })
                        .collect(),
                    _ => (if d.field == Field::EmploymentType {
                        EmploymentKind::EmploymentType
                    } else {
                        EmploymentKind::WorkLocation
                    })
                    .choices(data)
                    .iter()
                    .filter(|v| v.active && v.company_id == data.company.id)
                    .map(|v| (v.id, v.name.clone()))
                    .collect(),
                };
                let current = choices
                    .iter()
                    .find(|(id, _)| Some(*id) == d.reference)
                    .map_or("Choose a value", |(_, v)| v.as_str());
                egui::ComboBox::from_id_salt("bulk-new")
                    .width(310.0)
                    .truncate()
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (id, label) in choices {
                            ui.selectable_value(&mut d.reference, Some(id), label);
                        }
                    });
                if d.field == Field::Shift {
                    forms::date(
                        ui,
                        "Effective date",
                        &mut d.date,
                        true,
                        data.company.today(),
                    );
                }
            }
        }
        ui.label("Reason for this change");
        ui.add(
            egui::TextEdit::singleline(&mut d.reason)
                .desired_width(430.0)
                .hint_text("Required · up to 500 characters"),
        );
        if primary(ui, "Review changes →") {
            match d.preview(data) {
                Ok(batch) => {
                    self.review = Some(batch);
                    self.pager.page = 0;
                    self.error.clear();
                }
                Err(e) => self.error = e.to_string(),
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
    }
}

impl HrisApp {
    pub(super) fn bulk_editor(&mut self, ui: &mut Ui) {
        let Some(mut state) = self.bulk.take() else {
            return;
        };
        if !bulk::allowed(&self.data) {
            return;
        }
        let mut close = false;
        let step = if state.review.is_some() {
            "3 · Review changes"
        } else if state.editing {
            "2 · Choose a change"
        } else {
            "1 · Select employees"
        };
        ui.horizontal_wrapped(|ui| {
            ui.heading("Bulk update");
            ui.label(step);
            close = ui
                .button(if state.sent { "Close review" } else { "Cancel" })
                .clicked();
        });
        card(ui, |ui| {
            if let Some(batch) = &state.review {
                ui.heading(format!("{} → {}", state.draft.field.label(), batch.after));
                ui.label(format!("Reason · {}", state.draft.reason.trim()));
                ui.strong(format!(
                    "{} to update · {} already match and will be skipped",
                    batch.len(),
                    batch.unchanged
                ));
                if state.draft.field == Field::Shift {
                    ui.weak("The shift starts on the effective date. Existing punches and issued payslips stay intact.");
                }
                ui.weak(
                    "All changes save together. If records conflict, refresh and review again.",
                );
                if state.sent && !self.busy {
                    ui.label("No confirmation yet. Retry this same update or verify the records before starting over.");
                }
                let mut back = false;
                ui.horizontal_wrapped(|ui| {
                    back = ui
                        .button(if state.sent { "Return to edit" } else { "Back" })
                        .clicked();
                    let label = if state.sent {
                        "Retry same update".to_owned()
                    } else {
                        format!("Apply to {} employee(s)", batch.len())
                    };
                    if primary(ui, &label) && !self.busy {
                        state.sent = true;
                        self.send(Command::Change(Action::Bulk(batch.clone())));
                    }
                });
                state.pager.controls(ui, batch.len(), "changes");
                let range = state.pager.range(batch.len());
                for (name, before) in batch.details().skip(range.start).take(range.len()) {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(name);
                        ui.label(format!("{before} → {}", batch.after));
                    });
                }
                if back {
                    state.review = None;
                    state.sent = false;
                    state.pager.page = 0;
                }
            } else if state.editing {
                state.edit(ui, &self.data);
            } else {
                state.choose(ui, &self.data);
            }
        });
        if !close {
            self.bulk = Some(state);
        }
    }
}
