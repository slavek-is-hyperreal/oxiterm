/* @ts-self-types="./oxiterm_local.d.ts" */

/**
 * The core running in the browser.
 */
export class LocalApp {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        LocalAppFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_localapp_free(ptr, 0);
    }
    /**
     * Action `id` failed (network, non-200): no response, like a dead App Server.
     * @param {number} id
     */
    action_failed(id) {
        wasm.localapp_action_failed(this.__wbg_ptr, id);
    }
    /**
     * The App Server answered action `id` with `json`. False when the text is not JSON.
     * @param {number} id
     * @param {string} json
     * @returns {boolean}
     */
    action_reply(id, json) {
        const val2 = +id;
        const ptr0 = passStringToWasm0(json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.localapp_action_reply(this.__wbg_ptr, val2, ptr0, len0);
        return ret !== 0;
    }
    /**
     * The bridge reports request `id`: kind 1 head (`status` = HTTP status), 2 body text,
     * 3 end, 4 error (`status` = 1 network, 2 timeout, 3 too large, 4 redirect, 6 bad response).
     * False for a stale id. Call `pump` afterwards.
     * @param {number} id
     * @param {number} kind
     * @param {number} status
     * @param {string} text
     * @returns {boolean}
     */
    http_event(id, kind, status, text) {
        const val2 = +id;
        const val3 = +kind;
        const val4 = +status;
        const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.localapp_http_event(this.__wbg_ptr, val2, val3, val4, ptr0, len0);
        return ret !== 0;
    }
    /**
     * Feeds one web-protocol input message (0x01/0x02/0x03/0x04/0x10/0x11/0x31).
     * @param {Uint8Array | number[]} bytes
     * @param {number} now_ms
     */
    input(bytes, now_ms) {
        const val2 = +now_ms;
        const ptr0 = passArray8ToWasm0(bytes, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.localapp_input(this.__wbg_ptr, ptr0, len0, val2);
    }
    /**
     * Re-emits media coordinates after the page cached a requested asset.
     */
    media_refresh() {
        wasm.localapp_media_refresh(this.__wbg_ptr);
    }
    /**
     * Hands a fetched diagram file (`assets/flow.mmd`) to the core's virtual file system.
     * @param {string} rel
     * @param {Uint8Array | number[]} bytes
     * @returns {boolean}
     */
    mount_asset(rel, bytes) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(rel, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(bytes, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.localapp_mount_asset(this.__wbg_ptr, ptr0, len0, ptr1, len1);
        return ret !== 0;
    }
    /**
     * `pages_json` is the server's page index (`{"pages": {"path": "THTML text", ...}, "dirs": [...]}`); times are
     * `performance.now()` milliseconds.
     * @param {string} pages_json
     * @param {string} start_page
     * @param {number} cols
     * @param {number} rows
     * @param {boolean} mobile
     * @param {boolean} actions
     * @param {string} app_token
     * @param {string} env_json
     * @param {number} now_ms
     */
    constructor(pages_json, start_page, cols, rows, mobile, actions, app_token, env_json, now_ms) {
        const val5 = +cols;
        const val6 = +rows;
        const val7 = +mobile;
        const val8 = +actions;
        const val9 = +now_ms;
        let ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3;
        try {
            ptr0 = passStringToWasm0(pages_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passStringToWasm0(start_page, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len1 = WASM_VECTOR_LEN;
            ptr2 = passStringToWasm0(app_token, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len2 = WASM_VECTOR_LEN;
            ptr3 = passStringToWasm0(env_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len3 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr3) { wasm.__wbindgen_free(ptr3, len3 * 1, 1); }
            if (ptr2) { wasm.__wbindgen_free(ptr2, len2 * 1, 1); }
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        const ret = wasm.localapp_new(ptr0, len0, ptr1, len1, val5, val6, val7, val8, ptr2, len2, ptr3, len3, val9);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        LocalAppFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Milliseconds until `pump` is next due, or `None` (`undefined` in JS) when idle.
     * @param {number} now_ms
     * @returns {number | undefined}
     */
    next_delay_ms(now_ms) {
        const ret = wasm.localapp_next_delay_ms(this.__wbg_ptr, now_ms);
        return ret[0] === 0 ? undefined : ret[1];
    }
    /**
     * Runs the loop (reply queue, tick) and paints the newest frame, if any, straight from
     * the display list: no wire encode, no inflate.
     * @param {WebTerminal} term
     * @param {number} now_ms
     */
    pump(term, now_ms) {
        _assertClass(term, WebTerminal);
        wasm.localapp_pump(this.__wbg_ptr, term.__wbg_ptr, now_ms);
    }
    /**
     * Repaints the last list (after a canvas resize that cleared the canvas).
     * @param {WebTerminal} term
     */
    repaint(term) {
        _assertClass(term, WebTerminal);
        wasm.localapp_repaint(this.__wbg_ptr, term.__wbg_ptr);
    }
    /**
     * The page script's last error (compile error, trap, refused capability) or `undefined`.
     * The page logs it to the console: in local mode the visitor runs the code themselves.
     * @returns {string | undefined}
     */
    script_error() {
        const ret = wasm.localapp_script_error(this.__wbg_ptr);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * Actions to forward to the proxy: `[{"id":n,"body":"<json payload>"}]`.
     * @returns {string}
     */
    take_actions() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.localapp_take_actions(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * `host:http` work for the page's `fetch` bridge, as JSON:
     * `[{"id":n,"op":"fetch","method","url","headers":[[name,value]],"body","stream","timeout_ms"}]`
     * and `{"id":n,"op":"cancel"}`. The URL was validated against the allowlist by the core.
     * @returns {string}
     */
    take_http() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.localapp_take_http(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * Side-channel messages since the last call: `[u32le len][bytes]` repeated. Same tags as
     * the WebSocket protocol (0x30, 0x33..0x35, 0x37, 0x21) plus local-only 0xE0.
     * @returns {Uint8Array}
     */
    take_messages() {
        const ret = wasm.localapp_take_messages(this.__wbg_ptr);
        var v1 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        return v1;
    }
}
if (Symbol.dispose) LocalApp.prototype[Symbol.dispose] = LocalApp.prototype.free;

/**
 * Static template playground WASM endpoint.
 */
export class Playground {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        PlaygroundFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_playground_free(ptr, 0);
    }
    /**
     * Mounts raw file contents to the static playground virtual filesystem cache.
     * @param {string} path
     * @param {Uint8Array | number[]} data
     */
    static mount_asset(path, data) {
        let ptr0, len0, ptr1, len1;
        try {
            ptr0 = passStringToWasm0(path, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            len0 = WASM_VECTOR_LEN;
            ptr1 = passArray8ToWasm0(data, wasm.__wbindgen_malloc);
            len1 = WASM_VECTOR_LEN;
        } catch (e) {
            if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
            if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
            throw e;
        }
        wasm.playground_mount_asset(ptr0, len0, ptr1, len1);
    }
    /**
     * Renders the given THTML document to either ANSI sequence or HTML.
     *
     * NOTE: Reactive dynamic states are not simulated or evaluated in this static
     * rendering playground mode. Consequently, nodes containing `bind-show` conditional show
     * attributes will default to being visible rather than being hidden.
     * @param {string} html_content
     * @param {number} width
     * @param {number} height
     * @param {string | null} [format]
     * @returns {string}
     */
    static render(html_content, width, height, format) {
        let deferred6_0;
        let deferred6_1;
        try {
            const val3 = +width;
            const val4 = +height;
            let ptr0, len0, ptr1, len1;
            try {
                ptr0 = passStringToWasm0(html_content, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len0 = WASM_VECTOR_LEN;
                ptr1 = isLikeNone(format) ? 0 : passStringToWasm0(format, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
                len1 = WASM_VECTOR_LEN;
            } catch (e) {
                if (ptr1) { wasm.__wbindgen_free(ptr1, len1 * 1, 1); }
                if (ptr0) { wasm.__wbindgen_free(ptr0, len0 * 1, 1); }
                throw e;
            }
            const ret = wasm.playground_render(ptr0, len0, val3, val4, ptr1, len1);
            var ptr5 = ret[0];
            var len5 = ret[1];
            if (ret[3]) {
                ptr5 = 0; len5 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred6_0 = ptr5;
            deferred6_1 = len5;
            return getStringFromWasm0(ptr5, len5);
        } finally {
            wasm.__wbindgen_free(deferred6_0, deferred6_1, 1);
        }
    }
}
if (Symbol.dispose) Playground.prototype[Symbol.dispose] = Playground.prototype.free;

/**
 * Canvas rendering WebTerminal WASM wrapper.
 */
export class WebTerminal {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        WebTerminalFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_webterminal_free(ptr, 0);
    }
    /**
     * Re-applies the device-pixel-ratio scale transform and font after a
     * canvas backing resize.
     *
     * `canvas.width` assignment resets ALL canvas 2D context state (transform
     * AND font). This must be called immediately after every backing resize so
     * that WASM coordinate math (which uses CSS-pixel units) maps correctly to
     * the device-pixel backing.
     * @param {number} dpr
     */
    apply_dpr_scale(dpr) {
        wasm.webterminal_apply_dpr_scale(this.__wbg_ptr, dpr);
    }
    /**
     * Resets the canvas sizing and fills background color.
     * @param {number} cols
     * @param {number} rows
     */
    clear(cols, rows) {
        wasm.webterminal_clear(this.__wbg_ptr, cols, rows);
    }
    /**
     * Closes all active streams (e.g. on WebSocket reconnect).
     */
    clear_streams() {
        wasm.webterminal_clear_streams(this.__wbg_ptr);
    }
    /**
     * Closes a stream and releases its `ImageBitmap` immediately.
     * @param {number} stream_id
     */
    close_stream(stream_id) {
        wasm.webterminal_close_stream(this.__wbg_ptr, stream_id);
    }
    /**
     * Renders incoming binary ANSI commands directly to the 2D canvas context.
     * @param {Uint8Array | number[]} bytes
     */
    draw_commands(bytes) {
        const ptr0 = passArray8ToWasm0(bytes, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.webterminal_draw_commands(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Paints a full display-list frame (OxiUI phase 3a) from its inflated wire payload.
     *
     * Repaints from scratch (the list starts with a full-viewport fill). The canvas is not
     * resized here: its size and DPR transform are owned by the JS `resizeTerminal`.
     * @param {Uint8Array | number[]} payload
     */
    draw_display_list(payload) {
        const ptr0 = passArray8ToWasm0(payload, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.webterminal_draw_display_list(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Returns the active character cell rendering width and height dimensions.
     * @returns {Float64Array}
     */
    get_char_dimensions() {
        const ret = wasm.webterminal_get_char_dimensions(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Creates a new `WebTerminal` canvas bridge.
     * @param {HTMLCanvasElement} canvas
     * @param {string} font
     * @param {number} line_height
     */
    constructor(canvas, font, line_height) {
        const val2 = +line_height;
        const ptr0 = passStringToWasm0(font, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.webterminal_new(canvas, ptr0, len0, val2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        WebTerminalFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Registers or replaces an open stream slot targeting `target_node` at `(x, y, w, h)` cells.
     * @param {number} stream_id
     * @param {number} target_node
     * @param {number} x
     * @param {number} y
     * @param {number} w
     * @param {number} h
     */
    open_stream(stream_id, target_node, x, y, w, h) {
        wasm.webterminal_open_stream(this.__wbg_ptr, stream_id, target_node, x, y, w, h);
    }
    /**
     * Repaints the active GUI display list (including streams in exact z-order), or paints
     * active stream rects onto the cell canvas when in cell mode.
     */
    repaint_streams() {
        wasm.webterminal_repaint_streams(this.__wbg_ptr);
    }
    /**
     * Updates the CSS-pixel cell dimensions used for coordinate mapping.
     *
     * Called after a backing-resize to inform WASM of the new cell size
     * (which may differ from the initial measurement when DPR changes).
     * @param {number} w
     * @param {number} h
     */
    set_char_dimensions(w, h) {
        wasm.webterminal_set_char_dimensions(this.__wbg_ptr, w, h);
    }
    /**
     * Records the face ids registered from `/oxiui/fonts.json` (or `local_fonts_json`) so bold
     * and italic runs pick the real styled face when available instead of synthesising.
     * @param {string} ids_csv
     */
    set_loaded_faces(ids_csv) {
        const ptr0 = passStringToWasm0(ids_csv, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.webterminal_set_loaded_faces(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Updates or clears a stream's clip rectangle in logical cell units.
     * @param {number} stream_id
     * @param {boolean} has_clip
     * @param {number} cx
     * @param {number} cy
     * @param {number} cw
     * @param {number} ch
     */
    set_stream_clip(stream_id, has_clip, cx, cy, cw, ch) {
        wasm.webterminal_set_stream_clip(this.__wbg_ptr, stream_id, has_clip, cx, cy, cw, ch);
    }
    /**
     * Stores the latest decoded `ImageBitmap` for `stream_id`, closing any previous bitmap.
     * @param {number} stream_id
     * @param {ImageBitmap} bitmap
     */
    set_stream_frame(stream_id, bitmap) {
        wasm.webterminal_set_stream_frame(this.__wbg_ptr, stream_id, bitmap);
    }
    /**
     * Updates a stream node's rectangle in logical cell units.
     * @param {number} stream_id
     * @param {number} x
     * @param {number} y
     * @param {number} w
     * @param {number} h
     */
    update_stream_rect(stream_id, x, y, w, h) {
        wasm.webterminal_update_stream_rect(this.__wbg_ptr, stream_id, x, y, w, h);
    }
}
if (Symbol.dispose) WebTerminal.prototype[Symbol.dispose] = WebTerminal.prototype.free;

/**
 * The bytes of an embedded face (`oxi-mono`, `oxi-sans`) for `new FontFace(id, bytes)`: the
 * core already carries them, so local mode never downloads them a second time.
 * @param {string} id
 * @returns {Uint8Array}
 */
export function local_font_bytes(id) {
    const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.local_font_bytes(ptr0, len0);
    var v2 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    return v2;
}

/**
 * `FontBundle::metrics()` as JSON: the same document `/oxiui/fonts.json` serves.
 * @returns {string}
 */
export function local_fonts_json() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.local_fonts_json();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg___wbindgen_is_undefined_be5b34249ff1fc15: function(arg0) {
            const ret = arg0 === undefined;
            return ret;
        },
        __wbg___wbindgen_throw_4c88d8bf264fd984: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_arcTo_a347b807c468785d: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5) {
            arg0.arcTo(arg1, arg2, arg3, arg4, arg5);
        }, arguments); },
        __wbg_beginPath_ab690dc0c7efe6dc: function(arg0) {
            arg0.beginPath();
        },
        __wbg_bezierCurveTo_fcaa1adffbe3419a: function(arg0, arg1, arg2, arg3, arg4, arg5, arg6) {
            arg0.bezierCurveTo(arg1, arg2, arg3, arg4, arg5, arg6);
        },
        __wbg_clip_26239db7c0b67972: function(arg0) {
            arg0.clip();
        },
        __wbg_closePath_e9e11e034c5d75a3: function(arg0) {
            arg0.closePath();
        },
        __wbg_close_b4ebb04d70c95184: function(arg0) {
            arg0.close();
        },
        __wbg_drawImage_2543f7ff238f9f80: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5) {
            arg0.drawImage(arg1, arg2, arg3, arg4, arg5);
        }, arguments); },
        __wbg_error_42166345ac3646a1: function(arg0, arg1) {
            console.error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_fillRect_e1f0b9915220348b: function(arg0, arg1, arg2, arg3, arg4) {
            arg0.fillRect(arg1, arg2, arg3, arg4);
        },
        __wbg_fillText_89d353a9ad9f4a1a: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            arg0.fillText(getStringFromWasm0(arg1, arg2), arg3, arg4);
        }, arguments); },
        __wbg_fill_cb36fe21a8d46cd7: function(arg0) {
            arg0.fill();
        },
        __wbg_getContext_d93f904b714852ae: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.getContext(getStringFromWasm0(arg1, arg2));
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_getItem_49556a3e59cfb688: function() { return handleError(function (arg0, arg1, arg2, arg3) {
            const ret = arg1.getItem(getStringFromWasm0(arg2, arg3));
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_height_a587c99454238459: function(arg0) {
            const ret = arg0.height;
            return ret;
        },
        __wbg_instanceof_CanvasRenderingContext2d_72a60be8aaadecab: function(arg0) {
            let result;
            try {
                result = arg0 instanceof CanvasRenderingContext2D;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_instanceof_Window_5cf453f5639aa1a2: function(arg0) {
            let result;
            try {
                result = arg0 instanceof Window;
            } catch (_) {
                result = false;
            }
            const ret = result;
            return ret;
        },
        __wbg_key_63ff854ef83f5a09: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg1.key(arg2 >>> 0);
            var ptr1 = isLikeNone(ret) ? 0 : passStringToWasm0(ret, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            var len1 = WASM_VECTOR_LEN;
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 1, len1, true);
            getDataViewMemory0().setInt32((arg0 >>> 0) + 4 * 0, ptr1, true);
        }, arguments); },
        __wbg_length_ea72997cbff8f351: function() { return handleError(function (arg0) {
            const ret = arg0.length;
            return ret;
        }, arguments); },
        __wbg_lineTo_91262b25fb37c461: function(arg0, arg1, arg2) {
            arg0.lineTo(arg1, arg2);
        },
        __wbg_localStorage_6827cfe6db14a9f6: function() { return handleError(function (arg0) {
            const ret = arg0.localStorage;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        }, arguments); },
        __wbg_measureText_d831259b682a3f7d: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = arg0.measureText(getStringFromWasm0(arg1, arg2));
            return ret;
        }, arguments); },
        __wbg_moveTo_b4cd3b0b7e1585a5: function(arg0, arg1, arg2) {
            arg0.moveTo(arg1, arg2);
        },
        __wbg_quadraticCurveTo_f9dba59fd1d7d276: function(arg0, arg1, arg2, arg3, arg4) {
            arg0.quadraticCurveTo(arg1, arg2, arg3, arg4);
        },
        __wbg_rect_ab5601e64afdbc33: function(arg0, arg1, arg2, arg3, arg4) {
            arg0.rect(arg1, arg2, arg3, arg4);
        },
        __wbg_removeItem_6db621e167d16a1c: function() { return handleError(function (arg0, arg1, arg2) {
            arg0.removeItem(getStringFromWasm0(arg1, arg2));
        }, arguments); },
        __wbg_restore_f322d9dcee2d3472: function(arg0) {
            arg0.restore();
        },
        __wbg_save_1375b4c2f3596b8b: function(arg0) {
            arg0.save();
        },
        __wbg_setItem_cfa3cb31f271776a: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4) {
            arg0.setItem(getStringFromWasm0(arg1, arg2), getStringFromWasm0(arg3, arg4));
        }, arguments); },
        __wbg_setTransform_ee8f5d076fcdec0f: function() { return handleError(function (arg0, arg1, arg2, arg3, arg4, arg5, arg6) {
            arg0.setTransform(arg1, arg2, arg3, arg4, arg5, arg6);
        }, arguments); },
        __wbg_set_fillStyle_95fde67582a9c695: function(arg0, arg1, arg2) {
            arg0.fillStyle = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_font_aa0c0c514c73a5fa: function(arg0, arg1, arg2) {
            arg0.font = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_height_ae0610d318c3428c: function(arg0, arg1) {
            arg0.height = arg1 >>> 0;
        },
        __wbg_set_lineWidth_12f039d09cd36dad: function(arg0, arg1) {
            arg0.lineWidth = arg1;
        },
        __wbg_set_strokeStyle_b90c8a6e0d37c80d: function(arg0, arg1, arg2) {
            arg0.strokeStyle = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_textBaseline_ff2e3c5c84684b23: function(arg0, arg1, arg2) {
            arg0.textBaseline = getStringFromWasm0(arg1, arg2);
        },
        __wbg_set_width_5f89a551b5472887: function(arg0, arg1) {
            arg0.width = arg1 >>> 0;
        },
        __wbg_static_accessor_GLOBAL_THIS_003ee833af9699fc: function() {
            const ret = typeof globalThis === 'undefined' ? undefined : globalThis;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_static_accessor_GLOBAL_e4293fb22cbe77da: function() {
            const ret = typeof global === 'undefined' ? undefined : global;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_static_accessor_SELF_53bb20457401453d: function() {
            const ret = typeof self === 'undefined' ? undefined : self;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_static_accessor_WINDOW_b5e0810bfecb7feb: function() {
            const ret = typeof window === 'undefined' ? undefined : window;
            return isLikeNone(ret) ? 0 : addToExternrefTable0(ret);
        },
        __wbg_stroke_19fa3f3ec093bc25: function(arg0) {
            arg0.stroke();
        },
        __wbg_width_28f5533f1b3b5abc: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbg_width_f84552448726a9a9: function(arg0) {
            const ret = arg0.width;
            return ret;
        },
        __wbindgen_generic_0000000000000001: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            table.set(0, undefined);
            table.set(1024, undefined);
            table.set(1025, null);
            table.set(1026, true);
            table.set(1027, false);
        },
    };
    return {
        __proto__: null,
        "./oxiterm_local_bg.js": import0,
    };
}

const LocalAppFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_localapp_free(ptr, 1));
const PlaygroundFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_playground_free(ptr, 1));
const WebTerminalFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_webterminal_free(ptr, 1));

function addToExternrefTable0(obj) {
    const idx = wasm.__externref_table_alloc();
    wasm.__wbindgen_externrefs.set(idx, obj);
    return idx;
}

function _assertClass(instance, klass) {
    if (!(instance instanceof klass)) {
        throw new Error(`expected instance of ${klass.name}`);
    }
}

function getArrayF64FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat64ArrayMemory0().subarray(ptr / 8, ptr / 8 + len);
}

function getArrayU8FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint8ArrayMemory0().subarray(ptr / 1, ptr / 1 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
}

let cachedFloat64ArrayMemory0 = null;
function getFloat64ArrayMemory0() {
    if (cachedFloat64ArrayMemory0 === null || cachedFloat64ArrayMemory0.byteLength === 0) {
        cachedFloat64ArrayMemory0 = new Float64Array(wasm.memory.buffer);
    }
    return cachedFloat64ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return decodeText(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        const idx = addToExternrefTable0(e);
        wasm.__wbindgen_exn_store(idx);
    }
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(bytes) {
    numBytesDecoded += bytes.length;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true });
        cachedTextDecoder.decode();
        numBytesDecoded = bytes.length;
    }
    return cachedTextDecoder.decode(bytes);
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedFloat64ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

let __wbg_init_promise;
async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;
    if (__wbg_init_promise === undefined) {
        __wbg_init_promise = __wbg_init_once(module_or_path);
        __wbg_init_promise.catch(() => { __wbg_init_promise = undefined; });
    }
    return __wbg_init_promise;
}

async function __wbg_init_once(module_or_path) {

    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('oxiterm_local_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
