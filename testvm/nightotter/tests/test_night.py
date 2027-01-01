"""The night (nolib/night.py) against a farm that isn't there: the claim, the clock, what is published,
a restart, and what goes wrong.  No host, no claim, no message."""

import os
import signal
import unittest
from unittest import mock

import fake
from fake import COMMIT, Base, row

from nolib import data, night, pick, report


class Plain(Base):
    def test_a_whole_night_in_its_order(self):
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "boot", "test"])
        self.assertEqual(self.ops.published(), ["aa", "bsd1"])
        stores = [c[1].split()[0] for c in self.ops.calls if c[0] == "store"]
        self.assertEqual(stores, ["publish", "publish", "relink-caches", "push"])
        self.assertFalse(self.ops.claimed)
        self.assertEqual(len(self.ops.sent), 1)
        d = self.doc()
        self.assertEqual((d["outcome"], d["claimed"], d["commit"]), ("done", False, COMMIT))
        upd = next(c for c in self.ops.calls if c[:2] == ("batch", "update"))[2]
        self.assertIn("--allow-update", upd)
        self.assertEqual(upd[upd.index("--stop-starts") + 1], "00:40")       # 01:00 less its longest job
        test = next(c for c in self.ops.calls if c[:2] == ("batch", "test"))[2]
        self.assertEqual((test[test.index("--stop-starts") + 1], test[test.index("--stop-at") + 1]), ("03:30", "04:30"))
        with open(test[0]) as f:
            text = f.read()
        self.assertIn("t2 SticTest2 aa id=stic", text)
        self.assertIn("t2 HoltTest2 aa bsd1 id=holt", text)
        self.assertNotIn("GuestTest2", text)                                # the boot check was it
        self.assertIn("--expect-generation g-aa", next(c for c in self.ops.calls if c[0] == "store" and "publish aa" in c[1])[1])

    def test_a_second_start_does_nothing(self):
        lk = night.Lock(self.root)
        self.assertTrue(lk.take())
        night.Night(self.ops, "20270105", "20270105").save()                # this night, as the first start left it
        self.assertEqual(self.run_night(), 0)
        self.assertIn("running already", self.out)
        self.assertEqual((self.ops.calls, self.ops.sent), ([], []))
        lk.close()
        self.run_night()
        n = len(self.ops.calls)
        self.ops.t = self.at("2027-01-06 02:00")
        self.assertEqual(self.run_night(), 0)                               # the night has ended
        self.assertEqual(len(self.ops.calls), n)

    def test_a_trial_that_still_runs_at_22(self):
        lk = night.Lock(self.root)
        self.assertTrue(lk.take())
        sleep, end = self.ops.sleep, self.at("2027-01-05 22:40")

        def until(s):
            sleep(s)
            if self.ops.t >= end and lk.fd is not None:
                lk.close()
                lk.fd = None
        self.ops.sleep = until
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.doc()["outcome"], "done")
        self.assertGreaterEqual(self.doc()["started"], end)

    def test_a_trial_that_runs_too_long(self):
        lk = night.Lock(self.root)
        self.assertTrue(lk.take())
        self.addCleanup(lk.close)
        self.assertEqual(self.run_night(), 0)
        self.assertEqual((self.ops.calls, len(self.ops.sent)), ([], 1))
        self.assertIn("was still going at 01:00", self.report())

    def test_a_signal_while_it_publishes(self):
        store = self.ops.store

        def s(args, timeout, tick):
            if args.startswith("publish"):
                os.kill(os.getpid(), signal.SIGTERM)
            return store(args, timeout, tick)
        self.ops.store = s
        self.assertEqual(self.run_night(), 1)
        self.assertEqual((self.ops.phases(), self.ops.claimed), (["update", "boot"], False))

    def test_a_try_comes_first_where_it_is_due(self):
        self.ops.guests[0].can_update = "try"
        self.run_night()
        self.assertEqual(self.ops.phases(), ["try", "update", "boot", "test"])
        self.ops.calls.clear()

    def test_a_failed_try_means_no_update_but_the_tests(self):
        self.ops.guests[0].can_update = "try"
        self.ops.can = {"bsd1"}
        self.ops.verdicts[("try", "guest:aa")] = "FAIL"
        self.run_night()
        self.assertEqual(self.ops.published(), ["bsd1"])
        self.assertEqual(self.doc()["not_updated"]["aa"], "its try gave no PASS")
        test = next(c for c in self.ops.calls if c[:2] == ("batch", "test"))[2]
        with open(test[0]) as f:
            self.assertIn("t2 HoltTest2 aa bsd1", f.read())

    def test_the_time_goes_to_the_tests_before_the_updates(self):
        self.ops.t = self.at("2027-01-06 00:45")
        self.run_night()
        self.assertEqual(self.ops.phases(), ["test"])
        self.assertIn("couldn't end by 01:00", self.doc()["not_updated"]["aa"])

    def test_trial_evening(self):
        self.ops.t = self.at("2027-01-05 20:10")
        self.assertEqual(self.run_night("--guests", "1"), 0)
        d = self.doc("20270105-trial2010")
        self.assertEqual(([g["guest"] for g in d["choice"]["guests"]], d["outcome"]), (["aa"], "done"))
        self.assertIn("only run from 00:30", d["push"])
        self.assertIsNone(self.doc())                                       # the night itself is still to come
        self.ops.t = self.at("2027-01-05 23:00")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.doc()["outcome"], "done")

    def test_dry_run_starts_nothing(self):
        self.assertEqual(self.run_night("--dry-run"), 0)
        self.assertEqual((self.ops.calls, self.ops.sent, os.listdir(self.root)), ([], [], []))
        self.assertIn("--- update.batch", self.out)
        self.ops.stamp["chopin"] = "1234567"
        self.assertEqual(self.run_night("--dry-run"), 0)
        self.assertIn("would be skipped now: the hosts have different versions", self.out)


