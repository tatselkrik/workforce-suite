use super::search_index::{self, Target};
use super::*;
use crate::desktop::Product;

const QUERY_ID: &str = "find-employee-query";
const MAX_RESULTS: usize = 40;

#[derive(Clone)]
pub(super) struct State {
    query: String,
    focus_query: bool,
    access: crate::access::Access,
    company: Uuid,
    modules: Vec<Module>,
}

impl State {
    fn new(data: &Snapshot) -> Self {
        Self {
            query: String::new(),
            focus_query: true,
            access: data.access.clone(),
            company: data.company.id,
            modules: data.workspaces.enabled.clone(),
        }
    }
    fn current(&self, data: &Snapshot) -> bool {
        search_index::available(data)
            && self.company == data.company.id
            && self.access == data.access
            && self.modules == data.workspaces.enabled
    }
}

pub(super) enum RecordOrigin {
    Calendar,
    Search(State),
    Document(Option<Uuid>),
}

fn finder_dialog(
    ctx: &egui::Context,
    data: &Snapshot,
    state: &mut State,
    shortcuts: &shortcuts::State,
    can_open: bool,
) -> egui::ModalResponse<Option<Target>> {
    egui::Modal::new(egui::Id::unique("employee-finder")).show(ctx, |ui| {
        let width = (ctx.content_rect().width() - 72.0).clamp(240.0, 520.0);
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.heading("Search WorkforcePH HR");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Close").clicked() {
                    ui.close();
                }
            });
        });
        let query = ui.add(
            egui::TextEdit::singleline(&mut state.query)
                .id(egui::Id::unique(QUERY_ID))
                .hint_text("Employee, applicant, page or action")
                .char_limit(120)
                .desired_width(f32::INFINITY),
        );
        if std::mem::take(&mut state.focus_query) {
            query.request_focus();
        }
        ui.small("Search uses your current loaded records and permissions.");
        let mut results = search_index::matches(data, &state.query);
        if state.query.trim().is_empty() {
            let mut people = shortcuts.suggestions(data);
            people.append(&mut results);
            results = people;
        }
        if results.is_empty() {
            ui.label("No permitted results match. Try a name, code or page title.");
            return None;
        }
        let enter = (query.has_focus() || query.lost_focus())
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let mut open = if can_open && enter && results.len() == 1 {
            Some(results[0].target)
        } else {
            None
        };
        let shown = results.len().min(MAX_RESULTS);
        let height = (ctx.content_rect().height() - 220.0).clamp(96.0, 300.0);
        let results_scroll = egui::ScrollArea::vertical()
            .id_salt("employee-finder-results")
            .max_height(height);
        let results_scroll = if query.changed() {
            results_scroll.vertical_scroll_offset(0.0)
        } else {
            results_scroll
        };
        results_scroll.show(ui, |ui| {
            for result in results.iter().take(shown) {
                let detail = if result.detail.is_empty() {
                    result.kind.to_owned()
                } else {
                    format!("{} · {}", result.kind, result.detail)
                };
                let label = format!("{}\n{detail}", result.label);
                let button = egui::Button::new(label)
                    .wrap_mode(egui::TextWrapMode::Wrap)
                    .min_size(Vec2::new(ui.available_width(), 30.0));
                if ui.add_enabled(can_open, button).clicked() {
                    open = Some(result.target);
                }
            }
        });
        if results.len() > MAX_RESULTS {
            ui.small(format!(
                "Showing {shown} of {}. Type more to narrow the results.",
                results.len()
            ));
        } else if results.len() == 1 {
            ui.small("Press Enter to open the match.");
        }
        open
    })
}

impl HrisApp {
    fn reconcile_search_scope(&mut self, ctx: &egui::Context) {
        if self
            .employee_finder
            .as_ref()
            .is_some_and(|s| !s.current(&self.data))
        {
            self.employee_finder = None;
            clear_edit_history(ctx, &[QUERY_ID]);
        }
        if self
            .applicant_search_origin
            .as_ref()
            .is_some_and(|s| !s.current(&self.data))
        {
            self.applicant_search_origin = None;
            clear_edit_history(ctx, &[QUERY_ID]);
        }
        if let Some(RecordOrigin::Search(state)) = &mut self.employee_record_origin {
            if !state.current(&self.data) {
                *state = State::new(&self.data);
            }
        }
    }

