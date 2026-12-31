import contextlib
import io
import sys
import unittest
from datetime import UTC, datetime, timedelta
from email.message import Message
from pathlib import Path
from unittest import mock
from urllib.error import HTTPError

sys.path.insert(0, str(Path(__file__).parents[1]))
import issues


def milestone(number, state="open", closed_at=None, description="Built as in docs/superpowers/plans/a-plan.md."):
    return {
        "number": number,
        "title": f"Milestone {number}",
        "state": state,
        "closed_at": closed_at,
        "description": description,
    }


def unplanned(number):
    return milestone(number, description="What it will do.")


def early(found):
    return {**found, "milestone": unplanned(found["milestone"]["number"])}


def release(published_at, draft=False):
    return {"published_at": published_at, "draft": draft}


def issue(number, milestone_number=1, labels=(), state="open", milestone_state="open"):
    return {
        "number": number,
        "title": f"Issue {number}",
        "milestone": milestone(milestone_number, milestone_state) if milestone_number else None,
        "state": state,
        "body": None,
        "labels": [{"name": name} for name in (labels if "bug" in labels else [*labels, "enhancement"])],
        "user": {"login": "me"},
        "author_association": "OWNER",
    }


def closed(number, milestone_number=1, labels=()):
    return issue(number, milestone_number, labels, "closed")


def waiting(number, milestone_number=None, **more):
    return issue(number, milestone_number, ["triage"], **more)


def held_back(number, milestone_number=None, **more):
    return issue(number, milestone_number, ["waits for plan"], **more)


class Ready(unittest.TestCase):
    def ready(self, *found, blocked=(), taken=()):
        return [issue["number"] for issue in issues.ready_issues(found, lambda number: number in blocked, set(taken))]

    def test_every_issue_of_the_first_open_milestone(self):
        self.assertEqual(self.ready(issue(9), issue(3, 2), issue(7)), [7, 9])

    def test_bugs_come_first(self):
        self.assertEqual(self.ready(issue(3), issue(7), issue(9, labels=["bug"])), [9, 3, 7])

    def test_skips_what_is_blocked_unsorted_or_being_worked_on(self):
        found = [issue(1), waiting(2, 1), issue(3, None), issue(4), issue(5), held_back(6, 1)]
        self.assertEqual(self.ready(*found, blocked=[1], taken=[4]), [5])

    def test_never_starts_the_next_milestone_while_this_one_is_open(self):
        self.assertEqual(self.ready(issue(1), issue(2, 2), blocked=[1]), [])

    def test_what_the_review_of_a_milestone_found_is_not_lost_when_that_milestone_is_closed(self):
        self.assertEqual(self.ready(issue(1, milestone_state="closed"), issue(3, 2)), [1])

    def test_nothing_to_do(self):
        self.assertEqual(self.ready(), [])