class Claim(Base):
    """Every session of this machine has the same label: "ours" is the claim that this night's own take got."""

    def left_alone(self, purpose):
        self.assertEqual((self.ops.standing or {}).get("purpose"), purpose)

    def test_after_a_kill_another_sessions_claim_is_left_alone(self):
        nt = night.Night(self.ops, "20270105", "20270105")
        nt.doc.update(claimed=True, claim_started="2027-01-05T21:00:00Z")   # as a kill left it
        nt.save()
        self.ops.steal()
        self.ops.t = self.at("2027-01-06 08:00")
        self.assertEqual(self.run_night(), 0)                               # only its report
        self.left_alone("OtterGrind1")
        self.assertIn("was left alone", self.report())
        self.assertFalse(self.doc()["claimed"])

    def test_nor_taken_when_the_killed_night_goes_on(self):
        nt = night.Night(self.ops, "20270105", "20270105")
        nt.doc.update(claimed=True, claim_started="2027-01-05T21:00:00Z")
        nt.save()
        self.ops.steal()
        before = dict(self.ops.standing)
        self.assertEqual(self.run_night(), 1)
        self.assertEqual((self.ops.standing, self.ops.phases()), (before, []))
        self.assertEqual([c[1] for c in self.ops.calls if c[0] == "claim"], ["take"] * 4)    # no refresh, no release

    def test_a_night_from_before_the_start_was_kept(self):
        nt = night.Night(self.ops, "20270105", "20270105")
        nt.doc["claimed"] = True
        self.ops.steal("NightOtter")                                        # the same purpose, another start
        nt.release()
        self.left_alone("NightOtter")

    def test_expired_and_taken_by_another_session(self):
        nt = night.Night(self.ops, "20270105", "20270105")
        self.assertIsNone(nt.take_once())
        self.ops.t += 4 * 3600
        for purpose in ("OtterGrind1", "NightOtter"):
            self.ops.steal(purpose)
            nt.doc.update(claimed=True)
            with self.assertRaisesRegex(night.Stopped, "the farm claim was lost"):
                nt.keep_claim()
            nt.release()
            self.left_alone(purpose)

    def test_no_answer_until_its_end_is_lost(self):
        self.ops.minutes["test"] = 200
        self.ops.hook["test"] = lambda: setattr(self.ops, "answers", False)
        self.assertEqual(self.run_night(), 1)
        self.assertEqual((self.ops.procs[-1].termed, self.doc()["claimed"]), (1, False))
        self.assertIn("the farm claim was lost: no answer", self.report())
        self.assertLess(self.ops.t, self.ops.standing["until"])             # nobody else could have it yet

    def test_a_take_whose_answer_was_lost(self):
        claim = self.ops.claim

        def lost(verb, started=None):
            r = claim(verb, started)
            return (3, "no answer", None) if verb == "take" else r
        self.ops.claim = lost
        self.assertEqual(self.run_night(), 0)
        self.assertFalse(self.ops.claimed)
        self.assertEqual([c[1] for c in self.ops.calls if c[0] == "claim"][:3], ["take", "show", "refresh"])

    def test_held_then_free_at_midnight(self):
        free = self.at("2027-01-05 23:30")
        self.ops.claim_free = lambda: self.ops.t >= free
        self.assertEqual(self.run_night(), 0)
        self.assertEqual([c[2] for c in self.ops.calls if c[:2] == ("claim", "take")], ["22:00", "23:00", "00:00"])

    def test_held_all_night(self):
        self.ops.claim_free = lambda: False
        self.assertEqual(self.run_night(), 1)
        self.assertEqual([c[2] for c in self.ops.calls if c[:2] == ("claim", "take")], ["22:00", "23:00", "00:00", "01:00"])
        self.assertNotIn(("claim", "release", "01:00"), self.ops.calls)     # never a claim it didn't get
        self.assertEqual(self.ops.phases(), [])
        self.assertIn("skipped: the farm claim wasn't free", self.report())
        self.assertEqual(len(self.ops.sent), 1)

    def test_another_sessions_run_is_waited_for_with_the_claim_given_back(self):
        self.ops.blocks = ["run t2h-x is unfinished"]
        self.assertEqual(self.run_night(), 1)
        self.assertFalse(self.ops.claimed)
        self.assertEqual(self.ops.phases(), [])
        self.assertIn("t2h-x is unfinished", self.report())

    def test_refreshed_while_it_runs(self):
        self.run_night()
        self.assertGreaterEqual(len([c for c in self.ops.calls if c[:2] == ("claim", "refresh")]), 3)

    def test_lost_stops_the_batch_and_releases_nothing(self):
        self.ops.minutes["test"] = 90
        self.ops.hook["test"] = self.ops.steal
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.ops.procs[-1].termed, 1)
        self.assertEqual([c for c in self.ops.calls if c[:2] == ("claim", "release")], [])
        self.left_alone("OtterGrind1")
        self.assertIn("the farm claim was lost", self.report())

    def test_no_answer_from_chopin_changes_nothing(self):
        self.ops.hook["test"] = lambda: setattr(self.ops, "answers", False)
        self.assertEqual(self.run_night(), 0)
        self.assertIn("wasn't released (no answer): it ends by itself", self.report())

    def test_released_after_a_failure(self):
        def boom(hosts, say):
            raise RuntimeError("no such thing")
        self.ops.world = boom
        self.assertEqual(self.run_night(), 1)
        self.assertFalse(self.ops.claimed)
        self.assertIn("RuntimeError: no such thing", self.report())
        self.assertEqual(len(self.ops.sent), 1)

    def test_a_signal(self):
        self.ops.hook["test"] = lambda: os.kill(os.getpid(), signal.SIGTERM)
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.ops.procs[-1].termed, 1)
        self.assertFalse(self.ops.claimed)
        self.assertIn("stopped by SIGTERM", self.report())
        self.assertEqual(len(self.ops.sent), 1)


