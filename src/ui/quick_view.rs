//! Employee directory and read-only preview. Store only the selected key.
//! Re-evaluate the filtered page and current permissions on every frame.
use super::*;
use crate::staff_roles::Capability;

#[derive(Default)]
pub(super) struct Selection {
    pub(super) employee: Option<Uuid>,
    reveal: bool,
    offset: f32,
}

impl Selection {
    fn reconcile(&mut self, rows: &[&Employee]) -> Option<usize> {
        let index = rows.iter().position(|e| Some(e.id) == self.employee);
        if self.employee.is_some() && index.is_none() {
            *self = Self::default();
        }
        index
    }
}

fn contacts<'a>(data: &'a Snapshot, employee: &Employee) -> Option<&'a EmployeeContacts> {
    if !search_index::employee_visible(data, employee)
        || !data.access.can_read_contacts(employee.id)
    {
        return None;
    }
    data.contacts
        .iter()
        .find(|c| c.company_id == data.company.id && c.employee_id == employee.id)
}

fn detail(ui: &mut Ui, label: &str, value: &str) {
    let width = ui.available_width();
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(105.0, 18.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(105.0);
            ui.label(RichText::new(label).size(13.0).color(muted(ui)));
        });
        ui.vertical(|ui| {
            ui.set_width((width - 105.0 - ui.spacing().item_spacing.x).max(80.0));
            ui.add(
                egui::Label::new(if value.trim().is_empty() {
                    "Not set"
                } else {
                    value
                })
                .wrap(),
            );
        });
    });
}

fn preview(
    ui: &mut Ui,
    data: &Snapshot,
    e: &Employee,
    shortcuts: &mut shortcuts::State,
) -> Option<ContactSection> {
    let mut open = None;
    let personnel = data.access.allows(Capability::Personnel);
    let p = design::palette(ui);
    ui.spacing_mut().item_spacing.y = 7.0;
    ui.horizontal(|ui| {
        avatar(ui, None, &e.full_name, 44.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(&e.full_name).font(design::semibold(19.0))).wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(&e.employee_code)
                        .size(13.0)
                        .color(p.secondary),
                );
                badge(ui, e.status.label(), e.status == EmployeeStatus::Active);
            });
        });
    });
    ui.horizontal_wrapped(|ui| {
        if primary(
            ui,
            if personnel {
                "Open & edit record"
            } else {
                "Full record"
            },
        ) {
            open = Some(ContactSection::Employment);
        }
        shortcuts.pin_button(ui, data, e.id);
    });
    ui.separator();
    detail(ui, "Job title", &e.job_title);
    detail(ui, "Department", &e.department);
    detail(
        ui,
        "Employment",
        &EmploymentKind::EmploymentType.display(data, e.employment_type_id),
    );
    detail(
        ui,
        "Location",
        &EmploymentKind::WorkLocation.display(data, e.work_location_id),
    );
    detail(ui, "Joined", &directory_start(e));
    let manager = e.reports_to.and_then(|id| {
        data.employees
            .iter()
            .find(|m| m.id == id && search_index::employee_visible(data, m))
    });
    detail(
        ui,
        "Reports to",
        manager.map_or(
            if e.reports_to.is_some() {
                "Unavailable"
            } else {
                "Unassigned"
            },
            |m| m.full_name.as_str(),
        ),
    );
    detail(
        ui,
        "Annual leave",
        &HrisApp::directory_balance(data, e, data.company.today()),
    );
    if let Some(c) = contacts(data, e) {
        ui.separator();
        ui.label(RichText::new("Contact details").font(design::semibold(15.0)));
        detail(ui, "Phone", &c.phone);
        detail(ui, "Personal email", &c.personal_email);
    }
    if personnel {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if let Some(label) = employee_summary::file_label(data, e.id)
                && ui.add(egui::Button::new(label).wrap()).clicked()
            {
                open = Some(ContactSection::Documents);
            }
            if ui.link("Employment history").clicked() {
                open = Some(ContactSection::History);
            }
        });
        let history = crate::history::timeline(data, e.id);
        if let Some(event) = history.first() {
            let date = event
                .recorded_at
                .with_timezone(&data.company.tz())
                .format("%b %d, %Y");
            ui.small(format!("{} · {date}", event.kind.label()));
        }
    }
    open
}

