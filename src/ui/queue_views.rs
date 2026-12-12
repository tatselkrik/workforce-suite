use super::*;
use crate::queue_views::{DayBasis, Filters, Queue, Request, View};
use crate::report_views::Period;
use std::collections::BTreeMap;

pub(super) fn actor(data: &Snapshot) -> crate::access::Access {
    let mut a = data.access.clone();
    if data.mode == Mode::Demo && a.user_id.is_nil() {
        a.user_id = crate::queue_views::DEMO_USER;
    }
    a
}
#[derive(Default)]
struct Slot {
    selected: Option<Uuid>,
    name: String,
    day_basis: Option<DayBasis>,
    period: Period,
    remove: bool,
}
#[derive(Default)]
pub(super) struct State {
    actor: Option<crate::access::Access>,
    load_attempted: bool,
    slots: BTreeMap<Queue, Slot>,
    pending: Option<Request>,
    error: Option<String>,
}
#[derive(Default)]
struct Outcome {
    apply: Option<Filters>,
    command: Option<AccountAction>,
}
impl State {
    pub(super) fn editing(&self) -> bool {
        self.pending.is_some() || self.slots.values().any(|s| s.remove)
    }
    pub(super) fn sync(&mut self, data: &Snapshot, account: Option<&AccountProfile>) {
        let access = actor(data);
        if self.actor.as_ref() != Some(&access) {
            *self = Self {
                actor: Some(access.clone()),
                ..Self::default()
            };
        }
        if let (Some(request), Some(saved)) =
            (&self.pending, account.and_then(|a| a.queue_views.as_ref()))
        {
            if request.accept(saved, &access).is_ok() {
                self.pending = None;
                self.error = None;
                for slot in self.slots.values_mut() {
                    slot.remove = false;
                }
            }
        }
    }
    fn show(
        &mut self,
        ui: &mut Ui,
        data: &Snapshot,
        account: Option<&AccountProfile>,
        current: Filters,
        busy: bool,
        can_apply: bool,
    ) -> Outcome {
        self.sync(data, account);
        let access = actor(data);
        let queue = current.queue();
        let mut out = Outcome::default();
        let source = account
            .and_then(|a| a.queue_views.as_ref())
            .filter(|p| p.validate(&access).is_ok());
        egui::CollapsingHeader::new("Saved filters").id_salt(("queue-presets",queue,access.company_id,access.user_id)).show(ui,|ui| {
            ui.label(RichText::new("Save these filters for your account.").small().color(muted(ui)));
            if source.is_none() {
                if !busy && !self.load_attempted {
                    self.load_attempted=true;out.command=Some(AccountAction::LoadQueueViews{company_id:data.company.id});
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(if busy {"Loading saved filters…"}else{"Saved filters have not been loaded."});
                    if ui.add_enabled(!busy,egui::Button::new("Load saved filters")).clicked() {
                        self.load_attempted=true;out.command=Some(AccountAction::LoadQueueViews{company_id:data.company.id});
                    }
                }); return;
            }
            let source=source.unwrap();
            if let Some(request)=self.pending.clone() {
                ui.label(if busy {"Saving your filters…"}else{"The previous change has not been confirmed."});
                let conflicted=source.revision>request.source.revision && request.accept(source,&access).is_err();
                if conflicted { ui.label("Another saved version is available. Keep it and review your filters before saving again."); }
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!busy&&!conflicted,egui::Button::new("Retry same change")).clicked() {
                        out.command=Some(AccountAction::SaveQueueViews(request));
                    }
                    if ui.add_enabled(!busy,egui::Button::new("Reload saved filters")).clicked() {
                        out.command=Some(AccountAction::LoadQueueViews{company_id:data.company.id});
                    }
                    if ui.add_enabled(!busy&&conflicted,egui::Button::new("Keep loaded version")).clicked() {
                        self.pending=None;self.error=None;
                        for s in self.slots.values_mut() {s.remove=false;}
                    }
                }); return;
            }
            let mut slot=self.slots.remove(&queue).unwrap_or_default();
            let old=slot.selected;
            let selected=source.views.iter().find(|v|Some(v.id)==slot.selected && v.filters.queue()==queue);
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt(("saved-queue",queue)).width(220.0).truncate()
                    .selected_text(selected.map_or("Choose a saved filter",|v|v.name.as_str()))
                    .show_ui(ui,|ui| {
                        ui.selectable_value(&mut slot.selected,None,"Choose a saved filter");
                        for v in source.views.iter().filter(|v|v.filters.queue()==queue) {
                            ui.selectable_value(&mut slot.selected,Some(v.id),&v.name);
                        }
                    });
                if ui.add_enabled(!busy&&can_apply&&selected.is_some(),egui::Button::new("Apply filter")).clicked() {
                    match selected.unwrap().filters.resolve(data,data.company.today()) {
                        Ok(f)=>{out.apply=Some(f);self.error=None;},Err(e)=>self.error=Some(e.to_string()),
                    }
                }
                if ui.add_enabled(!busy&&selected.is_some(),egui::Button::new("Remove filter")).clicked() {
                    slot.remove=true;
                }
            });
            if old!=slot.selected {
                slot.remove=false;
                if let Some(v)=source.views.iter().find(|v|Some(v.id)==slot.selected) {
                    slot.name=v.name.clone();
                    match &v.filters {
                        Filters::Attendance{day,..}=>slot.day_basis=Some(day.basis),
                        Filters::Leave{period,..}=>slot.period=*period,_=>{},
                    }
                }
            }
            let mut to_save=current;
            ui.horizontal_wrapped(|ui| {
                ui.label("Name");
                ui.add_enabled(!busy,egui::TextEdit::singleline(&mut slot.name)
                    .id_salt(("queue-filter-name",queue,access.company_id,access.user_id))
                    .char_limit(80).desired_width(200.0));
                match &mut to_save {
                    Filters::Attendance{day,..}=>{
                        let fixed=day.resolve(data.company.today()).ok();
                        let basis=slot.day_basis.get_or_insert(day.basis);
                        egui::ComboBox::from_id_salt("queue-day-basis").selected_text(match basis {
                            DayBasis::Today=>"Company today",DayBasis::Yesterday=>"Yesterday",DayBasis::Fixed=>"Current selected date",
                        }).show_ui(ui,|ui| {
                            ui.selectable_value(basis,DayBasis::Today,"Company today");
                            ui.selectable_value(basis,DayBasis::Yesterday,"Yesterday");
                            ui.selectable_value(basis,DayBasis::Fixed,"Current selected date");
                        });
                        day.basis=*basis;day.date=if *basis==DayBasis::Fixed{fixed}else{None};
                    }
                    Filters::Leave{period,..}=>{
                        egui::ComboBox::from_id_salt("queue-period").selected_text(slot.period.label()).show_ui(ui,|ui| {
                            for p in Period::ALL {ui.selectable_value(&mut slot.period,p,p.label());}
                        }); *period=slot.period;
                    },_=>{},
                }
            });
            let name=slot.name.trim().to_owned();
            let valid=!name.is_empty() && to_save.validate().is_ok();
            let mut change=None;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!busy&&valid&&source.views.len()<crate::queue_views::MAX_VIEWS,
                    egui::Button::new("Save as new filter")).clicked() {change=Some((Uuid::new_v4(),false));}
                if ui.add_enabled(!busy&&valid&&slot.selected.is_some(),egui::Button::new("Update selected filter")).clicked() {
                    change=Some((slot.selected.unwrap(),false));
                }
            });
            if slot.remove {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Remove only this saved filter?");
                    if ui.add_enabled(!busy,egui::Button::new("Remove saved filter")).clicked() {
                        change=slot.selected.map(|id|(id,true));
                    }
                    if ui.add_enabled(!busy,egui::Button::new("Cancel")).clicked(){slot.remove=false;}
                });
            }
            if let Some((id,remove))=change {
                let mut views=source.views.clone();views.retain(|v|v.id!=id);
                if !remove {views.push(View{id,company_id:data.company.id,name,filters:to_save});}
                match Request::new(source,views,&access) {
                    Ok(r)=>{slot.selected=if remove{None}else{Some(id)};self.pending=Some(r.clone());
                        self.error=None;out.command=Some(AccountAction::SaveQueueViews(r));},
                    Err(e)=>self.error=Some(e.to_string()),
                }
            }
            if let Some(error)=&self.error {ui.colored_label(ui.visuals().error_fg_color,error);}
            self.slots.insert(queue,slot);
        });
        out
    }
}
impl HrisApp {
    pub(super) fn saved_queue_filters(&mut self, ui: &mut Ui, current: Filters) -> Option<Filters> {
        let can_apply = !self.busy && !self.has_unsaved_edits();
        let mut state = std::mem::take(&mut self.queue_views_state);
        let out = state.show(
            ui,
            &self.data,
            self.account.as_ref(),
            current,
            self.busy,
            can_apply,
        );
        self.queue_views_state = state;
        if let Some(command) = out.command {
            self.send(Command::Account(command));
        }
        out.apply
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_foreign_or_changed_response_keeps_the_pending_change_until_exact_confirmation() {
        let mut data = DemoStore::new().data;
        data.access.user_id = Uuid::from_u128(8802);
        let access = actor(&data);
        let source = crate::queue_views::Preferences::empty(&access);
        let view = View {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            name: "Mine".into(),
            filters: Filters::Services {
                query: "".into(),
                status: "active".into(),
                assignee: "mine".into(),
            },
        };
        let request = Request::new(&source, vec![view], &access).unwrap();
        let mut state = State::default();
        state.sync(&data, None);
        state.pending = Some(request.clone());
        let mut next = crate::queue_views::Preferences {
            revision: 1,
            last_request_id: Some(request.id),
            views: request.views.clone(),
            ..source
        };
        let mut account = AccountProfile::demo();
        next.user_id = Uuid::new_v4();
        account.queue_views = Some(next.clone());
        state.sync(&data, Some(&account));
        assert!(state.pending.is_some());
        next.user_id = access.user_id;
        next.last_request_id = Some(Uuid::new_v4());
        account.queue_views = Some(next.clone());
        state.sync(&data, Some(&account));
        assert!(state.pending.is_some());
        next.last_request_id = Some(request.id);
        account.queue_views = Some(next);
        state.sync(&data, Some(&account));
        assert!(state.pending.is_none());
    }
    #[test]
    fn changing_actor_clears_names_selected_ids_confirmations_and_uncertain_changes() {
        let mut data = DemoStore::new().data;
        let access = actor(&data);
        let mut state = State::default();
        state.sync(&data, None);
        state.slots.insert(
            Queue::Leave,
            Slot {
                selected: Some(Uuid::new_v4()),
                name: "Previous personal name".into(),
                remove: true,
                ..Slot::default()
            },
        );
        state.pending = Some(
            Request::new(
                &crate::queue_views::Preferences::empty(&access),
                vec![],
                &access,
            )
            .unwrap(),
        );
        assert!(state.editing());
        data.access.user_id = Uuid::new_v4();
        state.sync(&data, None);
        assert!(!state.editing() && state.slots.is_empty() && !state.load_attempted);
    }
    #[test]
    fn roster_capture_and_apply_keep_blank_departments_and_relative_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        let mut roster = shifts_view::RosterSearch::default();
        let filters = Filters::Attendance {
            query: "Team".into(),
            department: Some("".into()),
            status: "missing".into(),
            day: crate::queue_views::Day {
                basis: DayBasis::Fixed,
                date: Some(today),
            },
        };
        let (status, date) = roster.apply_saved(filters).unwrap();
        assert!(status == shifts_view::RosterFilter::Missing && date == today);
        let Filters::Attendance {
            department, day, ..
        } = roster.saved(status, date, today)
        else {
            panic!()
        };
        assert_eq!(department, Some("".into()));
        assert_eq!(day.basis, DayBasis::Today);
        assert!(day.date.is_none());
    }
}