class Version(Base):
    def skipped(self, text):
        self.assertEqual(self.run_night(), 1)
        self.assertIn(text, self.report())
        self.assertEqual((self.ops.phases(), len(self.ops.sent)), ([], 1))
        self.assertFalse(self.ops.claimed)

    def test_hosts_differ(self):
        self.ops.stamp["cinqcent"] = "1234567"
        self.skipped("the hosts have different versions: chopin ccccccc, cinqcent 1234567")

    def test_not_in_main(self):
        self.ops.in_main = False
        self.skipped("isn't part of origin/main")

    def test_from_before_nightotter(self):
        self.ops.has_nightotter = False
        self.skipped("from before NightOtter")

    def test_synced_while_it_waited(self):
        free = self.at("2027-01-05 22:30")

        def claim_free():
            if self.ops.t < free:
                return False
            self.ops.stamp = {"chopin": None, "cinqcent": COMMIT[:7]}
            return True
        self.ops.claim_free = claim_free
        self.skipped("changed while the night waited")

    def test_a_host_that_is_off_is_left_out(self):
        self.ops.stamp["cinqcent"] = None
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.doc()["hosts"], ["chopin"])

    def test_another_commit_only_from_its_own_worktree(self):
        self.ops.head = fake.OLD
        self.skipped("start it from")


