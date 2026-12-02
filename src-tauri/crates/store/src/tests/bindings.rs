//! Tests for the folders agents run in: they survive a reopen and go away with their task.

use super::*;

fn binding(task: &str, agent: &str, worktree: &str) -> GuardBinding {
    GuardBinding {
        task_id: task.into(),
        agent_id: agent.into(),
        worktree: worktree.into(),
        read_only: true,
        services: vec!["api".into()],
    }
}

#[test]
fn bindings_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let setup = join(dir.path(), "kiki.yaml");
    let db = Store::open(&setup).unwrap();
    db.save_guard_binding(&binding("t1", "a", "/w/one")).unwrap();
    db.save_guard_binding(&binding("t2", "a", "/w/two")).unwrap();
    db.close().unwrap();
    let db = Store::open(&setup).unwrap();
    let got = db.guard_bindings().unwrap();
    assert_eq!(got, vec![binding("t1", "a", "/w/one"), binding("t2", "a", "/w/two")]);
}

#[test]
fn binding_again_makes_it_the_newest() {
    let (_dir, db) = open_task_store();
    db.save_guard_binding(&binding("t1", "a", "/w/one")).unwrap();
    db.save_guard_binding(&binding("t1", "a", "/w/two")).unwrap();
    db.save_guard_binding(&binding("t1", "a", "/w/one")).unwrap();
    let got: Vec<String> = db.guard_bindings().unwrap().into_iter().map(|b| b.worktree).collect();
    assert_eq!(got, ["/w/two", "/w/one"]);
}

#[test]
fn many_tasks_keep_every_binding_but_taskless_ones_are_capped() {
    let (_dir, db) = open_task_store();
    for n in 0..60 {
        db.save_guard_binding(&binding(&format!("t{n}"), "a", &format!("/w/t{n}")))
            .unwrap();
    }
    for n in 0..60 {
        db.save_guard_binding(&binding("", "a", &format!("/w/plain{n}")))
            .unwrap();
    }
    let all = db.guard_bindings().unwrap();
    assert_eq!(all.iter().filter(|b| !b.task_id.is_empty()).count(), 60);
    let plain: Vec<&str> = all
        .iter()
        .filter(|b| b.task_id.is_empty())
        .map(|b| b.worktree.as_str())
        .collect();
    assert_eq!(plain.len(), 40);
    assert_eq!(plain[0], "/w/plain20");
    assert_eq!(plain[39], "/w/plain59");
}

#[test]
fn bindings_go_with_their_task_or_agent() {
    let (_dir, db) = open_task_store();
    let task = db
        .create_task(TaskInput {
            name: "Ship billing".into(),
            ..Default::default()
        })
        .unwrap();
    db.save_guard_binding(&binding(&task.id, "a", "/w/a")).unwrap();
    db.save_guard_binding(&binding(&task.id, "b", "/w/b")).unwrap();
    db.save_guard_binding(&binding("other", "a", "/w/other")).unwrap();
    db.delete_agent_guard_bindings(&task.id, "a").unwrap();
    let left: Vec<String> = db.guard_bindings().unwrap().into_iter().map(|b| b.worktree).collect();
    assert_eq!(left, ["/w/b", "/w/other"]);
    db.delete_task(&task.id).unwrap();
    let left: Vec<String> = db.guard_bindings().unwrap().into_iter().map(|b| b.worktree).collect();
    assert_eq!(left, ["/w/other"]);
}
