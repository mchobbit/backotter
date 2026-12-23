//! An sftp repository (rescue-screens.md, "A server seen for the first
//! time"; approved 2026-12-09 by the user): the host-key screen before the
//! password, the key accepted added to root's known_hosts and taken out at
//! the session's end, a key known or changed, and the login with a key
//! file (keys only: a refused login gets the "use a key" help and Log in).

use super::*;

const KEY: &[u8] = b"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ\n-----END OPENSSH PRIVATE KEY-----\n";

fn sftp_t(tools: &[&'static str]) -> T {
    let extra: Vec<&'static str> = tools.to_vec();
    let t = t_with("stick-three", "lovelace", LINUX, false, move |f| f.tools.extend(extra));
    fs::create_dir(t.base.0.join("home")).unwrap();
    t
}

fn known_hosts(t: &T) -> PathBuf {
    t.base.0.join("home/.ssh/known_hosts")
}

#[test]
fn a_server_seen_for_the_first_time() {
    let mut t = sftp_t(&["ssh-keyscan", "ssh-keygen"]);
    t.seen.borrow_mut().scan = Some(SCAN.to_vec());
    t.seen.borrow_mut().strict = true;
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Reply::Yes, Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "Is this nas.local?", "The backup password", "Which backup?"]);
    let q = ui.flat("Is this nas.local?", 0);
    assert!(q.contains(FINGERPRINT) && q.contains("ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"), "{q}");
    assert!(q.contains("< Yes, they match >") && q.contains("<  No  >"), "{q}");
    ui.golden("Is this nas.local?", 0, "hostkey");
    let r = ran(&t);
    assert!(r.contains(&"/fake/bin/ssh-keyscan -T 10 -p 22 nas.local".to_string()), "{r:#?}");
    // Nothing known for it: looked up in root's file only (no system file).
    assert!(!r.iter().any(|l| l.contains(" -F ")), "no known_hosts yet: nothing to look up: {r:#?}");
    let kh = known_hosts(&t);
    assert_eq!(fs::read_to_string(&kh).unwrap(), format!("{NAS_ED25519}\n"), "the key shown, the best one, only");
    assert_eq!(fs::metadata(&kh).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(kh.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    // The fingerprint's file went at once.
    assert!(!t.app.session.path("host-key").exists());
    assert_eq!(ran(&t).iter().filter(|l| l.contains("rustic-bko")).count(), 2, "rustic-bko's strict check passed with it at once");
    drop(t.app);
    assert!(!kh.exists() && !t.base.0.join("home/.ssh").exists(), "made by bko-rescue: gone at the end");
    assert!(t.base.0.join("home").is_dir());
}

#[test]
fn no_goes_back_and_nothing_is_kept() {
    let mut t = sftp_t(&["ssh-keyscan", "ssh-keygen"]);
    t.seen.borrow_mut().scan = Some(SCAN.to_vec());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Reply::No, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "Is this nas.local?", "Which machine is this?"]);
    assert!(!known_hosts(&t).exists());
    assert!(!ran(&t).iter().any(|l| l.contains("rustic-bko")), "nothing sent to it");
    assert_eq!(t.app.history, Vec::<Step>::new());
}

#[test]
fn a_key_known_already_asks_nothing_and_stays_as_it_was() {
    let mut t = sftp_t(&["ssh-keyscan", "ssh-keygen"]);
    t.seen.borrow_mut().scan = Some(SCAN.to_vec());
    t.seen.borrow_mut().strict = true;
    let kh = known_hosts(&t);
    fs::DirBuilder::new().mode(0o755).create(kh.parent().unwrap()).unwrap();
    let before = format!("other.example ssh-rsa AAAAB3Nza\n{NAS_ED25519}");
    fs::write(&kh, &before).unwrap();
    fs::set_permissions(&kh, fs::Permissions::from_mode(0o644)).unwrap();
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Sec(PASSWORD.to_vec()), P, P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", "Which backup?"]);
    assert!(ran(&t).contains(&format!("/fake/bin/ssh-keygen -F nas.local -f {}", kh.display())));
    drop(t.app);
    assert_eq!(fs::read_to_string(&kh).unwrap(), before);
    assert_eq!(fs::metadata(&kh).unwrap().permissions().mode() & 0o777, 0o644);
}

#[test]
fn a_key_that_changed_is_a_problem_not_a_question() {
    let mut t = sftp_t(&["ssh-keyscan", "ssh-keygen"]);
    t.seen.borrow_mut().scan = Some(SCAN.to_vec());
    t.seen.borrow_mut().global_known = Some(b"nas.local ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOldOldOld\n".to_vec());
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    let title = "Problem: the server's key has changed";
    assert_eq!(ui.titles(), ["Which machine is this?", title, "Which machine is this?"]);
    let p = ui.flat(title, 0);
    assert!(p.contains("nas.local's key isn't the one this computer knows for it") && p.contains("Your backup is safe"), "{p}");
    assert!(!p.contains("Try again") && !p.contains("Use a key file"), "{p}");
    assert!(ran(&t).contains(&"/fake/bin/ssh-keygen -F nas.local -f /etc/ssh/ssh_known_hosts".to_string()));
    assert!(!ran(&t).iter().any(|l| l.contains("rustic-bko")));
    assert!(!known_hosts(&t).exists());
    ui.golden(title, 0, "problem-key-changed");
}

