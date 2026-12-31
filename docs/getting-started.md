# Guide: Creating Applications with OxiTerm

OxiTerm is a framework for creating server-side rendered TUI (Terminal User Interface) applications. You describe the interface declaratively using the **THTML** markup language and style it using **TCSS**. The OxiTerm server parses these files, computes the layout using Flexbox, and then sends minimal ANSI instructions (diffs) to the client via SSH or WebSocket. The client only needs a standard terminal — no dedicated software needs to be installed.

---

## 1. Installation

A Rust environment is required to build OxiTerm from source. If you don't have it, install it from: [https://rustup.rs](https://rustup.rs)

The server embeds the web client bundle, so the bundle is built first (this needs `wasm-pack` and the `wasm32-unknown-unknown` target: `rustup target add wasm32-unknown-unknown && cargo install wasm-pack`). Then clone the repository and build the project:
```bash
git clone https://github.com/slavek-is-hyperreal/oxiterm && cd oxiterm
wasm-pack build --target web --release --out-dir ../oxiterm-server/assets/pkg oxiterm-web -- --no-default-features
wasm-pack build --target web --release --out-dir ../oxiterm-server/assets/pkg --out-name oxiterm_local oxiterm-web -- --features local
cargo build --release -p oxiterm-cli
```
You can find the compiled executable in: `target/release/oxiterm-cli` (the examples below use `oxiterm` as shorthand — alias it, or call `target/release/oxiterm-cli` / `cargo run --bin oxiterm-cli --` directly).

---

## 2. Quick Start (First Application)

Create a file named `hello.thtml` with the following content:

```html
<box style="flex-direction: column; width: 80; height: 24; bg: #0f172a;">
  <box style="height: 3; bg: #1e293b; align-items: center;
              padding-left: 2; border-style: single; border-color: #334155;">
    <text style="fg: #38bdf8; height: 1;">Welcome to OxiTerm!</text>
  </box>
  <box style="padding: 2;">
    <text style="fg: #e2e8f0; height: 1;">This is a server-side rendered TUI application.</text>
  </box>
</box>
```

Start the server in development mode (without authentication):
```bash
oxiterm serve hello.thtml --port 2222 --no-auth
```

Now you can connect to the application from any terminal using SSH:
```bash
ssh localhost -p 2222
```

The same page is also served to browsers on the web port (`http://localhost:8080` by default) in three client modes:
* **Cell canvas** (default): the server streams cell diffs, the browser paints a terminal grid.
* **GUI** (`?gui=1`): the server streams a display list (pixel geometry, proportional text) and the browser paints it on a canvas. TCSS font properties and `@media (render: gui)` apply only here.
* **Local mode** (`?local=1`): the OxiUI core runs in the page as WebAssembly and fetches the app's THTML pages; actions are proxied to your App Server. It is off by default and must be enabled with `--local-mode` (or `OXITERM_LOCAL_MODE=1`), because it publishes every page of the app to every visitor.

Add `--a11y` to `serve` for accessible rendering: a linear text tree for screen readers instead of a two-dimensional ANSI buffer (the AT-SPI/D-Bus transport is not implemented).

---

## 3. Hot Reload

OxiTerm automatically monitors the served `.thtml` file. After editing and saving the file to disk, all active SSH and Web connection sessions will be **instantly updated** without needing to reconnect. Crucially, the application state (stored in `StateManager`) is fully preserved during layout reloads!

---

## 4. Adding State and Actions

You manage state and interaction using `bind-state` and `event-htmx` attributes:

```html
<box style="flex-direction: column; width: 80; height: 24; bg: #0f172a;">
  <!-- bind-state binds text content to the state key "n" -->
  <text bind-state="n" style="fg: #fbbf24; height: 1; margin: 2;">0</text>
  
  <box style="flex-direction: row; padding-left: 2;">
    <!-- event-htmx defines the action when clicked or submitted with Enter -->
    <box style="border-style: single; border-color: #f87171; padding: 1; height: 3;
               align-items: center; margin-right: 1;" event-htmx="dec:n">
      <text style="fg: #f87171; height: 1;">−</text>
    </box>
    <box style="border-style: single; border-color: #4ade80; padding: 1; height: 3;
               align-items: center;" event-htmx="inc:n">
      <text style="fg: #4ade80; height: 1;">+</text>
    </box>
  </box>
</box>
```

