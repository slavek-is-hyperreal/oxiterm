/* tslint:disable */
/* eslint-disable */

/**
 * The core running in the browser.
 */
export class LocalApp {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Action `id` failed (network, non-200): no response, like a dead App Server.
     */
    action_failed(id: number): void;
    /**
     * The App Server answered action `id` with `json`. False when the text is not JSON.
     */
    action_reply(id: number, json: string): boolean;
    /**
     * The bridge reports request `id`: kind 1 head (`status` = HTTP status), 2 body text,
     * 3 end, 4 error (`status` = 1 network, 2 timeout, 3 too large, 4 redirect, 6 bad response).
     * False for a stale id. Call `pump` afterwards.
     */
    http_event(id: number, kind: number, status: number, text: string): boolean;
    /**
     * Feeds one web-protocol input message (0x01/0x02/0x03/0x04/0x10/0x11/0x31).
     */
    input(bytes: Uint8Array | number[], now_ms: number): void;
    /**
     * Re-emits media coordinates after the page cached a requested asset.
     */
    media_refresh(): void;
    /**
     * Hands a fetched diagram file (`assets/flow.mmd`) to the core's virtual file system.
     */
    mount_asset(rel: string, bytes: Uint8Array | number[]): boolean;
    /**
     * `pages_json` is the server's page index (`{"pages": {"path": "THTML text", ...}, "dirs": [...]}`); times are
     * `performance.now()` milliseconds.
     */
    constructor(pages_json: string, start_page: string, cols: number, rows: number, mobile: boolean, actions: boolean, app_token: string, env_json: string, now_ms: number);
    /**
     * Milliseconds until `pump` is next due, or `None` (`undefined` in JS) when idle.
     */
    next_delay_ms(now_ms: number): number | undefined;
    /**
     * Runs the loop (reply queue, tick) and paints the newest frame, if any, straight from
     * the display list: no wire encode, no inflate.
     */
    pump(term: WebTerminal, now_ms: number): void;
    /**
     * Repaints the last list (after a canvas resize that cleared the canvas).
     */
    repaint(term: WebTerminal): void;
    /**
     * The page script's last error (compile error, trap, refused capability) or `undefined`.
     * The page logs it to the console: in local mode the visitor runs the code themselves.
     */
    script_error(): string | undefined;
    /**
     * Actions to forward to the proxy: `[{"id":n,"body":"<json payload>"}]`.
     */
    take_actions(): string;
    /**
     * `host:http` work for the page's `fetch` bridge, as JSON:
     * `[{"id":n,"op":"fetch","method","url","headers":[[name,value]],"body","stream","timeout_ms"}]`
     * and `{"id":n,"op":"cancel"}`. The URL was validated against the allowlist by the core.
     */
    take_http(): string;
    /**
     * Side-channel messages since the last call: `[u32le len][bytes]` repeated. Same tags as
     * the WebSocket protocol (0x30, 0x33..0x35, 0x37, 0x21) plus local-only 0xE0.
     */
    take_messages(): Uint8Array;
}

/**
 * Static template playground WASM endpoint.
 */
export class Playground {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Mounts raw file contents to the static playground virtual filesystem cache.
     */
    static mount_asset(path: string, data: Uint8Array | number[]): void;
    /**
     * Renders the given THTML document to either ANSI sequence or HTML.
     *
     * NOTE: Reactive dynamic states are not simulated or evaluated in this static
     * rendering playground mode. Consequently, nodes containing `bind-show` conditional show
     * attributes will default to being visible rather than being hidden.
     */
    static render(html_content: string, width: number, height: number, format?: string | null): string;
}

/**
 * Canvas rendering WebTerminal WASM wrapper.
 */