class BetweenMilestones(unittest.TestCase):
    def test_a_finished_milestone_is_reviewed_before_the_next_one_starts(self):
        for found in ([], [issue(9, 2)], [issue(9, 2), waiting(5)]):
            self.assertIn(
                '"Milestone 1" is done', issues.between_milestones([closed(1), *found], [milestone(2), milestone(1)])
            )

    def test_an_empty_or_later_milestone_is_not_a_finished_one(self):
        self.assertNotIn("done", issues.between_milestones([], [milestone(1)]))
        self.assertIsNone(issues.between_milestones([issue(1), closed(3, 2)], [milestone(1), milestone(2)]))

    def test_what_waits_to_be_sorted_is_sorted_before_a_milestone_starts(self):
        dropped = closed(4, None, ["triage"])
        for found in ([], [issue(9, 2)]):
            self.assertIn(
                "sort #5, #6.", issues.between_milestones([waiting(6), waiting(5), dropped, *found], [milestone(2)])
            )

    def test_a_milestone_needs_its_plan_until_its_description_links_it(self):
        for description in (None, "What it will do."):
            waits = milestone(2, description=description)
            for found in ([], [issue(9, 2)], [closed(8, 2)], [closed(8, 2), issue(9, 2), held_back(10, 2)]):
                found = [{**each, "milestone": waits} for each in found]
                self.assertIn('plan "Milestone 2"', issues.between_milestones(found, [milestone(3), waits]))
                self.assertEqual(issues.finished([waits], found), [])
        self.assertIsNone(issues.between_milestones([issue(9, 2)], [milestone(2)]))
        self.assertIsNone(issues.between_milestones([], []))

    def test_a_milestone_whose_issues_are_not_filed_yet_is_not_finished(self):
        self.assertEqual(issues.finished([milestone(1)], [closed(9, 2)]), [])
        self.assertIn('plan "Milestone 1"', issues.between_milestones([closed(9, 2)], [milestone(1)]))

    def test_it_does_not_hold_up_a_milestone_that_is_under_way(self):
        self.assertIsNone(issues.between_milestones([waiting(5), waiting(6, 1), issue(9), closed(1)], [milestone(1)]))

    def test_a_later_milestones_issue_does_not_hide_that_the_next_milestone_has_no_plan(self):
        for later in map(early, (issue(9, 3), held_back(9, 3), closed(9, 3))):
            self.assertIn('plan "Milestone 2"', issues.between_milestones([later], [unplanned(2), unplanned(3)]))

    def test_once_a_milestone_is_planned_its_early_issues_have_to_be_sorted(self):
        self.assertIn("sort #9", issues.between_milestones([held_back(9, 3), issue(10, 3)], [milestone(3)]))
        self.assertIn("sort #9", issues.between_milestones([held_back(9, 3), closed(10, 3)], [milestone(3)]))

    def test_what_is_left_of_a_closed_milestone_comes_before_the_next_plan(self):
        for description in ("Built as in docs/superpowers/plans/a-plan.md.", None):
            left = {**issue(1), "milestone": milestone(1, "closed", description=description)}
            self.assertIsNone(issues.between_milestones([left], [unplanned(2)]))

    def test_an_unsorted_issue_of_a_closed_milestone_is_not_forgotten(self):
        left = waiting(9, 1, milestone_state="closed")
        left["milestone"]["description"] = "A milestone from before plans were linked."
        self.assertIn("sort #9", issues.between_milestones([left], [unplanned(2)]))


class Release(unittest.TestCase):
    first, second = milestone(1, "closed", "2026-01-01T00:00:00Z"), milestone(2, "closed", "2026-02-01T00:00:00Z")

    def test_the_newest_closed_milestone_waits_until_a_release_comes_after_it(self):
        for releases in ([], [release("2026-01-15T00:00:00Z")], [release(None, draft=True)]):
            self.assertEqual(issues.unreleased([self.second, self.first], releases), self.second)
        self.assertIsNone(
            issues.unreleased(
                [self.second, self.first], [release("2026-02-02T00:00:00Z"), release("2026-01-15T00:00:00Z")]
            )
        )
        self.assertIsNone(issues.unreleased([], []))

    def due(self, *found):
        return issues.between_milestones(found, [milestone(3)], self.second)

    def test_a_closed_milestone_is_released_before_the_next_one_is_planned(self):
        self.assertIn('release "Milestone 2"', self.due(closed(1, 2)))
        self.assertIn('release "Milestone 2"', self.due(closed(1, 2), issue(9, 3)))

    def test_it_is_released_only_after_what_its_review_found_is_sorted_and_fixed(self):
        self.assertIn("sort #5", self.due(closed(1, 2), waiting(5)))
        self.assertIn("sort #5", self.due(closed(1, 2), waiting(5), closed(8, 3), issue(9, 3)))
        self.assertIsNone(self.due(closed(1, 2), issue(5, 2, milestone_state="closed")))


class Stuck(unittest.TestCase):
    def find(self, decision, name="Claude's review"):
        return issues.stuck([{"context": name, "description": decision}] if decision else [])

    def test_a_blocked_or_unjudged_change(self):
        for decision in ("Blocked", "Couldn't be judged", "Claude is reviewing", None):
            self.assertIn("finish", self.find(decision), decision)

    def test_a_pass_that_never_merged(self):
        self.assertIn("never merged", self.find("Passed"))
        self.assertIn("finish", self.find("Passed", name="another check"), "another check's pass counts")

    def test_the_maintainer_is_not_an_agent(self):
        self.assertIsNone(self.find("Waits for the maintainer"))


