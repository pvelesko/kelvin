use super::*;
use kelvin_engine::project::lockfile::lock_path;

pub(super) fn target(project: &Path, name: &str) -> io::Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.starts_with(['.', '~']) || name.ends_with('.') || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control) || name.to_ascii_lowercase().contains(".kicad_") {
        return Err(io::Error::other("Enter a layout name without a folder or file extension."));
    }
    Ok(project.with_file_name(format!("{name}.kicad_pcb")))
}

fn archive(project: &Path, root: &Path) -> io::Result<PathBuf> {
    let folder = project.with_file_name(".kelvin-deleted-layouts");
    if folder.is_symlink() {
        return Err(io::Error::other("The recovery folder is a symbolic link."));
    }
    fs::create_dir_all(&folder)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let dest = folder.join(format!("{}-{stamp}", name(project)));
    fs::create_dir(&dest)?;
    let mut moved = Vec::new();
    let result = (|| {
        for ext in ["kicad_pcb", "kicad_dru", "kicad_prl", "kicad_pro"] {
            if ext == "kicad_pro" && project.with_extension("kicad_sch") == root {
                continue;
            }
            let old = project.with_extension(ext);
            if !old.try_exists()? && matches!(ext, "kicad_dru" | "kicad_prl") {
                continue;
            }
            if !old.symlink_metadata()?.is_file() {
                return Err(io::Error::other("Only regular layout files can be moved."));
            }
            let new = dest.join(old.file_name().unwrap_or_default());
            fs::rename(&old, &new)?;
            moved.push((old, new));
        }
        Ok(dest.clone())
    })();
    if result.is_err() {
        for (old, new) in moved.into_iter().rev() {
            if !old.try_exists()? { fs::rename(new, old)?; }
        }
        let _ = fs::remove_dir(dest);
    }
    result
}

fn locked(file: &Path) -> bool {
    [file.to_owned(), file.with_extension("kicad_pcb")].iter().any(|path| lock_path(path).exists())
}

pub(super) fn run(s: &mut State, action: Action, project: &Path, new_name: &str) -> io::Result<()> {
    s.finish_saving();
    let Some((current, root)) = source(s) else { return Err(io::Error::other("Open a saved board and schematic first.")) };
    let active = current == project;
    if s.unsaved_work() || s.agent_bar.running.is_some() || s.agents.pending.is_some() {
        return Err(io::Error::other("Finish the agent request and save your changes first."));
    }
    if !s.engine.as_ref().unwrap().disk_changes().is_empty() {
        return Err(io::Error::other("The project changed on disk. Reload it before changing layouts."));
    }
    if project.parent() != current.parent() || !matches_root(project, root) || !root.is_file() {
        return Err(io::Error::other("The layout or shared schematic changed. Reopen this project."));
    }
    if !active && (workspace::tab_of(s, project).is_some() || locked(project)) {
        return Err(io::Error::other("Close that layout in its other tab or window first."));
    }
    let next = if action == Action::Delete {
        let other = siblings(s).into_iter().find(|p| p != project && (p == current || (!locked(p) && workspace::tab_of(s, p).is_none())))
            .ok_or_else(|| io::Error::other("Keep at least one layout. Close other windows using this project first."))?;
        if active {
            kelvin_engine::core::Engine::open(&other).map_err(|error| io::Error::other(error.to_string()))?;
        }
        other
    } else {
        let board = target(project, new_name)?;
        if locked(&board.with_extension("kicad_pro")) {
            return Err(io::Error::other("That layout name is locked."));
        }
        create(project, root, &board, action)?
    };
    if matches!(action, Action::Delete | Action::Rename) {
        if let Err(error) = archive(project, root) {
            if action == Action::Rename {
                let _ = archive(&next, root);
            }
            return Err(error);
        }
    }
    if active && matches!(action, Action::Delete | Action::Rename) {
        s.forget_work_beside_the_frame();
        s.close_autosave(false);
        s.keep_view = Some(View::Board);
        crate::project_manager::open_in_place(s, next, false);
    } else {
        s.pcb_layouts = siblings(s);
        if matches!(action, Action::Blank | Action::Duplicate) {
            switch(s, next);
        } else {
            manage(s);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{open, plot_board_tests::board_copy};

    fn load(s: &mut State) {
        let path = s.pending.take().unwrap();
        s.install(open::open(&path, s.look(), None).unwrap());
        s.set_view(View::Board);
    }

    #[test]
    fn blank_board_has_no_footprints_and_still_loads_the_original_sheet() {
        let (dir, mut s) = board_copy("blank-layout");
        let project = dir.join("pic_programmer.kicad_pro");
        let original = fs::read(project.with_extension("kicad_pcb")).unwrap();
        run(&mut s, Action::Blank, &project, "Debug").unwrap();
        load(&mut s);
        assert!(s.engine.as_ref().unwrap().design().pcb().footprints.is_empty());
        assert_eq!(source(&s).unwrap().1, project.with_extension("kicad_sch"));
        crate::dialogs::open(&mut s, &crate::dialogs::pcb::UPDATE_PCB);
        (crate::dialogs::pcb::UPDATE_PCB.buttons[0].press)(&mut s);
        assert!(!s.palette.form.as_ref().unwrap().messages.is_empty());
        assert_eq!(fs::read(project.with_extension("kicad_pcb")).unwrap(), original);
        drop(s);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn manager_renames_and_recovers_layout_files_without_removing_the_root() {
        let (dir, mut s) = board_copy("manage-layout");
        let project = dir.join("pic_programmer.kicad_pro");
        let root = project.with_extension("kicad_sch");
        let original = fs::read(&root).unwrap();
        let board = fs::read(project.with_extension("kicad_pcb")).unwrap();
        assert!(run(&mut s, Action::Delete, &project, "").is_err());
        for name in ["", "..", "../test", "a/b", "Debug.kicad_pro", "pic_programmer"] {
            assert!(run(&mut s, Action::Rename, &project, name).is_err());
        }
        run(&mut s, Action::Duplicate, &project, "Debug").unwrap();
        load(&mut s);
        let debug = dir.join("Debug.kicad_pro");
        let next = dir.join("Rev.2.kicad_pro");
        run(&mut s, Action::Rename, &debug, "Rev.2").unwrap();
        load(&mut s);
        assert!(!debug.exists());
        assert_eq!(fs::read(next.with_extension("kicad_pcb")).unwrap(), board);
        assert_eq!(source(&s), Some((next.as_path(), root.as_path())));
        manage(&mut s);
        confirm::pick_list_row(&mut s, 1);
        confirm::answer(&mut s, Reply::No);
        confirm::answer(&mut s, Reply::Cancel);
        assert!(project.with_extension("kicad_pcb").exists());
        manage(&mut s);
        confirm::pick_list_row(&mut s, 1);
        confirm::answer(&mut s, Reply::No);
        confirm::answer(&mut s, Reply::Yes);
        assert!(!project.with_extension("kicad_pcb").exists());
        assert!(project.is_file());
        assert_eq!(fs::read(root).unwrap(), original);
        assert!(fs::read_dir(dir.join(".kelvin-deleted-layouts")).unwrap().flatten()
            .any(|entry| fs::read(entry.path().join("pic_programmer.kicad_pcb")).ok().as_ref() == Some(&board)));
        assert_eq!(siblings(&s), vec![next]);
        drop(s);
        fs::remove_dir_all(dir).unwrap();
    }
}