---

## 5. CSS Classes

To avoid repeating inline styles, you can define a `<style>` block containing TCSS rules:

```html
<style>
  .card  { border-style: rounded; padding: 1; flex-direction: column; }
  .blue  { border-color: #38bdf8; }
  .muted { fg: #64748b; height: 1; }
</style>

<box class="card blue" style="height: 8;">
  <text style="fg: #38bdf8; height: 1;">Blue Card</text>
  <text class="muted">Sample card content.</text>
</box>
```

---

## 6. Tabs Using `bind-show`

The `bind-show` attribute allows you to conditionally hide or show elements based on state:

```html
<box style="flex-direction: row; height: 3;">
  <box event-htmx="set:tab=info" style="border-style: single; padding: 1; height: 3;">
    <text style="height: 1;">Info</text>
  </box>
  <box event-htmx="set:tab=logs" style="border-style: single; padding: 1; height: 3;">
    <text style="height: 1;">Logs</text>
  </box>
</box>

<!-- tab=false means the element is visible when the key "tab" is absent in state (visible by default) -->
<box bind-show="tab=false" style="padding: 2;">
  <text style="height: 1;">Info tab content.</text>
</box>

<box bind-show="tab=logs" style="padding: 2;">
  <text style="height: 1;">Logs tab content.</text>
</box>
```

---

## 7. Text Input Fields (Input)

The `<input>` tag allows you to collect data typed by the user:

```html
<input bind-value="query" placeholder="Search..."
       style="height: 1; border-style: single; border-color: #38bdf8;"/>
<text bind-state="query" style="fg: #94a3b8; height: 1;"/>
```

* Use the `Tab` key to focus on the `<input>` element.
* Start typing — each character is saved to the state under the key defined in `bind-value` (e.g. `"query"`) **immediately, on every keystroke**, so any `bind-state` bound to the same key updates in real time. Predictive Echo also updates the view locally to hide network latency.
* The `Backspace` key deletes the last character (and updates the state).
* The `Enter` key does not "commit" the text (it is already saved live) — it triggers the `event-htmx` action on the field, if one is defined.

---

## 8. Images and Media

OxiTerm enables directly embedding vector graphics, animations, and video files:

```html
<img src="logo.svg"    alt="Project logo" style="width: 20; height: 10;"/>
<img src="bell.json"   alt="Vector bell animation" style="width: 12; height: 6;"/>
<video src="clip.mp4"  alt="Video presentation" style="width: 40; height: 20;"/>
```

* **Automatic Protocol Detection:** OxiTerm dynamically matches the graphic format to your terminal capabilities (Kitty Graphics Protocol → Sixel → Unicode character blocks `▀▄█`).
* **Formats:** SVG, PNG, JPG images and Lottie animations (`.json`) are supported.
* **Video:** Video playback requires the `ffmpeg` tool to be present in your environment's `PATH`.

---

## 9. Key Bindings

| Key | Action |
|---------|-----------|
| `Tab` / `↓` / `→` | Go to the next interactive element (focus) |
| `Shift + Tab` / `↑` / `←` | Return to the previous element |
| `Enter` | Activate the focused element |
| `PgUp` / `b` | Scroll view one page up |
| `PgDn` / `Space` | Scroll view one page down |
| Mouse wheel | Scroll the view by a few lines per notch (web + native SSH terminals) |
| `Q` / `q` | Close session and disconnect (SSH only; web clients ignore this) |

---

## 10. Page Navigation

You can switch entire screens by pointing to a `.thtml` file in the `event-htmx` action:

```html
<text event-htmx="settings.thtml" style="height: 1;">→ Go to settings</text>
```

> [!TIP]
> The session state (`StateManager`) is shared and **preserved** during navigation between `.thtml` pages. Variables set on one page will be available on the newly loaded page.

---

## 11. Web Session Management & Reconnection

When running OxiTerm applications over WebSockets (via browser clients), the platform provides robust connection and session persistence features:

* **Session Reattachment:** OxiTerm sessions persist on the server even if the network connection drops. The browser client resumes its session by sending the session token in the first message of the new connection. An address never carries the token: `session` in the address of the page or of `/ws` is ignored.
* **One tab, one session:** The token is kept in the tab's `sessionStorage`. A reload, "back" or a restored tab comes back to its session; a new tab, a duplicated tab, a link or a typed address starts a new one and leaves the sessions of other tabs alone. The visible URL only contains page parameters (e.g. `?page=settings.thtml`), so copying it shares no session.
* **A number for the App Server:** `?act=123456` (exactly six digits, given once; anything else is ignored) is removed from the address and handed to the App Server once, as the event `opened` (see [app-server-guide.md](app-server-guide.md)).
* **Auto-Reconnection:** If the WebSocket connection is temporarily lost, the client attempts to reconnect using an exponential backoff algorithm capped at 8 seconds.
* **Connection Takeover:** If a second connection resumes a session that is still connected (for example a tab whose old connection has not timed out yet), the new connection takes over the session. The old connection is notified via a `0xFF` byte and closed automatically, immediately disabling its reconnection loop to prevent loop-fighting over the socket channel.
* **Reattach Page Sync:** If a tab resumes its session while its address names another page than the session shows, the session navigates to the page of the address.

---

## 12. Integration with an External Application Server (App Server)

If your application requires complex business logic, database access, or external APIs, you can connect an external application server.

Run OxiTerm with the `OXITERM_APP_SERVER` and `OXITERM_APP_TOKEN` variables:
```bash
OXITERM_APP_SERVER=http://localhost:3000/events \
OXITERM_APP_TOKEN=<your-secret-token> \
oxiterm serve app.thtml
```

For every user action (`event-htmx`), OxiTerm will dispatch an asynchronous POST request in the background with the current state. The request includes an `Authorization: Bearer <token>` header — your App Server **must** verify it on every request:
```json
{
  "action": "save_profile",
  "state": { "username": "admin", "email": "user@example.com" },
  "session_id": 42,
  "username": "alice",
  "auth_method": "SshKey"
}
```

The App Server can return a `200 OK` response with a JSON object to apply a **State Patch** back to the active session state. If no state changes are required, it can return a `204 No Content` status.

For complete protocol details, examples in five frameworks (Python, Node.js, Rust), the patch limits, and the push endpoint (`POST /sessions/{id}/patch`), see [app-server-guide.md](app-server-guide.md).

---

## 13. Mobile Support & Responsive Design

OxiTerm features built-in support for responsive mobile interfaces using a unified web client page at `/`.

### Responsive Viewport Detection
Rather than using server-side redirects or cookies, the mobile layout selection operates dynamically:
* **Viewport Check:** On load, the web client detects the screen width. If the width is under `800px`, the client classifies the session as mobile.
* **Viewport Synchronization:** The client sends a `0x11` viewport configuration message to the server immediately after connecting, indicating the mobile status (`1` for mobile, `0` for desktop).
* **Dynamic Resizing:** If the client window size is resized across the `800px` threshold, the client sends another `0x11` message to notify the server of the viewport change.
* **Server-Side Hot-Reload:** Upon receiving the `0x11` message, the server triggers a `SwitchViewport` event, updates the session's mobile status flag (`is_mobile`), and reloads the current page.

To build a mobile-optimized view:
1. **Naming Convention:** Create a duplicate of your THTML file and add the `_mobile.thtml` suffix. For example, if your desktop file is `dashboard.thtml`, name the mobile file `dashboard_mobile.thtml`.
2. **Dynamic Fallback:** If a user accesses your app on a mobile device and `dashboard_mobile.thtml` exists, OxiTerm will automatically load it. If not, it will fallback to `dashboard.thtml`.
3. **Optimized Dimensions:** While desktop layouts typically use `80x24` grid dimensions, mobile layouts are optimized for a `48x30` grid to fit neatly on phone screens and provide comfortable tap target sizes for buttons.

---

## 14. Environment Variables

You can configure the server behavior using the following environment variables:

