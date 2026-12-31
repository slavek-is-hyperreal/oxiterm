# Integration with an External Application Server (App Server)

OxiTerm is responsible for the user interface layer (THTML/TCSS), handling terminal events (keyboard/mouse), and managing basic session state (`StateManager`). However, for operations that go beyond built-in actions — such as form validation, database queries, or external API integration — you must connect an external application server (**App Server**).

---

## 1. Authentication

Both channels between OxiTerm and your App Server are protected by a shared secret token.

### Setting the token

Set `OXITERM_APP_TOKEN` on the OxiTerm server:
```bash
export OXITERM_APP_TOKEN="<your-secret-token>"
```

Set the **same** token on your App Server and verify it on every incoming request.

### OxiTerm → App Server (Bearer header)

OxiTerm attaches the token to every outgoing `POST /events` request:
```
Authorization: Bearer <token>
```

Your App Server **must** verify this header with a constant-time comparison (e.g. `secrets.compare_digest` in Python, `crypto.timingSafeEqual` in Node). Reject requests with a wrong or missing token with `401 Unauthorized`.

### Enabling / disabling the push endpoint

If `OXITERM_APP_TOKEN` is **unset or empty**, OxiTerm disables the inbound push endpoint entirely — all `POST /sessions/{id}/patch` requests receive `404 Not Found`. Setting a non-empty token enables it. This is a **circuit breaker**, not optional hardening.

> [!IMPORTANT]
> All five examples below (five frameworks in three languages: Flask and FastAPI, Express and Hono, Axum) include the `Authorization: Bearer` check. An App Server that skips this check allows any caller on the network to inject arbitrary state into any active user session.

---

## 2. Communication Protocol

### OxiTerm → App Server (`POST /events`)

On every `event-htmx` event, OxiTerm sends an asynchronous HTTP POST to the URL in `OXITERM_APP_SERVER`:

```json
{
  "action": "validate_form",
  "state": {
    "email": "user@example.com",
    "step": "2"
  },
  "session_id": 42
}
```

| Field | Type | Description |
|---|---|---|
| `action` | string | The raw value of the `event-htmx` attribute (e.g. `"login"`, `"save_record"`) that triggered the event. |
| `state` | object | A key-value dictionary representing active session state values referenced on the current page. All state values are sent as strings. |
| `session_id` | integer | The unique identifier assigned to the given SSH or WebSocket session. Used to distinguish between individual connected users. Ids are random (below 2^53, so exact in JavaScript), not 0, 1, 2, ...; never treat an id as proof of anything: a request that carries one from a browser (a login link, a form) needs its own check that the browser belongs to that session. |
| `username` | string \| null | Optional. The authenticated user's name, when the session was authenticated (SSH key / proxy-forwarded identity); `null` for anonymous/guest sessions. |
| `auth_method` | string \| null | Optional. How the session authenticated (e.g. the SSH/identity method), when known. |
| `app_token` | string \| null | Optional. Permanent application session token presented by the web client via APC on connection. |

#### The `opened` event

If the page was opened with a number in its address (`?act=123456`, exactly six digits), OxiTerm sends
one extra event at the start of that session, before the user did anything:
```json
{ "action": "opened", "state": { "act": "123456" }, "session_id": 42, "username": "guest", "auth_method": "Guest" }
```
`state` also holds the keys the start page binds, as in every event. Anybody can write such an address,
so treat the number as input to look up, never as a permission: show what it stands for and let the user
decide. Without a valid number no `opened` event is sent. The answer is a State Patch as for any action.

#### State Patch Response (App Server → OxiTerm)

If the App Server returns `200 OK` with a JSON object, OxiTerm applies it as a **state patch** to the session. For no state change, return `204 No Content` (or `200 OK` with an empty body).

```json
{
  "email_error": "Invalid email domain",
  "step": "3"
}
```

> [!NOTE]
> Event dispatching runs asynchronously in a spawned thread to avoid blocking the terminal event loop. The state patch is applied as soon as the HTTP request completes.

#### Client Navigation (`open_url` / `open:URL`) & App Token (`set_app_token`)

OxiTerm supports redirecting Web clients and managing permanent application tokens via state patches:

