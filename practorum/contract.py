"""The contract: a numbered feature list plus written checks.

This is what the orchestrator produces first, and what the validator judges
against. Serialized as features.json (machine state) and validation.md (the
human-readable assertion spec), both stored in the context space.
"""
from __future__ import annotations
import json
import re
from dataclasses import dataclass, field, asdict
from pathlib import Path

from . import runsecrets


TEST_FILES_MAX = 20


def test_files_error(files) -> str:
    """Why `files` cannot be a check's `fails_before` (the test files that must fail on the old code); "" when it can."""
    if not isinstance(files, list) or not 1 <= len(files) <= TEST_FILES_MAX or not all(isinstance(f, str) for f in files):
        return f"it must be a list of 1 to {TEST_FILES_MAX} file paths"
    for f in files:
        parts = Path(f).parts
        # .git in any case (a Mac's disk does not tell them apart): it says which checkout git works on
        if not parts or Path(f).is_absolute() or ".." in parts or ".git" in [x.lower() for x in parts]:
            return f"{f!r} is not a file inside the checkout"
    return ""


@dataclass
class Check:
    """One assertion the validator must confirm. `kind` selects how to check."""
    id: str
    kind: str              # e.g. "file_equals", "file_contains", "tests_pass"
    params: dict = field(default_factory=dict)
    status: str = "pending"  # pending | pass | fail
    detail: str = ""
    proves: list[int] = field(default_factory=list)   # 1-based numbers of the feature's `expected` it shows
    assertions: list[str] = field(default_factory=list)   # ids of the contract's assertions it proves
    log: str = ""          # the full output of its last run (evidence/ in the run folder), when it has one


@dataclass
class Feature:
    id: str
    description: str
    spec: dict = field(default_factory=dict)   # what the worker must do
    checks: list[Check] = field(default_factory=list)
    deps: list[str] = field(default_factory=list)  # feature ids that must land first
    status: str = "pending"   # pending | building | built | merge_waiting | validated | failed | skipped
    worker_session: str | None = None
    commit_id: str | None = None
    attempts: int = 0
    last_failure: str = ""   # why the previous attempt failed; told to the next one
    milestone: str = ""      # the planner's group; the whole-repo checks run when a group has landed
    handoff: dict = field(default_factory=dict)   # the last builder's notes: left_undone, issues_found
    preconditions: list[str] = field(default_factory=list)   # what must be true before it is built
    expected: list[str] = field(default_factory=list)        # observable behavior once it is done


@dataclass
class Contract:
    brief: str
    features: list[Feature] = field(default_factory=list)
    final_checks: list[Check] = field(default_factory=list)   # whole-repo checks, run after each milestone
    # milestone ("" = no milestones) -> scenarios a tester agent tries after that milestone's checks pass
    user_tests: dict[str, list[str]] = field(default_factory=dict)
    # the behaviour the run must show, [{"id", "text"}]; checks name the ones they prove (Check.assertions).
    # A plan from before assertions has none: its features' `expected` lines with `proves` stand for them.
    assertions: list[dict] = field(default_factory=list)
    assumptions: list[str] = field(default_factory=list)      # what the planner decided without asking
    clarifications: list[dict] = field(default_factory=list)  # the planner's questions: [{"question", "answer"}]
    notes: str = ""   # the planner's architecture notes for every builder; saved as documents/notes.md

    # serialization ---------------------------------------------------------
    def to_json(self) -> str:
        return json.dumps({"brief": self.brief,
                           "features": [_feature_dict(f) for f in self.features],
                           "final_checks": [asdict(c) for c in self.final_checks],
                           "user_tests": self.user_tests, "assertions": self.assertions,
                           "assumptions": self.assumptions, "clarifications": self.clarifications},
                          indent=2)

    @classmethod
    def from_json(cls, text: str) -> "Contract":
        d = json.loads(text)
        feats = []
        for f in d["features"]:
            checks = [Check(**c) for c in f.get("checks", [])]
            f = {**f, "checks": checks}
            feats.append(Feature(**f))
        return cls(brief=d["brief"], features=feats,
                   final_checks=[Check(**c) for c in d.get("final_checks") or []],
                   user_tests=d.get("user_tests") or {}, assertions=d.get("assertions") or [],
                   assumptions=d.get("assumptions") or [], clarifications=d.get("clarifications") or [])

    def validation_md(self) -> str:
        lines = ["# What must be true", "", f"Brief: {self.brief}", ""]
        if self.assertions:
            lines.append("## Assertions")
            for a in self.assertions:
                by = [c.id for f in self.features for c in f.checks if a.get("id") in c.assertions]
                lines.append(f"- [{a.get('id')}] {a.get('text')}" + (f" (proven by {', '.join(by)})" if by else " (no check)"))
            lines.append("")
        for f in self.features:
            lines.append(f"## {f.id}: {f.description}" + (f" (stage {f.milestone})" if f.milestone else ""))
            for c in f.checks:
                lines.append(f"- [{c.id}] ({c.kind}) {json.dumps(c.params)}")
            lines.append("")
        if self.final_checks:
            lines.append("## Whole-repo checks (after each stage)")
            lines += [f"- [{c.id}] ({c.kind}) {json.dumps(c.params)}" for c in self.final_checks]
        for m, tests in self.user_tests.items():
            lines += ["", f"## User tests (after stage {m or '(all)'})"] + [f"- {t}" for t in tests]
        return "\n".join(lines)

    def save(self, space) -> None:
        # a run secret is masked in what the checks and builders reported, never in the plan itself: a check command
        # or an id holding the same text would no longer run or match once read back
        mask = runsecrets.mask
        d = json.loads(self.to_json())
        for f in d["features"]:
            f["last_failure"] = mask(f["last_failure"])
            f["handoff"] = json.loads(mask(json.dumps(f["handoff"])))
        for c in [c for f in d["features"] for c in f["checks"]] + d["final_checks"]:
            c["detail"] = mask(c["detail"])
        space.put_document("features.json", json.dumps(d, indent=2), mask=False)
        space.put_document("validation.md", self.validation_md())
        if self.notes.strip():   # a contract read back from features.json has none: the saved notes stay
            space.put_document("notes.md", self.notes.strip() + "\n")

    def pending(self) -> list[Feature]:
        return [f for f in self.features if f.status in ("pending", "failed")]

    def all_validated(self) -> bool:
        return bool(self.features) and all(f.status == "validated" for f in self.features)


def safe_id(text: str) -> str:
    """`text` as a lowercase id that is safe in branch names and paths (may be empty)."""
    s = re.sub(r"[^a-z0-9._-]+", "-", str(text).lower())
    return re.sub(r"\.{2,}", ".", s).lstrip("-.")   # git refuses ".." inside a branch name


def _feature_dict(f: Feature) -> dict:
    d = asdict(f)
    return d