class Publish(Base):
    def test_a_held_guest_is_never_published(self):
        self.ops.hook["boot"] = lambda: self.ops.held.add("aa")              # held after it was merged
        self.run_night()
        self.assertEqual(self.ops.published(), ["bsd1"])
        self.assertEqual(self.doc()["publish"]["aa"], "no: on hold")
        self.assertNotIn(" aa", self.batch_text("test"))
        self.assertIn("on hold since the night began, so not tested: aa", self.report())

    def test_a_hold_that_the_hosts_dont_have_yet(self):
        self.ops.held_main = {"aa"}                                         # on origin/main only
        self.assertEqual(self.run_night(), 0)
        self.assertEqual([g["guest"] for g in self.doc()["choice"]["guests"]], ["bsd1"])
        for ph in ("update", "boot", "test"):
            self.assertNotIn(" aa", self.batch_text(ph))
        self.assertEqual(self.ops.published(), ["bsd1"])

    def test_held_between_the_choice_and_the_update(self):
        self.ops.guests[1].can_update = "try"
        self.ops.hook["try"] = lambda: self.ops.held_main.add("aa")
        self.run_night()
        self.assertNotIn(" aa", self.batch_text("update"))
        self.assertEqual(self.doc()["not_updated"]["aa"], "held")

    def test_no_night_when_the_holds_cant_be_read(self):
        self.ops.holds_ok = False
        self.assertEqual(self.run_night(), 1)
        self.assertEqual((self.ops.phases(), self.ops.claimed), ([], False))
        self.assertIn("skipped: testvm/test2/holds.json of origin/main can't be read", self.report())

    def test_a_latest_that_would_stay_means_no_update_but_the_tests(self):
        self.ops.versions["aa"] = [self.ops.version("i0b771a47085713d1")]
        self.assertEqual(self.run_night(), 0)
        self.assertNotIn(" aa", self.batch_text("update"))
        self.assertIn("t2 HoltTest2 aa bsd1", self.batch_text("test"))
        self.assertIn("t2 GuestTest2 aa", self.batch_text("test"))
        self.assertIn("Not updated: 1 (aa: the store would keep its old version as the latest: you decide (--set-latest))", self.report())

    def test_an_exit_0_that_leaves_latest_where_it_was(self):
        store = self.ops.store

        def s(args, timeout, tick):                                         # (the list that was read first is old by now)
            if args.startswith("publish aa"):
                self.ops.versions["aa"] = [self.ops.version("i0b771a47085713d1")]
            return store(args, timeout, tick)
        self.ops.store = s
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.published(), ["aa", "bsd1"])
        self.assertEqual(self.doc()["publish"]["aa"], "no: the store has it, but latest stays i0b771a47085713d1")
        self.assertIn("relink-caches bsd1", [c[1] for c in self.ops.calls if c[0] == "store"])
        self.assertIn("Published: 1;", self.report())
        self.assertFalse([c for c in self.ops.calls if c[0] == "store" and "set-latest" in c[1]])

    def test_a_lost_answer_is_looked_up_in_the_store(self):
        self.ops.publish_rc.update(aa=255, bsd1=255)
        self.ops.lands["aa"] = True
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.doc()["publish"], {"aa": "yes", "bsd1": "no: exit 255: said"})
        self.assertIn("relink-caches aa", [c[1] for c in self.ops.calls if c[0] == "store"])

    def test_the_stores_list_is_lost_after_a_publish(self):
        self.ops.publish_rc["aa"] = 255
        store = self.ops.store

        def s(args, timeout, tick):
            if args.startswith("publish"):
                self.ops.store_ok = False
            return store(args, timeout, tick)
        self.ops.store = s
        self.assertEqual(self.run_night(), 0)
        self.assertIn("can't tell: the store's list can't be read after it (exit 255)", self.doc()["publish"]["aa"])
        self.assertIn("Merged, not published, from earlier nights: can't tell", self.report())

    def test_a_stop_while_it_publishes(self):
        for lands in (True, False):
            with self.subTest(lands=lands):
                self.setUp()
                store = self.ops.store

                def s(args, timeout, tick, store=store):
                    if args.startswith("publish"):
                        os.kill(os.getpid(), signal.SIGTERM)
                    return store(args, timeout, tick)
                self.ops.store, self.ops.down = s, True
                self.ops.lands["aa"] = lands
                self.assertEqual(self.run_night(), 1)
                self.assertEqual(self.doc()["publish"], {"aa": "yes"} if lands else {})
                self.ops.store, self.ops.down, self.ops.lands = store, False, {}
                self.ops.calls.clear()
                self.assertEqual(self.run_night(), 0)                       # it goes on with the rest
                self.assertEqual(self.ops.published(), ["bsd1"] if lands else ["aa", "bsd1"])
                self.assertEqual(self.doc()["publish"], {"aa": "yes", "bsd1": "yes"})

    def test_publishing_has_an_end(self):
        for seconds, why in ((2400, "no: no time: publishing ends at 02:15"), (1500, "no: no time: publishing ends at 02:15"), (600, "yes")):
            with self.subTest(seconds=seconds):
                self.setUp()
                self.ops.minutes["boot"], self.ops.publish_s = 180, seconds     # publishing starts at 01:30
                self.assertEqual(self.run_night(), 0)
                self.assertEqual(self.doc()["publish"], {"aa": "yes", "bsd1": why})
                test = next(c for c in self.ops.calls if c[:2] == ("batch", "test"))
                self.assertLessEqual(test[3], "02:20")

    def test_relinking_has_an_end(self):
        self.ops.minutes["boot"] = 219                                      # 22:30 and 3 h 39: 02:09
        self.ops.publish_s = 200
        store, limits = self.ops.store, {}

        def s(args, timeout, tick):
            limits[args.split()[0]] = timeout
            return store(args, timeout, tick)
        self.ops.store = s
        self.assertEqual(self.run_night(), 0)
        self.assertLessEqual(limits["relink-caches"], 36 * 60)
        self.ops.t = self.at("2027-01-06 02:42")
        nt = night.Night(self.ops, "x", "20270105")
        nt.doc["publish"] = {"aa": "yes"}
        nt.step_publish()
        self.assertIn("no time to link the caches", nt.doc["notes"][0])

    def test_only_what_booted(self):
        self.ops.verdicts[("boot", "guest:aa")] = "FAIL"
        self.ops.verdicts[("boot", "guest:bsd1")] = "TO-CLASS"
        self.run_night()
        self.assertEqual(self.ops.published(), [])
        self.assertEqual(self.doc()["publish"], {"aa": "no: the boot check gave FAIL",
                                                 "bsd1": "no: its boot check waits for you to accept log lines"})

    def test_the_users_setting_for_log_lines(self):
        self.ops.verdicts[("boot", "guest:bsd1")] = "TO-CLASS"
        with mock.patch.object(night, "PUBLISH_TO_CLASS", True):
            self.run_night()
        self.assertEqual(self.ops.published(), ["aa", "bsd1"])

    def test_merged_and_then_stopped_is_named_until_it_is_published(self):
        self.ops.hook["boot"] = lambda: os.kill(os.getpid(), signal.SIGTERM)
        self.assertEqual(self.run_night(), 1)
        self.assertIn("Guests updated: 2 (aa, bsd1)", self.report())
        self.assertIn("Not published: 2 (aa, bsd1: the night ended before it)", self.report())
        self.ops.can = {"bsd1"}                                             # t2's 7 days: aa isn't due again
        for date in ("20270106", "20270107"):
            self.ops.t = self.at(f"2027-01-{date[6:]} 22:00")
            self.assertEqual(self.run_night(), 0)
            self.assertIn("Merged on an earlier night, still not published: 1 (aa 2027-01-05)", self.report(date))
        self.ops.versions["aa"].append(self.ops.version(data.version_of("g-aa")))
        self.ops.versions["aa"][0]["latest"] = False
        self.ops.t = self.at("2027-01-08 22:00")
        self.run_night()
        self.assertNotIn("still not published", self.report("20270108"))

    def test_merged_by_a_night_that_collect_ended(self):
        self.ops.cut["update"] = self.at("2027-01-05 22:20")
        self.ops.hook["update"] = lambda: os.kill(os.getpid(), signal.SIGTERM)
        self.assertEqual(self.run_night(), 1)
        self.assertIn("Guests updated: 0", self.report())
        import contextlib
        import io
        with contextlib.redirect_stdout(io.StringIO()):
            night.cmd_collect([], self.ops)
        self.assertIn("Guests updated: 2 (aa, bsd1)", self.report())       # (the jobs on Chopin had ended by themselves)
        self.assertIn("Not published: 2 (aa, bsd1: the night ended before it)", self.report())

    def test_not_without_a_boot_check(self):
        self.ops.verdicts[("boot", "guest:aa")] = "NOT-RUN"
        self.run_night()
        self.assertEqual(self.doc()["publish"]["aa"], "no: the boot check did not run")

    def test_only_what_was_merged_tonight(self):
        self.ops.verdicts[("update", "guest:aa")] = "FAIL"
        self.run_night()
        self.assertEqual(self.ops.published(), ["bsd1"])
        self.assertEqual(self.doc()["not_updated"]["aa"], "it broke")

    def test_a_guest_new_to_the_store(self):
        del self.ops.versions["aa"]
        self.run_night()
        self.assertEqual(self.ops.published(), ["bsd1"])

    def test_store_full_stops_publishing(self):
        self.ops.publish_rc["aa"] = 4
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.published(), ["aa"])
        self.assertEqual(self.doc()["publish"]["bsd1"], "no: the store has no room")
        self.assertEqual(self.ops.phases()[-1], "test")                     # the tests run all the same
        self.assertIn("the store has no room", self.report())

    def test_a_busy_guest_stops_only_itself(self):
        self.ops.publish_rc["aa"] = 3
        self.run_night()
        self.assertEqual(self.ops.published(), ["aa", "bsd1"])