- **From `event-htmx`:** Setting `event-htmx="open:https://example.com"` triggers inline navigation. Web clients open the target URL, while SSH sessions log a warning.
- **From App Server State Patch (`open_url`):** Including `{"open_url": "https://example.com"}` in a state patch instructs OxiTerm to trigger client navigation. `open_url` is reserved for navigation events and is not saved to persistent session state.
- **From App Server State Patch (`set_app_token`):** Including `{"set_app_token": "<token>"}` in a state patch (or `/events` response) sets the internal `_app_token` session state and delivers opcode `0x35` to the web client to persist the token in browser `localStorage`. An empty string `""` clears `_app_token` and instructs the client to delete it. `set_app_token` is removed before applying key-value state patches.
- **From App Server State Patch (`navigate`):** Including `{"navigate": "path/page.thtml"}` in a state patch (in an `/events` response or a `POST /sessions/{id}/patch` push) moves the session to that page. It works for **SSH and web** sessions alike.
  - The path is relative to the **application base directory**, not to the page the user is on.
  - The rest of the patch is applied first, so the new page already sees the patched state. `navigate` itself is never stored as state.
  - Only relative `.thtml` paths are accepted (no scheme, no absolute path, no `open:`).
  - The page must lie inside the app base directory and is subject to the same NAV throttle as `event-htmx` page links. A refused or missing page produces the generic navigation error notice.
  - Typical use: an App Server that generates a page on demand (e.g. `oxiterm-reader`) writes it under the app directory and answers `{"navigate": "cache/<id>.thtml"}`.

---

### App Server → OxiTerm (`POST /sessions/{id}/patch`)

Your App Server can push state patches to OxiTerm at any time — without waiting for a user event:

```
POST /sessions/{session_id}/patch
Authorization: Bearer <token>
Content-Type: application/json

{"now_playing": "Dark Side of the Moon", "progress": "42"}
```

| Response code | Meaning |
|---|---|
| `200` | Patch applied to the session |
| `401` | Token missing or wrong |
| `404` | Endpoint disabled (empty token) **or** session does not exist |
| `400` | `{id}` is not a valid integer |

**Patch limits** (the same for a patch in an `/events` response and for a pushed one, enforced in `SessionState::apply_patch_keys`): at most 100 keys per patch (a larger patch is ignored as a whole), keys at most 256 characters, strings at most 64 KiB, lists at most 1000 items (each item at most 64 KiB), keys starting with `_` are reserved and skipped; a push body is limited to 64 KiB. The `state` that OxiTerm sends with an event holds the keys bound on the current page (`bind-state`, `bind-value`, `bind-show`, ...), not the whole session state. Keep that in mind when an action needs a value the page does not bind.

> [!NOTE]
> The mapping from `session_id` to a user identity belongs to your App Server. **Never send that mapping back** to OxiTerm in a state patch — it would become visible to the client.

---

### Table rows (`<table rows="key">`)

A data-bound table (`docs/thtml-reference.md` §14) is fed by patching a list key. Each item is a row: a JSON object `{"id":"b-1042","class":"failed","cells":["b-1042","core",{"t":"FAIL","c":"fail","a":"r"}]}`, a JSON array of cells, or a tab-separated string. The patch limits apply (1000 items, 64 KiB per string; an object or array item arrives as its JSON text, a JSON string item as plain text). Send the whole list on every patch: rows whose item text is unchanged are not rebuilt, so a patch that adds a build at the top and changes one status costs one row. A click on a row with an `id` arrives at `/events` as the action `row-action:<id>` (or the `{id}` template). Row ids and classes are restricted to `[A-Za-z0-9_-]`.

```python
requests.post(f"{OXITERM}/sessions/{sid}/patch", headers=auth, json={"builds": [
    {"id": "b-1042", "cells": ["b-1042", "core", {"t": "FAIL", "c": "fail"}, "3m 12s"]},
    {"id": "b-1041", "cells": ["b-1041", "core", {"t": "ok", "c": "pass"}, "2m 59s"]},
]})
```

## 3. Python Implementation

### Flask (with Bearer auth + State Patching)
```bash
pip install flask
```

