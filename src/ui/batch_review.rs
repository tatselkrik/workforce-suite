use super::*;
use crate::bulk::log::{Entry, PAGE, Undo};

#[derive(Default)]
pub(super) struct History {
    page: usize,
    list: Option<Vec<Entry>>,
    detail: Option<usize>,
    reviewing: bool,
    reason: String,
    retry: Option<Undo>,
    error: String,
    pager: ListPager,
}
impl History {
    pub(super) fn loaded(page: usize, rows: Vec<Entry>) -> Self {
        Self {
            page,
            list: Some(rows),
            ..Default::default()
        }
    }
    pub(super) fn confirmed(&self, id: Uuid) -> bool {
        self.retry.as_ref().is_some_and(|u| u.retry_id == id)
    }
    pub(super) fn editing(&self) -> bool {
        self.reviewing || self.retry.is_some()
    }
}
impl HrisApp {
    pub(super) fn history_panel(&mut self, ui: &mut Ui) {
        let Some(mut state) = self.batch_history.take() else {
            return;
        };
        if !crate::bulk::allowed(&self.data) {
            return;
        }
        let mut close = false;
        let mut reload = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading("Bulk history");
            if !state.editing() {
                if ui.button("Directory").clicked() {
                    close = true;
                }
                if ui.button("Reload history").clicked() {
                    reload = Some(state.page);
                }
            }
        });
        if let Some(list) = &state.list {
            let tz = self.data.company.tz();
            let fmt = self.time_format();
            if let Some(e) = state.detail.and_then(|i| list.get(i)) {
                let reversed = e.reversed_at.is_some();
                card(ui, |ui| {
                    ui.heading(format!(
                        "{} · {} {}",
                        e.field.label(),
                        e.total,
                        if e.total == 1 {
                            "employee"
                        } else {
                            "employees"
                        }
                    ));
                    ui.label(format!(
                        "{} · {}",
                        account_timestamp(&e.saved_at.to_rfc3339(), tz, fmt),
                        e.actor_name.as_deref().unwrap_or("Earlier batch")
                    ));
                    ui.label(format!("Reason · {}", e.reason));
                    if let Some(day) = e.effective_on {
                        ui.label(format!("Effective {day}"));
                    }
                    if let Some(when) = e.reversed_at {
                        ui.strong(format!(
                            "Reversed by {} · {}",
                            e.reversed_name.as_deref().unwrap_or("HR staff"),
                            account_timestamp(&when.to_rfc3339(), tz, fmt)
                        ));
                        ui.label(e.reversal_reason.as_deref().unwrap_or_default());
                    }
                    if state.reviewing {
                        ui.strong("Review reversal · saved value → original value");
                        ui.label("All rows must still match. Reversing adds a new history entry for every change.");
                        if state.retry.is_none() {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.reason)
                                    .hint_text("Reason for reversal")
                                    .desired_width(400.0),
                            );
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("Cancel reversal").clicked() {
                                    state.reviewing = false;
                                    state.error.clear();
                                    state.reason.clear();
                                }
                                if primary(ui, &format!("Confirm reversal ({})", e.total)) {
                                    match e.request(&self.data, &state.reason) {
                                        Ok(u) => {
                                            state.error.clear();
                                            state.retry = Some(u.clone());
                                            self.send(Command::ReverseBatch(u));
                                        }
                                        Err(err) => state.error = err.to_string(),
                                    }
                                }
                            });
                            if !state.error.is_empty() {
                                ui.colored_label(ui.visuals().error_fg_color, &state.error);
                            }
                        } else if let Some(request) = &state.retry {
                            ui.label(format!("Reversal reason · {}", request.reason));
                            if !self.busy {
                                ui.label("Retry the same request if confirmation was interrupted, or reload history to check its status.");
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("Retry same reversal").clicked() {
                                        self.send(Command::ReverseBatch(request.clone()));
                                    }
                                    if ui.button("Discard review and reload").clicked() {
                                        reload = Some(state.page);
                                    }
                                });
                            }
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("All batches").clicked() {
                                state.detail = None;
                                state.pager.page = 0;
                            }
                            if !reversed {
                                match e.eligible(&self.data) {
                                    Ok(()) => {
                                        if ui.button("Review reversal").clicked() {
                                            state.reviewing = true;
                                            state.pager.page = 0;
                                        }
                                    }
                                    Err(err) => {
                                        ui.weak(err.to_string());
                                    }
                                }
                            }
                        });
                    }
                    if let Some(rows) = &e.changes {
                        state.pager.controls(ui, rows.len(), "changes");
                        for row in &rows[state.pager.range(rows.len())] {
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                ui.strong(&row.person);
                                let (a, b) = if state.reviewing {
                                    (&row.after, &row.before)
                                } else {
                                    (&row.before, &row.after)
                                };
                                ui.label(format!("{a} → {b}"));
                            });
                        }
                    }
                });
            } else {
                ui.weak("Newest first · select a batch to see its original changes and reversal status.");
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(state.page > 0, egui::Button::new("Newer"))
                        .clicked()
                    {
                        reload = Some(state.page.saturating_sub(1));
                    }
                    ui.label(format!("Page {}", state.page + 1));
                    if ui
                        .add_enabled(list.len() > PAGE, egui::Button::new("Older"))
                        .clicked()
                    {
                        reload = Some(state.page + 1);
                    }
                });
                if list.is_empty() {
                    ui.label("No saved batches on this page.");
                }
                for (i, e) in list.iter().take(PAGE).enumerate() {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(format!("{} · {}", e.field.label(), e.total))
                            .clicked()
                        {
                            state.detail = Some(i);
                        }
                        ui.label(account_timestamp(&e.saved_at.to_rfc3339(), tz, fmt));
                        ui.label(e.actor_name.as_deref().unwrap_or("Earlier batch"));
                        ui.strong(if e.reversed_at.is_some() {
                            "Reversed"
                        } else if e.changes.is_none() {
                            "History only"
                        } else {
                            "Applied"
                        });
                    });
                    ui.weak(&e.reason);
                }
            }
        } else if self.busy {
            ui.label("Loading batch history…");
        } else {
            ui.label("History unavailable. Reload to try again.");
        }
        if let Some(page) = reload {
            state = History {
                page,
                ..Default::default()
            };
            self.send(Command::BatchHistory(page));
        }
        if !close {
            self.batch_history = Some(state);
        }
    }
}
