//! Runs the real helper process without elevation, using its debug-only test mode.

use std::process::{Child, Command};
use uuid::Uuid;
use wcc_core::model::{ChangeStatus, Trigger};
use wcc_core::startup::StartupMode;
use wcc_protocol::client::Client;
use wcc_protocol::{Reply, Request};

struct Helper(Child, tempfile::TempDir);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(pipe: Uuid, client: u32) -> Helper {
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_wcc-helper"))
        .args(["--pipe", &pipe.to_string(), "--client", &client.to_string()])
        .arg("--test-dir")
        .arg(dir.path())
        .spawn()
        .unwrap();
    Helper(child, dir)
}

#[test]
fn serves_requests_and_exits_with_the_app() {
    let pipe = Uuid::new_v4();
    let mut helper = start(pipe, std::process::id());
    let mut client = Client::connect(pipe, &helper.0).unwrap();
    assert!(client.is_alive());

    let mut apply = |id: &str| {
        client.call(&Request::Apply {
            ids: vec![id.into()],
            trigger: Trigger::SelfTest,
            restore_point: false,
        })
    };
    assert_eq!(apply("made.up").unwrap_err().code, "unknownTweak");
    assert_eq!(apply("selftest.user").unwrap_err().code, "invalid");

    // Without elevation Windows must refuse the write, and the record must say so.
    if !is_admin() {
        let Reply::Change(change) = apply("selftest.machine").unwrap() else {
            panic!("expected a change record")
        };
        assert_eq!(change.status, ChangeStatus::Failed);
        assert!(change.user_sid.starts_with("S-1-5-"));
        assert!(helper
            .1
            .path()
            .join(format!("journal/{}.json", change.id))
            .exists());
    }

    // Startup items are looked up by the helper, so an invented one must not work.
    for id in ["startup.runMachine.Wcc made up", "startup.runUser.OneDrive"] {
        let answer = client.call(&Request::SetStartup {
            id: id.into(),
            mode: StartupMode::Off,
            restore_point: false,
        });
        assert_eq!(answer.unwrap_err().code, "unknownTweak");
    }

    // Only built-in categories of the machine scope can be cleaned.
    for id in ["userTemp", r"C:\Windows"] {
        let answer = client.call(&Request::Clean {
            ids: vec![id.into()],
        });
        assert_eq!(answer.unwrap_err().code, "unknownTweak");
    }

    // Only adapters that Windows itself reports, and only a pause that ends.
    let answer = client.call(&Request::SetAcknowledge {
        adapter: Uuid::nil(),
        on: true,
        restore_point: false,
    });
    assert_eq!(answer.unwrap_err().code, "invalid");
    let answer = client.call(&Request::PauseUpdates {
        weeks: Some(200),
        restore_point: false,
    });
    assert_eq!(answer.unwrap_err().code, "invalid");

    let missing = client.call(&Request::Rollback {
        id: Uuid::now_v7(),
        tweak_id: None,
        force: false,
    });
    assert_eq!(missing.unwrap_err().code, "unknownJournal");

    drop(client);
    assert!(helper.0.wait().unwrap().success());
}

#[test]
fn rejects_a_different_process() {
    // The helper expects some other process, so this test's connection must fail.
    let mut other = Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .spawn()
        .unwrap();
    let pipe = Uuid::new_v4();
    let helper = start(pipe, other.id());
    assert!(Client::connect(pipe, &helper.0).is_err());
    let _ = other.kill();
    let _ = other.wait();
}

#[test]
fn refuses_to_start_for_an_unknown_program() {
    // Without the test folder, the caller must be the app itself.
    let status = Command::new(env!("CARGO_BIN_EXE_wcc-helper"))
        .args(["--pipe", &Uuid::new_v4().to_string()])
        .args(["--client", &std::process::id().to_string()])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
}

fn is_admin() -> bool {
    std::fs::read_dir(r"C:\Windows\System32\config").is_ok()
}
