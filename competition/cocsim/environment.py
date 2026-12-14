"""cocsim as a Halo environment, registered as ``cocsim``: one turn, in which the model picks a loadout of the menu
and writes the plan for a scouted base, then cocsim plays what the plan can play (plan.Rules.read), each deploy spot at
its point, on the full base once per battle seed. The grade is coceval's reward, 100 * stars + percent averaged over the
seeds, divided by its maximum, 400; a plan that plays nothing grades 0. Each answer's violations are recorded, and a
training run may take ``violation_penalty`` reward points off the grade for each one, down to 0 (none by default, as
the eval)."""

import math
from statistics import fmean
from typing import Any

from halo.environments.environment_base import EnvironmentBase
from halo.environments.episodes.episode_keys import (
    COMPLETED_KEY,
    CONTEXT_KEY,
    EPISODE_INVALID_KEY,
    EPISODE_INVALID_REASON_KEY,
    LAST_TURN_KEY,
    SOLVE_RATE_KEY,
)
from halo.environments.episodes.episode_scoring import EpisodeGrade
from halo.environments.episodes.messages import StepOutcome, Trajectory, task_prompt
from halo.environments.registry import register_environment
from halo.inference.response import ENGINE_CUT_FINISH_REASONS

from .menu import read_menu
from .plan import Rules
from .prompt import REASONING_EFFORT, system_text, task_text
from .rows import episode_context
from .scorer import Cocsim, SimulatorError
from .scouting import observe, transformed
from .tables import EXPORT, LAYOUTS, SUITE, Tables, read_layout, read_suite

VERDICT_KEY = "cocsim_verdict"
MAX_REWARD = 400
PLAN_ERROR_KEY = "plan_error"
READING_KEY = "plan_reading"


def reward(stars, percent):
    """coceval's reward for one battle."""
    return 100 * stars + percent


def validate_violation_penalty(penalty):
    """Raise ValueError unless ``penalty`` is a finite number of reward points, 0 or more."""
    if not (math.isfinite(penalty) and penalty >= 0):
        raise ValueError(f"violation_penalty {penalty} must be 0 or more reward points, and finite")