class Stop(Base):
    def test_the_rest_is_collected_and_nothing_starts(self):
        self.ops.cut["test"] = self.at("2027-01-06 04:33")
        self.assertEqual(self.run_night(), 0)
        last = [c for c in self.ops.calls if c[0] == "batch"][-1][2]
        self.assertEqual(last, ["resume", "NightOtter-20270105-test", "--stop-starts", "now", "--stop-at", "05:30"])

    def test_a_refused_batch_is_tried_once_more(self):
        self.ops.batch_rc["test"] = 2
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.ops.phases(), ["update", "boot", "test", "test"])
        self.assertEqual(self.doc()["outcome"], "refused")
        self.assertIn("t2 batch refused the test batch", self.report())
        self.assertIn("but t2 refused tests: all tests: ", self.report())
        self.assertIn("Not run: 3", self.report())
        self.assertIn("but t2 refused tests", self.ops.sent[0])

    def test_a_host_that_a_refusal_names_is_left_out(self):
        self.ops.bad_hosts = {"cinqcent": "Tctl 93.0 C (>= 90)"}
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "update2", "boot", "test", "test2"])
        self.assertIn("set hosts chopin\n", self.batch_text("test2"))
        self.assertIn("t2 HoltTest2 aa bsd1 id=holt", self.batch_text("test2"))
        self.assertIn("--allow-update", self.batch_args("update2")[0])
        self.assertEqual(self.ops.published(), ["aa", "bsd1"])
        r = self.report()
        self.assertIn("test: without cinqcent, which t2 refused: holt: preflight refuses: cinqcent: Tctl 93.0 C", r)
        self.assertIn("Passed: 5 of 5 tests", r)

    def test_chopin_is_never_left_out_of_an_update(self):
        self.ops.bad_hosts = {"chopin": "/bkoscratch has 70 GB free (< 80)"}
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "update2", "test", "test2"])
        self.assertIn("set hosts chopin,cinqcent\n", self.batch_text("update2"))
        self.assertIn("set hosts cinqcent\n", self.batch_text("test2"))
        self.assertIn("the update didn't run: preflight refuses: chopin: /bkoscratch has 70 GB free", self.doc()["not_updated"]["aa"])

    def test_only_the_refused_entry_goes_again(self):
        self.ops.refuse = {("test", "holt"): ["another HoltTest2 run holds its lock"]}
        self.assertEqual(self.run_night(), 0)
        self.assertNotIn("SticTest2", self.batch_text("test2"))
        self.assertIn("set hosts chopin,cinqcent\n", self.batch_text("test2"))
        self.assertIn("Passed: 5 of 5 tests", self.report())

    def test_refused_twice_is_no_done(self):
        self.ops.refuse = {("test", "holt"): ["no such bko-holt", "no such bko-holt"]}
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.doc()["outcome"], "refused")
        head = self.report().splitlines()[0]
        self.assertIn("but t2 refused tests: HoltTest2: no such bko-holt", head)
        self.assertIn(head, self.ops.sent[0])
        self.assertIn("Passed: 3 of 5 tests", self.report())
        self.assertIn("Not run: 2 (holt:aa, holt:bsd1)", self.report())
        self.assertEqual(self.run_night(), 0)                               # it doesn't start again
        self.assertEqual(len(self.ops.sent), 1)


