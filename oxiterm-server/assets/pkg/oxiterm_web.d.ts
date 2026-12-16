/* tslint:disable */
/* eslint-disable */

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

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_playground_free: (a: number, b: number) => void;
    readonly __wbg_webterminal_free: (a: number, b: number) => void;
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
