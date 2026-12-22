use super::*;

pub(in crate::shell) const ANCHOR: &str = "pcb-layouts";

pub(super) fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub(in crate::shell) fn rows(s: &State) -> Vec<Row> {
    let Some(project) = s.engine.as_ref().and_then(|e| e.project.as_ref()) else { return Vec::new() };
    let item = |label: &str, pick: Pick| Row::Item { label: label.to_owned(), keys: Vec::new(), disabled: None, pick, checked: None };
    let active = s.pcb_layouts.contains(&project.path);
    let mut list = if active { vec![
        item("New Blank Layout…", Pick::BlankLayout),
        item("Duplicate Layout…", Pick::DuplicateLayout),
        Row::Separator,
    ] } else { Vec::new() };
    for path in &s.pcb_layouts {
        list.push(Row::Item {
            label: name(path), keys: Vec::new(), disabled: None,
            pick: Pick::OpenLayout(path.clone()), checked: Some(project.path == *path),
        });
    }
    if active { list.extend([
        Row::Separator,
        item("Rename Layout…", Pick::RenameLayout),
        item("Delete Layout…", Pick::DeleteLayout),
        item("Manage Layouts…", Pick::ManageLayouts),
    ]); }
    list
}

pub(in crate::shell) fn toggle(s: &mut State) {
    if s.palette.menu.as_ref().is_some_and(|menu| menu.anchor == Some(ANCHOR)) {
        s.palette.menu = None;
        return;
    }
    s.pcb_layouts = siblings(s);
    s.palette.menu = Some(Menu { at: [0.0, 0.0], rows: rows(s), open: None, open_sub: None, clear: None, anchor: Some(ANCHOR) });
}

pub(in crate::shell) fn manage(s: &mut State) {
    s.pcb_layouts = siblings(s);
    let Some((current, root)) = source(s) else { return };
    let files = s.pcb_layouts.clone();
    let index = files.iter().position(|file| file == current).unwrap_or_default();
    let items = files.iter().map(|file| vec![name(file), if file == current { "Active".into() } else { String::new() }]).collect();
    let message = format!("These layouts share {}. Choose a layout to open, rename or delete.", root.file_name().unwrap_or_default().to_string_lossy());
    let dialog = Dialog::new("Manage Layouts", &message, move |s, answer| {
        let Some(file) = answer.choice.and_then(|i| files.get(i)) else { return };
        match answer.reply {
            Reply::Ok => switch(s, file.clone()),
            Reply::Yes => prompt(s, Action::Rename, file.clone(), None),
            Reply::No => prompt(s, Action::Delete, file.clone(), None),
            Reply::Cancel => {}
        }
    }).choices(&["Layout", "Status"], items, index)
        .buttons(&[(Reply::Cancel, "Close"), (Reply::No, "Delete…"), (Reply::Yes, "Rename…"), (Reply::Ok, "Open")], Some(Reply::Ok))
        .destructive(Reply::No);
    confirm::show(s, dialog);
}

pub(in crate::shell) fn begin(s: &mut State, action: Action) {
    let Some((current, _)) = source(s) else { return };
    prompt(s, action, current.to_owned(), None);
}

fn prompt(s: &mut State, action: Action, project: PathBuf, problem: Option<(String, String)>) {
    s.finish_saving();
    if s.agent_bar.running.is_some() || s.agents.pending.is_some() || s.unsaved_work() {
        return confirm::display_error(s, "Finish any agent request and save your changes before modifying layouts.");
    }
    let Some((_, root)) = source(s) else { return };
    let sheet = root.file_name().unwrap_or_default().to_string_lossy();
    let old = name(&project);
    let (title, button, description) = match action {
        Action::Blank => ("New Blank Layout", "Create", format!("Start with an empty board linked to {sheet}. Use F8 to bring in footprints.")),
        Action::Duplicate => ("Duplicate Layout", "Duplicate", format!("Copy the board and routing from {old}. Both layouts will share {sheet}.")),
        Action::Rename => ("Rename Layout", "Rename", format!("Rename {old} and its board files. The shared schematic {sheet} keeps its name.")),
        Action::Delete => {
            if siblings(s).len() < 2 {
                return confirm::display_error(s, "Keep at least one layout. Create another layout before deleting this one.");
            }
            let message = format!("Move {old} to .kelvin-deleted-layouts in the project folder? The shared schematic {sheet} will stay in place.");
            let dialog = Dialog::new("Delete Layout", &message, move |s, answer| {
                if answer.reply == Reply::Yes && let Err(error) = changes::run(s, action, &project, "") {
                    confirm::display_error(s, &error.to_string());
                }
            }).buttons(&[(Reply::Cancel, "Cancel"), (Reply::Yes, "Delete Layout")], Some(Reply::Cancel)).destructive(Reply::Yes);
            return confirm::show(s, dialog);
        }
    };
    let (value, message) = problem.unwrap_or_else(|| (if action == Action::Rename { old } else { String::new() }, description));
    let dialog = Dialog::new(title, &message, move |s, answer| {
        if let Some(value) = answer.text && let Err(error) = changes::run(s, action, &project, &value) {
            prompt(s, action, project, Some((value, error.to_string())));
        }
    }).name_field("Layout name", &value).buttons(&[(Reply::Cancel, "Cancel"), (Reply::Ok, button)], Some(Reply::Ok));
    confirm::show(s, dialog);
}