class Restart(Base):
    def cut_off(self, phase="test"):
        """A night that this machine's end cut off in PHASE, as its files say."""
        self.ops.down = True
        self.ops.hook[phase] = lambda: os.kill(os.getpid(), signal.SIGTERM)
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.ops.sent, [])                                 # no message: it goes on
        self.ops.down = False
        self.ops.calls.clear()

    def test_it_goes_on_where_it_was(self):
        self.cut_off()
        self.ops.t += 600
        self.assertEqual(self.run_night(), 0)
        self.assertEqual([c[2] for c in self.ops.calls if c[0] == "batch"], [["resume", "NightOtter-20270105-test"]])
        self.assertEqual(self.ops.published(), [])                          # done before
        self.assertEqual((self.doc()["outcome"], len(self.ops.sent)), ("done", 1))

    def test_stopped_by_hand_is_final(self):
        self.ops.hook["test"] = lambda: os.kill(os.getpid(), signal.SIGTERM)
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.doc()["outcome"], "stopped")
        self.assertIn("stopped by hand at", self.report())
        self.ops.calls.clear()
        for when in ("2027-01-06 01:00", "2027-01-06 03:00", "2027-01-06 08:00"):
            self.ops.t = max(self.ops.t, self.at(when))
            self.assertEqual(self.run_night(), 0)
        self.assertEqual((self.ops.calls, len(self.ops.sent)), ([], 1))

    def test_any_other_end_is_final_too(self):
        self.ops.minutes["test"] = 90
        self.ops.hook["test"] = self.ops.steal
        self.run_night()
        self.assertEqual(self.doc()["outcome"], "cut off")
        self.ops.calls.clear()
        self.ops.standing = None
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.calls, [])

    def test_killed_at_any_step_it_goes_on(self):
        """The kill that ends a user's services 2 minutes into a shutdown: night.json as it was at that moment."""
        for phase in ("update", "boot", "publish", "test"):
            with self.subTest(phase=phase):
                self.setUp()
                path, kept = os.path.join(self.root, "nights", "20270105", "night.json"), {}

                def snap(kept=kept, path=path):
                    with open(path) as f:
                        kept.update(text=f.read(), states=dict(self.ops.states), t=self.ops.t, rows=list(self.ops.rows),
                                    standing=dict(self.ops.standing), sums={k: list(v) for k, v in self.ops.sums.items()})
                if phase == "publish":
                    store = self.ops.store

                    def s(args, timeout, tick, store=store, snap=snap, kept=kept):
                        if not kept:
                            snap()
                        return store(args, timeout, tick)
                    self.ops.store = s
                else:
                    self.ops.hook[phase] = snap
                self.run_night()
                with open(path, "w") as f:
                    f.write(kept["text"])
                for k in ("states", "rows", "standing", "sums"):
                    setattr(self.ops, k, kept[k])
                self.ops.t, self.ops.sent = kept["t"] + 420, []             # a restart, and the timer's 5 minutes
                self.ops.versions = {g: [self.ops.version("g0")] for g in self.ops.versions}
                self.ops.calls.clear()
                self.assertEqual(self.run_night(), 0)
                self.assertEqual((self.doc()["outcome"], self.ops.standing, len(self.ops.sent)), ("done", None, 1))
                self.assertEqual(self.ops.phases()[0], {"publish": "test"}.get(phase, phase))
                self.assertEqual(self.ops.published(), [] if phase == "test" else ["aa", "bsd1"])

    def test_a_shutdown_takes_less_than_its_two_minutes(self):
        self.ops.down = True
        at = []

        def stop():
            self.ops.procs[-1].deaf = True
            at.append(self.ops.t)
            os.kill(os.getpid(), signal.SIGTERM)
        self.ops.hook["test"] = stop
        self.assertEqual(self.run_night(), 1)
        self.assertLess(self.ops.t - at[0], 100)
        self.assertTrue(self.doc()["goes_on"])
        self.assertFalse(self.ops.claimed)

    def test_in_the_morning_only_its_report(self):
        self.cut_off()
        self.ops.t = self.at("2027-01-06 08:00")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), [])
        self.assertIn("its time was over", self.report())
        self.assertEqual(len(self.ops.sent), 1)
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(len(self.ops.sent), 1)                             # told once

    def test_the_next_night_collects_it(self):
        self.cut_off()
        self.ops.t = self.at("2027-01-06 22:00")
        self.assertEqual(self.run_night(), 0)
        first = next(c for c in self.ops.calls if c[0] == "batch")[2]
        self.assertEqual(first[:4], ["resume", "NightOtter-20270105-test", "--stop-starts", "now"])
        self.assertEqual(first[5], f"@{int(self.at('2027-01-06 22:30'))}")      # one moment, not a clock time
        self.assertIn("left its test batch unfinished", self.report("20270106"))

    def test_a_run_that_cant_be_collected_blocks_one_night_at_most(self):
        self.cut_off()
        bid = "NightOtter-20270105-test"
        self.ops.stuck, self.ops.waits = {bid}, [f"run-{bid}"]
        self.ops.t = self.at("2027-01-06 22:00")
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.doc("20270106")["outcome"], "blocked")
        self.assertEqual(self.ops.phases(), ["test"])                       # the collect, and nothing of its own
        self.assertIn(f"blocked by run run-{bid}", self.report("20270106").splitlines()[0])
        self.assertIn(f"blocked by run run-{bid}", self.ops.sent[-1])
        self.assertFalse(self.ops.claimed)
        self.ops.calls.clear()
        self.ops.t = self.at("2027-01-07 22:00")                            # t2 still waits for it: not touched again
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.ops.phases(), [])
        self.ops.waits = []                                                 # 12 hours after the last change
        self.ops.t = self.at("2027-01-08 22:00")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "boot", "test"])

    def test_collect_by_hand(self):
        self.cut_off()
        import contextlib
        import io
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(night.cmd_collect([], self.ops), 0)
        self.assertEqual([c[2][2:4] for c in self.ops.calls if c[0] == "batch"], [["--stop-starts", "now"]])
        self.assertFalse(self.ops.claimed)

    def test_a_missed_night_is_said(self):
        self.run_night()
        self.ops.t = self.at("2027-01-07 09:00")                            # the night of the 6th never was
        self.assertEqual(self.run_night(), 0)
        self.assertIn("it never started", self.report("20270106"))
        self.assertEqual(len(self.ops.sent), 2)

    def test_a_missed_night_is_said_after_noon_too(self):
        self.run_night()
        self.ops.t = self.at("2027-01-07 15:00")
        self.assertEqual(self.run_night(), 0)
        self.assertIn("it never started", self.report("20270106"))
        self.ops.t = self.at("2027-01-07 17:00")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(len(self.ops.sent), 2)                             # told once

    def test_a_missed_night_is_said_by_the_next_one(self):
        self.run_night()
        self.ops.t = self.at("2027-01-07 22:00")
        self.assertEqual(self.run_night(), 0)
        self.assertIn("the night of 20270106 never started", self.report("20270107"))

    def test_cut_off_and_back_after_noon(self):
        self.cut_off()
        self.ops.t = self.at("2027-01-06 15:00")
        self.assertEqual(self.run_night(), 0)
        self.assertIn("its time was over", self.report())

    def test_a_start_by_day_does_nothing(self):
        self.ops.t = self.at("2027-01-05 15:00")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual((self.ops.calls, self.ops.sent), ([], []))


