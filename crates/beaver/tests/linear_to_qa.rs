//! A Linear issue all the way to an open pull request, with a fake Linear, a
//! fake agent, a fake `gh` and a local bare repository as the remote.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use beaver::serve::App;
use serde_json::{json, Value};
use tiny_http::{Method, Response, Server};

const URL: &str = "https://github.com/acme/widget/pull/7";

/// Writes the change; the first commit line breaks the convention, so the
/// gate must send it back. A change request edits the file again.
const AGENT: &str = r#"#!/bin/sh
emit() { printf '{"type":"result","is_error":false,"result":"%s","session_id":"s1","num_turns":1,"total_cost_usd":0.01,"usage":{"input_tokens":10,"output_tokens":5}}\n' "$1"; }
case "$*" in
  *"You are the reviewer"*) emit 'VERDICT: {\"verdict\": \"changes\", \"comments\": [\"check the plural\"]}' ;;
  *"commit message was refused"*) emit 'Pronto.\nCOMMIT: fix: rename the column\nSUMMARY: The list shows the full name.' ;;
  *"one more thing"*) echo again >> done.txt; emit 'COMMIT: fix: rename the column everywhere' ;;
  *) echo fixed > done.txt; emit 'Pronto, troquei.\nCOMMIT: fix: Troca o nome.' ;;
esac
"#;

fn sh(dir: &Path, cmd: &str) -> String {
    let out = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{cmd}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn script(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Answers one issue per key and keeps every request it got.
fn fake_linear(log: Arc<Mutex<Vec<String>>>) -> String {
    let server = Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let mut body = String::new();
            std::io::Read::read_to_string(req.as_reader(), &mut body).unwrap();
            log.lock().unwrap().push(body.clone());
            let issue = |key: &str, state: &str, assignee: Value| {
                json!({"id": format!("id-{key}"), "identifier": key, "title": "Rename the column",
                    "description": "Use the full name.",
                    "url": format!("https://linear.app/acme/issue/{key}"),
                    "state": {"name": state, "type": if state == "Done" { "completed" } else { "unstarted" }},
                    "assignee": assignee})
            };
            let ana = json!({"name": "Ana", "isMe": false});
            let data = if body.contains("issues(") {
                json!({"issues": {"nodes": [
                    issue("CWS-12", "Ready to Start", Value::Null),
                    issue("CWS-14", "Ready to Start", ana),
                ]}})
            } else if body.contains("CWS-13") {
                json!({"issue": issue("CWS-13", "Done", Value::Null)})
            } else if body.contains("CWS-14") {
                json!({"issue": issue("CWS-14", "Ready to Start", ana)})
            } else {
                json!({"issue": issue("CWS-12", "Ready to Start", Value::Null)})
            };
            let _ = req.respond(Response::from_string(json!({ "data": data }).to_string()));
        }
    });
    base
}

fn call(app: &App, method: Method, url: &str, body: Value) -> (u16, Value) {
    app.handle(&method, url, &body.to_string())
}