fn row(ui: &mut Ui, data: &Snapshot, e: &Employee, selected: bool, split: bool) -> egui::Response {
    let width = ui.available_width();
    let wide = !split && width >= 900.0;
    let show_department = width >= 450.0;
    let p = design::palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 59.0), egui::Sense::click());
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(
            egui::Role::Button,
            ui.is_enabled(),
            format!("Quick view for {} · {}", e.full_name, e.employee_code),
        );
        info.selected = Some(selected);
        info
    });
    let painter = ui.painter();
    if selected || response.hovered() {
        painter.rect_filled(rect, 9, if selected { p.selected } else { p.hover });
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            9,
            Stroke::new(2.0, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    let center = rect.center().y;
    let initials = egui::pos2(rect.left() + 28.0, center);
    painter.circle_filled(
        initials,
        17.0,
        if selected { p.surface } else { p.selected },
    );
    painter.text(
        initials,
        egui::Align2::CENTER_CENTER,
        branding::initials(&e.full_name),
        design::semibold(12.0),
        p.accent,
    );
    let text = |x: f32, y: f32, space: f32, value: &str, font: FontId, color: Color32| {
        let area = egui::Rect::from_min_size(
            egui::pos2(rect.left() + x, center + y - 11.0),
            Vec2::new(space, 22.0),
        );
        let mut job = egui::text::LayoutJob::simple_singleline(value.into(), font, color);
        job.wrap.max_width = space;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        painter
            .with_clip_rect(area.intersect(ui.clip_rect()))
            .galley(
                egui::pos2(area.left(), center + y - galley.size().y / 2.0),
                galley,
                color,
            );
    };
    let end = width - 96.0;
    let dept = if wide {
        width * 0.32
    } else if show_department {
        width * 0.54
    } else {
        end
    };
    text(
        56.0,
        -10.0,
        dept - 66.0,
        &e.full_name,
        design::semibold(15.0),
        if selected { p.accent } else { p.text },
    );
    let sub = if show_department {
        e.employee_code.clone()
    } else {
        format!("{} · {}", e.employee_code, e.department)
    };
    text(
        56.0,
        11.0,
        dept - 66.0,
        &sub,
        FontId::proportional(12.0),
        p.secondary,
    );
    if show_department {
        let space = if wide { width * 0.19 } else { end - dept };
        text(
            dept,
            -10.0,
            space,
            &e.department,
            FontId::proportional(14.0),
            p.text,
        );
        text(
            dept,
            11.0,
            space,
            &e.job_title,
            FontId::proportional(12.0),
            p.secondary,
        );
    }
    if wide {
        let x = width * 0.52;
        text(
            x,
            -10.0,
            width * 0.17,
            &EmploymentKind::EmploymentType.display(data, e.employment_type_id),
            FontId::proportional(14.0),
            p.text,
        );
        text(
            x,
            11.0,
            width * 0.17,
            &EmploymentKind::WorkLocation.display(data, e.work_location_id),
            FontId::proportional(12.0),
            p.secondary,
        );
        text(
            width * 0.70,
            -10.0,
            end - width * 0.70,
            &HrisApp::directory_balance(data, e, data.company.today()),
            FontId::proportional(13.0),
            p.text,
        );
        text(
            width * 0.70,
            11.0,
            end - width * 0.70,
            &format!("Joined {}", directory_start(e)),
            FontId::proportional(12.0),
            p.secondary,
        );
    }
    let status = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 49.0, center),
        Vec2::new(78.0, 25.0),
    );
    let active = e.status == EmployeeStatus::Active;
    painter.rect_filled(
        status,
        12,
        if active {
            p.positive_soft
        } else {
            p.warning_soft
        },
    );
    painter.text(
        status.center(),
        egui::Align2::CENTER_CENTER,
        e.status.label(),
        design::semibold(12.0),
        if active { p.positive } else { p.warning },
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{} · {}\n{} · {}",
            e.full_name, e.employee_code, e.job_title, e.department
        ))
}

fn list(
    ui: &mut Ui,
    data: &Snapshot,
    rows: &[&Employee],
    selection: &mut Selection,
    split: bool,
    height: f32,
) {
    card(ui, |ui| {
        let width = ui.available_width();
        let p = design::palette(ui);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), egui::Sense::hover());
        let header = |x: f32, label: &str| {
            ui.painter().text(
                rect.left_center() + Vec2::new(x, 0.0),
                egui::Align2::LEFT_CENTER,
                label,
                design::semibold(12.0),
                p.secondary,
            );
        };
        header(10.0, "Employee");
        if !split && width >= 900.0 {
            header(width * 0.32, "Department");
            header(width * 0.52, "Employment");
            header(width * 0.70, "Annual leave");
        } else if width >= 450.0 {
            header(width * 0.54, "Department");
        }
        header(width - 72.0, "Status");
        ui.separator();
        ui.spacing_mut().item_spacing.y = 3.0;
        selection.offset = egui::ScrollArea::vertical()
            .id_salt("directory-employees")
            .vertical_scroll_offset(selection.offset)
            .min_scrolled_height(height - 46.0)
            .animated(false)
            .auto_shrink([false, true])
            .max_height(height - 46.0)
            .show(ui, |ui| {
                for employee in rows {
                    let selected = selection.employee == Some(employee.id);
                    let response = row(ui, data, employee, selected, split);
                    if response.gained_focus()
                        || (selected && std::mem::take(&mut selection.reveal))
                    {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        selection.employee = Some(employee.id);
                    }
                }
            })
            .state
            .clamped_offset()
            .y;
    });
}

pub(super) fn stacked(width: f32) -> bool {
    width < 775.0
}