| Variable | Default | Description |
|---|---|---|
| `OXITERM_PORT` | `2222` | Port on which the SSH server listens |
| `OXITERM_HOST` | `0.0.0.0` | SSH listening IP address |
| `OXITERM_PASSWORD` | (none) | SSH login password (if set, enables password authentication) |
| `OXITERM_NO_AUTH` | `false` | Disables SSH authentication: the SSH `none` method is accepted, so `ssh` logs in without a password prompt (any password or key is accepted too). Required in dev mode when authorized_keys are missing; never on a reachable host |
| `OXITERM_WEB_PORT` | `8080` | HTTP/WebSocket server port for web browser access |
| `OXITERM_APP_SERVER` | (none) | URL of the external application server for event-htmx actions. `http`/`https` only; a host that is or resolves to a link-local or cloud-metadata address (`169.254.0.0/16`, `fe80::/10`, `100.100.100.200`, `fd00:ec2::254`, also as IPv4-mapped IPv6) is refused, and redirects are not followed. Loopback and private addresses are allowed (the App Server usually runs next to OxiTerm). Responses above 1 MiB are dropped. |
| `OXITERM_APP_TOKEN` | (none) | **Circuit breaker for the `/patch` push endpoint.** When set to a non-empty value, OxiTerm includes `Authorization: Bearer <token>` in every outgoing `/events` POST, and enables `POST /sessions/{id}/patch` for push patches from the App Server. **Unset or empty ⇒ the `/patch` endpoint returns 404 (disabled).** |
| `OXITERM_MAX_SESSIONS` | (config default) | Maximum number of concurrent sessions the server will hold |
| `OXITERM_MEDIA_BASE_URL` | (none) | Base path/URL used to resolve media (`src`) resources |
| `OXITERM_METRICS_HOST` | `127.0.0.1` | Bind host for the Prometheus metrics endpoint (standalone `oxiterm-server`) |
| `OXITERM_TRUSTED_PROXY` | (none) | IP of a trusted reverse proxy allowed to forward the authenticated user identity |
| `OXITERM_ALLOW_GUEST` | `false` | Allow unauthenticated ("guest") web access |
| `OXITERM_LOCAL_MODE` | `false` | Enable browser local mode (`?local=1`); same as `serve --local-mode` |
| `OXITERM_ALLOWED_HOSTS` | (none) | Comma-separated `host[:port]` values the `Host` header must match on `/ws` and the local-mode routes. Set it for a server on loopback or a LAN address: it is the defence against DNS rebinding. |
| `OXITERM_ALLOWED_ORIGINS` | (none) | Comma-separated full origins (`https://term.example.com`) whose pages may open `/ws` although they are not served by this server. See "WebSocket origin check" below. |
| `RUST_LOG` | `warn` | Server logging level (e.g. `debug`, `info`, `warn`, `error`) |

### WebSocket origin check

A browser lets any web page open a WebSocket to any server, carrying the user's cookies or the
login a reverse proxy adds. So `/ws` accepts a browser connection only from a page of the same
origin: the `Origin` header must name the same host and port as the `Host` header, and
`Sec-Fetch-Site` (when the browser sends it) must be `same-origin` or `none`. Otherwise the
upgrade gets `403`.

- The page served by OxiTerm itself (`/`) always passes.
- Native clients (`oxiterm-gui`, scripts) send no `Origin` and pass.
- A reverse proxy must pass the original `Host` header on (nginx: `proxy_set_header Host $host;`;
  Caddy and Cloudflare Tunnel do this by default). If it cannot, list the public origin in
  `OXITERM_ALLOWED_ORIGINS`, for example `OXITERM_ALLOWED_ORIGINS=https://term.example.com`.
- A page served from another origin that should drive OxiTerm goes into
  `OXITERM_ALLOWED_ORIGINS` too.
- `OXITERM_ALLOWED_ORIGINS=*` turns the check off. Do not use it on a server that users reach
  with a browser login: any site they visit could then type into their session.
- The origin check does not stop DNS rebinding (a rebound page has a matching `Host`). On
  loopback or a LAN address, also set `OXITERM_ALLOWED_HOSTS`.

A reattach token (the first message on `/ws`, kept by the browser in `sessionStorage`) only resumes a
web session for the same identity that opened it (same user name and authentication method); any
other caller gets a new session. SSH sessions are never resumed over `/ws`.

The page (`/`) cannot be shown in a frame, and a page that opened it keeps no handle to its window
(`Cross-Origin-Opener-Policy: same-origin`; browsers apply it on `https://` and on loopback only).

