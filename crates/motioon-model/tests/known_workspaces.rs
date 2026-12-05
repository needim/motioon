//! The app's list of workspaces, in a process of its own: it changes `HOME`.

use motioon_model::workspace;

#[test]
fn a_list_of_workspaces_that_cannot_be_read_is_not_written_over() {
    let home = std::env::temp_dir().join(format!("motioon-known-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: the only test of this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("HOME", &home) };
    let support = motioon_model::bundle::app_support_dir().unwrap();
    std::fs::create_dir_all(&support).unwrap();
    let list = support.join("workspaces.json");

    // Nothing seen yet is an empty list, and remembering one starts it.
    assert_eq!(workspace::known().unwrap(), vec![]);
    let first = home.join("First.motioonspace");
    std::fs::create_dir_all(&first).unwrap();
    workspace::remember(&first);
    assert_eq!(workspace::known().unwrap().len(), 1);

    // A list that does not parse is an error, and is not written over: the next change keeps
    // it aside and starts a new list.
    let damaged = "[{\"path\": \"/somewhere/Kept.motioonspace\", \"opened\": 1}";
    std::fs::write(&list, damaged).unwrap();
    assert!(workspace::known().unwrap_err().contains("workspaces.json"));
    workspace::remember(&first);
    let aside = support.join("workspaces.unreadable.json");
    assert_eq!(std::fs::read_to_string(&aside).unwrap(), damaged);
    assert_eq!(workspace::known().unwrap().len(), 1);
    // A second damaged list does not take the first one's place aside.
    std::fs::write(&list, damaged).unwrap();
    workspace::forget(&first);
    assert!(support.join("workspaces.unreadable-2.json").is_file());
    assert_eq!(workspace::known().unwrap(), vec![]);
    let _ = std::fs::remove_dir_all(&home);
}
