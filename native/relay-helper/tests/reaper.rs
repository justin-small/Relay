#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The `reaper` capability on a real folder: create, never overwrite, replace keeping the old file, open, and names that
//! try to leave the folder.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use relay_helper::capability::Capability;
use relay_helper::config::ReaperConfig;
use relay_helper::reaper::{safe_project, Launcher, Reaper};
use serde_json::json;

#[derive(Default)]
struct Opened(Mutex<Vec<PathBuf>>);

impl Launcher for Opened {
    fn launch(&self, _program: &str, project: &Path) -> Result<(), String> {
        self.0.lock().unwrap().push(project.to_path_buf());
        Ok(())
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("relay-helper-reaper-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(dir.join("projects")).unwrap();
    dir
}

#[tokio::test]
async fn creates_once_replaces_on_purpose_and_opens() {
    let root = scratch("create");
    let template = root.join("template.RPP");
    std::fs::write(&template, "<REAPER_PROJECT\n>\n").unwrap();
    let opened = Arc::new(Opened::default());
    let config = ReaperConfig { projects: root.join("projects").display().to_string(), template: template.display().to_string(), program: String::new() };
    let r = Reaper::new(config, Arc::clone(&opened) as _);
    let name = "2026-12-13 1030 Sunday";
    let file = root.join("projects").join(name).join(format!("{name}.RPP"));

    assert!(r.call("open", json!({"name": name})).await.is_err(), "nothing to open yet");
    assert_eq!(r.call("create", json!({"name": name})).await.unwrap(), json!({"created": true, "exists": false}));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "<REAPER_PROJECT\n>\n");
    std::fs::write(&file, "the recording").unwrap();
    assert_eq!(r.call("create", json!({"name": name})).await.unwrap(), json!({"created": false, "exists": true}));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "the recording", "left alone");
    assert_eq!(r.call("create", json!({"name": name, "replace": true})).await.unwrap()["created"], json!(true));
    assert_eq!(std::fs::read_to_string(file.with_file_name(format!("{name} (before replace 1).RPP"))).unwrap(), "the recording");
    assert_eq!(r.call("list", json!({})).await.unwrap(), json!({"projects": [name]}));
    r.call("open", json!({"name": name})).await.unwrap();
    assert_eq!(opened.0.lock().unwrap().len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn refuses_names_that_are_paths() {
    for bad in ["", "..", "a/b", r"a\b", "/etc", "C:x", ".hidden", "trail.", " lead", "nul", "COM1", "a\nb"] {
        assert!(safe_project(bad).is_err(), "{bad:?}");
    }
    assert!(safe_project("2026-12-13 1030 Sunday & Friends").is_ok());
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_folder_is_refused() {
    let root = scratch("link");
    let outside = root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("projects").join("Sunday")).unwrap();
    let config = ReaperConfig { projects: root.join("projects").display().to_string(), ..ReaperConfig::default() };
    assert!(Reaper::new(config, Arc::new(Opened::default())).create("Sunday", true).is_err());
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_unset_or_missing_folder_is_said() {
    let none = Reaper::new(ReaperConfig::default(), Arc::new(Opened::default()));
    assert!(none.list().unwrap_err().starts_with("No project folder is set"));
    let gone = Reaper::new(ReaperConfig { projects: "/no/such/relay/folder".to_string(), ..ReaperConfig::default() }, Arc::new(Opened::default()));
    assert_eq!(gone.create("x", false).unwrap_err(), "The project folder is not there on the REAPER computer.");
}
