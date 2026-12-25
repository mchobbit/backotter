//! A rest-server that wants a login (rescue-screens.md, "A server that
//! wants a login"; bko-backup.md, build step BB12): its password on a
//! screen of its own before the repository's, kept with the address in one
//! 0600 file that bko-holt is given (`--repo-file`), never in an argument,
//! a variable shown or a screen; a refused login typed again.

use super::*;

/// lovelace's address on the stick, its login's user name in it.
const URL: &str = "rest:https://m@nas.local:8000/lovelace";
/// The login's password, and the address with it.
const LOGIN: &[u8] = b"n/a s@fe";
const WHOLE: &str = "rest:https://m:n%2Fa%20s%40fe@nas.local:8000/lovelace";
const ASK: &str = "Log in to nas.local";
const NOT_THERE: &str = "Problem: no backups at that address";

fn rest_t(f: impl FnOnce(&mut Fake)) -> T {
    let stick = String::from_utf8(fixture("scenarios/stick-three/02-stick/stdout")).unwrap();
    let stick = stick.replacen("sftp://nas.local/backotter/lovelace", URL, 1);
    assert!(stick.contains(URL));
    let t = t_with("stick-three", "lovelace", LINUX, false, move |x| {
        x.stick = Some(stick);
        f(x);
    });
    t.seen.borrow_mut().rest_address = Some(WHOLE.into());
    t
}

/// Neither form of the login's password in any argument or variable.
fn never_said(t: &T) {
    let seen = t.seen.borrow();
    let lines = seen.ran.iter().map(|(l, e, _)| (l, e)).chain(seen.started.iter().map(|(l, e, _)| (l, e)));
    for (l, env) in lines {
        for p in ["n%2Fa", "n/a s", "s%40fe", "s@fe"] {
            assert!(!l.contains(p) && !env.iter().any(|(_, v)| v.contains(p)), "{l} {env:?}");
        }
    }
}

#[test]
fn a_login_is_asked_for_before_the_password() {
    let mut t = rest_t(|_| {});
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(Vec::new()), Sec(LOGIN.to_vec()), Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", ASK, ASK, "The backup password", "Which backup?"]);
    let q = ui.flat(ASK, 0);
    assert!(q.contains("Type the server's password:") && !q.contains("Type the backup password") && q.contains("not the backup's"), "{q}");
    assert!(q.contains("the password of its user m"), "{q}");
    ui.golden(ASK, 0, "rest-login");
    let file = t.app.session.path(restlogin::FILE);
    assert_eq!(fs::read_to_string(&file).unwrap(), WHOLE);
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let r = ran(&t);
    let rustic: Vec<&String> = r.iter().filter(|l| l.contains("rustic-bko")).collect();
    assert_eq!(rustic.len(), 2, "{r:#?}");
    assert!(rustic.iter().all(|l| l.starts_with("/fake/bin/rustic-bko --password-file ")), "{rustic:?}");
    never_said(&t);
    // Another address is never given this one's login.
    assert_eq!(t.app.repo_file_for(URL), Some(file.clone()));
    assert_eq!(t.app.repo_file_for("rest:https://m@other/lovelace"), None);
    drop(t.app);
    assert!(!file.exists(), "wiped with the session");
}

#[test]
fn a_refused_login_is_typed_again() {
    let mut t = rest_t(|_| {});
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(b"wrong".to_vec()), Sec(PASSWORD.to_vec()), P, B(B_FIX), Sec(LOGIN.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", ASK, "The backup password", NOT_THERE, ASK, "Which backup?"], "the repository's password, typed once, is kept");
    let p = ui.flat(NOT_THERE, 0);
    assert!(p.contains("refused the login as m") && p.contains("< Log in again >"), "{p}");
    ui.golden(NOT_THERE, 0, "problem-rest-login");
    never_said(&t);
}

#[test]
fn a_server_that_wants_a_login_the_address_has_not() {
    let mut t = tt("stick-three", "lovelace");
    t.seen.borrow_mut().rest_address = Some(WHOLE.into());
    let mut ui = Shots::new(script(&[&start(), &[Pick(1), Sec(PASSWORD.to_vec()), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    let p = ui.flat(NOT_THERE, 0);
    assert!(p.contains("wants a login") && p.contains("rest:https://NAME@server/folder") && !p.contains("Log in again"), "{p}");
}

#[test]
fn another_machine_forgets_the_login() {
    let mut t = rest_t(|_| {});
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(LOGIN.to_vec()), Back, Pick(1), Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", ASK, "The backup password", "Which machine is this?", "The backup password"]);
    assert!(t.app.rest_login.is_none() && !t.app.session.path(restlogin::FILE).exists());
}

#[test]
fn a_bko_holt_without_repo_file_stops_a_login_at_repository() {
    let version = api_with(&["repo_file"], &[], false);
    let mut t = rest_t(|f| f.version = Some(version));
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "Problem: this stick can't log in to a REST server";
    assert_eq!(ui.titles(), ["Which machine is this?", title, "Which machine is this?"]);
    let p = ui.flat(title, 0);
    assert!(p.contains(&format!("lovelace's backups are at {URL}")) && p.contains("(--repo-file)"), "{p}");
    assert!(!ran(&t).iter().any(|l| l.contains("rustic-bko")));
}

/// The whole restore: every bko-holt that reads the repository gets
/// `--repo-file`, none `--repo`; the committing run also hands the file
/// over to be wiped, and after it no run names it.
#[test]
fn restored_to_done_with_repo_file() {
    let mut t = rest_t(|f| {
        f.disks = "app-rec-restore".into();
        f.in_turn = true;
    });
    let mut keys = to_restore(b"for md1");
    let at = keys.iter().position(|k| matches!(k, Sec(p) if p == PASSWORD)).unwrap();
    keys.insert(at, Sec(LOGIN.to_vec()));
    let mut ui = Shots::new(script(&[&keys, &[P, B(B_RESTART)]]));
    assert_eq!(t.app.run(&mut ui), Exit::Done(0));
    ui.done();
    let file = t.app.session.path(restlogin::FILE).display().to_string();
    {
        let seen = t.seen.borrow();
        assert_eq!(seen.started.len(), 1, "{:#?}", seen.started);
        let run = &seen.started[0].0;
        assert!(run.contains(&format!(" --repo-file {file} --password-file ")) && run.contains(&format!(" --wipe-secret {file} ")), "{run}");
        let holt: Vec<&String> = seen.ran.iter().map(|(l, _, _)| l).chain([run]).filter(|l| l.contains("--password-file") && l.contains("bko-holt")).collect();
        assert!(holt.len() > 2 && holt.iter().all(|l| l.contains(&format!(" --repo-file {file} ")) && !l.contains(" --repo ")), "{holt:#?}");
    }
    never_said(&t);
}