fn run_to_the_end(app: &Arc<App>, url: &str) -> Value {
    assert_eq!(app.tick().unwrap(), 1);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let (_, t) = call(app, Method::Get, url, json!(null));
        let (_, chat) = call(app, Method::Get, &format!("{url}/chat"), json!(null));
        let told = chat.to_string();
        // The pull request opens right after the card reaches Review.
        let ended = t["column"] == "failed"
            || (t["column"] == "review" && t["prUrl"].is_string() && app.tick().unwrap() == 0);
        if ended && (told.contains("Opened a pull request") || t["column"] == "failed") {
            return t;
        }
        assert!(Instant::now() < deadline, "never finished: {t}\n{told}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_linear_issue_becomes_a_pull_request_and_linear_is_only_read() {
    let d = tempfile::tempdir().unwrap();
    let d = d.path();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let bin = d.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let gh_log = d.join("gh.log");
    script(
        &bin.join("gh"),
        &format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$*\" in *create*) echo {URL};; \
             *) echo '{{\"state\":\"OPEN\"}}';; esac\n",
            gh_log.display()
        ),
    );
    // SAFETY: this file has a single test, so nothing else reads the env.
    unsafe {
        std::env::set_var("BEAVER_LINEAR_API_BASE", fake_linear(asked.clone()));
        std::env::set_var("BEAVER_LINEAR_API_KEY", "lin_secret");
        let old = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{old}", bin.display()));
    }

    let agent = d.join("fake-agent");
    script(&agent, AGENT);
    sh(d, "git init -q --bare -b main origin.git");
    let repo = d.join("repo");
    sh(d, "git clone -q origin.git repo 2>/dev/null");
    std::fs::write(
        repo.join("beaver.toml"),
        format!(
            "checks = [\"grep -q fixed done.txt\"]\nmax_attempts = 2\n\
             [review]\nenabled = true\nmax_rounds = 1\n\
             [agent]\ncommand = \"{}\"\n\
             [tracker]\nkind = \"linear\"\nteam = \"CWS\"\nread_only = true\nrequired = true\n\
             [branch]\nfrom = \"origin/main\"\n\
             [commit]\nconventional = true\ncheck = \"grep -q CWS-\"\n\
             [autopilot]\nland = \"pr\"\n\
             [qa]\nenabled = true\nlabel = \"preview\"\n",
            agent.display()
        ),
    )
    .unwrap();
    sh(
        &repo,
        "git checkout -q -B main && git config user.email t@e.com && git config user.name t \
         && git config commit.gpgsign false && git add -A && git commit -qm init \
         && git push -q -u origin main && git checkout -q -b someone-elses-work \
         && git commit -q --allow-empty -m 'not mine'",
    );
    let app = App::new(d.join("home"));
    call(
        &app,
        Method::Post,
        "/api/projects",
        json!({"path": repo, "name": "Demo"}),
    );

    // The form lists what can be taken: the issue of someone else is left out.
    let (_, v) = call(
        &app,
        Method::Get,
        "/api/projects/demo/tracker/issues",
        json!(null),
    );
    assert_eq!(v["issues"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["issues"][0]["key"], "CWS-12");

    // Without an issue, closed, someone else's or of another team: refused.
    let create = |issue: Value| {
        call(
            &app,
            Method::Post,
            "/api/tasks",
            json!({"project": "demo", "title": "Rename the column", "column": "ready", "issue": issue}),
        )
    };
    for (issue, why) in [
        (json!(null), "exist in Linear"),
        (json!("CWS-13"), "closed"),
        (json!("CWS-14"), "assigned to Ana"),
        (json!("INV-1"), "CWS team"),
    ] {
        let (code, v) = create(issue);
        assert_eq!(code, 409, "{v}");
        assert!(v.to_string().contains(why), "{v}");
    }

    let (code, t) = create(json!("https://linear.app/acme/issue/cws-12/rename"));
    assert_eq!(code, 200, "{t}");
    assert_eq!(t["source"]["identifier"], "CWS-12");
    let url = format!("/api/tasks/{}", t["id"].as_str().unwrap());
    let t = run_to_the_end(&app, &url);
    assert_eq!(t["column"], "review", "{t}");
    assert_eq!(t["branch"], "CWS-12");
    assert_eq!(t["prUrl"], URL);
    // The reviewer asked for changes; the pull request opened all the same.
    assert_eq!(t["review"]["verdict"], "changes");

    // Only the card's own commit is on the branch, in the project's format.
    let log = "git log --format=%B main..CWS-12";
    assert_eq!(
        sh(&d.join("origin.git"), log),
        "fix(CWS-12): rename the column\n\nThe list shows the full name."
    );
    let gh = std::fs::read_to_string(&gh_log).unwrap();
    assert!(
        gh.contains("--title fix(CWS-12): rename the column --body ## Task"),
        "{gh}"
    );
    assert!(gh.contains("--head CWS-12"), "{gh}");

    // A change request reaches the same pull request.
    call(
        &app,
        Method::Post,
        &format!("{url}/changes"),
        json!({"text": "one more thing"}),
    );
    run_to_the_end(&app, &url);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !sh(&d.join("origin.git"), log).contains("rename the column everywhere") {
        assert!(Instant::now() < deadline, "the new commit was never pushed");
        std::thread::sleep(Duration::from_millis(100));
    }
    let gh = std::fs::read_to_string(&gh_log).unwrap();
    assert_eq!(gh.matches("pr create").count(), 1, "{gh}");

    // Merging happens on GitHub, never into the checkout here.
    let (code, v) = call(&app, Method::Post, &format!("{url}/merge"), json!(null));
    assert_eq!(code, 409, "{v}");
    // Nothing was checked yet, so nobody can send it to QA.
    let (code, v) = call(&app, Method::Post, &format!("{url}/qa"), json!(null));
    assert_eq!(code, 409, "{v}");

    let asked = asked.lock().unwrap();
    assert!(!asked.is_empty());
    assert!(asked.iter().all(|q| !q.contains("mutation")), "{asked:?}");
}