#[test]
fn a_refused_login_takes_a_key_file() {
    // No ssh-keyscan: the key isn't checked here (strict off in the fake).
    let mut t = sftp_t(&["ssh-keygen"]);
    t.seen.borrow_mut().needs_key = true;
    let dir = t.base.0.join("usb");
    fs::create_dir(&dir).unwrap();
    let key = dir.join("id_ed25519");
    fs::write(&key, KEY).unwrap();
    // As on a FAT stick: anyone may read it, which ssh refuses; the copy is 0600.
    fs::set_permissions(&key, fs::Permissions::from_mode(0o755)).unwrap();
    let public = dir.join("id_ed25519.pub");
    fs::write(&public, "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGNsaWVudA== root@x\n").unwrap();
    let title = "Problem: the server refused the login";
    let mut ui = Shots::new(script(&[
        &start(),
        &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_FIX), Reply::Text("id_ed25519".into()), Reply::Text(public.display().to_string()), Reply::Text(key.display().to_string()), P, P, Reply::Quit],
    ]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", title, "Log in to nas.local", "Log in to nas.local", "Log in to nas.local", "Which backup?"]);
    let p = ui.flat(title, 0);
    assert!(p.contains("nas.local didn't let this stick log in as root") && p.contains("SSH key only, never a password"), "{p}");
    assert!(p.contains("< Use a key file >") && p.contains("< Raw output >"), "{p}");
    ui.golden(title, 0, "problem-login-key");
    let l = ui.flat("Log in to nas.local", 0);
    assert!(l.contains("with an SSH key, never a password") && l.contains("logs in as root"), "{l}");
    ui.golden("Log in to nas.local", 0, "login");
    assert!(ui.flat("Log in to nas.local", 1).contains("Type the whole path, from /."));
    assert!(ui.flat("Log in to nas.local", 2).contains("That's a public key"));
    let copy = t.app.session.path("ssh-key");
    let seen = t.seen.borrow();
    assert_eq!(seen.keys_checked.len(), 1);
    assert_eq!((&seen.keys_checked[0].0, seen.keys_checked[0].1, seen.keys_checked[0].2.as_slice()), (&copy, 0o600, KEY));
    let opened: Vec<&Ran> = seen.ran.iter().filter(|(l, _, _)| l.contains("rustic-bko")).collect();
    assert_eq!(opened.len(), 3, "refused, then config and snapshots with the key");
    assert!(!opened[0].1.iter().any(|(k, _)| k == "OPENDAL_KEY"));
    for (_, env, _) in &opened[1..] {
        assert!(env.contains(&("OPENDAL_KEY".to_string(), copy.display().to_string())), "{env:?}");
    }
    // Its bytes never in an argv or the environment.
    let body = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ";
    assert!(!seen.ran.iter().any(|(l, env, _)| l.contains(body) || env.iter().any(|(_, v)| v.contains(body))));
    drop(seen);
    assert_eq!(t.app.ssh_key_typed, key.display().to_string());
    drop(t.app);
    assert!(!copy.exists(), "wiped with the session");
    assert_eq!(fs::read(&key).unwrap(), KEY, "the user's own file untouched");
}

#[test]
fn a_key_with_a_passphrase_is_refused_and_its_copy_wiped() {
    let mut t = sftp_t(&["ssh-keygen"]);
    t.seen.borrow_mut().needs_key = true;
    t.seen.borrow_mut().key_has_passphrase = true;
    let key = t.base.0.join("id_rsa");
    fs::write(&key, KEY).unwrap();
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), Sec(PASSWORD.to_vec()), P, B(B_FIX), Reply::Text(key.display().to_string()), Back, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert!(ui.flat("Log in to nas.local", 1).contains("it has a passphrase"), "{}", ui.flat("Log in to nas.local", 1));
    assert!(t.app.ssh_key.is_none());
    assert!(!t.app.session.path("ssh-key").exists());
    assert_eq!(ui.titles().last().map(String::as_str), Some("The backup password"), "Back: the password screen, its password kept");
    assert!(t.app.password.is_some());
}

#[test]
fn a_key_unknown_to_rustic_is_asked_for_again() {
    // ssh-keyscan found nothing: no screen, rustic-bko's strict check
    // refuses, and Try again asks for the key again.
    let mut t = sftp_t(&["ssh-keyscan", "ssh-keygen"]);
    t.seen.borrow_mut().strict = true;
    let title = "Problem: the server's key couldn't be checked";
    let mut ui = Shots::new(script(&[&start(), &[Pick(0), P, Sec(PASSWORD.to_vec()), P, B(B_TRY), P, Reply::Quit]]));
    assert_eq!(t.app.run(&mut ui), Exit::Quit);
    ui.done();
    assert_eq!(ui.titles(), ["Which machine is this?", "The backup password", title, "The backup password"]);
    let p = ui.flat(title, 0);
    assert!(p.contains("This stick doesn't know nas.local's key") && p.contains("< Try again >"), "{p}");
    assert_eq!(ran(&t).iter().filter(|l| l.contains("ssh-keyscan")).count(), 2);
}