pub(super) fn directory(
    ui: &mut Ui,
    data: &Snapshot,
    rows: &[&Employee],
    selection: &mut Selection,
    shortcuts: &mut shortcuts::State,
) -> Option<(Uuid, ContactSection)> {
    let index = selection.reconcile(rows);
    if rows.is_empty() {
        empty(ui, shortcuts.empty_message());
        return None;
    }
    let width = ui.available_width();
    let height = (ui.clip_rect().bottom() - ui.cursor().top() - 83.0)
        .clamp(300.0, ui.clip_rect().height().max(300.0));
    let Some(index) = index else {
        list(ui, data, rows, selection, false, height);
        return None;
    };
    let employee = rows[index];
    if !search_index::permitted(data, search_index::Target::Employee(employee.id)) {
        *selection = Selection::default();
        return None;
    }
    let mut action = None;
    let mut panel = |ui: &mut Ui, selection: &mut Selection| {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Quick view").font(design::semibold(17.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        selection.employee = None;
                        selection.reveal = false;
                    }
                    if ui
                        .add_enabled(index + 1 < rows.len(), egui::Button::new("›"))
                        .on_hover_text("Next employee")
                        .clicked()
                    {
                        selection.employee = Some(rows[index + 1].id);
                        selection.reveal = true;
                    }
                    if ui
                        .add_enabled(index > 0, egui::Button::new("‹"))
                        .on_hover_text("Previous employee")
                        .clicked()
                    {
                        selection.employee = Some(rows[index - 1].id);
                        selection.reveal = true;
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(("employee-preview", employee.id))
                .min_scrolled_height(height - 66.0)
                .auto_shrink([false, true])
                .max_height(height - 66.0)
                .show(ui, |ui| {
                    action = preview(ui, data, employee, shortcuts);
                });
        });
    };
    if !stacked(width) {
        let right = (width * 0.42).clamp(360.0, 445.0);
        let left = width - right - 16.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.allocate_ui_with_layout(
                Vec2::new(left, height + 42.0),
                Layout::top_down(Align::Min),
                |ui| list(ui, data, rows, selection, true, height),
            );
            ui.allocate_ui_with_layout(
                Vec2::new(right, height + 42.0),
                Layout::top_down(Align::Min),
                |ui| panel(ui, selection),
            );
        });
    } else {
        panel(ui, selection);
    }
    if shortcuts.view == shortcuts::View::Pinned && !shortcuts.pinned(employee.id) {
        selection.employee = None;
    }
    action.map(|section| (employee.id, section))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_filtered_or_removed_employee_clears_selection() {
        let data = DemoStore::new().data;
        let e = &data.employees[0];
        let mut selection = Selection {
            employee: Some(e.id),
            reveal: true,
            offset: 180.0,
        };
        assert_eq!(selection.reconcile(&[e]), Some(0));
        assert_eq!(selection.reconcile(&[&data.employees[1]]), None);
        assert!(selection.employee.is_none() && !selection.reveal);
    }
    #[test]
    fn directory_uses_the_available_height_and_keeps_its_place_between_widths() {
        let ctx = egui::Context::default();
        configure_theme_for(&ctx, crate::desktop::Product::Hris);
        let data = DemoStore::new().data;
        let mut selection = Selection {
            offset: 110.0,
            ..Default::default()
        };
        let rows: Vec<_> = data.employees.iter().collect();
        for (width, id) in [
            (1000., None),
            (1000., Some(rows[2].id)),
            (630., Some(rows[2].id)),
            (1000., None),
        ] {
            selection.employee = id;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(width, 390.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let box_rect = ui
                        .scope(|ui| {
                            assert!(
                                directory(
                                    ui,
                                    &data,
                                    &rows,
                                    &mut selection,
                                    &mut shortcuts::State::default()
                                )
                                .is_none()
                            );
                        })
                        .response
                        .rect;
                    assert!(box_rect.height() >= 300., "Collapsed preview: {box_rect:?}");
                    assert!(
                        box_rect.width() <= width + 1.0,
                        "Horizontal overflow: {box_rect:?}"
                    );
                },
            );

            output.textures_delta.clear();
            assert!((selection.offset - 110.).abs() < 1.);
        }
    }
    #[test]
    fn team_preview_excludes_private_fields_and_rechecks_membership() {
        let mut data = DemoStore::new().data;
        let e = data.employees[1].clone();
        data.contacts[0].employee_id = e.id;
        assert!(contacts(&data, &e).is_some());
        data.access.role = Role::Manager;
        data.access.employee_id = e.reports_to;
        data.access.direct_reports = vec![e.id];
        assert!(search_index::employee_visible(&data, &e));
        assert!(contacts(&data, &e).is_none());
        assert!(employee_summary::file_label(&data, e.id).is_none());
        data.access.direct_reports.clear();
        assert!(!search_index::employee_visible(&data, &e));
        data.access.role = Role::Administrator;
        data.contacts
            .iter_mut()
            .find(|row| row.employee_id == e.id)
            .unwrap()
            .company_id = Uuid::new_v4();
        assert!(contacts(&data, &e).is_none());
    }
}
