#![cfg(unix)]
//! Offline lifecycle tests for `docker/test-server.sh` using a recording fake
//! container engine (`SS25-5` ownership and `SS25-6` readiness).

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct FakeEngine {
    dir: PathBuf,
    engine: PathBuf,
    log: PathBuf,
}

impl FakeEngine {
    fn new(inspect_line: Option<&str>, running_line: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mssql-test-server-script-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let engine = dir.join("fake-engine.sh");
        let log = dir.join("calls.log");
        let inspect_file = dir.join("inspect.txt");
        if let Some(line) = inspect_line {
            fs::write(&inspect_file, format!("{line}|existing-id\n")).unwrap();
        }
        let running_file = dir.join("running.txt");
        fs::write(&running_file, format!("{running_line}\n")).unwrap();

        let script = r#"#!/usr/bin/env bash
set -euo pipefail
dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
printf '%s\n' "$*" >> "$dir/calls.log"
case "${1:-}" in
  container)
    if [ "${2:-}" = "inspect" ]; then
      if [ "${4:-}" = "{{.State.Running}}" ]; then
        cat "$dir/running.txt"
        exit 0
      fi
      if [ -f "$dir/inspect.txt" ]; then
        cat "$dir/inspect.txt"
        exit 0
      fi
      exit 1
    fi
    ;;
  port)
    echo "${FAKE_BINDING:-127.0.0.1:1433}"
    ;;
  logs)
    # An engine drops an `--rm` container, log and all, when it exits.
    if [ "${FAKE_FAILURE:-}" = crash ]; then
      if [ -f "$dir/auto-removed" ]; then
        echo "Error: no such container" >&2
        exit 1
      fi
      echo "sqlservr: fatal startup error"
      exit 0
    fi
    if [ "${FAKE_FAILURE:-}" != readiness ]; then
      echo "SQL Server is now ready for client connections"
    fi
    exit 0
    ;;
  exec)
    if [ "${FAKE_FAILURE:-}" = login ] && [ ! -f "$dir/tried" ]; then
      touch "$dir/tried"
      exit 1
    fi
    ;;
  run)
    if [ "${FAKE_FAILURE:-}" = collision ]; then exit 125; fi
    while [ "$#" -gt 0 ]; do
      if [ "$1" = --rm ]; then touch "$dir/auto-removed"; fi
      if [ "$1" = --cidfile ]; then printf 'new-id' > "$2"; fi
      shift
    done
    if [ "${FAKE_FAILURE:-}" = start ]; then exit 125; fi
    ;;
  build|rm)
    exit 0
    ;;
esac
exit 0
"#;
        fs::write(&engine, script).unwrap();
        let mut perms = fs::metadata(&engine).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&engine, perms).unwrap();

        Self { dir, engine, log }
    }

    fn run(&self, subcommand: &str, envs: &[(&str, &str)]) -> Output {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("docker/test-server.sh");
        let mut cmd = Command::new("bash");
        cmd.arg(script).arg(subcommand);
        cmd.env("ENGINE", &self.engine);
        cmd.env("NAME", "audit-existing");
        cmd.env_remove("IMAGE");
        cmd.env_remove("PORT");
        cmd.env_remove("FAKE_BINDING");
        cmd.env_remove("FAKE_FAILURE");
        for (k, v) in envs {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn unowned_existing_container_is_never_removed_by_up_or_down() {
    let fake = FakeEngine::new(Some("<no value>|<no value>|<no value>|true"), "true");

    let up = fake.run("up", &[]);
    assert!(!up.status.success(), "up should refuse unowned collision");
    let stderr_up = String::from_utf8_lossy(&up.stderr);
    assert!(stderr_up.contains("SS25-5"), "{stderr_up}");

    let down = fake.run("down", &[]);
    assert!(
        !down.status.success(),
        "down should refuse unowned container"
    );
    let stderr_down = String::from_utf8_lossy(&down.stderr);
    assert!(stderr_down.contains("SS25-5"), "{stderr_down}");

    let calls = fake.calls();
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("rm ") || c.starts_with("run ")),
        "unexpected rm/run calls: {calls:?}"
    );
}

#[test]
fn unoccupied_name_creates_labeled_container_without_rm() {
    let fake = FakeEngine::new(None, "true");

    let up = fake.run("up", &[("IMAGE", "mssql-2025"), ("PORT", "1435")]);
    assert!(
        up.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&up.stdout),
        String::from_utf8_lossy(&up.stderr)
    );

    let calls = fake.calls();
    assert!(!calls.iter().any(|c| c.starts_with("rm ")), "{calls:?}");
    assert!(calls.iter().any(|c| c.starts_with("build ")), "{calls:?}");
    let run_call = calls.iter().find(|c| c.starts_with("run ")).unwrap();
    assert!(!run_call.contains(" --rm "), "{run_call}");
    assert!(run_call.contains("--label io.mssql-rust.test-server=true"));
    assert!(run_call.contains("--label io.mssql-rust.image=mssql-2025"));
    assert!(run_call.contains("--label io.mssql-rust.port=1435"));
    assert!(run_call.contains("-p 127.0.0.1:1435:1433 "), "{run_call}");
}