    fn activate_search_target(&mut self, target: Target, state: State, ctx: &egui::Context) {
        if !state.current(&self.data)
            || !self.can_open_employee_finder()
            || !search_index::permitted(&self.data, target)
        {
            return;
        }
        match target {
            Target::Employee(id) => {
                self.open_employee(id);
                self.employee_record_origin = Some(RecordOrigin::Search(state));
            }
            Target::Applicant(id) => {
                self.navigate(Page::Hiring, ctx);
                if self.page != Page::Hiring {
                    return;
                }
                let Some(record) = self
                    .data
                    .hiring
                    .records
                    .iter()
                    .find(|a| a.id == id && a.company_id == self.data.company.id)
                    .cloned()
                else {
                    return;
                };
                self.recruiting_state = Default::default();
                self.onboarding_state = Default::default();
                self.hiring_state.open(record);
                self.hiring_state.tab = hiring_view::Tab::Details;
                self.applicant_search_origin = Some(state);
            }
            Target::Page(page) => self.navigate(page, ctx),
            Target::AddEmployee => {
                self.navigate(Page::Employees, ctx);
                if self.page == Page::Employees {
                    self.employee_view = EmployeeView::Directory;
                    self.new_employee();
                }
            }
            Target::AddApplicant => {
                self.navigate(Page::Hiring, ctx);
                if self.page == Page::Hiring {
                    self.recruiting_state = Default::default();
                    self.onboarding_state = Default::default();
                    self.hiring_state.add(self.data.company.today());
                    self.applicant_search_origin = None;
                }
            }
        }
    }

    pub(super) fn return_to_applicant_search(&mut self) {
        if let Some(mut state) = self.applicant_search_origin.take()
            && state.current(&self.data)
            && self.can_open_employee_finder()
        {
            state.focus_query = true;
            self.employee_finder = Some(state);
        }
    }

    pub(super) fn employee_finder_available(&self) -> bool {
        self.desktop.product == Product::Hris
            && self.data.mode != Mode::SignedOut
            && self.data.access.uses_desktop()
            && search_index::available(&self.data)
    }

    fn can_open_employee_finder(&self) -> bool {
        self.employee_finder_available()
            && !self.busy
            && !self.has_unsaved_edits()
            && self.correction_history.is_none()
            && self.session_confirmation.is_none()
            && !self.update_confirmation
    }