export class WebTerminal {
    free(): void;
    [Symbol.dispose](): void;
    /**
     * Re-applies the device-pixel-ratio scale transform and font after a
     * canvas backing resize.
     *
     * `canvas.width` assignment resets ALL canvas 2D context state (transform
     * AND font). This must be called immediately after every backing resize so
     * that WASM coordinate math (which uses CSS-pixel units) maps correctly to
     * the device-pixel backing.
     */
    apply_dpr_scale(dpr: number): void;
    /**
     * Resets the canvas sizing and fills background color.
     */
    clear(cols: number, rows: number): void;
    /**
     * Closes all active streams (e.g. on WebSocket reconnect).
     */
    clear_streams(): void;
    /**
     * Closes a stream and releases its `ImageBitmap` immediately.
     */
    close_stream(stream_id: number): void;
    /**
     * Renders incoming binary ANSI commands directly to the 2D canvas context.
     */
    draw_commands(bytes: Uint8Array | number[]): void;
    /**
     * Paints a full display-list frame (OxiUI phase 3a) from its inflated wire payload.
     *
     * Repaints from scratch (the list starts with a full-viewport fill). The canvas is not
     * resized here: its size and DPR transform are owned by the JS `resizeTerminal`.
     */
    draw_display_list(payload: Uint8Array | number[]): void;
    /**
     * Returns the active character cell rendering width and height dimensions.
     */
    get_char_dimensions(): Float64Array;
    /**
     * Creates a new `WebTerminal` canvas bridge.
     */
    constructor(canvas: HTMLCanvasElement, font: string, line_height: number);
    /**
     * Registers or replaces an open stream slot targeting `target_node` at `(x, y, w, h)` cells.
     */
    open_stream(stream_id: number, target_node: number, x: number, y: number, w: number, h: number): void;
    /**
     * Repaints the active GUI display list (including streams in exact z-order), or paints
     * active stream rects onto the cell canvas when in cell mode.
     */
    repaint_streams(): void;
    /**
     * Updates the CSS-pixel cell dimensions used for coordinate mapping.
     *
     * Called after a backing-resize to inform WASM of the new cell size
     * (which may differ from the initial measurement when DPR changes).
     */
    set_char_dimensions(w: number, h: number): void;
    /**
     * Records the face ids registered from `/oxiui/fonts.json` (or `local_fonts_json`) so bold
     * and italic runs pick the real styled face when available instead of synthesising.
     */
    set_loaded_faces(ids_csv: string): void;
    /**
     * Updates or clears a stream's clip rectangle in logical cell units.
     */
    set_stream_clip(stream_id: number, has_clip: boolean, cx: number, cy: number, cw: number, ch: number): void;
    /**
     * Stores the latest decoded `ImageBitmap` for `stream_id`, closing any previous bitmap.
     */
    set_stream_frame(stream_id: number, bitmap: ImageBitmap): void;
    /**
     * Updates a stream node's rectangle in logical cell units.
     */
    update_stream_rect(stream_id: number, x: number, y: number, w: number, h: number): void;
}

/**
 * The bytes of an embedded face (`oxi-mono`, `oxi-sans`) for `new FontFace(id, bytes)`: the
 * core already carries them, so local mode never downloads them a second time.
 */
export function local_font_bytes(id: string): Uint8Array;

/**
 * `FontBundle::metrics()` as JSON: the same document `/oxiui/fonts.json` serves.
 */
export function local_fonts_json(): string;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_localapp_free: (a: number, b: number) => void;
    readonly __wbg_playground_free: (a: number, b: number) => void;
    readonly __wbg_webterminal_free: (a: number, b: number) => void;
    readonly local_font_bytes: (a: number, b: number) => [number, number];
    readonly local_fonts_json: () => [number, number];
    readonly localapp_action_failed: (a: number, b: number) => void;
    readonly localapp_action_reply: (a: number, b: number, c: number, d: number) => number;
    readonly localapp_http_event: (a: number, b: number, c: number, d: number, e: number, f: number) => number;
    readonly localapp_input: (a: number, b: number, c: number, d: number) => void;
    readonly localapp_media_refresh: (a: number) => void;
    readonly localapp_mount_asset: (a: number, b: number, c: number, d: number, e: number) => number;
    readonly localapp_new: (a: number, b: number, c: number, d: number, e: number, f: number, g: number, h: number, i: number, j: number, k: number, l: number, m: number) => [number, number, number];
    readonly localapp_next_delay_ms: (a: number, b: number) => [number, number];
    readonly localapp_pump: (a: number, b: number, c: number) => void;
    readonly localapp_repaint: (a: number, b: number) => void;
    readonly localapp_script_error: (a: number) => [number, number];
    readonly localapp_take_actions: (a: number) => [number, number];
    readonly localapp_take_http: (a: number) => [number, number];
    readonly localapp_take_messages: (a: number) => [number, number];
    readonly playground_mount_asset: (a: number, b: number, c: number, d: number) => void;
    readonly playground_render: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly webterminal_apply_dpr_scale: (a: number, b: number) => void;
    readonly webterminal_clear: (a: number, b: number, c: number) => void;
    readonly webterminal_clear_streams: (a: number) => void;
    readonly webterminal_close_stream: (a: number, b: number) => void;
    readonly webterminal_draw_commands: (a: number, b: number, c: number) => [number, number];
    readonly webterminal_draw_display_list: (a: number, b: number, c: number) => [number, number];
    readonly webterminal_get_char_dimensions: (a: number) => [number, number];
    readonly webterminal_new: (a: any, b: number, c: number, d: number) => [number, number, number];
    readonly webterminal_open_stream: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly webterminal_repaint_streams: (a: number) => void;
    readonly webterminal_set_char_dimensions: (a: number, b: number, c: number) => void;
    readonly webterminal_set_loaded_faces: (a: number, b: number, c: number) => void;
    readonly webterminal_set_stream_clip: (a: number, b: number, c: number, d: number, e: number, f: number, g: number) => void;
    readonly webterminal_set_stream_frame: (a: number, b: number, c: any) => void;
    readonly webterminal_update_stream_rect: (a: number, b: number, c: number, d: number, e: number, f: number) => void;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
