use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, Tx};
use serde_json::{Value, json};

use super::{State, View, feedback::Kind, workspace};

fn source(s: &State) -> Option<(&Path, &Path)> {
    let engine = s.engine.as_ref()?;
    let project = engine.project.as_ref()?;
    let design = engine.design();
    let sheets = design.schematic.as_ref()?;
    let root = &sheets.screens[sheets.top_levels.first()?.screen].file;
    let board = &design.board.as_ref()?.0;
    (root.is_file() && board.is_file() && board == &project.path.with_extension("kicad_pcb")
        && project.root_schematics.first()? == root).then_some((&project.path, root))
}

fn matches_root(file: &Path, root: &Path) -> bool {
    if !file.with_extension("kicad_pcb").is_file() {
        return false;
    }
    let Some(json) = fs::read(file).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()) else { return false };
    let sheet = json.pointer("/schematic/top_level_sheets/0/filename").and_then(Value::as_str)
        .map_or_else(|| file.with_extension("kicad_sch"), |name| file.with_file_name(name));
    sheet == root
}

pub(super) fn siblings(s: &State) -> Vec<PathBuf> {
    let Some((project, root)) = source(s) else { return Vec::new() };
    let mut files = vec![project.to_owned()];
    if let Some(entries) = project.parent().and_then(|dir| fs::read_dir(dir).ok()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path != project && path.extension().is_some_and(|ext| ext == "kicad_pro")
                && path.is_file() && matches_root(&path, root) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn duplicate(project: &Path, root: &Path, target: &Path) -> io::Result<PathBuf> {
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
    if target.parent() != project.parent() || !matches_root(project, root) {
        return Err(invalid("Choose a new layout name in the current project folder and check the schematic link."));
    }
    if target.try_exists()? {
        return Err(invalid("That name is already in use. Choose a new layout name."));
    }
    let board = if target.extension().is_some_and(|ext| ext == "kicad_pcb") {
        target.to_owned()
    } else {
        let mut name = target.as_os_str().to_owned();
        name.push(".kicad_pcb");
        PathBuf::from(name)
    };
    for ext in ["kicad_pcb", "kicad_pro", "kicad_sch", "kicad_prl", "kicad_dru"] {
        if board.with_extension(ext).symlink_metadata().is_ok() {
            return Err(invalid("That name is already in use. Choose a new layout name."));
        }
    }
    let new_project = board.with_extension("kicad_pro");
    let mut settings: Value = serde_json::from_slice(&fs::read(project)?)?;
    if !settings.is_object() || ["meta", "schematic"].iter().any(|key| settings.get(key).is_some_and(|v| !v.is_object())) {
        return Err(invalid("Cannot read the project settings."));
    }
    settings["meta"]["filename"] = json!(new_project.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Invalid layout name."))?);
    if settings.pointer("/schematic/top_level_sheets/0").is_none() {
        settings["schematic"]["top_level_sheets"] = json!([{
            "filename": root.file_name().and_then(|n| n.to_str()).ok_or_else(|| invalid("Invalid sheet name."))?,
            "name": root.file_stem().unwrap_or_default().to_string_lossy(),
            "uuid": "00000000-0000-0000-0000-000000000000"
        }]);
    }
    let mut created = Vec::new();
    let mut write = |path: &Path, data: &[u8]| -> io::Result<()> {
        let mut file = fs::File::create_new(path)?;
        created.push(path.to_owned());
        file.write_all(data)?;
        file.sync_all()
    };
    let result = (|| {
        write(&board, &fs::read(project.with_extension("kicad_pcb"))?)?;
        let rules = project.with_extension("kicad_dru");
        if rules.try_exists()? {
            write(&board.with_extension("kicad_dru"), &fs::read(rules)?)?;
        }
        write(&new_project, &serde_json::to_vec_pretty(&settings)?)?;
        Ok(new_project)
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
    }
    result
}

pub(super) fn switch(s: &mut State, path: PathBuf) {
    let Some((current, root)) = source(s) else { return };
    if current == path { return; }
    if !matches_root(&path, root) || s.agent_bar.running.is_some() {
        return s.say(Kind::Refusal { near: None }, "PCB Layouts", "Check the layout files and finish any running agent request first.");
    }
    if let Some(tab) = workspace::tab_of(s, &path) {
        workspace::activate(s, tab);
        return;
    }
    s.before_leaving_the_project(move |s| {
        s.keep_view = Some(View::Board);
        crate::project_manager::open_in_place(s, path, false);
    });
}

pub(super) fn choose(s: &mut State, tx: &mut Tx) {
    s.finish_saving();
    if s.unsaved_work() || s.agent_bar.running.is_some() {
        return s.say(Kind::Refusal { near: None }, "Duplicate Layout", "Finish any running agent request and save your changes first.");
    }
    let Some((file, sheet)) = source(s) else { return };
    let (project, root) = (file.to_owned(), sheet.to_owned());
    let options = FileDialogOptions {
        title: "Duplicate PCB Layout in This Project Folder".into(),
        directory: project.parent().map(Path::to_owned),
        file_name: Some(format!("{}-debug.kicad_pcb", root.file_stem().unwrap_or_default().to_string_lossy())),
        ..FileDialogOptions::default()
    }.filter("KiCad board files", &["kicad_pcb"]);
    tx.save_file(options, move |s: &mut State, result: rune::FileDialogResult, _: &mut Tx| {
        let Ok(Some(path)) = result else { return };
        if source(s) != Some((&project, &root)) || s.unsaved_work() || s.agent_bar.running.is_some() {
            return s.say(Kind::Refusal { near: None }, "Duplicate Layout", "The project changed. Save it and try again.");
        }
        match duplicate(&project, &root, &path) {
            Ok(file) => {
                s.pcb_layouts = siblings(s);
                switch(s, file);
            }
            Err(error) => s.show_save_failed(&error.to_string()),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{open, plot_board_tests::board_copy};
    use kelvin_engine::core::{DocId, Engine};

    #[test]
    fn layouts_share_sheets_and_keep_boards_and_rules_separate() {
        let (dir, mut state) = board_copy("shared-layouts");
        let (project, root) = source(&state).unwrap();
        let original = project.to_owned();
        let sheet = root.to_owned();
        let before = fs::read(project.with_extension("kicad_pcb")).unwrap();
        let schematic = fs::read(root).unwrap();
        let rules = project.with_extension("kicad_dru");
        fs::write(&rules, "(version 1)\n").unwrap();
        let debug = duplicate(project, root, &dir.join("debug")).unwrap();
        assert_eq!(siblings(&state).len(), 2);
        assert!(kelvin_engine::project::lockfile::project_lock_files(&debug).contains(&sheet));
        assert!(!debug.with_extension("kicad_sch").exists());
        assert_eq!(fs::read(debug.with_extension("kicad_dru")).unwrap(), fs::read(&rules).unwrap());
        switch(&mut state, debug.clone());
        assert_eq!(state.pending.take(), Some(debug.clone()));
        state.install(open::open(&debug, state.look(), None).unwrap());
        assert_eq!(state.pcb_layouts.len(), 2);
        state.set_view(View::Board);
        let picks = crate::shell::palette::menubar::bar_picks(&state);
        assert!(picks.contains(&crate::shell::palette::menu::Pick::OpenLayout(original.clone())));
        assert!(picks.contains(&crate::shell::palette::menu::Pick::DuplicateLayout));
        assert_eq!(source(&state), Some((debug.as_path(), sheet.as_path())));
        let engine = state.engine.as_mut().unwrap();
        assert_eq!(engine.design().file(DocId::Board), debug.with_extension("kicad_pcb"));
        engine.mark_unsaved(DocId::Board);
        engine.save().unwrap();
        let next = duplicate(&debug, &sheet, &dir.join("production.kicad_pcb")).unwrap();
        let reopened = Engine::open(&next).unwrap();
        assert_eq!(reopened.project.unwrap().root_schematics, vec![sheet.clone()]);
        assert_eq!(fs::read(original.with_extension("kicad_pcb")).unwrap(), before);
        assert_eq!(fs::read(&sheet).unwrap(), schematic);
        state.set_view(View::Board);
        crate::dialogs::open(&mut state, &crate::dialogs::pcb::UPDATE_PCB);
        (crate::dialogs::pcb::UPDATE_PCB.buttons[0].press)(&mut state);
        assert!(!state.palette.form.as_ref().unwrap().messages.is_empty());
        state.palette.form = None;
        state.engine.as_mut().unwrap().mark_unsaved(DocId::Screen(0));
        switch(&mut state, original.clone());
        assert!(state.confirm.is_open());
        crate::shell::confirm::answer(&mut state, crate::shell::confirm::Reply::Cancel);
        assert_eq!(source(&state).unwrap().0, debug);
        switch(&mut state, original.clone());
        crate::shell::confirm::answer(&mut state, crate::shell::confirm::Reply::Yes);
        assert_eq!(state.pending, Some(original));
        assert_ne!(fs::read(&sheet).unwrap(), schematic);
        assert!(!debug.with_extension("kicad_sch").exists());
        drop(state);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reject_collisions_and_unrelated_projects() {
        let (dir, state) = board_copy("layout-collisions");
        let (project, root) = source(&state).unwrap();
        let target = dir.join("other.kicad_pcb");
        fs::write(&target, "keep").unwrap();
        assert!(duplicate(project, root, &target).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
        assert!(!target.with_extension("kicad_pro").exists());
        fs::write(target.with_extension("kicad_pro"), "{}").unwrap();
        assert_eq!(siblings(&state), vec![project.to_owned()]);
        assert!(duplicate(project, root, &dir.join("elsewhere/another")).is_err());
        assert!(duplicate(project, root, project).is_err());
        drop(state);
        fs::remove_dir_all(dir).unwrap();
    }
}
