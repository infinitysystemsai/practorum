"""Session tree: one orchestrator session and the worker sessions it spawns.

Kept as a single JSON file inside the context space so the whole shape of a run
is inspectable without any service.
"""
from __future__ import annotations
import json
import threading
import uuid
from pathlib import Path

from .space import write_atomic


class SessionTree:
    def __init__(self, path: str | Path):
        self.path = Path(path)
        self._lock = threading.Lock()  # workers add sessions in parallel
        if not self.path.exists():
            self._write({"sessions": {}, "rootId": None})

    def _read(self) -> dict:
        return json.loads(self.path.read_text())

    def _write(self, data: dict) -> None:
        write_atomic(self.path, json.dumps(data, indent=2))

    def add(self, role: str, parent_id: str | None = None,
            title: str = "", session_id: str | None = None) -> str:
        with self._lock:
            data = self._read()
            sid = session_id or uuid.uuid4().hex[:12]
            if sid in data["sessions"]:
                raise ValueError(f"session already exists: {sid}")
            data["sessions"][sid] = {
                "role": role, "parent": parent_id, "title": title, "children": [],
            }
            if parent_id:
                if parent_id not in data["sessions"]:
                    raise ValueError(f"unknown parent: {parent_id}")
                data["sessions"][parent_id]["children"].append(sid)
            if role == "orchestrator" and data["rootId"] is None:
                data["rootId"] = sid
            self._write(data)
            return sid

    def children(self, session_id: str) -> list[str]:
        return self._read()["sessions"][session_id]["children"]

    def all(self) -> dict:
        return self._read()["sessions"]
