//! SPEC-TASKS, T2: calls. Programs that record what they get show that only checked values
//! arrive: each as one whole argument or on standard input, in canonical form, with an
//! environment of four variables, in the task's own folder, without a shell. A repeated
//! request gets the stored answer and does not run twice; the time limit ends a program with
//! the programs it started; the limit, the deadline and a changed program refuse a call; a
//! call that ran when the daemon stopped is answered `interrupted`.

mod common;

use std::{collections::BTreeMap, time::Duration};

use chrono::Utc;
use common::*;
use iroh::address_lookup::memory::MemoryLookup;
use klopf::{
    daemon::calls::{self, call_now},
    tasks::{
        call::{CallAnswer, Op},
        toolbox::Tool,
    },
};
use serde_json::{Value, json};

const BEN: &str = "ben-device";
const AGENT: &str = "ben-proj-1";

fn op(tool: Value, fixed: &[(&str, &str)]) -> Op {
    let tool = Tool::from_value(&tool).unwrap();
    tool.check().unwrap();
    Op { tool, fixed: fixed.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(), changed: false }
}

/// The operations: printf prints each argument on a line, env the environment, cat its
/// standard input, pwd the folder. No shell anywhere.
fn ops() -> Vec<Op> {
    vec![
        op(
            json!({ "name": "args", "kind": "read", "label": "Show {host} and {net}",
                "run": ["/usr/bin/printf", "%s\\n", "{host}", "--net={net}", "{day}", "{word}", "{n}"],
                "params": { "host": { "type": "ip" }, "net": { "type": "cidr" }, "day": { "type": "date" },
                            "word": { "type": "word", "max_len": 16 }, "n": { "type": "int", "min": 1, "max": 9 } } }),
            &[("n", "7")],
        ),
        op(json!({ "name": "env", "kind": "read", "label": "Show the environment", "run": ["/usr/bin/env"] }), &[]),
        op(json!({ "name": "pwd", "kind": "read", "label": "Show the folder", "run": ["/bin/pwd"] }), &[]),
        op(
            json!({ "name": "note", "kind": "change", "label": "Take a note", "run": ["/bin/cat"],
                "params": { "body": { "type": "text", "max_len": 1000 } }, "stdin": "body", "max_output": 10 }),
            &[],
        ),
        op(json!({ "name": "fail", "kind": "read", "label": "Fail", "run": ["/usr/bin/false"] }), &[]),
        op(json!({ "name": "nap", "kind": "read", "label": "Sleep", "run": ["/bin/sleep", "30"], "timeout": 1 }), &[]),
    ]
}

async fn start_single() -> (TestDaemon, MemoryLookup) {
    let lookup = MemoryLookup::new();
    (start(&lookup).await, lookup)
}

fn later() -> chrono::DateTime<Utc> {
    Utc::now() + chrono::Duration::minutes(15)
}

async fn call(d: &TestDaemon, id: &str, text: Value, ops: &[Op]) -> CallAnswer {
    call_now(d.shared(), BEN, AGENT, id, &text.to_string(), ops, later()).await.unwrap().expect("an answer")
}

fn lines(a: &CallAnswer) -> Vec<String> {
    assert!(a.ok, "{a:?}");
    a.output.as_deref().unwrap().lines().map(str::to_owned).collect()
}