class Switches(Base):
    def switch(self, name):
        import contextlib
        import io
        with contextlib.redirect_stdout(io.StringIO()):
            night.COMMANDS[name]([], self.ops)

    def test_pause_and_resume(self):
        self.switch("pause")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.calls, [])
        self.assertIn("is paused", self.report())
        self.assertEqual(len(self.ops.sent), 1)
        self.switch("resume")
        self.ops.t = self.at("2027-01-06 22:00")
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "boot", "test"])

    def test_skip_is_for_one_night(self):
        self.switch("skip")
        self.run_night()
        self.assertEqual((self.ops.calls, len(self.ops.sent)), ([], 1))
        self.assertIn("you asked to skip", self.report())
        self.ops.t = self.at("2027-01-06 22:00")
        self.run_night()
        self.assertEqual(self.ops.phases(), ["update", "boot", "test"])


class Clock(fake.Paris):
    def test_the_nights_when_summer_time_changes(self):
        import time
        f = lambda t: time.strftime("%Y-%m-%d %H:%M", time.localtime(t))   # noqa: E731
        for d, morning, h in (("20270327", "2027-03-28", 4.5), ("20271030", "2027-10-31", 6.5), ("20271231", "2028-01-01", 5.5)):
            self.assertEqual(f(night.clock(d, "03:30")), f"{morning} 03:30")
            self.assertEqual((night.clock(d, "03:30") - night.clock(d, "22:00")) / 3600, h)
            self.assertEqual(night.night_date(night.clock(d, "03:30")), d)
            self.assertEqual(night.night_date(night.clock(d, "22:00")), d)