```python
import hmac, os
from flask import Flask, request, jsonify, abort

app = Flask(__name__)
APP_TOKEN = os.environ["OXITERM_APP_TOKEN"]

def require_bearer():
    auth = request.headers.get("Authorization", "")
    if not auth.startswith("Bearer "):
        abort(401)
    token = auth[len("Bearer "):]
    if not hmac.compare_digest(token, APP_TOKEN):
        abort(401)

@app.route("/events", methods=["POST"])
def handle_event():
    require_bearer()
    payload    = request.json
    action     = payload["action"]
    state      = payload["state"]
    session_id = payload["session_id"]

    if action == "validate_form":
        email = state.get("email", "")
        if "@" not in email:
            return jsonify({"email_error": "Invalid email format"}), 200

    elif action == "save_record":
        print(f"Saving record for session {session_id}: {state}")

    return "", 204

if __name__ == "__main__":
    app.run(port=3000)
```

### FastAPI (asynchronous, with Bearer auth + State Patching)
```bash
pip install fastapi uvicorn
```

```python
import hmac, os
from fastapi import FastAPI, Header, HTTPException, Response, status
from pydantic import BaseModel

app = FastAPI()
APP_TOKEN = os.environ["OXITERM_APP_TOKEN"]

def require_bearer(authorization: str = Header(...)):
    if not authorization.startswith("Bearer "):
        raise HTTPException(status_code=401)
    token = authorization[len("Bearer "):]
    if not hmac.compare_digest(token, APP_TOKEN):
        raise HTTPException(status_code=401)

class OxiEvent(BaseModel):
    action: str
    state: dict[str, str]
    session_id: int

@app.post("/events")
async def handle(ev: OxiEvent, response: Response,
                 authorization: str = Header(...)):
    require_bearer(authorization)
    match ev.action:
        case "validate_form":
            email = ev.state.get("email", "")
            if "@" not in email:
                return {"email_error": "Invalid email format"}
        case "save_record":
            await save_to_db(ev.session_id, ev.state)

    response.status_code = status.HTTP_204_NO_CONTENT
    return {}

async def save_to_db(session_id: int, state: dict[str, str]):
    pass

# Run with: uvicorn server:app --port 3000
```

---

## 4. Node.js Implementation (JavaScript / TypeScript)

### Express (with Bearer auth)
```bash
npm install express
```

```javascript
const express = require("express");
const crypto  = require("crypto");
const app = express();
app.use(express.json());

const APP_TOKEN = process.env.OXITERM_APP_TOKEN;

function requireBearer(req, res, next) {
  const auth = req.headers["authorization"] || "";
  if (!auth.startsWith("Bearer ")) return res.status(401).end();
  const token = auth.slice("Bearer ".length);
  // constant-time comparison
  try {
    const a = Buffer.from(token);
    const b = Buffer.from(APP_TOKEN);
    if (a.length !== b.length || !crypto.timingSafeEqual(a, b))
      return res.status(401).end();
  } catch { return res.status(401).end(); }
  next();
}

app.post("/events", requireBearer, (req, res) => {
  const { action, state, session_id } = req.body;

  switch (action) {
    case "login":
      if (state.username === "admin" && state.password === "secret") {
        return res.json({ auth_error: "", logged_in: "true" });
      } else {
        return res.json({ auth_error: "Invalid username or password" });
      }
    case "fetch_data":
      fetchFromDB(state).then(data => {
        console.log(`Session ${session_id}: data fetched`, data);
      });
      break;
  }
  res.status(204).send();
});

app.listen(3000);
```

### Hono (Bun / Edge, with Bearer auth)
```javascript
import { Hono } from "hono"
import { timingSafeEqual } from "node:crypto"

const app = new Hono()
const APP_TOKEN = process.env.OXITERM_APP_TOKEN

function checkBearer(c) {
  const auth = c.req.header("Authorization") || ""
  if (!auth.startsWith("Bearer ")) return false
  const token = auth.slice("Bearer ".length)
  try {
    const a = Buffer.from(token)
    const b = Buffer.from(APP_TOKEN)
    return a.length === b.length && timingSafeEqual(a, b)
  } catch { return false }
}

app.post("/events", async c => {
  if (!checkBearer(c)) return c.body(null, 401)
  const { action, state, session_id } = await c.req.json()

  if (action === "check_username") {
    const username = state.username || ""
    if (username.length < 3) return c.json({ username_error: "Too short!" })
    return c.json({ username_error: "" })
  }

  return c.body(null, 204)
})

export default { port: 3000, fetch: app.fetch }
```

---

## 5. Rust Implementation (Axum, with Bearer auth)