#[test]
fn readiness_retries_a_failed_query_after_the_log_message() {
    let fake = FakeEngine::new(None, "true");
    let up = fake.run("up", &[("FAKE_FAILURE", "login")]);
    assert!(up.status.success());
    let calls = fake.calls();
    assert_eq!(
        calls
            .iter()
            .filter(|c| c.starts_with("exec new-id "))
            .count(),
        2,
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| c.starts_with("rm ")));
}

#[test]
fn failed_startup_only_removes_the_container_created_by_this_run() {
    for failure in ["start", "readiness", "collision"] {
        let fake = FakeEngine::new(None, "false");
        assert!(!fake
            .run("up", &[("FAKE_FAILURE", failure)])
            .status
            .success());
        let calls = fake.calls();
        let removals: Vec<_> = calls.iter().filter(|c| c.starts_with("rm ")).collect();
        if failure == "collision" {
            assert!(removals.is_empty(), "{calls:?}");
        } else {
            assert_eq!(removals, ["rm -f -v new-id"], "{calls:?}");
        }
    }
}

#[test]
fn startup_crash_prints_the_server_log_before_removing_the_container() {
    let fake = FakeEngine::new(None, "false");
    let up = fake.run("up", &[("FAKE_FAILURE", "crash")]);
    assert!(!up.status.success());
    let stdout = String::from_utf8_lossy(&up.stdout);
    assert!(
        stdout.contains("sqlservr: fatal startup error"),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&up.stderr)
    );
    assert!(fake.calls().iter().any(|c| c == "rm -f -v new-id"));
}

#[test]
fn failed_readiness_of_reused_container_leaves_it_alone() {
    let fake = FakeEngine::new(Some("true|azure-sql-edge|1433|true"), "false");
    assert!(!fake
        .run("up", &[("FAKE_FAILURE", "readiness")])
        .status
        .success());
    assert!(!fake.calls().iter().any(|c| c.starts_with("rm ")));
}

#[test]
fn compose_publishes_every_test_server_on_loopback() {
    let mappings: Vec<_> = include_str!("../docker-compose.yml")
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("- "))
        .collect();
    assert_eq!(mappings, vec![r#"- "127.0.0.1:1433:1433""#; 5]);
}

#[test]
fn exposed_container_is_neither_reused_nor_removed() {
    let fake = FakeEngine::new(Some("true|azure-sql-edge|1433|true"), "true");
    let up = fake.run("up", &[("FAKE_BINDING", "0.0.0.0:1433")]);
    assert!(!up.status.success());
    assert!(!fake.calls().iter().any(|c| c.starts_with("rm ")));
}

#[test]
fn healthy_matching_owned_container_is_reused_without_build_run_or_rm() {
    let fake = FakeEngine::new(Some("true|azure-sql-edge|1433|true"), "true");

    let up = fake.run("up", &[]);
    assert!(
        up.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&up.stderr)
    );

    let calls = fake.calls();
    assert!(
        !calls
            .iter()
            .any(|c| c.starts_with("build ") || c.starts_with("run ") || c.starts_with("rm ")),
        "{calls:?}"
    );
    assert!(calls.iter().any(|c| c.starts_with("logs ")), "{calls:?}");
    assert!(calls.iter().any(|c| c.starts_with("exec existing-id ")));
}

#[test]
fn owned_container_with_mismatched_image_or_port_is_protected_and_matching_down_removes() {
    let fake = FakeEngine::new(Some("true|mssql-2022|1434|true"), "true");

    let up = fake.run("up", &[("IMAGE", "mssql-2025"), ("PORT", "1435")]);
    assert!(!up.status.success());
    let down_mismatch = fake.run("down", &[("IMAGE", "mssql-2025"), ("PORT", "1435")]);
    assert!(!down_mismatch.status.success());
    assert!(
        !fake.calls().iter().any(|c| c.starts_with("rm ")),
        "{:?}",
        fake.calls()
    );

    let down_match = fake.run("down", &[("IMAGE", "mssql-2022"), ("PORT", "1434")]);
    assert!(
        down_match.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&down_match.stderr)
    );
    assert!(fake.calls().iter().any(|c| c == "rm -f -v existing-id"));
}