class CocsimEnvironment(EnvironmentBase):
    """``cocsim`` is the shared library or executable that plays a plan (scorer.Cocsim), ``menu`` the loadout menu's
    file (menu.read_menu); ``battle_seeds`` default to the suite's. ``violation_penalty`` is in reward points (of 400)
    per violation counted, a grade floored at 0 as Halo's grades lie in [0, 1]."""

    DEFAULT_MAX_TURNS = 1
    LENGTH_CUTOFF_NUDGE = "The plan was cut off. Write a shorter plan: one JSON object and nothing else."
    EMPTY_TURN_NUDGE = "Write the plan: one JSON object and nothing else."

    def __init__(
        self,
        cocsim: str,
        menu: str,
        suite: str = str(SUITE),
        layouts: str = str(LAYOUTS),
        battle_seeds: list[int] | None = None,
        violation_penalty: float = 0.0,
        reasoning_effort: str | None = REASONING_EFFORT,
        **kwargs,
    ):
        super().__init__(reasoning_effort=reasoning_effort, **kwargs)
        self.tables = Tables(EXPORT)
        self.suite = read_suite(self.tables, suite)
        self.layouts = layouts
        self.simulator = Cocsim(cocsim, EXPORT)
        self.battle_seeds = list(self.suite["seeds"] if battle_seeds is None else battle_seeds)
        if not self.battle_seeds:
            raise ValueError("battle_seeds is empty: a plan needs at least one battle")
        self.simulator.reject_seeds(self.battle_seeds)
        validate_violation_penalty(violation_penalty)
        self.violation_penalty = violation_penalty
        self.menu = read_menu(menu, self.tables, self.suite, layouts)
        self.system_prompt = system_text(self.tables, self.menu)
        self._verify_simulator()

    def _verify_simulator(self):
        """Raise SimulatorError when this cocsim build cannot play the prompt's example plan on the base it was written
        for: a build that refuses the export or the layouts fails here, not as every battle scored 0 one by one."""
        example = self.menu.example
        full, scouted = self.bases(episode_context(example["base"], example["sym"]))
        rules = Rules(self.tables, scouted)
        plan = rules.play(example["answer"], self.menu.loadouts).plan
        try:
            self.simulator.play(full, rules.compiled(plan), self.battle_seeds[0])
        except SimulatorError as exc:
            raise SimulatorError(
                f"{self.simulator.path} cannot play the prompt's example plan on {example['base']}: {exc}; "
                "check that the build matches the table export and the layouts"
            ) from exc

    def bases(self, context):
        """(full base, scouted base) of an episode's context, refused when the suite does not pin the layout."""
        full = transformed(self.tables, read_layout(self.suite, context["base"], self.layouts), context["sym"])
        return full, observe(self.tables, full)

    def task(self, context):
        """The user turn for one context."""
        return task_text(self.tables, self.bases(context)[1])

    def _reset_single(self, prompt: str | list[dict[str, str]], context: dict[str, Any] | None = None) -> Trajectory:
        if context is None or {"base", "sym"} - context.keys():
            raise ValueError("a cocsim row needs a context with the base and its symmetry (episode_context)")
        if task_prompt(prompt) != self.task(context):
            raise ValueError(
                f"the row's prompt is not the scouted base {context['base']} under symmetry {context['sym']}; "
                "rebuild the dataset with this export and suite"
            )
        return self._init_trajectory(prompt, context, system_prompt=self.system_prompt)

    def _step_single(self, trajectory: Trajectory, action: str, context: dict[str, Any] | None = None) -> StepOutcome:
        step = context or {}
        last_turn = bool(step.get(LAST_TURN_KEY))
        if step.get("finish_reason") in ENGINE_CUT_FINISH_REASONS:
            return self._recover_length_cutoff(trajectory, last_turn=last_turn)
        if not action.strip():
            return self._recover_empty_turn(trajectory, last_turn=last_turn)
        trajectory.info[COMPLETED_KEY] = True
        full, scouted = self.bases(trajectory.info[CONTEXT_KEY])
        rules = Rules(self.tables, scouted)
        reading = rules.read(action, self.menu.loadouts)
        trajectory.info[READING_KEY] = {
            "loadout": reading.loadout,
            "violations": reading.violations,
            "written": reading.written,
            "dropped": reading.dropped,
        }
        if reading.violations:
            trajectory.info[PLAN_ERROR_KEY] = ", ".join(f"{k} x{n}" for k, n in sorted(reading.violations.items()))
        if reading.plan is None:
            return StepOutcome(trajectory=trajectory, reward=0.0, done=True, truncated=False, info={})
        plan = rules.compiled(reading.plan)
        try:
            verdicts = [self.simulator.play(full, plan, seed) for seed in self.battle_seeds]
        except SimulatorError as exc:
            # The plan is legal and cocsim could not play it: no grade, so the episode leaves the group baseline.
            trajectory.info[EPISODE_INVALID_KEY] = True
            trajectory.info[EPISODE_INVALID_REASON_KEY] = str(exc)
            return StepOutcome(trajectory=trajectory, reward=0.0, done=True, truncated=False, info={})
        trajectory.info[VERDICT_KEY] = {
            "stars": fmean(v.stars for v in verdicts),
            "percent": fmean(v.percent for v in verdicts),
            "reward": fmean(reward(v.stars, v.percent) for v in verdicts),
            "three_stars": fmean(v.stars == 3 for v in verdicts),
            "warnings": len({w for v in verdicts for w in v.warnings}),
        }
        return StepOutcome(trajectory=trajectory, reward=0.0, done=True, truncated=False, info={})

    def _grade_episode(self, trajectory: Trajectory, context: dict[str, Any] | None = None) -> EpisodeGrade:
        verdict = trajectory.info.get(VERDICT_KEY)
        reading = trajectory.info.get(READING_KEY)
        penalty = self.violation_penalty * sum(reading["violations"].values()) if reading else 0.0
        return EpisodeGrade(max((verdict["reward"] if verdict else 0.0) - penalty, 0.0) / MAX_REWARD)

    def rollout_metrics(self, trajectory: Trajectory) -> dict[str, float]:
        metrics = super().rollout_metrics(trajectory)
        verdict = trajectory.info.get(VERDICT_KEY)
        unplayed = bool(trajectory.info.get(EPISODE_INVALID_KEY))
        reading = trajectory.info.get(READING_KEY)
        legal = reading is not None and not reading["violations"]
        metrics["outcome/legal_plan"] = float(legal)
        metrics["outcome/played_plan"] = float(verdict is not None)
        metrics["outcome/dropped_actions"] = float(reading["dropped"]) if reading else 0.0
        if unplayed:
            # A legal plan cocsim could not play has no verdict: no outcome, and no solve verdict either way.
            return metrics
        metrics["outcome/stars"] = verdict["stars"] if verdict else 0.0
        metrics["outcome/percent"] = verdict["percent"] if verdict else 0.0
        metrics["outcome/reward"] = verdict["reward"] if verdict else 0.0
        metrics["outcome/strict_reward"] = verdict["reward"] if verdict and legal else 0.0
        metrics[SOLVE_RATE_KEY] = verdict["three_stars"] if verdict else 0.0
        return metrics


register_environment("cocsim", lambda env_config: CocsimEnvironment(**env_config))
