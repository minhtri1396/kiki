//! The four built-in repositories, for tests that still exercise repository files.
//! A new app does not create them; a template does.

use kiki_console as console;
use kiki_store::Store;
use kiki_toolchain as toolchain;

pub(crate) fn seed_builtin_repos(store: &Store) {
    let mut snap = store.load().expect("load setup");
    snap.repos = toolchain::KINDS
        .iter()
        .map(|kind| console::Repo {
            kind: (*kind).to_string(),
            ..Default::default()
        })
        .collect();
    store.save(&snap).expect("seed repositories");
}
