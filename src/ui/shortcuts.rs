//! Directory shortcuts. Resolve every key against the current protected roster.
//! History lives only in this session. The local pin file contains scoped digests.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const MAX_PINS: usize = 12;
const MAX_RECENT: usize = 10;
type Key = [u8; 32];

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum View {
    #[default]
    All,
    Pinned,
    Recent,
}

#[derive(Default)]
pub(super) struct State {
    owner: Option<Key>,
    file: Option<PathBuf>,
    pins: Vec<Uuid>,
    recent: Vec<Uuid>,
    pub(super) view: View,
    // Keep the list stable as the user steps through Recent.
    order: Vec<Uuid>,
    warning: Option<&'static str>,
}

fn owner(data: &Snapshot) -> Option<Key> {
    if !search_index::available(data)
        || !workspaces::people_directory(&data.access)
        || (data.mode == Mode::Supabase && data.access.user_id.is_nil())
    {
        return None;
    }
    Some(
        Sha256::new()
            .chain_update(b"hr-directory-pins-v1")
            .chain_update([u8::from(data.mode == Mode::Demo)])
            .chain_update(data.company.id.as_bytes())
            .chain_update(data.access.user_id.as_bytes())
            .finalize()
            .into(),
    )
}
fn key(scope: Key, id: Uuid) -> Key {
    Sha256::new()
        .chain_update(scope)
        .chain_update(id.as_bytes())
        .finalize()
        .into()
}
fn visible(data: &Snapshot, id: Uuid) -> bool {
    search_index::permitted(data, search_index::Target::Employee(id))
}
fn read_keys(file: &Path) -> io::Result<Vec<Key>> {
    let handle = match fs::File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut bytes = vec![];
    handle
        .take((MAX_PINS * 32 + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PINS * 32 || bytes.len() % 32 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid pin list",
        ));
    }
    Ok(bytes
        .chunks_exact(32)
        .map(|chunk| chunk.try_into().unwrap())
        .collect())
}
fn save(file: &Path, scope: Key, pins: &[Uuid]) -> io::Result<()> {
    let parent = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let tmp = file.with_extension(format!("{}.tmp", Uuid::new_v4()));
    let mut stream = fs::File::create_new(&tmp)?;
    let result = (|| {
        for &id in pins {
            stream.write_all(&key(scope, id))?;
        }
        stream.sync_all()?;
        drop(stream);
        fs::rename(&tmp, file)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

impl State {
    pub(super) fn sync(&mut self, data: &Snapshot) {
        self.sync_at(
            data,
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .as_deref(),
        );
    }
    fn sync_at(&mut self, data: &Snapshot, base: Option<&Path>) {
        let current = owner(data);
        if current != self.owner || current.is_none() {
            *self = Self::default();
            let Some(scope) = current else { return };
            self.owner = current;
            if data.mode == Mode::Supabase {
                self.file = base.map(|path| {
                    path.join("HRIS Desktop")
                        .join("directory-pins")
                        .join(format!("{:x}.bin", Sha256::digest(scope)))
                });
                let Some(file) = self.file.as_ref() else {
                    self.warning = Some("Local storage unavailable. Pins last until sign-out.");
                    return;
                };
                match read_keys(file) {
                    Ok(keys) => {
                        let allowed: std::collections::HashMap<Key, Uuid> = data
                            .employees
                            .iter()
                            .filter(|e| search_index::employee_visible(data, e))
                            .map(|e| (key(scope, e.id), e.id))
                            .collect();
                        for digest in keys {
                            if let Some(&id) = allowed.get(&digest)
                                && !self.pins.contains(&id)
                            {
                                self.pins.push(id);
                            }
                        }
                    }
                    Err(_) => {
                        self.file = None;
                        self.warning = Some("Saved pins unavailable. Changes last until sign-out.");
                    }
                }
            }
        }
        self.pins.retain(|&id| visible(data, id));
        self.recent.retain(|&id| visible(data, id));
        self.order.retain(|&id| visible(data, id));
    }
    pub(super) fn visit(&mut self, data: &Snapshot, id: Uuid) {
        if self.owner.is_none() || self.owner != owner(data) || !visible(data, id) {
            return;
        }
        self.recent.retain(|&other| other != id);
        self.recent.insert(0, id);
        self.recent.truncate(MAX_RECENT);
    }
    fn toggle(&mut self, data: &Snapshot, id: Uuid) {
        let Some(scope) = self.owner else { return };
        if Some(scope) != owner(data) || !visible(data, id) {
            return;
        }
        if self.pinned(id) {
            self.pins.retain(|&other| other != id);
        } else if self.pins.len() < MAX_PINS {
            self.pins.insert(0, id);
        } else {
            return;
        }
        if let Some(file) = &self.file {
            self.warning = save(file, scope, &self.pins)
                .err()
                .map(|_| "Could not save pins on this PC. Changes are in memory only.");
        }
    }
    pub(super) fn pinned(&self, id: Uuid) -> bool {
        self.pins.contains(&id)
    }
    pub(super) fn pin_button(&mut self, ui: &mut Ui, data: &Snapshot, id: Uuid) {
        let pinned = self.pinned(id);
        let limited = !pinned && self.pins.len() >= MAX_PINS;
        let button = ui.add_enabled(
            !limited,
            egui::Button::new(if pinned { "Unpin" } else { "Pin" }).selected(pinned),
        );
        if button
            .on_hover_text(if limited {
                "Unpin a record first. You can pin up to 12."
            } else if pinned {
                "Remove from Pinned"
            } else {
                "Pin this employee on this PC"
            })
            .clicked()
        {
            self.toggle(data, id);
        }
    }
    fn clear_recent(&mut self) {
        self.recent.clear();
        self.order.clear();
    }
    fn choose(&mut self, view: View) {
        self.view = view;
        if view == View::Recent {
            self.order.clone_from(&self.recent);
        }
    }
    pub(super) fn controls(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for (view, label) in [
                (View::All, "All employees".to_string()),
                (View::Pinned, format!("Pinned ({})", self.pins.len())),
                (View::Recent, format!("Recent ({})", self.recent.len())),
            ] {
                if ui.selectable_label(self.view == view, label).clicked() {
                    self.choose(view);
                    changed = true;
                }
            }
            if self.view == View::Recent
                && !self.recent.is_empty()
                && ui.link("Clear recent").clicked()
            {
                self.clear_recent();
                changed = true;
            }
        });
        changed
    }
    pub(super) fn notice(&self, ui: &mut Ui) {
        if let Some(message) = self.warning {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    }
    pub(super) fn filter(&self, rows: &mut Vec<&Employee>) {
        let ids = match self.view {
            View::All => return,
            View::Pinned => &self.pins,
            View::Recent => &self.order,
        };
        rows.retain(|row| ids.contains(&row.id));
        rows.sort_by_key(|row| ids.iter().position(|&id| id == row.id));
    }
    pub(super) fn empty_message(&self) -> &'static str {
        match self.view {
            View::Pinned if self.pins.is_empty() => {
                "Open an employee in All employees and choose Pin to keep them here."
            }
            View::Recent if self.recent.is_empty() => {
                "Employees you open during this session will appear here."
            }
            _ => "No employees match these filters.",
        }
    }
    pub(super) fn suggestions(&self, data: &Snapshot) -> Vec<search_index::Match> {
        let mut results = vec![];
        if self.owner.is_none() || self.owner != owner(data) {
            return results;
        }
        for &id in self.pins.iter().chain(&self.recent) {
            let target = search_index::Target::Employee(id);
            if results
                .iter()
                .any(|r: &search_index::Match| r.target == target)
            {
                continue;
            }
            if let Some(e) = data
                .employees
                .iter()
                .find(|e| e.id == id && search_index::employee_visible(data, e))
            {
                results.push(search_index::Match {
                    target,
                    label: format!("{} · {}", e.full_name, e.employee_code),
                    detail: if e.status == EmployeeStatus::Archived {
                        "Archived employee".into()
                    } else {
                        e.job_title.clone()
                    },
                    kind: if self.pinned(id) { "Pinned" } else { "Recent" },
                });
                if results.len() == 5 {
                    break;
                }
            }
        }
        results
    }
    #[cfg(feature = "qa-screenshot")]
    pub(super) fn example(&mut self, data: &Snapshot, view: View) {
        if data.mode != Mode::Demo {
            return;
        }
        self.sync(data);
        for i in [103, 101] {
            self.toggle(data, Uuid::from_u128(i));
        }
        for i in [100, 104, 103, 101] {
            self.visit(data, Uuid::from_u128(i));
        }
        self.choose(view);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (Snapshot, State) {
        let data = DemoStore::new().data;
        let mut state = State::default();
        state.sync_at(&data, None);
        (data, state)
    }
    #[test]
    fn recent_is_unique_stable_while_browsing_and_clears_without_unpinning() {
        let (data, mut state) = fixture();
        let (a, b) = (data.employees[0].id, data.employees[1].id);
        state.toggle(&data, a);
        for id in [a, b, a] {
            state.visit(&data, id);
        }
        assert_eq!(state.recent, [a, b]);
        state.choose(View::Recent);
        state.visit(&data, b);
        let mut rows: Vec<_> = data.employees.iter().collect();
        state.filter(&mut rows);
        assert_eq!(rows.iter().map(|e| e.id).collect::<Vec<_>>(), [a, b]);
        assert_eq!(state.recent, [b, a]);
        state.clear_recent();
        assert_eq!(state.suggestions(&data).len(), 1);
        assert!(state.pinned(a));
        assert!(state.recent.is_empty() && state.order.is_empty());
    }
    #[test]
    fn manager_loses_removed_reports_and_cannot_inject_another_record() {
        let (mut data, mut state) = fixture();
        let e = data.employees[1].clone();
        state.visit(&data, e.id);
        state.toggle(&data, e.id);
        data.access.role = Role::Manager;
        data.access.employee_id = e.reports_to;
        data.access.direct_reports = vec![e.id];
        state.sync_at(&data, None);
        assert_eq!(state.suggestions(&data).len(), 1);
        data.access.direct_reports.clear();
        assert!(state.suggestions(&data).is_empty());
        state.sync_at(&data, None);
        state.toggle(&data, e.id);
        state.visit(&data, e.id);
        assert!(state.pins.is_empty() && state.recent.is_empty());
    }
    #[test]
    fn local_pins_are_scoped_and_only_fingerprints_survive_restart() {
        let (mut data, mut state) = fixture();
        let base = std::env::temp_dir().join(format!("hr-pin-test-{}", Uuid::new_v4()));
        let account = Uuid::new_v4();
        let id = data.employees[1].id;
        data.mode = Mode::Supabase;
        data.access.user_id = account;
        state.sync_at(&data, Some(&base));
        state.toggle(&data, id);
        state.visit(&data, id);
        let file = state.file.clone().unwrap();
        assert_eq!(fs::read(&file).unwrap(), key(owner(&data).unwrap(), id));
        data.mode = Mode::SignedOut;
        state.sync_at(&data, Some(&base));
        assert!(state.pins.is_empty() && state.recent.is_empty());
        data.mode = Mode::Supabase;
        data.access.user_id = Uuid::new_v4();
        state.sync_at(&data, Some(&base));
        assert!(state.pins.is_empty());
        data.access.user_id = account;
        state.sync_at(&data, Some(&base));
        assert!(state.pinned(id) && state.recent.is_empty());
        state.toggle(&data, id);
        assert!(read_keys(&file).unwrap().is_empty());
        fs::write(&file, vec![0u8; 32 * MAX_PINS + 1]).unwrap();
        let mut broken = State::default();
        broken.sync_at(&data, Some(&base));
        assert!(broken.warning.is_some() && broken.pins.is_empty());
        fs::remove_dir_all(&base).unwrap();
    }
    #[test]
    fn limits_deduplication_filter_intersection_and_owner_change() {
        let (mut data, mut state) = fixture();
        let mut ids = vec![];
        for _ in 0..14 {
            let mut e = data.employees[1].clone();
            e.id = Uuid::new_v4();
            ids.push(e.id);
            data.employees.push(e);
        }
        for &id in &ids {
            state.toggle(&data, id);
            state.visit(&data, id);
        }
        assert_eq!(state.pins.len(), MAX_PINS);
        assert_eq!(state.recent.len(), MAX_RECENT);
        assert_eq!(state.recent[0], ids[13]);
        state.choose(View::Pinned);
        let mut rows: Vec<_> = data
            .employees
            .iter()
            .filter(|e| [ids[0], ids[1], ids[13]].contains(&e.id))
            .collect();
        state.filter(&mut rows);
        assert_eq!(
            rows.iter().map(|e| e.id).collect::<Vec<_>>(),
            [ids[1], ids[0]]
        );
        let results = state.suggestions(&data);
        assert_eq!(results.len(), 5);
        assert!(results.iter().all(|r| r.kind == "Pinned"));
        data.company.id = Uuid::new_v4();
        data.access.company_id = data.company.id;
        state.sync_at(&data, None);
        assert!(state.pins.is_empty() && state.recent.is_empty() && state.view == View::All);
    }
}
