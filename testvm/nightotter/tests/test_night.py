"""The night (nolib/night.py) against a farm that isn't there: the claim, the clock, what is published,
a restart, and what goes wrong.  No host, no claim, no message."""

import os
import signal
import unittest

import fake
from fake import COMMIT, Base, row

from nolib import night, pick


class Plain(Base):
    def test_a_whole_night_in_its_order(self):
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "boot", "test"])
        self.assertEqual(self.ops.published(), ["aa", "bsd1"])
        stores = [c[1].split()[0] for c in self.ops.calls if c[0] == "store"]
        self.assertEqual(stores, ["list", "publish", "publish", "relink-caches", "push"])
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
        self.ops.hook["test"] = lambda: setattr(self.ops, "refresh_rc", 2)
        self.assertEqual(self.run_night(), 1)
        self.assertEqual(self.ops.procs[-1].termed, 1)
        self.assertEqual([c for c in self.ops.calls if c[:2] == ("claim", "release")], [])
        self.assertIn("the farm claim was lost", self.report())

    def test_no_answer_from_chopin_changes_nothing(self):
        self.ops.hook["test"] = lambda: setattr(self.ops, "refresh_rc", 3)
        self.assertEqual(self.run_night(), 0)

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
        self.ops.held = {"aa"}
        self.run_night()
        self.assertEqual(self.ops.published(), ["bsd1"])
        self.assertEqual(self.doc()["publish"]["aa"], "no: on hold")

    def test_only_what_booted(self):
        self.ops.verdicts[("boot", "guest:aa")] = "FAIL"
        self.ops.verdicts[("boot", "guest:bsd1")] = "TO-CLASS"
        self.run_night()
        self.assertEqual(self.ops.published(), ["bsd1"])
        self.assertEqual(self.doc()["publish"]["aa"], "no: the boot check gave FAIL")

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
        self.ops.known = {"bsd1"}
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
        self.assertEqual(self.run_night(), 0)
        self.assertEqual(self.ops.phases(), ["update", "boot", "test", "test"])
        self.assertIn("t2 batch refused the test batch", self.report())
        self.assertIn("Not run: 3", self.report())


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
        self.assertIn("left its test batch unfinished", self.report("20270106"))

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