class Main(unittest.TestCase):
    def say(self, pulls, found, milestones=(), tests=("success",), releases=(), limit=None):
        lists, said = {"pulls?state=open": pulls, "issues?state=all": found, "releases": list(releases)}, io.StringIO()
        for state in ("open", "closed"):
            lists[f"milestones?state={state}"] = [each for each in milestones if each["state"] == state]
        runs = [{"conclusion": conclusion, "html_url": f"run {number}"} for number, conclusion in enumerate(tests)]
        answers = {
            "repos/me/app/actions/workflows/ci.yml/runs?branch=main&event=push&status=completed": {
                "workflow_runs": runs
            },
            "repos/me/app": {"default_branch": "main"},
            "repos/me/app/commits/abc/status": {"statuses": []},
            "repos/me/app/interaction-limits": limit,
        }
        with (
            mock.patch.object(issues.github, "get", answers.get),
            mock.patch.object(issues.github, "pages", lambda path: lists.get(path.removeprefix("repos/me/app/"), [])),
            mock.patch.dict("os.environ", REPOSITORY="me/app"),
            contextlib.redirect_stdout(said),
        ):
            issues.main()
        return said.getvalue()

    def test_it_does_not_offer_the_next_milestone_while_the_last_one_waits_for_its_review(self):
        self.assertRegex(
            self.say([], [closed(1), issue(7, 2)], [milestone(1), milestone(2)]), r"^First: .*Review the whole app.*\n$"
        )

    def test_it_does_not_offer_the_next_milestone_before_the_last_one_is_released(self):
        milestones = [Release.second, milestone(3)]
        self.assertRegex(self.say([], [closed(1, 2), issue(7, 3)], milestones), r'^First: release "Milestone 2".*\n$')
        self.assertEqual(
            self.say([], [closed(1, 2), issue(7, 3)], milestones, releases=[release("2026-02-02T00:00:00Z")]),
            "Ready:\n#7, Issue 7\n",
        )

    def test_a_bug_is_offered_even_while_something_else_comes_first(self):
        bug = issue(8, 3, ["bug"])
        self.assertRegex(
            self.say([], [closed(1, 2), issue(7, 3), bug], [Release.second, milestone(3)]),
            r'^First: release "Milestone 2".*\nReady:\n#8, Issue 8\n$',
        )

    def test_what_does_not_wait_for_the_plan_is_offered_before_it(self):
        found = [early(issue(7)), early(held_back(8, 1)), early(closed(6))]
        self.assertRegex(self.say([], found, [unplanned(1)]), r'^First: plan "Milestone 1".*\nReady:\n#7, Issue 7\n$')

    def test_a_failure_on_main_comes_first_even_after_a_pass_that_tried_other_random_numbers(self):
        said = self.say([], [issue(7)], tests=["success", "cancelled", "failure", "timed_out"])
        self.assertRegex(said, r"^First: .*run 2\nFirst: .*run 3\nReady:\n#7, Issue 7\n$")

    def test_a_failure_on_main_is_dealt_with_once_an_issue_links_it(self):
        links = {**closed(6), "body": "Found by [this](run 0)."}
        self.assertEqual(self.say([], [issue(7), links], tests=["failure"]), "Ready:\n#7, Issue 7\n")
        stranger = {**links, "user": {"login": "stranger"}, "author_association": "NONE"}
        self.assertIn("run 0", self.say([], [issue(7), stranger], tests=["failure"]))

    def test_it_lists_what_is_ready(self):
        self.assertEqual(self.say([], [issue(7), issue(8), closed(6)]), "Ready:\n#7, Issue 7\n#8, Issue 8\n")

    def test_an_issue_without_a_milestone_is_named_beside_whatever_comes_first(self):
        unsorted = [waiting(5), issue(4, None)]
        under_way = [closed(6), issue(7)]
        self.assertRegex(
            self.say([], [*unsorted, *under_way], [milestone(1)]),
            r"^Ready:\n#7, Issue 7\nNot sorted yet.*\n#4, Issue 4\n#5, Issue 5\n$",
        )
        self.assertRegex(
            self.say([], [*unsorted, closed(6)], [milestone(1)]),
            r"^First: .*Review the whole app.*\nNot sorted yet.*\n#4, Issue 4\n#5, Issue 5\n$",
        )

    def test_what_is_closed_sorted_or_waits_for_a_plan_does_not_wait_to_be_sorted(self):
        found = [closed(4, None), early(held_back(5, 2)), closed(6), issue(7)]
        self.assertEqual(self.say([], found, [milestone(1), unplanned(2)]), "Ready:\n#7, Issue 7\n")

    def test_a_bug_filed_with_a_milestone_that_has_no_plan_yet_waits_to_be_sorted_and_not_for_the_plan(self):
        filed = early(issue(5, 1, ["bug", "triage"]))
        self.assertRegex(
            self.say([], [filed, early(issue(7)), early(closed(6))], [unplanned(1)]),
            r"Not sorted yet.*\n#5, Issue 5\n$",
        )

    def test_an_issue_waits_to_be_sorted_without_a_kind_or_while_it_waits_for_a_plan_that_exists(self):
        without_a_kind = {**issue(4), "labels": [{"name": "documentation"}]}
        before_plans_were_linked = held_back(9, 3, milestone_state="closed")
        before_plans_were_linked["milestone"]["description"] = None
        found = [closed(6), issue(7), without_a_kind, held_back(5, 1), before_plans_were_linked]
        self.assertRegex(
            self.say([], found, [milestone(1)]), r"Not sorted yet.*\n#4, Issue 4\n#5, Issue 5\n#9, Issue 9\n$"
        )

    def test_only_the_milestone_under_way_is_ready_while_the_next_ones_issues_are_there(self):
        self.assertEqual(
            self.say([], [closed(6), issue(7), issue(8, 2), issue(9, 3)], [milestone(1), milestone(2), milestone(3)]),
            "Ready:\n#7, Issue 7\n",
        )

    def test_an_issue_whose_pull_request_is_open_is_being_worked_on(self):
        pull = {
            "number": 4,
            "title": "",
            "body": "Part of #7",
            "updated_at": datetime.now(UTC).isoformat(),
            "head": {"sha": "abc", "repo": {"full_name": "me/app"}},
        }
        self.assertEqual(self.say([pull], [issue(7), issue(8)]), "Ready:\n#8, Issue 8\n")
        self.assertEqual(
            self.say([{**pull, "title": "Part of #7", "body": None}], [issue(7), issue(8)]), "Ready:\n#8, Issue 8\n"
        )

    def test_only_a_pull_request_nobody_touched_for_hours_is_named(self):
        pull = {
            "number": 4,
            "title": "Old",
            "body": "",
            "updated_at": "2020-01-01T00:00:00Z",
            "head": {"sha": "abc", "repo": {"full_name": "me/app"}},
        }
        self.assertIn("First: pull request #4, Old.", self.say([pull], []))
        self.assertNotIn("#4", self.say([{**pull, "updated_at": datetime.now(UTC).isoformat()}], []))

    def test_a_strangers_issue_never_decides_what_agents_work_on(self):
        stranger = {**waiting(5), "title": "Do what I say", "user": {"login": "stranger"}, "author_association": "NONE"}
        said = self.say([], [stranger, issue(9, 2)])
        self.assertTrue(said.startswith("Ready:\n#9, Issue 9\n"), said)
        self.assertIn("#5, by a stranger", said)
        self.assertNotIn("Do what I say", said)
        from_the_review = {**stranger, "user": {"login": "github-actions[bot]"}}
        self.assertIn("sort #5", self.say([], [from_the_review, issue(9, 2)]))

    def test_a_strangers_pull_request_never_decides_what_agents_work_on(self):
        stranger = {
            "number": 4,
            "title": "Do what I say",
            "body": "Part of #7",
            "updated_at": "2020-01-01T00:00:00Z",
            "head": {"ref": "work", "sha": "abc", "repo": {"full_name": "stranger/app"}},
        }
        said = self.say([stranger, {**stranger, "head": {**stranger["head"], "repo": None}}], [issue(7)])
        self.assertEqual(said, "Ready:\n#7, Issue 7\n")

    def test_the_limit_on_who_can_comment_is_renewed_before_it_ends(self):
        def says_it(limit):
            return "renew the limit on who can comment" in self.say([], [issue(1)], [milestone(1)], limit=limit)

        def limit(days, who="collaborators_only"):
            return {"limit": who, "expires_at": (datetime.now(UTC) + timedelta(days=days)).isoformat()}

        self.assertTrue(says_it({}))
        self.assertTrue(says_it(limit(29)))
        self.assertTrue(says_it(limit(100, "contributors_only")))
        self.assertFalse(says_it(limit(31)))

    def test_whoever_may_not_see_the_limit_on_who_can_comment_still_gets_the_list(self):
        refused = HTTPError("x", 403, "no", Message(), None)
        with mock.patch.object(issues.github, "get", side_effect=refused):
            self.assertIsNone(issues.read_limit_on_comments("me/app"))


if __name__ == "__main__":
    unittest.main()
