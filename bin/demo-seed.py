#!/usr/bin/env python3
"""Наполнить демо-стенд живыми данными: сессии, команда, заявка. Идемпотентно.

Использование: bin/demo-seed.py <api-url> <token>
"""

import json
import sys
import urllib.error
import urllib.request

api, token = sys.argv[1], sys.argv[2]


def call(method: str, path: str, body=None):
    data = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(
        api + path,
        data=data,
        method=method,
        headers={
            "authorization": "Bearer " + token,
            "content-type": "application/json",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=5) as response:
            return json.loads(response.read() or b"{}")
    except urllib.error.HTTPError as error:
        return {"error": error.code, "body": error.read().decode()[:200]}
    except Exception as error:  # noqa: BLE001 — стенду достаточно сообщить
        return {"error": str(error)}


workspaces = call("GET", "/v1/workspaces").get("workspaces", [])
by_name = {workspace["name"]: workspace["id"] for workspace in workspaces}
backend = by_name.get("backend")
frontend = by_name.get("frontend")
if not backend:
    sys.exit(0)

sessions = call("GET", "/v1/sessions").get("sessions", [])
titles = {session.get("title") or "" for session in sessions}
if "lead" not in titles:
    call(
        "POST",
        "/v1/sessions",
        {"workspace_id": backend, "role": "orchestrator", "name": "lead"},
    )
if "worker-1" not in titles:
    call(
        "POST",
        "/v1/sessions",
        {"workspace_id": backend, "role": "worker", "name": "worker-1"},
    )

teams = call("GET", "/v1/teams").get("teams", [])
team = next((item for item in teams if item.get("workspace_id") == backend), None)
if not team:
    team = call("POST", "/v1/teams", {"workspace_id": backend, "name": "backend"}).get("team")
if team:
    requests = call("GET", f"/v1/teams/{team['id']}/status").get("requests", [])
    if not requests and frontend:
        call(
            "POST",
            f"/v1/teams/{team['id']}/requests",
            {
                "from": "frontend",
                "title": "Добавить пагинацию в /orders",
                "body": "нужна для экрана заказов",
            },
        )
