//! Read-only calendar over the current desktop projections. Never store a second
//! copy of HR events or carry results across a change of permissions.
use super::overview_work::Target as Work;
use super::*;
use crate::{learning, leave, performance, recruiting, services, staff_roles::Capability};

use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Leave,
    Hiring,
    Learning,
    Documents,
    Tasks,
    Company,
    Anniversary,
}
use Kind::*;
impl Kind {
    const ALL: [Self; 7] = [
        Leave,
        Hiring,
        Learning,
        Documents,
        Tasks,
        Company,
        Anniversary,
    ];
    fn label(self) -> &'static str {
        match self {
            Leave => "Leave",
            Hiring => "Hiring",
            Learning => "Development",
            Documents => "Documents",
            Tasks => "Tasks",
            Company => "Company",
            Anniversary => "Anniversaries",
        }
    }
    fn color(self, ui: &Ui) -> Color32 {
        let (light, dark) = match self {
            Leave => ([15, 124, 90], [74, 210, 165]),
            Hiring => ([32, 99, 187], [132, 183, 255]),
            Learning => ([117, 79, 180], [194, 166, 253]),
            Documents => ([170, 87, 18], [255, 178, 106]),
            Tasks => ([181, 52, 73], [255, 140, 153]),
            Company => ([80, 99, 126], [171, 191, 216]),
            Anniversary => ([162, 53, 135], [243, 154, 217]),
        };
        let [r, g, b] = if ui.visuals().dark_mode { dark } else { light };
        Color32::from_rgb(r, g, b)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Link {
    Work(Work),
    Leave(Uuid),
    Document(Uuid),
    Employee(Uuid),
    Certificate(Uuid, Uuid),
    Hire(Uuid),
    Policy,
}
#[derive(Debug)]
struct Event {
    day: NaiveDate,
    kind: Kind,
    title: String,
    person: String,
    employee: Option<Uuid>,
    department: String,
    code: String,
    link: Link,
    deadline: bool,
    time: Option<chrono::NaiveTime>,
}
impl Event {
    fn new(day: NaiveDate, kind: Kind, title: impl Into<String>, link: Link) -> Self {
        Self {
            day,
            kind,
            title: title.into(),
            person: String::new(),
            employee: None,
            department: String::new(),
            code: String::new(),
            link,
            deadline: false,
            time: None,
        }
    }
    fn due(mut self) -> Self {
        self.deadline = true;
        self
    }
    fn for_person(mut self, id: Uuid, name: &str) -> Self {
        self.employee = Some(id);
        self.person = name.into();
        self
    }
    fn matches(&self, state: &State, query: &str) -> bool {
        state.kind.is_none_or(|k| k == self.kind)
            && state.employee.is_none_or(|id| self.employee == Some(id))
            && (state.department.is_empty() || state.department == self.department)
            && (query.is_empty()
                || [&self.person, &self.title, &self.code]
                    .iter()
                    .any(|v| v.to_lowercase().contains(query)))
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum View {
    #[default]
    Month,
    Week,
    Agenda,
}
impl View {
    fn range(self, day: NaiveDate) -> (NaiveDate, NaiveDate) {
        match self {
            Self::Month => {
                let start = month_start(day);
                (start, start + Months::new(1) - Duration::days(1))
            }
            Self::Week => {
                let start = day - Duration::days(day.weekday().num_days_from_monday() as i64);
                (start, start + Duration::days(6))
            }
            Self::Agenda => (day, day + Duration::days(29)),
        }
    }
    fn step(self, day: NaiveDate, forward: bool) -> NaiveDate {
        let next = match self {
            Self::Month if forward => day + Months::new(1),
            Self::Month => day - Months::new(1),
            Self::Week => day + Duration::days(if forward { 7 } else { -7 }),
            Self::Agenda => day + Duration::days(if forward { 30 } else { -30 }),
        };
        if (1900..=2200).contains(&next.year()) {
            next
        } else {
            day
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    day: Option<NaiveDate>,
    view: View,
    kind: Option<Kind>,
    employee: Option<Uuid>,
    department: String,
    query: String,
    pager: ListPager,
    requested: bool,
    filters_open: bool,
    pub(super) visit: Option<Page>,
    cache: Option<((NaiveDate, NaiveDate), Vec<Event>)>,
}
fn calendar_days(data: &Snapshot, first: NaiveDate, last: NaiveDate, events: &mut Vec<Event>) {
    for day in first.iter_days().take_while(|d| *d <= last) {
        let p = leave::dated::policy_on(data, day);
        if p.company_id != data.company.id {
            continue;
        }
        if let Some(h) = p.holidays.iter().find(|h| h.date == day) {
            events.push(Event::new(
                day,
                Company,
                format!("Holiday · {}", h.name),
                Link::Policy,
            ));
        } else if !p.workweek.contains(&day.weekday().number_from_monday()) {
            events.push(Event::new(day, Company, "Non-working day", Link::Policy));
        }
    }
}

fn events(
    data: &Snapshot,
    service: Option<&services::Context>,
    first: NaiveDate,
    last: NaiveDate,
) -> Vec<Event> {
    let mut rows = Vec::new();
    if !search_index::available(data)
        || (data.mode != Mode::Demo && data.access.user_id.is_nil())
        || first > last
    {
        return rows;
    }
    let company = data.company.id;
    let within = |d: &NaiveDate| (first..=last).contains(d);
    let active: HashMap<_, _> = data
        .active()
        .filter(|e| e.company_id == company)
        .map(|e| (e.id, e))
        .collect();
    let operational = |id: &Uuid| {
        active
            .get(id)
            .copied()
            .filter(|e| data.access.can_read_operational_employee(e))
    };
    calendar_days(data, first, last, &mut rows);
    for l in &data.leave {
        if l.company_id != company
            || l.status != LeaveStatus::Approved
            || l.starts_on > last
            || l.ends_on < first
        {
            continue;
        }
        let Some(e) = operational(&l.employee_id) else {
            continue;
        };
        for charge in l.charges() {
            if !within(&charge.date)
                || charge.date < l.starts_on
                || charge.date > l.ends_on
                || charge.units <= 0
            {
                continue;
            }
            let label = match (charge.units, l.policy.day_part) {
                (1, leave::DayPart::Am) => "Approved leave · Morning",
                (1, leave::DayPart::Pm) => "Approved leave · Afternoon",
                (1, _) => "Approved leave · Half day",
                _ => "Approved leave · Full day",
            };
            rows.push(
                Event::new(charge.date, Leave, label, Link::Leave(l.id))
                    .for_person(e.id, &e.full_name),
            );
        }
    }
    if workspaces::people_directory(&data.access) {
        for &e in active.values() {
            let Some(start) = e.joined_on else { continue };
            if !data.access.can_read_operational_employee(e) {
                continue;
            }
            for year in first.year()..=last.year() {
                if year <= start.year() {
                    continue;
                }
                if let Some(day) = start.with_year(year).filter(within) {
                    let years = year - start.year();
                    rows.push(
                        Event::new(
                            day,
                            Anniversary,
                            format!("{years}-year work anniversary"),
                            Link::Employee(e.id),
                        )
                        .for_person(e.id, &e.full_name),
                    );
                }
            }
        }
    }
    if workspaces::hiring(data) {
        let tz = data.company.tz();
        for i in &data.recruiting.interviews {
            let day = i.starts_at.with_timezone(&tz).date_naive();
            if i.company_id != company
                || i.status == recruiting::InterviewStatus::Cancelled
                || !within(&day)
                || recruiting::interview(data, i.id).is_err()
            {
                continue;
            }
            let mut event = Event::new(
                day,
                Hiring,
                format!("{} · {}", i.title, i.applicant_name),
                Link::Work(Work::Interview(i.id)),
            );
            event.time = Some(i.starts_at.with_timezone(&tz).time());
            event.employee = Some(i.interviewer_employee_id);
            if let Some(e) = operational(&i.interviewer_employee_id) {
                event.person = e.full_name.clone();
            }
            rows.push(event);
        }
        if data.access.allows(Capability::Recruiting) {
            for c in &data.onboarding.cases {
                if c.company_id == company && c.status == "open" && within(&c.starts_on) {
                    rows.push(
                        Event::new(c.starts_on, Hiring, "Onboarding starts", Link::Hire(c.id))
                            .for_person(c.employee_id, &c.employee_name),
                    );
                }
            }
        }
        for t in &data.onboarding.tasks {
            if t.case_status == "open"
                && t.status == "open"
                && t.visible_to(data)
                && let Some(day) = t.due_on.filter(within)
            {
                rows.push(
                    Event::new(
                        day,
                        Tasks,
                        format!("Onboarding · {}", t.title),
                        Link::Work(Work::Onboarding(t.id)),
                    )
                    .for_person(t.employee_id, &t.employee_name)
                    .due(),
                );
            }
        }
    }
    for t in overview_work::assigned_services(data, service) {
        if let Some(day) = t.due_on.filter(within) {
            rows.push(
                Event::new(
                    day,
                    Tasks,
                    format!("Service · {}", t.title),
                    Link::Work(Work::Service(t.id)),
                )
                .for_person(t.employee_id, &t.requester_name)
                .due(),
            );
        }
    }
    if workspaces::development(data) {
        for r in &data.performance.reviews {
            if within(&r.due_on)
                && matches!(r.status.as_str(), "draft" | "submitted")
                && active.contains_key(&r.employee_id)
                && performance::can_read_review(data, r)
                && data
                    .performance
                    .cycles
                    .iter()
                    .any(|c| c.company_id == company && c.id == r.cycle_id && c.status == "open")
            {
                rows.push(
                    Event::new(
                        r.due_on,
                        Learning,
                        format!("Appraisal · {}", r.cycle_name),
                        Link::Work(Work::Appraisal(r.id)),
                    )
                    .for_person(r.employee_id, &r.employee_name)
                    .due(),
                );
            }
        }
        for t in &data.learning.training {
            if t.company_id != company
                || !active.contains_key(&t.employee_id)
                || !matches!(t.status.as_str(), "assigned" | "in_progress")
                || !learning::in_scope(data, t.employee_id)
            {
                continue;
            }
            let link = Link::Work(Work::Training {
                id: t.id,
                employee: t.employee_id,
            });
            for (date, label) in [
                (t.starts_on, "Training starts"),
                (t.ends_on, "Training ends"),
                (t.due_on, "Training due"),
            ] {
                if let Some(day) = date.filter(within) {
                    let due = Some(day) == t.due_on;
                    if due && label != "Training due"
                        || label == "Training ends" && t.starts_on == date
                    {
                        continue;
                    }
                    let mut event =
                        Event::new(day, Learning, format!("{label} · {}", t.title), link)
                            .for_person(t.employee_id, &t.employee_name);
                    event.deadline = due;
                    rows.push(event);
                }
            }
        }
        for c in &data.learning.certificates {
            if c.company_id == company
                && !c.archived
                && c.status != "revoked"
                && active.contains_key(&c.employee_id)
                && let Some(day) = c.expires_on.filter(within)
                && learning::in_scope(data, c.employee_id)
            {
                rows.push(
                    Event::new(
                        day,
                        Learning,
                        format!("Certificate expires · {}", c.title),
                        Link::Certificate(c.employee_id, c.id),
                    )
                    .for_person(c.employee_id, &c.employee_name),
                );
            }
        }
    }
    if data.access.allows(Capability::PersonnelDocuments) {
        for d in &data.documents {
            if d.company_id != company || d.archived || d.state != DocumentState::Ready {
                continue;
            }
            let Some(e) = active.get(&d.employee_id) else {
                continue;
            };
            if documents::authorize(data, e.id).is_err() {
                continue;
            }
            let end = d.details.contract_end;
            for (date, label) in [
                (end, "Contract ends"),
                (
                    d.details.expires_on.filter(|d| Some(*d) != end),
                    "Document expires",
                ),
            ] {
                if let Some(day) = date.filter(within) {
                    rows.push(
                        Event::new(
                            day,
                            Documents,
                            format!("{label} · {}", d.details.title),
                            Link::Document(d.id),
                        )
                        .for_person(e.id, &e.full_name),
                    );
                }
            }
        }
    }
    // Department and employee code are optional enrichments, never a directory
    // lookup for an interviewer or a cross-team task handler.
    for row in &mut rows {
        if let Some(e) = row.employee.as_ref().and_then(operational) {
            row.department = e.department.clone();
            row.code = e.employee_code.clone();
        }
    }
    rows.sort_by(|a, b| {
        (a.day, a.time, a.kind, &a.person, &a.title, a.employee)
            .cmp(&(b.day, b.time, b.kind, &b.person, &b.title, b.employee))
    });
    rows
}

fn day_button(
    ui: &mut Ui,
    day: NaiveDate,
    selected: NaiveDate,
    today: NaiveDate,
    events: &[&Event],
    width: f32,
    week: bool,
) -> bool {
    let pal = design::palette(ui);
    let chosen = day == selected;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, if week { 70.0 } else { 48.0 }),
        egui::Sense::click(),
    );
    let p = ui.painter();
    let is_today = day == today;
    let fill = if chosen {
        pal.selected
    } else if response.hovered() {
        pal.hover
    } else if events.iter().any(|e| e.kind == Company) {
        pal.input
    } else {
        pal.surface
    };
    p.rect_filled(rect, 7, fill);
    if chosen || is_today || response.has_focus() {
        p.rect_stroke(
            rect,
            7,
            Stroke::new(if chosen { 2.0 } else { 1.0 }, pal.accent),
            egui::StrokeKind::Inside,
        );
    }
    let pos = |y: f32| egui::pos2(rect.center().x, rect.top() + y);
    p.text(
        pos(15.),
        egui::Align2::CENTER_CENTER,
        day.day().to_string(),
        FontId::proportional(16.),
        if chosen || is_today {
            pal.accent
        } else {
            pal.text
        },
    );
    let kinds = events.iter().map(|e| e.kind).collect::<BTreeSet<_>>();
    let count = kinds.len().min(((width - 8.) / 8.).max(1.) as usize);
    for (i, k) in kinds.iter().take(count).enumerate() {
        p.circle_filled(
            pos(33.) + egui::vec2((i as f32 - (count - 1) as f32 * 0.5) * 8., 0.),
            3.,
            k.color(ui),
        );
    }
    if week {
        p.text(
            pos(53.),
            egui::Align2::CENTER_CENTER,
            events.len().to_string(),
            FontId::proportional(12.),
            pal.secondary,
        );
    }
    let summary = format!("{} · {} events", day.format("%A, %d %B"), events.len());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), chosen, &summary)
    });
    let clicked = response.clicked();
    response.on_hover_ui(|ui| {
        ui.strong(summary);
        for e in events.iter().take(4) {
            ui.label(format!("{}  {}", e.title, e.person));
        }
        if events.len() > 4 {
            ui.label(format!("+ {} more", events.len() - 4));
        }
    });
    clicked
}
fn grid(ui: &mut Ui, day: &mut NaiveDate, today: NaiveDate, rows: &[&Event], week: bool) {
    let mut days: HashMap<_, Vec<_>> = HashMap::new();
    for &row in rows {
        days.entry(row.day).or_default().push(row);
    }
    let width = ((ui.available_width() - 24.) / 7.).floor();
    let first = View::Week.range(*day).0;
    let cells = if week {
        (0..7)
            .map(|n| Some(first + Duration::days(n)))
            .collect::<Vec<_>>()
    } else {
        calendar_cells(*day).into_iter().collect()
    };
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
        ui.horizontal(|ui| {
            for name in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
                ui.add_sized(
                    [width, 20.],
                    egui::Label::new(RichText::new(name).color(muted(ui)).size(12.))
                        .halign(Align::Center),
                );
            }
        });
        for line in cells.chunks(7).filter(|l| l.iter().any(Option::is_some)) {
            ui.horizontal(|ui| {
                for &cell in line {
                    if let Some(d) = cell {
                        if day_button(
                            ui,
                            d,
                            *day,
                            today,
                            days.get(&d).map(Vec::as_slice).unwrap_or_default(),
                            width,
                            week,
                        ) {
                            *day = d;
                        }
                    } else {
                        ui.allocate_space(egui::vec2(width, 48.));
                    }
                }
            });
        }
    });
}
impl State {
    pub(super) fn invalidate(&mut self) {
        self.cache = None;
    }
    fn controls(&mut self, ui: &mut Ui, day: &mut NaiveDate, today: NaiveDate, zone: &str) {
        let compact = ui.available_width() < 700.;
        ui.horizontal_wrapped(|ui| {
            for (view, label) in [
                (View::Month, "Month"),
                (View::Week, "Week"),
                (View::Agenda, "Agenda"),
            ] {
                ui.selectable_value(&mut self.view, view, label);
            }
            ui.separator();
            if ui.button("Today").clicked() {
                *day = today;
            }
            if compact {
                ui.toggle_value(&mut self.filters_open, "Filters");
                ui.end_row();
            }
            if ui.button("‹").on_hover_text("Previous period").clicked() {
                *day = self.view.step(*day, false);
            }
            let (start, end) = self.view.range(*day);
            let heading = if self.view == View::Month {
                day.format("%B %Y").to_string()
            } else if compact && start.year() == end.year() {
                format!("{} – {}", start.format("%b %-d"), end.format("%b %-d, %Y"))
            } else {
                format!(
                    "{} – {}",
                    start.format("%b %-d, %Y"),
                    end.format("%b %-d, %Y")
                )
            };
            let button = ui
                .button(RichText::new(heading).strong())
                .on_hover_text("Jump to a date");
            let id = button.id.with("calendar-month");
            if button.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(id, month_start(*day)));
            }
            egui::Popup::from_toggle_button_response(&button).show(|ui| {
                let mut month = ui
                    .ctx()
                    .data(|d| d.get_temp::<NaiveDate>(id))
                    .unwrap_or(month_start(*day));
                if date_calendar(
                    ui,
                    day,
                    &mut month,
                    today,
                    NaiveDate::from_ymd_opt(2200, 12, 31).unwrap(),
                    None,
                ) {
                    ui.close();
                }
                ui.ctx().data_mut(|d| d.insert_temp(id, month));
            });
            if ui.button("›").on_hover_text("Next period").clicked() {
                *day = self.view.step(*day, true);
            }
            if !compact || self.view == View::Month {
                ui.weak(zone);
            }
        });
    }
    fn filters(&mut self, ui: &mut Ui, rows: &[Event]) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.kind, None, "All events");
            for kind in Kind::ALL {
                ui.selectable_value(
                    &mut self.kind,
                    Some(kind),
                    RichText::new(format!("● {}", kind.label())).color(kind.color(ui)),
                );
            }
        });
        let mut people = BTreeSet::new();
        let mut departments = BTreeSet::new();
        for e in rows {
            if !e.department.is_empty() {
                departments.insert(e.department.as_str());
            }
            if let Some(id) = e.employee
                && !e.person.is_empty()
            {
                people.insert((e.person.as_str(), e.code.as_str(), id));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .id(egui::Id::unique("calendar-search"))
                    .desired_width(166.)
                    .hint_text("Name, code or event"),
            );
            egui::ComboBox::from_id_salt("cal-dept")
                .width(148.)
                .truncate()
                .selected_text(if self.department.is_empty() {
                    "All departments"
                } else {
                    &self.department
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.department, String::new(), "All departments");
                    for name in departments {
                        ui.selectable_value(&mut self.department, name.to_owned(), name);
                    }
                });
            let selected = self
                .employee
                .map(|id| {
                    people
                        .iter()
                        .find(|p| p.2 == id)
                        .map_or("Selected employee", |p| p.0)
                })
                .unwrap_or("All employees");
            egui::ComboBox::from_id_salt("cal-employee")
                .width(150.)
                .truncate()
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.employee, None, "All employees");
                    for (name, code, id) in people {
                        ui.selectable_value(
                            &mut self.employee,
                            Some(id),
                            format!("{name}  {code}"),
                        );
                    }
                });
            if ui.button("Clear filters").clicked() {
                self.kind = None;
                self.employee = None;
                self.department.clear();
                self.query.clear();
            }
        });
    }
    fn list(
        &mut self,
        ui: &mut Ui,
        rows: &[&Event],
        day: NaiveDate,
        today: NaiveDate,
        enabled: bool,
        time_format: &str,
    ) -> Option<Link> {
        let agenda = self.view == View::Agenda;
        let shown: Vec<_> = rows.iter().filter(|e| agenda || e.day == day).collect();
        let mut open = None;
        let heading = if agenda {
            "30-day agenda".to_owned()
        } else {
            day.format("%A, %B %-d").to_string()
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(heading).size(18.).strong());
            ui.weak(format!(
                "{} {}",
                shown.len(),
                if shown.len() == 1 { "event" } else { "events" }
            ));
        });
        if shown.is_empty() {
            ui.weak("No events match this view.");
            return None;
        }
        self.pager.controls(ui, shown.len(), "events");
        let mut prior = None;
        for &event in &shown[self.pager.range(shown.len())] {
            ui.separator();
            if agenda && prior != Some(event.day) {
                ui.strong(event.day.format("%A, %B %-d").to_string());
                prior = Some(event.day);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("● {}", event.kind.label()))
                        .size(12.)
                        .strong()
                        .color(event.kind.color(ui)),
                );
                if let Some(at) = event.time {
                    ui.strong(at.format(time_format).to_string());
                }
                if event.deadline {
                    if event.day < today {
                        ui.colored_label(design::palette(ui).error, "Overdue");
                    } else if event.day == today {
                        ui.strong("Due today");
                    } else {
                        ui.weak("Due");
                    }
                }
            });
            let title = if event.person.is_empty() {
                event.title.clone()
            } else {
                format!("{} · {}", event.person, event.title)
            };
            if ui
                .add_enabled(enabled, egui::Link::new(title))
                .on_disabled_hover_text("Save or cancel open edits first.")
                .clicked()
            {
                open = Some(event.link);
            }
            ui.add_space(3.);
        }
        open
    }
}
impl HrisApp {
    pub(super) fn hr_calendar(&mut self, ui: &mut Ui) {
        if self.desktop.product != crate::desktop::Product::Hris
            || !search_index::available(&self.data)
        {
            return;
        }
        let mut state = std::mem::take(&mut self.calendar);
        let today = self.data.company.today();
        let mut day = state.day.unwrap_or(today);
        let old = (
            day,
            state.view,
            state.kind,
            state.employee,
            state.department.clone(),
            state.query.clone(),
        );
        let pending = self.services_state.overview_context(&self.data).is_none()
            && services::admitted(&self.data.access, services::Audience::Staff);
        let mut load = pending && !state.requested;
        if pending && !state.requested && self.has_unsaved_edits() {
            ui.weak("Finish open edits to load service deadlines.");
        }
        if pending && state.requested && !self.busy {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Service deadlines unavailable.");
                load = ui.button("Retry").clicked();
            });
        }
        if load && !self.busy && !self.has_unsaved_edits() {
            state.requested = true;
            self.send(Command::Services(services::Operation::Refresh));
        }
        let can_open = !self.busy && !self.has_unsaved_edits();
        let mut selected = None;
        card(ui, |ui| {
            state.controls(ui, &mut day, today, &self.data.company.timezone);
            let (start, end) = state.view.range(day);
            // All snapshot and service updates invalidate this period. Keep filtering
            // local so typing or moving the mouse never re-queries source records.
            let all = match state.cache.take() {
                Some((period, events)) if period == (start, end) => events,
                _ => events(
                    &self.data,
                    self.services_state.overview_context(&self.data),
                    start,
                    end,
                ),
            };
            if ui.available_width() >= 700. || state.filters_open {
                state.filters(ui, &all);
            } else {
                let mut filters = Vec::new();
                if let Some(k) = state.kind {
                    filters.push(k.label());
                }
                if !state.department.is_empty() {
                    filters.push(&state.department);
                }
                if let Some(id) = state.employee {
                    filters.push(
                        all.iter()
                            .find(|e| e.employee == Some(id))
                            .map_or("Selected employee", |e| e.person.as_str()),
                    );
                }
                if !state.query.is_empty() {
                    filters.push(&state.query);
                }
                if !filters.is_empty() && ui.link(filters.join(" · ")).clicked() {
                    state.filters_open = true;
                }
            }
            let query = state.query.trim().to_lowercase();
            let rows: Vec<_> = all.iter().filter(|e| e.matches(&state, &query)).collect();

            let time_format = self.time_format();
            ui.add_space(6.);
            let wide = ui.available_width() >= 790. && state.view == View::Month;
            let week = state.view == View::Week;
            let draw = |ui: &mut Ui, day: &mut NaiveDate| {
                grid(ui, day, today, &rows, week);
                ui.add_space(8.);
                if ui.available_width() < 700. && !wide {
                    ui.weak("Choose a date to see events. Open Filters for the color key.");
                } else {
                    ui.weak("Dots show event categories. Select a date to see its events.");
                }
            };
            let mut show = |ui: &mut Ui, state: &mut State, day: NaiveDate| {
                if old
                    != (
                        day,
                        state.view,
                        state.kind,
                        state.employee,
                        state.department.clone(),
                        state.query.clone(),
                    )
                {
                    state.pager.page = 0;
                }
                selected = state.list(ui, &rows, day, today, can_open, time_format);
            };
            if wide {
                ui.columns(2, |columns| {
                    draw(&mut columns[0], &mut day);
                    show(&mut columns[1], &mut state, day);
                });
            } else {
                if state.view != View::Agenda {
                    draw(ui, &mut day);
                    ui.add_space(8.);
                }
                show(ui, &mut state, day);
            }
            state.cache = Some(((start, end), all));
        });
        state.day = Some(day);
        self.calendar = state;
        if let Some(link) = selected {
            self.open_calendar_link(link, ui.ctx());
        }
    }
    fn open_calendar_link(&mut self, link: Link, ctx: &egui::Context) {
        if self.busy || self.has_unsaved_edits() || self.page != Page::Calendar {
            return;
        }
        let Some(day) = self.calendar.day else { return };
        let (first, last) = self.calendar.view.range(day);
        if !events(
            &self.data,
            self.services_state.overview_context(&self.data),
            first,
            last,
        )
        .iter()
        .any(|e| e.link == link)
        {
            return;
        }
        match link {
            Link::Document(id) => return self.open_document_reminder(id),
            Link::Employee(id) => {
                if search_index::permitted(&self.data, search_index::Target::Employee(id)) {
                    self.open_employee(id);
                    self.employee_record_origin = Some(employee_finder::RecordOrigin::Calendar);
                }
                return;
            }
            Link::Work(target) => {
                if !self.open_work_record(target, ctx) {
                    return;
                }
            }
            Link::Leave(id) => {
                self.navigate(Page::Leave, ctx);
                if self.page == Page::Leave {
                    self.leave_state.open_request(id);
                }
            }
            Link::Policy => {
                self.navigate(Page::Leave, ctx);
                if self.page == Page::Leave {
                    self.leave_state.view = leave_view::View::Policies;
                }
            }
            Link::Hire(id) => {
                self.navigate(Page::Hiring, ctx);
                if self.page == Page::Hiring {
                    self.onboarding_state.active = true;
                    self.onboarding_state.focused_task = None;
                    self.onboarding_state.case_id = Some(id);
                }
            }
            Link::Certificate(person, id) => {
                self.navigate(Page::Employees, ctx);
                if self.page == Page::Employees {
                    self.employee_view = EmployeeView::Development;
                    self.performance_state.open_learning_notice(true);
                    self.learning_state.open_notice(person, id, true);
                }
            }
        }
        if self.page != Page::Calendar {
            self.calendar.visit = Some(self.page);
        }
    }
    pub(super) fn calendar_return(&mut self, ui: &mut Ui) -> bool {
        if self.calendar.visit != Some(self.page) {
            self.calendar.visit = None;
            return false;
        }
        if ui
            .add_enabled(
                !self.busy && !self.has_unsaved_edits(),
                egui::Button::new("Back to Calendar"),
            )
            .on_disabled_hover_text("Save or cancel edits first.")
            .clicked()
        {
            self.navigate(Page::Calendar, ui.ctx());
            ui.ctx().request_repaint();
            return true;
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::super::overview_work::tests::{add_appraisal, fixture};
    use super::*;
    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }
    fn month(data: &Snapshot) -> Vec<Event> {
        events(data, None, d("2026-12-01"), d("2026-12-31"))
    }
    #[test]
    fn dates_cross_years_and_clamp_leap_months() {
        let day = d("2027-01-01");
        assert_eq!(View::Week.range(day), (d("2026-12-28"), d("2027-01-03")));
        assert_eq!(View::Month.step(d("2028-01-31"), true), d("2028-02-29"));
        assert_eq!(View::Agenda.range(d("2026-12-20")).1, d("2027-01-18"));
        assert_eq!(View::Week.step(d("1900-01-01"), false), d("1900-01-01"));
    }
    #[test]
    fn calendar_belongs_to_hr_and_requires_admission() {
        let (mut data, _) = fixture();
        assert_eq!(workspaces::entries(&data)[1].page, Page::Calendar);
        data.access.company_id = Uuid::new_v4();
        assert!(month(&data).is_empty());
        data.access.company_id = data.company.id;
        data.mode = Mode::SignedOut;
        assert!(month(&data).is_empty());
        data.mode = Mode::Demo;
        data.access.role = Role::Employee;
        data.access.staff_context = None;
        assert!(month(&data).is_empty());
    }
    #[test]
    fn approved_half_days_use_original_charges_and_exclude_later_cancellations() {
        let (mut data, _) = fixture();
        let mut l = data.leave[0].clone();
        l.starts_on = d("2026-12-03");
        l.ends_on = d("2026-12-08");
        l.status = LeaveStatus::Approved;
        l.policy.day_part = leave::DayPart::Pm;
        l.policy.charged_dates = vec![leave::DayCharge {
            date: l.starts_on,
            units: 1,
        }];
        l.reason = "private note".into();
        data.leave = vec![l.clone()];
        let rows = month(&data);
        let approved = rows.iter().filter(|e| e.kind == Leave).collect::<Vec<_>>();
        assert_eq!(approved.len(), 1);
        assert_eq!(approved[0].day, l.starts_on);
        assert!(approved[0].title.contains("Afternoon"));
        assert!(!approved[0].title.contains(&l.reason));
        for status in [
            LeaveStatus::Pending,
            LeaveStatus::Cancelled,
            LeaveStatus::Rejected,
        ] {
            data.leave[0].status = status;
            assert!(!month(&data).iter().any(|e| e.kind == Leave));
        }
    }
    #[test]
    fn department_and_current_direct_report_required_for_team_leave() {
        let (mut data, _) = fixture();
        data.access.role = Role::Manager;
        data.access.staff_context = None;
        data.access.staff_contract_version = 0;
        let id = data.employees[1].id;
        data.employees[1].reports_to = data.access.employee_id;
        data.access.direct_reports = vec![id];
        data.leave.truncate(1);
        let l = &mut data.leave[0];
        l.employee_id = id;
        l.status = LeaveStatus::Approved;
        l.starts_on = d("2026-12-04");
        l.ends_on = l.starts_on;
        let mut state = State {
            employee: Some(id),
            department: data.employees[1].department.clone(),
            kind: Some(Leave),
            ..Default::default()
        };
        let count = |data: &Snapshot, s: &State| {
            month(data)
                .iter()
                .filter(|e| e.matches(s, "ns-002"))
                .count()
        };
        assert_eq!(count(&data, &state), 1);
        state.department = "Unrelated".into();
        assert_eq!(count(&data, &state), 0);
        state.department.clear();
        data.employees[1].reports_to = None;
        assert_eq!(count(&data, &state), 0);
        data.employees[1].reports_to = data.access.employee_id;
        data.access.direct_reports.clear();
        assert_eq!(count(&data, &state), 0);
    }
    #[test]
    fn holidays_follow_effective_workweeks_without_double_counting() {
        let (mut data, _) = fixture();
        let day = d("2026-12-06");
        let mut context = leave::dated::Context::empty(&data);
        let mut policy = data.leave_setup.policy.clone();
        policy.workweek = vec![2, 3, 4, 5];
        policy.holidays.push(leave::Holiday {
            date: day,
            name: "Company day".into(),
        });
        context.timeline.versions.push(leave::versions::Scheduled {
            id: Uuid::new_v4(),
            effective_on: day,
            policy,
            withdrawn: false,
        });
        data.leave_setup.dated = Some(context);
        let only = |s: &Snapshot| {
            events(s, None, day, day + Duration::days(1))
                .into_iter()
                .filter(|e| e.kind == Company)
                .collect::<Vec<_>>()
        };
        assert_eq!(only(&data).len(), 2);
        assert!(only(&data)[0].title.contains("Company day"));
        data.leave_setup.dated.as_mut().unwrap().timeline.versions[0].withdrawn = true;
        assert_eq!(only(&data).len(), 1);
    }
    #[test]
    fn interviews_use_company_time_and_current_assignment() {
        let (mut data, _) = fixture();
        data.company.timezone = "Asia/Manila".into();
        let i = &mut data.recruiting.interviews[0];
        i.starts_at = "2026-11-30T16:30:00Z".parse().unwrap();
        let id = i.id;
        let rows = month(&data);
        let event = rows
            .iter()
            .find(|e| e.link == Link::Work(Work::Interview(id)))
            .unwrap();
        assert_eq!(event.day, d("2026-12-01"));
        assert_eq!(event.time.unwrap().to_string(), "00:30:00");
        data.recruiting.interviews[0].status = recruiting::InterviewStatus::Cancelled;
        assert!(!month(&data).iter().any(|e| e.link == event.link));
        data.recruiting.interviews[0].status = recruiting::InterviewStatus::Scheduled;
        data.access.role = Role::Manager;
        data.access.staff_context = None;
        data.access.staff_contract_version = 0;
        data.recruiting.interviews[0].interviewer_employee_id = Uuid::new_v4();
        assert!(!month(&data).iter().any(|e| e.link == event.link));
    }
    #[test]
    fn module_filters_and_completed_work_remove_events() {
        let (mut data, now) = fixture();
        let id = add_appraisal(&mut data, now);
        let initial = month(&data);
        assert!(
            initial
                .iter()
                .any(|e| e.link == Link::Work(Work::Appraisal(id)))
        );
        assert!(
            initial
                .iter()
                .any(|e| matches!(e.link, Link::Work(Work::Onboarding(_))) && e.deadline)
        );
        data.learning.training[0].starts_on = data.learning.training[0].due_on;
        assert_eq!(
            month(&data)
                .iter()
                .filter(|e| matches!(e.link, Link::Work(Work::Training { .. })))
                .count(),
            1
        );
        data.learning.training[0].status = "completed".into();
        assert!(
            !month(&data)
                .iter()
                .any(|e| matches!(e.link, Link::Work(Work::Training { .. })))
        );
        data.workspaces
            .enabled
            .retain(|m| ![Module::Hiring, Module::Development].contains(m));
        assert!(
            !month(&data)
                .iter()
                .any(|e| matches!(e.kind, Learning | Hiring | Tasks))
        );
    }
    #[test]
    fn anniversaries_do_not_invent_dates_or_include_archived_staff() {
        let (mut data, _) = fixture();
        let e = &mut data.employees[1];
        e.joined_on = Some(d("2024-02-29"));
        let id = e.id;
        let count = |s: &Snapshot, day| {
            events(s, None, day, day)
                .iter()
                .filter(|e| e.link == Link::Employee(id))
                .count()
        };
        assert_eq!(count(&data, d("2024-02-29")), 0);
        assert_eq!(count(&data, d("2025-02-28")), 0);
        assert_eq!(count(&data, d("2028-02-29")), 1);
        data.employees[1].status = EmployeeStatus::Archived;
        assert_eq!(count(&data, d("2028-02-29")), 0);
    }
    #[test]
    fn contract_and_document_dates_respect_file_permissions() {
        let (mut data, now) = fixture();
        let id = data.employees[1].id;
        let date = d("2026-12-02");
        data.documents.push(documents::EmployeeDocument {
            id: Uuid::new_v4(),
            company_id: data.company.id,
            employee_id: id,
            details: documents::DocumentDetails {
                category: DocumentCategory::Contract,
                title: "Contract".into(),
                notes: String::new(),
                issued_on: None,
                expires_on: Some(date),
                contract_start: None,
                contract_end: Some(date),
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
            created_by_name: "HR".into(),
            created_at: now,
            updated_at: now,
        });
        let count = |s: &Snapshot| month(s).iter().filter(|e| e.kind == Documents).count();
        assert_eq!(count(&data), 1);
        data.documents[0].details.expires_on = Some(d("2026-12-04"));
        assert_eq!(count(&data), 2);
        data.documents[0].archived = true;
        assert_eq!(count(&data), 0);
        data.documents[0].archived = false;
        data.access.role = Role::Manager;
        data.access.staff_context = None;
        data.access.staff_contract_version = 0;
        assert_eq!(count(&data), 0);
    }
}
#[cfg(test)]
pub(super) fn service_count_for_test(
    data: &Snapshot,
    c: &services::Context,
    day: NaiveDate,
) -> usize {
    events(data, Some(c), day, day)
        .iter()
        .filter(|e| matches!(e.link, Link::Work(Work::Service(_))))
        .count()
}
