use super::*;
use crate::safety::{Engine, Store};
use crate::targets::Windows;

#[test]
fn lists_this_machine_with_unique_ids() {
    let items: Vec<_> = [Scope::User, Scope::Machine]
        .into_iter()
        .flat_map(list)
        .collect();
    let ids: std::collections::HashSet<_> = items.iter().map(|i| &i.id).collect();
    assert_eq!(ids.len(), items.len());
    // Windows registers its security icon here on every PC.
    assert!(items.iter().any(|i| i.source == StartupSource::RunMachine));
}

#[test]
fn splits_command_lines_like_windows() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("My App");
    std::fs::create_dir(&folder).unwrap();
    let exe = folder.join("run me.exe");
    std::fs::write(&exe, "").unwrap();
    let path = exe.display().to_string();
    let found = |command: &str| resolve(command, Scope::User);
    assert_eq!(
        found(&format!("\"{path}\" -a \"b c\"")),
        Some((exe.clone(), "-a \"b c\"".into()))
    );
    assert_eq!(
        found(&format!("{path} -silent")),
        Some((exe.clone(), "-silent".into()))
    );
    assert_eq!(
        found(path.trim_end_matches(".exe")),
        Some((exe.clone(), String::new()))
    );
    assert_eq!(found("C:\\nope\\gone.exe -x"), None);
    let system = found("rundll32.exe a,b").unwrap();
    assert!(system.0.ends_with("rundll32.exe"));
    for scope in [Scope::User, Scope::Machine] {
        let (path, _) = resolve("%windir%\\system32\\cmd.exe", scope).unwrap();
        assert!(path.is_file());
    }
}

#[test]
fn expands_only_known_variables() {
    std::env::set_var("WCC_TEST", "yes");
    assert_eq!(
        expand("a%WCC_TEST%b%NOPE_X%c", Scope::User),
        "ayesb%NOPE_X%c"
    );
    assert_eq!(expand("100% sure", Scope::User), "100% sure");
    // A user's own variable must not influence machine items.
    assert_eq!(expand("%WCC_TEST%", Scope::Machine), "%WCC_TEST%");
}

/// Walks a real entry of the current user through every mode. The entry is off from the
/// beginning, so nothing would start even if the test were interrupted.
#[test]
fn a_real_entry_can_be_turned_off_delayed_and_restored() {
    let name = format!("WccTest & <{}>", uuid::Uuid::new_v4().simple());
    // A new account has no such key yet.
    let (run, _) = root(Scope::User)
        .create_subkey_with_flags(RUN, KEY_ALL_ACCESS)
        .unwrap();
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for key in [RUN.to_owned(), format!("{APPROVED}\\Run")] {
                let _ = registry::delete(Hive::HKCU, View::Bit64, &key, &self.0);
            }
        }
    }
    let _cleanup = Cleanup(name.clone());
    let command = "\"C:\\Windows\\System32\\cmd.exe\" /c \"exit & rem <x>\"";
    run.set_value(&name, &command).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let engine = Engine {
        backend: Windows,
        store: Store::new(dir.path().into()),
        scope: Scope::User,
        system: crate::system::info().unwrap(),
        user_sid: crate::identity::current_user_sid().unwrap(),
    };
    let id = format!("startup.runUser.{name}");
    let item = || find(&id, Scope::User).unwrap();
    let set = |mode| {
        let baseline = engine.store.baseline().unwrap();
        let tweak = plan(&item(), mode, &baseline, &engine.user_sid).unwrap();
        engine
            .apply_tweaks(&[tweak], Trigger::Manual, Default::default())
            .unwrap()
    };
    let approved =
        || registry::read(Hive::HKCU, View::Bit64, &format!("{APPROVED}\\Run"), &name).unwrap();
    let Target::Task { path } = item().delay_task() else {
        unreachable!()
    };

    assert!(item().can_delay);
    assert_eq!(set(StartupMode::Off).status, ChangeStatus::Applied);
    assert_eq!(item().mode, StartupMode::Off);

    let delayed = StartupMode::Delayed { minutes: 5 };
    let change = set(delayed);
    assert_eq!(
        change.status,
        ChangeStatus::Applied,
        "{:?}",
        change.operations
    );
    assert_eq!(item().mode, delayed);
    let state = task::read(&path).unwrap();
    let Some(Value::Task(TaskState { xml: Some(xml), .. })) = state.value else {
        panic!()
    };
    assert!(xml.contains("exit &amp; rem &lt;x&gt;"), "{xml}");
    assert!(!xml.contains("HighestAvailable"));

    // Replacing the delay and undoing that brings the first delay back.
    let change = set(StartupMode::Delayed { minutes: 2 });
    assert_eq!(item().mode, StartupMode::Delayed { minutes: 2 });
    engine.rollback(change.id, None, false).unwrap();
    assert_eq!(item().mode, delayed);

    // Turning the entry back on equals the original state, so nothing stays recorded.
    set(StartupMode::On);
    assert_eq!(item().mode, StartupMode::On);
    assert_eq!(approved(), State::absent());
    assert_eq!(task::read(&path).unwrap(), State::absent());
    let (changes, _) = engine.store.list().unwrap();
    assert!(changes.iter().all(|c| c.status == ChangeStatus::Reverted));
    assert!(engine.store.baseline().unwrap().entries.is_empty());
}

#[test]
fn rejects_what_an_item_does_not_support() {
    let command = "\"C:\\Windows\\System32\\cmd.exe\"".to_owned();
    let mut item = StartupItem::new(StartupSource::Task, "\\X", "X", command);
    let none = Baseline::default();
    assert!(plan(&item, StartupMode::Off, &none, "").is_err());
    item = item.switched_by(Target::Task { path: "\\X".into() }, true);
    assert!(plan(&item, StartupMode::Off, &none, "").is_ok());
    assert!(plan(&item, StartupMode::Delayed { minutes: 5 }, &none, "").is_err());
    item.can_delay = true;
    assert!(plan(&item, StartupMode::Delayed { minutes: 0 }, &none, "").is_err());
    assert!(plan(&item, StartupMode::Delayed { minutes: 5 }, &none, "").is_ok());
}