```toml
[dependencies]
axum       = "0.7"
axum-extra = { version = "0.9", features = ["typed-header"] }
tokio      = { version = "1", features = ["full"] }
serde      = { version = "1", features = ["derive"] }
serde_json = "1"
```

```rust
use axum::{Router, Json, response::IntoResponse, http::StatusCode, routing::post};
use axum_extra::{
    TypedHeader,
    headers::{Authorization, authorization::Bearer},
};
use serde::Deserialize;
use std::{collections::HashMap, env};

#[derive(Deserialize)]
struct OxiEvent {
    action:     String,
    state:      HashMap<String, String>,
    session_id: usize,
}

fn token_ok(bearer: &str) -> bool {
    let expected = env::var("OXITERM_APP_TOKEN").unwrap_or_default();
    // Constant-time comparison
    if bearer.len() != expected.len() { return false; }
    bearer.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

async fn handle(
    TypedHeader(auth): TypedHeader<Authorization<Bearer>>,
    Json(ev): Json<OxiEvent>,
) -> impl IntoResponse {
    if !token_ok(auth.token()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match ev.action.as_str() {
        "save_config" => {
            let k = ev.state.get("config_key").cloned().unwrap_or_default();
            let v = ev.state.get("config_val").cloned().unwrap_or_default();
            println!("[Session {}] Saved: {}={}", ev.session_id, k, v);
            StatusCode::NO_CONTENT.into_response()
        }
        "validate_age" => {
            let age_str = ev.state.get("age").cloned().unwrap_or_default();
            if let Ok(age) = age_str.parse::<u32>() {
                if age < 18 {
                    return (StatusCode::OK,
                        Json(serde_json::json!({ "age_error": "Must be 18 or older" }))
                    ).into_response();
                }
            }
            (StatusCode::OK, Json(serde_json::json!({ "age_error": "" }))).into_response()
        }
        _ => StatusCode::NO_CONTENT.into_response()
    }
}

#[tokio::main]
async fn main() {
    let app = Router::new().route("/events", post(handle));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await.unwrap();
    axum::serve(listener, app).await.unwrap();
}
```

---

## 6. Complete Flow (Login Form Example)

Here is how to construct a THTML interface to pass input values to your application server:

```html
<style>
  .field { border-style: single; border-color: #334155;
           height: 1; padding-left: 1; margin-top: 1; }
  .btn   { border-style: single; border-color: #4ade80;
           padding: 1; height: 3; align-items: center; }
</style>

<box style="flex-direction: column; width: 60; height: 24; bg: #0f172a;">
  <text style="fg: #38bdf8; height: 1; margin-bottom: 2;">Login Panel</text>

  <text style="fg: #94a3b8; height: 1;">Username:</text>
  <input bind-value="username" class="field" placeholder="Enter username..."/>

  <text style="fg: #94a3b8; height: 1; margin-top: 1;">Password:</text>
  <input type="password" bind-value="password" class="field" placeholder="••••••"/>

  <!-- Display auth error if set in state -->
  <text bind-state="auth_error" style="fg: #f87171; height: 1; margin-top: 1;"/>

  <!-- Clicking will trigger the "login" action -->
  <box class="btn" style="margin-top: 2;" event-htmx="login">
    <text style="fg: #4ade80; height: 1;">Log In</text>
  </box>
</box>
```

When the user fills in the fields and clicks "Log In", OxiTerm sends:
```json
{
  "action": "login",
  "state": {
    "username": "admin",
    "password": "mysecretpassword",
    "auth_error": ""
  },
  "session_id": 1
}
```

If the credentials are correct, the App Server responds with:
```json
{
  "auth_error": "",
  "logged_in": "true"
}
```

---

## 7. Concurrency and Multi-Session Patterns

When OxiTerm handles multiple users concurrently, your App Server must properly distinguish between sessions:

* **User Identification:** Use `session_id` as the unique key for the current connection. Map it to a logged-in user identifier in a cache (e.g. Redis or an in-memory dictionary).
* **State Isolation:** OxiTerm automatically isolates a separate `StateManager` per session. Your App Server must also maintain complete data isolation between different `session_id` values.
* **Identity Mapping Security:** The mapping from `session_id` to a user identity belongs to your App Server. **Do not send it back to OxiTerm in a state patch** — doing so exposes one user's identity to another user's client if sessions are ever confused.