    fn search_disabled_reason(&self) -> &'static str {
        if self.busy {
            "Wait for the current request to finish."
        } else if self.queue_views_state.editing() {
            "Confirm or resolve the saved-filter change first."
        } else if self.employee_form.is_some() {
            "Close the employee record, or save or discard its edits first."
        } else if self.hiring_state.editing() {
            "Close the applicant record, or finish its edits first."
        } else if self.correction_form.is_some() || self.request_state.editing() {
            "Save or cancel the attendance correction first."
        } else if self.leave_form.is_some() || self.leave_state.draft.is_some() {
            "Submit or cancel the open leave request first."
        } else if self.services_state.editing() {
            "Save, resolve or discard the service-request draft first."
        } else if self.has_unsaved_edits() {
            "Save, resolve or discard the open draft before searching."
        } else if self.correction_history.is_some() {
            "Close attendance correction history first."
        } else if self.session_confirmation.is_some() {
            "Confirm or cancel the session action first."
        } else if self.update_confirmation {
            "Confirm or cancel the app update first."
        } else {
            "Search requires an active staff session in this workspace."
        }
    }

    fn employee_in_finder_scope(&self, id: Uuid) -> bool {
        self.employee_finder_available()
            && search_index::permitted(&self.data, Target::Employee(id))
    }

    pub(super) fn reconcile_employee_record_origin(&mut self, ctx: &egui::Context) {
        self.reconcile_search_scope(ctx);
        let Some(origin) = &self.employee_record_origin else {
            return;
        };
        let visible = self
            .employee_form
            .as_ref()
            .and_then(|draft| draft.id)
            .is_some_and(|id| match origin {
                RecordOrigin::Search(_) => self.employee_in_finder_scope(id),
                RecordOrigin::Calendar => self.employee_in_finder_scope(id),
                RecordOrigin::Document(_) => documents::authorize(&self.data, id).is_ok(),
            });
        if !visible {
            self.employee_record_origin = None;
            self.employee_form = None;
            self.contacts_form = None;
            self.document_form = None;
            self.account_form = None;
            self.clear_profile_secrets(ctx);
        }
    }

    pub(super) fn return_to_employee_search(&mut self) {
        if let Some(RecordOrigin::Search(mut state)) = self.employee_record_origin.take() {
            state.focus_query = true;
            self.employee_finder = Some(state);
        }
    }

    pub(super) fn open_employee_finder(&mut self) {
        if self.employee_finder.is_none() && self.can_open_employee_finder() {
            self.employee_finder = Some(State::new(&self.data));
        }
    }

    pub(super) fn employee_finder_button(&mut self, ui: &mut Ui) {
        if self.employee_finder_available()
            && ui
                .add_enabled(
                    self.can_open_employee_finder(),
                    egui::Button::new(RichText::new("Search").size(12.0)),
                )
                .on_hover_text("Ctrl+K")
                .on_disabled_hover_text(self.search_disabled_reason())
                .clicked()
        {
            self.open_employee_finder();
        }
    }

    pub(super) fn employee_finder_shortcut(&mut self, ctx: &egui::Context) {
        self.reconcile_search_scope(ctx);
        if self.employee_finder.is_none()
            && self.can_open_employee_finder()
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::K))
        {
            self.open_employee_finder();
        }
    }

    pub(super) fn show_employee_finder(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.employee_finder.take() else {
            return;
        };
        if !self.employee_finder_available() || !state.current(&self.data) {
            clear_edit_history(ctx, &[QUERY_ID]);
            return;
        }
        let modal = finder_dialog(
            ctx,
            &self.data,
            &mut state,
            &self.shortcuts,
            self.can_open_employee_finder(),
        );
        if modal.should_close() {
            clear_edit_history(ctx, &[QUERY_ID]);
            return;
        }
        if let Some(target) = modal.inner
            && self.can_open_employee_finder()
            && search_index::permitted(&self.data, target)
        {
            self.activate_search_target(target, state, ctx);
            clear_edit_history(ctx, &[QUERY_ID]);
            return;
        }
        self.employee_finder = Some(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_focuses_search_and_opens_one_match_with_enter() {
        let data = DemoStore::new().data;
        let ctx = egui::Context::default();
        let mut state = State::new(&data);
        let mut draw = |events, can_open| {
            let mut selection = None;
            let mut closed = false;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(800.0, 576.0),
                    )),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |_| {
                    let dialog = finder_dialog(
                        &ctx,
                        &data,
                        &mut state,
                        &shortcuts::State::default(),
                        can_open,
                    );
                    selection = selection.or(dialog.inner);
                    closed |= dialog.should_close();
                },
            );
            output.textures_delta.clear();
            (selection, closed)
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(draw(vec![], true), (None, false));
        assert_eq!(
            draw(vec![egui::Event::Text("ns-002".into())], true),
            (None, false)
        );
        assert_eq!(
            draw(vec![key(egui::Key::Enter)], true),
            (Some(Target::Employee(data.employees[1].id)), false)
        );
        assert_eq!(draw(vec![key(egui::Key::Escape)], true), (None, true));
    }

    #[test]
    fn employee_search_requires_the_current_team_and_company_scope() {
        let mut data = DemoStore::new().data;
        let report = data.employees[1].id;
        data.access.role = Role::Manager;
        data.access.employee_id = Some(data.employees[3].id);
        data.access.direct_reports = vec![report, data.employees[2].id];
        let employees = |query: &str| {
            search_index::matches(&data, query)
                .into_iter()
                .filter_map(|r| {
                    if let Target::Employee(id) = r.target {
                        Some(id)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        let results = employees(" ns-00 ");
        assert_eq!(results.len(), 2);
        assert!(results.contains(&report));
        assert_eq!(employees("JAMIE")[0], report);
        data.employees[1].company_id = Uuid::from_u128(80);
        assert!(search_index::matches(&data, "Jamie").is_empty());
        assert!(search_index::matches(&data, "Taylor").is_empty());
        assert!(
            search_index::matches(&data, "   ")
                .iter()
                .all(|r| !matches!(r.target, Target::Employee(_)))
        );
    }

    #[test]
    fn a_search_query_cannot_carry_across_identity_role_team_or_hidden_module_changes() {
        let mut data = DemoStore::new().data;
        let state = State::new(&data);
        assert!(state.current(&data));
        data.access.direct_reports.push(Uuid::from_u128(92610));
        assert!(!state.current(&data));
        data.access = state.access.clone();
        data.access.user_id = Uuid::from_u128(92611);
        assert!(!state.current(&data));
        data.access = state.access.clone();
        data.access.role = Role::Manager;
        assert!(!state.current(&data));
        data.access = state.access.clone();
        data.workspaces.enabled.clear();
        assert!(!state.current(&data));
        data.workspaces.enabled = state.modules.clone();
        data.mode = Mode::SignedOut;
        assert!(!state.current(&data));
    }
}