#[tokio::test]
async fn only_checked_values_arrive() {
    let (d, _lookup) = start_single().await;
    let ops = ops();
    let a = call(
        &d,
        "r1",
        json!({ "op": "args", "host": "2001:DB8::1", "net": "10.0.0.0/24", "day": "2027-01-06", "word": "nginx-1.2" }),
        &ops,
    )
    .await;
    assert_eq!(lines(&a), ["2001:db8::1", "--net=10.0.0.0/24", "2027-01-06", "nginx-1.2", "7"]);

    // What a shell would read arrives nowhere: each of these is refused before anything runs.
    for (i, (param, value)) in [
        ("host", "10.0.0.1; rm -rf /"),
        ("net", "10.0.0.5/24"),
        ("day", "$(reboot)"),
        ("word", "-rf"),
        ("word", "a b"),
        ("word", "`id`"),
        ("n", "8"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args =
            json!({ "op": "args", "host": "10.0.0.1", "net": "10.0.0.0/8", "day": "2027-01-06", "word": "w" });
        args[param] = json!(value);
        let a = call(&d, &format!("bad{i}"), args, &ops).await;
        assert_eq!((a.error.as_deref(), a.param.as_deref()), (Some("bad_param"), Some(param)), "{value}");
    }

    // Four variables, nothing of the daemon's own environment.
    let env: BTreeMap<String, String> = lines(&call(&d, "r2", json!({ "op": "env" }), &ops).await)
        .into_iter()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_owned(), v.to_owned())))
        .collect();
    let dir = calls::work_dir(d.shared(), AGENT);
    let expected: BTreeMap<String, String> = [
        ("HOME", dir.to_string_lossy().as_ref()),
        ("KLOPF_AGENT", AGENT),
        ("LANG", "C.UTF-8"),
        ("PATH", "/usr/bin:/bin"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    assert_eq!(env, expected);
    let pwd = lines(&call(&d, "r3", json!({ "op": "pwd" }), &ops).await);
    assert_eq!(std::path::Path::new(&pwd[0]).canonicalize().unwrap(), dir.canonicalize().unwrap());

    // Text goes only to standard input, whole; the output is cut at max_output.
    let text = "line one; $(rm -rf /)\n`id` && echo\n";
    let a = call(&d, "r4", json!({ "op": "note", "body": text }), &ops).await;
    assert_eq!((a.output.as_deref(), a.truncated), (Some(&text[..10]), Some(true)));
}

#[tokio::test]
async fn every_kind_of_answer() {
    let (d, _lookup) = start_single().await;
    let ops = ops();
    let a = call(&d, "f", json!({ "op": "fail" }), &ops).await;
    assert_eq!((a.ok, a.error.as_deref(), a.exit), (false, Some("failed"), Some(1)));
    let a = call(&d, "h", json!({ "op": "help" }), &ops).await;
    let help = a.ops.unwrap();
    assert_eq!(help[0].label, "Show ‹host› and ‹net›");
    assert!(!help[0].params.contains_key("n"), "a fixed value is no parameter");
    assert_eq!(call(&d, "u", json!({ "op": "rm" }), &ops).await.error.as_deref(), Some("unknown_op"));
    let a = call_now(d.shared(), BEN, AGENT, "j", "rm -rf /", &ops, later()).await.unwrap().unwrap();
    assert_eq!(a.error.as_deref(), Some("not_json"));
    let a = call(&d, "fx", json!({ "op": "args", "n": "1" }), &ops).await;
    assert_eq!((a.param.as_deref(), a.error.as_deref()), (Some("n"), Some("bad_param")));
    let past = Utc::now() - chrono::Duration::seconds(1);
    let a = call_now(d.shared(), BEN, AGENT, "e", r#"{"op":"env"}"#, &ops, past).await.unwrap().unwrap();
    assert_eq!(a.error.as_deref(), Some("expired"));
}

#[tokio::test]
async fn a_repeated_request_does_not_run_twice() {
    let (d, _lookup) = start_single().await;
    // A delivered program that counts its runs.
    let program = "#!/bin/sh\necho run >> runs\nwc -l < runs\n";
    let sha = klopf::tasks::sha256_hex(program.as_bytes());
    d.shared().store.store_tool_version(BEN, &sha, program, "dev").unwrap();
    let count = op(
        json!({ "name": "count", "kind": "change", "label": "Count", "source": "tools/count.sh", "sha256": sha,
                "run": ["/bin/sh", "{program}"] }),
        &[],
    );
    let ops = [count];
    let first = call(&d, "once", json!({ "op": "count" }), &ops).await;
    assert_eq!(first.output.as_deref().map(str::trim), Some("1"));
    let again = call(&d, "once", json!({ "op": "count" }), &ops).await;
    assert_eq!(again, first, "the stored answer");
    let runs = std::fs::read_to_string(calls::work_dir(d.shared(), AGENT).join("runs")).unwrap();
    assert_eq!(runs.lines().count(), 1);

    // The stored copy changed: the program does not run.
    let stored = klopf::daemon::tasks::program_path(d.shared(), BEN, &sha).unwrap().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stored, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    std::fs::write(&stored, "#!/bin/sh\necho changed\n").unwrap();
    let a = call(&d, "changed", json!({ "op": "count" }), &ops).await;
    assert_eq!(a.error.as_deref(), Some("tool_changed"));

    // The limit: programs started per hour per agent and contact, `once` included; refusals
    // such as `changed` do not count.
    d.shared().store.set_limit(3).unwrap();
    let ops = self::ops();
    assert!(call(&d, "l1", json!({ "op": "env" }), &ops).await.ok);
    assert!(call(&d, "l2", json!({ "op": "env" }), &ops).await.ok);
    assert_eq!(call(&d, "l3", json!({ "op": "env" }), &ops).await.error.as_deref(), Some("rate_limited"));
}

#[tokio::test]
async fn the_time_limit_ends_the_program_and_what_it_started() {
    let (d, _lookup) = start_single().await;
    let program = "#!/bin/sh\n/bin/sleep 30 &\necho $! > child\nwait\n";
    let sha = klopf::tasks::sha256_hex(program.as_bytes());
    d.shared().store.store_tool_version(BEN, &sha, program, "dev").unwrap();
    let ops = [op(
        json!({ "name": "hang", "kind": "read", "label": "Hang", "source": "tools/hang.sh", "sha256": sha,
                "run": ["/bin/sh", "{program}"], "timeout": 1 }),
        &[],
    )];
    let started = std::time::Instant::now();
    let a = call(&d, "t", json!({ "op": "hang" }), &ops).await;
    assert_eq!((a.ok, a.error.as_deref()), (false, Some("timeout")));
    assert!(started.elapsed() < Duration::from_secs(10));
    let child = std::fs::read_to_string(calls::work_dir(d.shared(), AGENT).join("child")).unwrap();
    // Ended at once, but it has its number until the system has cleared it away.
    let gone = || {
        let kill = std::process::Command::new("/bin/kill")
            .args(["-0", child.trim()])
            .stderr(std::process::Stdio::null())
            .status();
        !kill.unwrap().success()
    };
    assert!(eventually(5, gone).await, "the program it started ended too");
}

#[tokio::test]
async fn a_call_running_when_the_daemon_stopped_is_interrupted() {
    let (d, lookup) = start_single().await;
    // As if the daemon stopped during a run.
    assert_eq!(d.shared().store.start_call(BEN, AGENT, "r", "dev", "nap", 60).unwrap(), Some(true));
    let d = restart(d, &lookup).await;
    let stored = call(&d, "r", json!({ "op": "nap" }), &ops()).await;
    assert_eq!((stored.op.as_deref(), stored.error.as_deref()), (Some("nap"), Some("interrupted")));
}