class Lines(Base):
    def test_known_new_fixed_waiting(self):
        t = self.at("2027-01-01 12:00")
        self.ops.rows = [row("holt:aa", t, "FAIL", fails=["it broke"]), row("stic:aa", t), row("holt:bsd1", t, "FAIL")]
        self.ops.verdicts = {("test", "holt:aa"): "FAIL", ("test", "stic:aa"): "FAIL", ("boot", "guest:aa"): "TO-CLASS"}
        self.run_night()
        r = self.report()
        self.assertIn("New failures: 1\n  stic:aa: it broke", r)
        self.assertIn("Known failures, the same as before: 1 (holt:aa)", r)
        self.assertIn("fixed since their last run: holt:bsd1", r)
        self.assertIn("Waiting for you to accept log lines: 1 (guest:aa)", r)
        self.assertIn("Programs against their branches: restic-bko can't tell", r)
        self.assertIn("Rescue images against main (holt, rescue, stick): can't tell", r)

    def test_every_planned_test_is_in_one_group(self):
        vs = ("PASS", "FAIL", "FLAKY-FAIL", "TO-CLASS", "HARNESS", "LOST", "NOT-RUN", "SKIPPED", "BLOCKED", "INCOMPLETE", "REFUSED",
              "ERROR", "UNKNOWN", "INVALID", "SOMETHING-NEW", "", None)
        res = {f"holt:g{i:02}": {"cell": f"holt:g{i:02}", "verdict": v, "reason": ""} for i, v in enumerate(vs)}
        k = report.classify(res, {}, [*res, "stic:never"])
        k.pop("fixed")
        self.assertEqual(sum(len(x) for x in k.values()), len(vs) + 1)
        self.assertEqual([c for c, _ in k["trouble"]], ["holt:g04", "holt:g05", "holt:g13", "holt:g14", "holt:g15", "holt:g16"])

    def test_an_invalid_result(self):
        self.ops.verdicts[("test", "holt:aa")] = "INVALID"
        self.run_night()
        self.assertIn("The test system failed, not the guest: 1 (holt:aa): INVALID: it broke", self.report())
        self.assertIn("1 test system faults", self.ops.sent[0])

    def test_a_batch_that_was_cut_off(self):
        def cut():
            self.ops.rows.append(row("holt:aa", self.ops.t, "FAIL", "run-NightOtter-20270105-test"))
            os.kill(os.getpid(), signal.SIGTERM)
        self.ops.hook["test"] = cut
        self.run_night()
        self.assertIn("New failures: 1\n  holt:aa: it broke", self.report())
        self.assertIn("Not run: 2 (holt:bsd1, stic:aa)", self.report())

    def test_at_most_30_lines(self):
        self.ops.guests = [pick.Guest(f"g{i:02}", {f"holt:g{i:02}": 1}, None, "no", "no update") for i in range(40)]
        self.ops.verdicts = {("test", f"holt:g{i:02}"): "FAIL" for i in range(40)}
        self.ops.free["cinqcent"] = 100.0
        nt = night.Night(self.ops, "20270105", "20270105")
        nt.doc["notes"] = [f"note {i}" for i in range(20)]
        nt.save()
        self.run_night()
        lines = self.report().splitlines()
        self.assertLessEqual(len(lines), 30)
        self.assertIn("WARNING: less than 150 GB free on /bkoscratch: cinqcent 100 GB", self.report())
        self.assertIn("more notes", self.report())


if __name__ == "__main__":
    unittest.main()
