/* C host implementation for OxiScript `--target micro` (ESP32-S3 / FreeRTOS).
 *
 * Implements the `oxih_*` contract of oxihost.h without Rust:
 *   - `host:log@1`: full UTF-8 validation, `oxiscript_abi::sanitize::sanitize_log_bounded`
 *     escaping (C0, DEL, C1, bidi/invisible controls; preserving U+200C ZWNJ and U+200D ZWJ),
 *     1024-byte line cap, and per-turn budget (64 lines / 16 KiB per turn).
 *   - `host:state@1`: in-RAM key/value store with the same `StateLimits` (256 keys, 64 KiB
 *     namespace quota, 256-byte keys, 16 KiB strings, 256 slots) and status codes (0 OK,
 *     1 BUFFER_TOO_SMALL, 2 DENIED, 16 NOT_SET, 17 TYPE_MISMATCH, 18 LIMIT). Callbacks
 *     (`watch`) are rejected at build/open time.
 *   - Other host interfaces are rejected at open time (and at build time by `oxiscript-native`).
 *   - Stack guard (`__cyg_profile_func_enter` on w2c2-generated C) and timeout flag checks.
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "esp_cpu.h"
#include "oxihost.h"
#include "oxi_micro.h"

#define OXI_LOG_MAX_LINE 1024u
#define OXI_LOG_MAX_LINES_PER_TURN 64u
#define OXI_LOG_MAX_BYTES_PER_TURN (16u * 1024u)
#define OXI_MAX_HOST_PAYLOAD (64u * 1024u)
#define OXI_RESERVED_LOW_BYTES 1024u

#define OXI_STATUS_OK 0
#define OXI_STATUS_BUFFER_TOO_SMALL 1
#define OXI_STATUS_DENIED 2
#define OXI_STATUS_NOT_SET 16
#define OXI_STATUS_TYPE_MISMATCH 17
#define OXI_STATUS_LIMIT 18

#define OXI_STATE_MAX_KEYS 256u
#define OXI_STATE_MAX_NS_BYTES (64u * 1024u)
#define OXI_STATE_MAX_KEY_LEN 256u
#define OXI_STATE_MAX_STR_LEN (16u * 1024u)
#define OXI_STATE_MAX_SLOTS 256u

#define OXI_MAX_NEEDS 32u
#define OXI_MAX_IMPS 4096u

volatile int g_oxi_timed_out = 0;
volatile uintptr_t g_oxi_stack_limit = 0;

static const char* const GUEST_KIND[] = {
    "none", "unreachable", "overflow", "div_by_zero", "bounds",
    "bad_cast", "null_deref", "out_of_memory", "assert", "bad_utf8", "panic"
};

enum CapKind {
    CAP_NONE = 0,
    CAP_LOG = 1,
    CAP_STATE = 2
};

enum ImpKind {
    IMP_NONE = 0,
    IMP_LOG_WRITE = 1,
    IMP_STATE_OPEN = 2,
    IMP_STATE_GET_I64 = 3,
    IMP_STATE_SET_I64 = 4,
    IMP_STATE_GET_F64 = 5,
    IMP_STATE_SET_F64 = 6,
    IMP_STATE_READ_STR = 7,
    IMP_STATE_WRITE_STR = 8
};

enum PendingKind {
    PENDING_NONE = 0,
    PENDING_BAD_ARG = 1,
    PENDING_DENIED = 2,
    PENDING_FAILURE = 3
};

enum StateValKind {
    SVAL_NONE = 0,
    SVAL_I64 = 1,
    SVAL_F64 = 2,
    SVAL_STR = 3
};

typedef struct {
    uint8_t used;
    char* key;
    uint32_t key_len;
} StateSlot;

typedef struct {
    uint8_t used;
    char* key;
    uint32_t key_len;
    uint8_t kind;
    uint64_t num_bits;
    char* str_val;
    uint32_t str_len;
} StateEntry;

typedef struct {
    StateSlot slots[OXI_STATE_MAX_SLOTS];
    uint32_t n_slots;
    StateEntry entries[OXI_STATE_MAX_KEYS];
    uint32_t n_entries;
    uint32_t total_bytes;
} StateStore;

typedef struct {
    uint8_t kind;
    uint32_t handle;
} CapSlot;

typedef struct {
    uint8_t ci;
    uint8_t kind;
} ImpSlot;

static CapSlot g_caps[OXI_MAX_NEEDS];
static uint32_t g_n_caps = 0;
static ImpSlot* g_imps = NULL;
static uint32_t g_n_imps = 0;

static uint32_t g_log_lines = 0;
static uint32_t g_log_bytes = 0;

static uint8_t g_pending_kind = PENDING_NONE;
static const char* g_pending_iface = "";
static const char* g_pending_func = "";

static StateStore* g_state = NULL;

/* Compiler-inserted function entry/exit hooks for generated w2c2 code (`-finstrument-functions`). */
void __attribute__((no_instrument_function)) __cyg_profile_func_enter(void* this_fn, void* call_site) {
    uintptr_t sp = (uintptr_t)esp_cpu_get_sp();
    (void)this_fn;
    (void)call_site;
    if (__builtin_expect(g_oxi_timed_out != 0, 0)) {
        oxi_micro_timeout_trap();
    }
    if (__builtin_expect(g_oxi_stack_limit != 0 && sp < g_oxi_stack_limit, 0)) {
        oxi_micro_stack_trap();
    }
}

void __attribute__((no_instrument_function)) __cyg_profile_func_exit(void* this_fn, void* call_site) {
    (void)this_fn;
    (void)call_site;
}

static void free_state_store(void) {
    uint32_t i;
    if (!g_state) return;
    for (i = 0; i < OXI_STATE_MAX_SLOTS; i++) {
        if (g_state->slots[i].used) {
            free(g_state->slots[i].key);
        }
    }
    for (i = 0; i < OXI_STATE_MAX_KEYS; i++) {
        if (g_state->entries[i].used) {
            free(g_state->entries[i].key);
            free(g_state->entries[i].str_val);
        }
    }
    free(g_state);
    g_state = NULL;
}

void oxih_micro_reset(void) {
    g_oxi_timed_out = 0;
    g_oxi_stack_limit = 0;
    free_state_store();
    memset(g_caps, 0, sizeof g_caps);
    g_n_caps = 0;
    free(g_imps);
    g_imps = NULL;
    g_n_imps = 0;
    g_log_lines = 0;
    g_log_bytes = 0;
    g_pending_kind = PENDING_NONE;
    g_pending_iface = "";
    g_pending_func = "";
}

int oxih_open(const char* const* needs, uint32_t n_needs, const char* const* imp_mod, const char* const* imp_name,
              uint32_t n_imps, uint32_t* handles, uint32_t* imp_ids) {
    uint32_t i;
    int need_state = 0;
    oxih_micro_reset();
    if (n_needs > OXI_MAX_NEEDS || n_imps > OXI_MAX_IMPS) return 1;
    if ((n_needs > 0u && (!needs || !handles)) || (n_imps > 0u && (!imp_mod || !imp_name || !imp_ids))) return 1;
    for (i = 0; i < n_needs; i++) {
        uint8_t kind = CAP_NONE;
        if (!needs[i]) {
            oxih_micro_reset();
            return 1;
        }
        if (strcmp(needs[i], "host:log@1") == 0) {
            kind = CAP_LOG;
        } else if (strcmp(needs[i], "host:state@1") == 0) {
            kind = CAP_STATE;
            need_state = 1;
        } else {
            oxih_micro_reset();
            return 2; /* host interface not supported on micro */
        }
        g_caps[i].kind = kind;
        g_caps[i].handle = 0x5EED0001u + i;
        handles[i] = g_caps[i].handle;
        g_n_caps++;
    }
    if (need_state) {
        g_state = (StateStore*)calloc(1, sizeof(StateStore));
        if (!g_state) {
            oxih_micro_reset();
            return 100;
        }
    }
    if (n_imps > 0u) {
        g_imps = (ImpSlot*)calloc((size_t)n_imps, sizeof(ImpSlot));
        if (!g_imps) {
            oxih_micro_reset();
            return 100;
        }
    }
    for (i = 0; i < n_imps; i++) {
        uint32_t ci;
        uint8_t imp_kind = IMP_NONE;
        const char* mod = imp_mod[i];
        const char* name = imp_name[i];
        if (!mod || !name) {
            oxih_micro_reset();
            return 3;
        }
        for (ci = 0; ci < g_n_caps; ci++) {
            const char* expected = (g_caps[ci].kind == CAP_LOG) ? "host:log@1" : "host:state@1";
            if (strcmp(mod, expected) == 0) break;
        }
        if (ci == g_n_caps) {
            oxih_micro_reset();
            return 4;
        }
        if (g_caps[ci].kind == CAP_LOG) {
            if (strcmp(name, "write") == 0) imp_kind = IMP_LOG_WRITE;
            else {
                oxih_micro_reset();
                return 5;
            }
        } else if (g_caps[ci].kind == CAP_STATE) {
            if (strcmp(name, "open") == 0) imp_kind = IMP_STATE_OPEN;
            else if (strcmp(name, "get_i64") == 0) imp_kind = IMP_STATE_GET_I64;
            else if (strcmp(name, "set_i64") == 0) imp_kind = IMP_STATE_SET_I64;
            else if (strcmp(name, "get_f64") == 0) imp_kind = IMP_STATE_GET_F64;
            else if (strcmp(name, "set_f64") == 0) imp_kind = IMP_STATE_SET_F64;
            else if (strcmp(name, "read_str") == 0) imp_kind = IMP_STATE_READ_STR;
            else if (strcmp(name, "write_str") == 0) imp_kind = IMP_STATE_WRITE_STR;
            else if (strcmp(name, "watch") == 0) {
                oxih_micro_reset();
                return 6;
            } else {
                oxih_micro_reset();
                return 5;
            }
        }
        g_imps[i].ci = (uint8_t)ci;
        g_imps[i].kind = imp_kind;
        imp_ids[i] = i;
        g_n_imps++;
    }
    return 0;
}

void oxih_begin_turn(void) {
    g_log_lines = 0;
    g_log_bytes = 0;
}

void oxih_end_turn(void) {}

void oxih_set_mode(int stream, int collect) {
    (void)stream;
    (void)collect;
}

/* Decode one UTF-8 code point starting at *idx. Returns 1 on valid UTF-8, 0 on error. */
static int utf8_decode_one(const uint8_t* s, uint32_t len, uint32_t* idx, uint32_t* out_cp) {
    uint32_t i = *idx;
    uint8_t b0;
    if (i >= len) return 0;
    b0 = s[i];
    if (b0 < 0x80u) {
        *out_cp = b0;
        *idx = i + 1u;
        return 1;
    }
    if ((b0 & 0xE0u) == 0xC0u) {
        uint8_t b1;
        uint32_t cp;
        if (len - i < 2u) return 0;
        b1 = s[i + 1u];
        if ((b1 & 0xC0u) != 0x80u) return 0;
        cp = ((uint32_t)(b0 & 0x1Fu) << 6) | (uint32_t)(b1 & 0x3Fu);
        if (cp < 0x80u) return 0;
        *out_cp = cp;
        *idx = i + 2u;
        return 1;
    }
    if ((b0 & 0xF0u) == 0xE0u) {
        uint8_t b1, b2;
        uint32_t cp;
        if (len - i < 3u) return 0;
        b1 = s[i + 1u];
        b2 = s[i + 2u];
        if ((b1 & 0xC0u) != 0x80u || (b2 & 0xC0u) != 0x80u) return 0;
        cp = ((uint32_t)(b0 & 0x0Fu) << 12) | ((uint32_t)(b1 & 0x3Fu) << 6) | (uint32_t)(b2 & 0x3Fu);
        if (cp < 0x800u || (cp >= 0xD800u && cp <= 0xDFFFu)) return 0;
        *out_cp = cp;
        *idx = i + 3u;
        return 1;
    }
    if ((b0 & 0xF8u) == 0xF0u) {
        uint8_t b1, b2, b3;
        uint32_t cp;
        if (len - i < 4u) return 0;
        b1 = s[i + 1u];
        b2 = s[i + 2u];
        b3 = s[i + 3u];
        if ((b1 & 0xC0u) != 0x80u || (b2 & 0xC0u) != 0x80u || (b3 & 0xC0u) != 0x80u) return 0;
        cp = ((uint32_t)(b0 & 0x07u) << 18) | ((uint32_t)(b1 & 0x3Fu) << 12) |
             ((uint32_t)(b2 & 0x3Fu) << 6) | (uint32_t)(b3 & 0x3Fu);
        if (cp < 0x10000u || cp > 0x10FFFFu) return 0;
        *out_cp = cp;
        *idx = i + 4u;
        return 1;
    }
    return 0;
}

static int utf8_valid(const uint8_t* s, uint32_t len) {
    uint32_t i = 0;
    uint32_t cp = 0;
    while (i < len) {
        if (!utf8_decode_one(s, len, &i, &cp)) return 0;
    }
    return 1;
}

/* Exact match for `oxiscript_abi::sanitize::is_unsafe_log_char`:
 * escapes C0/DEL/C1 controls, bidi controls, invisible format chars and Unicode line/paragraph
 * separators, while preserving U+200C (ZWNJ) and U+200D (ZWJ). */
static int is_unsafe_log_cp(uint32_t cp) {
    if (cp <= 0x1Fu || (cp >= 0x7Fu && cp <= 0x9Fu)) return 1;
    if (cp == 0x00ADu || cp == 0x061Cu || cp == 0x180Eu) return 1;
    if (cp == 0x200Bu || cp == 0x200Eu || cp == 0x200Fu) return 1;
    if (cp >= 0x2028u && cp <= 0x202Eu) return 1;
    if (cp >= 0x2060u && cp <= 0x2064u) return 1;
    if (cp >= 0x2066u && cp <= 0x206Fu) return 1;
    if (cp == 0xFEFFu) return 1;
    if (cp >= 0xFFF9u && cp <= 0xFFFBu) return 1;
    if (cp >= 0xE0000u && cp <= 0xE007Fu) return 1;
    return 0;
}

static uint32_t sanitize_log_bounded(const uint8_t* src, uint32_t src_len, char* dst, uint32_t max_bytes) {
    uint32_t idx = 0;
    uint32_t out_len = 0;
    while (idx < src_len) {
        uint32_t start = idx;
        uint32_t cp = 0;
        char esc[16];
        uint32_t piece_len;
        const char* piece;
        if (!utf8_decode_one(src, src_len, &idx, &cp)) break;
        if (is_unsafe_log_cp(cp)) {
            int n;
            if (cp < 0x100u) {
                n = snprintf(esc, sizeof esc, "\\x%02x", (unsigned)cp);
            } else {
                n = snprintf(esc, sizeof esc, "\\u{%x}", (unsigned)cp);
            }
            if (n <= 0) break;
            piece = esc;
            piece_len = (uint32_t)n;
        } else {
            piece = (const char*)(src + start);
            piece_len = idx - start;
        }
        if (out_len + piece_len > max_bytes) break;
        memcpy(dst + out_len, piece, piece_len);
        out_len += piece_len;
    }
    dst[out_len] = '\0';
    return out_len;
}

static int region_ok(const uint8_t* mem, uint32_t ptr, uint32_t len, uint64_t mem_len) {
    if (len == 0u) return 1;
    if (!mem) return 0;
    if (ptr < OXI_RESERVED_LOW_BYTES) return 0;
    return (uint64_t)ptr + (uint64_t)len <= mem_len;
}

static int trap_bad_arg(void) {
    g_pending_kind = PENDING_BAD_ARG;
    return 1;
}

static int trap_denied(const char* iface, const char* func) {
    g_pending_kind = PENDING_DENIED;
    g_pending_iface = iface;
    g_pending_func = func;
    return 1;
}

static int trap_failure(void) {
    g_pending_kind = PENDING_FAILURE;
    return 1;
}

static uint32_t slot_handle_from_idx(uint32_t idx) {
    return 0x20001u + idx;
}

static const StateSlot* lookup_slot(uint32_t handle) {
    uint32_t idx;
    if (!g_state || handle < 0x20001u) return NULL;
    idx = handle - 0x20001u;
    if (idx >= OXI_STATE_MAX_SLOTS || !g_state->slots[idx].used) return NULL;
    return &g_state->slots[idx];
}

static int find_entry(const char* key, uint32_t key_len) {
    uint32_t i;
    if (!g_state) return -1;
    for (i = 0; i < OXI_STATE_MAX_KEYS; i++) {
        if (g_state->entries[i].used && g_state->entries[i].key_len == key_len &&
            memcmp(g_state->entries[i].key, key, key_len) == 0) {
            return (int)i;
        }
    }
    return -1;
}

static uint32_t entry_val_size(const StateEntry* e) {
    return (e->kind == SVAL_STR) ? e->str_len : 8u;
}

static int state_set_value(const StateSlot* slot, uint8_t kind, uint64_t num_bits, const uint8_t* str_bytes, uint32_t str_len) {
    int ei;
    uint32_t val_size = (kind == SVAL_STR) ? str_len : 8u;
    uint32_t old_bytes = 0;
    uint32_t new_bytes;
    StateEntry* e = NULL;
    char* str_copy = NULL;
    if (!g_state) return OXI_STATUS_LIMIT;
    if (kind == SVAL_STR && str_len > OXI_STATE_MAX_STR_LEN) return OXI_STATUS_LIMIT;
    ei = find_entry(slot->key, slot->key_len);
    if (ei >= 0) {
        e = &g_state->entries[ei];
        old_bytes = entry_val_size(e) + e->key_len;
    } else {
        uint32_t i;
        if (g_state->n_entries >= OXI_STATE_MAX_KEYS) return OXI_STATUS_LIMIT;
        for (i = 0; i < OXI_STATE_MAX_KEYS; i++) {
            if (!g_state->entries[i].used) {
                e = &g_state->entries[i];
                break;
            }
        }
        if (!e) return OXI_STATUS_LIMIT;
    }
    new_bytes = g_state->total_bytes - old_bytes + val_size + slot->key_len;
    if (new_bytes > OXI_STATE_MAX_NS_BYTES) return OXI_STATUS_LIMIT;

    if (kind == SVAL_STR) {
        str_copy = (char*)malloc((size_t)str_len + 1u);
        if (!str_copy) return OXI_STATUS_LIMIT;
        if (str_len > 0u) memcpy(str_copy, str_bytes, str_len);
        str_copy[str_len] = '\0';
    }
    if (ei < 0) {
        char* key_copy = (char*)malloc((size_t)slot->key_len + 1u);
        if (!key_copy) {
            free(str_copy);
            return OXI_STATUS_LIMIT;
        }
        memcpy(key_copy, slot->key, slot->key_len);
        key_copy[slot->key_len] = '\0';
        e->used = 1;
        e->key = key_copy;
        e->key_len = slot->key_len;
        g_state->n_entries++;
    } else {
        free(e->str_val);
        e->str_val = NULL;
        e->str_len = 0;
    }
    e->kind = kind;
    e->num_bits = num_bits;
    e->str_val = str_copy;
    e->str_len = str_len;
    g_state->total_bytes = new_bytes;
    return OXI_STATUS_OK;
}

static int check_imp_arity(uint8_t kind, uint32_t nargs, uint32_t nres) {
    switch (kind) {
        case IMP_LOG_WRITE: return nargs == 4u;
        case IMP_STATE_OPEN: return nargs == 3u && nres >= 2u;
        case IMP_STATE_GET_I64:
        case IMP_STATE_GET_F64: return nargs == 2u && nres >= 2u;
        case IMP_STATE_SET_I64:
        case IMP_STATE_SET_F64: return nargs == 3u && nres >= 1u;
        case IMP_STATE_READ_STR: return nargs == 4u && nres >= 2u;
        case IMP_STATE_WRITE_STR: return nargs == 4u && nres >= 1u;
        default: return 0;
    }
}

int oxih_call(uint32_t imp_id, uint8_t* mem, uint64_t mem_len, const uint64_t* args, uint32_t nargs, uint64_t* res,
              uint32_t nres) {
    uint8_t ci, kind;
    uint32_t h;
    if (g_oxi_timed_out) {
        oxi_micro_timeout_trap();
    }
    if (!g_imps || imp_id >= g_n_imps || nargs < 1u || !args || (nres > 0u && !res)) return trap_failure();
    ci = g_imps[imp_id].ci;
    kind = g_imps[imp_id].kind;
    if (!check_imp_arity(kind, nargs, nres)) return trap_failure();
    h = (uint32_t)args[0];

    if (kind == IMP_LOG_WRITE) {
        int32_t level_i32;
        uint32_t ptr, len, out_len;
        char buf[OXI_LOG_MAX_LINE + 1u];
        if (h != g_caps[ci].handle) return trap_denied("host:log@1", "write");
        level_i32 = (int32_t)(uint32_t)args[1];
        if (level_i32 < 0 || level_i32 > 255) return trap_bad_arg();
        ptr = (uint32_t)args[2];
        len = (uint32_t)args[3];
        if (len > OXI_MAX_HOST_PAYLOAD) return trap_bad_arg();
        if (!region_ok(mem, ptr, len, mem_len)) return trap_bad_arg();
        if (len > 0u && !utf8_valid(mem + ptr, len)) return trap_bad_arg();
        out_len = (len > 0u) ? sanitize_log_bounded(mem + ptr, len, buf, OXI_LOG_MAX_LINE) : 0u;
        buf[out_len] = '\0';
        if (g_log_lines < OXI_LOG_MAX_LINES_PER_TURN && g_log_bytes + out_len <= OXI_LOG_MAX_BYTES_PER_TURN) {
            g_log_lines++;
            g_log_bytes += out_len;
            printf("log %u %s\n", (unsigned)(uint8_t)level_i32, buf);
        }
        if (g_oxi_timed_out) {
            oxi_micro_timeout_trap();
        }
        return 0;
    }

    /* All `host:state@1` operations return `result<...>` and turn an invalid capability handle into STATUS_DENIED. */
    if (h != g_caps[ci].handle) {
        uint32_t j;
        for (j = 0; j < nres; j++) res[j] = 0;
        if (nres > 0u) res[0] = (uint64_t)(uint32_t)OXI_STATUS_DENIED;
        return 0;
    }

    switch (kind) {
        case IMP_STATE_OPEN: {
            uint32_t ptr, len, i;
            ptr = (uint32_t)args[1];
            len = (uint32_t)args[2];
            if (len > OXI_MAX_HOST_PAYLOAD) return trap_bad_arg();
            if (!region_ok(mem, ptr, len, mem_len)) return trap_bad_arg();
            if (len > 0u && !utf8_valid(mem + ptr, len)) return trap_bad_arg();
            if (!g_state || len == 0u || len > OXI_STATE_MAX_KEY_LEN || g_state->n_slots >= OXI_STATE_MAX_SLOTS) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_LIMIT;
                res[1] = 0;
                return 0;
            }
            for (i = 0; i < OXI_STATE_MAX_SLOTS; i++) {
                if (!g_state->slots[i].used) {
                    char* key_copy = (char*)malloc((size_t)len + 1u);
                    if (!key_copy) {
                        res[0] = (uint64_t)(uint32_t)OXI_STATUS_LIMIT;
                        res[1] = 0;
                        return 0;
                    }
                    memcpy(key_copy, mem + ptr, len);
                    key_copy[len] = '\0';
                    g_state->slots[i].used = 1;
                    g_state->slots[i].key = key_copy;
                    g_state->slots[i].key_len = len;
                    g_state->n_slots++;
                    res[0] = OXI_STATUS_OK;
                    res[1] = (uint64_t)slot_handle_from_idx(i);
                    return 0;
                }
            }
            res[0] = (uint64_t)(uint32_t)OXI_STATUS_LIMIT;
            res[1] = 0;
            return 0;
        }
        case IMP_STATE_GET_I64:
        case IMP_STATE_GET_F64: {
            const StateSlot* slot;
            int ei;
            uint8_t want_kind = (kind == IMP_STATE_GET_I64) ? SVAL_I64 : SVAL_F64;
            slot = lookup_slot((uint32_t)args[1]);
            if (!slot) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_DENIED;
                res[1] = 0;
                return 0;
            }
            ei = find_entry(slot->key, slot->key_len);
            if (ei < 0) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_NOT_SET;
                res[1] = 0;
                return 0;
            }
            if (g_state->entries[ei].kind != want_kind) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_TYPE_MISMATCH;
                res[1] = 0;
                return 0;
            }
            res[0] = OXI_STATUS_OK;
            res[1] = g_state->entries[ei].num_bits;
            return 0;
        }
        case IMP_STATE_SET_I64:
        case IMP_STATE_SET_F64: {
            const StateSlot* slot;
            uint8_t vkind = (kind == IMP_STATE_SET_I64) ? SVAL_I64 : SVAL_F64;
            slot = lookup_slot((uint32_t)args[1]);
            if (!slot) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_DENIED;
                return 0;
            }
            res[0] = (uint64_t)(uint32_t)state_set_value(slot, vkind, args[2], NULL, 0u);
            return 0;
        }
        case IMP_STATE_READ_STR: {
            uint32_t out_ptr, out_cap;
            const StateSlot* slot;
            int ei;
            const StateEntry* e;
            out_ptr = (uint32_t)args[2];
            out_cap = (uint32_t)args[3];
            if (!region_ok(mem, out_ptr, out_cap, mem_len)) return trap_bad_arg();
            slot = lookup_slot((uint32_t)args[1]);
            if (!slot) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_DENIED;
                res[1] = 0;
                return 0;
            }
            ei = find_entry(slot->key, slot->key_len);
            if (ei < 0) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_NOT_SET;
                res[1] = 0;
                return 0;
            }
            e = &g_state->entries[ei];
            if (e->kind != SVAL_STR) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_TYPE_MISMATCH;
                res[1] = 0;
                return 0;
            }
            if (e->str_len > out_cap) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_BUFFER_TOO_SMALL;
                res[1] = (uint64_t)e->str_len;
                return 0;
            }
            if (e->str_len > 0u) {
                memcpy(mem + out_ptr, e->str_val, e->str_len);
            }
            res[0] = OXI_STATUS_OK;
            res[1] = (uint64_t)e->str_len;
            return 0;
        }
        case IMP_STATE_WRITE_STR: {
            uint32_t val_ptr, val_len;
            const StateSlot* slot;
            val_ptr = (uint32_t)args[2];
            val_len = (uint32_t)args[3];
            if (val_len > OXI_MAX_HOST_PAYLOAD) return trap_bad_arg();
            if (!region_ok(mem, val_ptr, val_len, mem_len)) return trap_bad_arg();
            if (val_len > 0u && !utf8_valid(mem + val_ptr, val_len)) return trap_bad_arg();
            slot = lookup_slot((uint32_t)args[1]);
            if (!slot) {
                res[0] = (uint64_t)(uint32_t)OXI_STATUS_DENIED;
                return 0;
            }
            res[0] = (uint64_t)(uint32_t)state_set_value(slot, SVAL_STR, 0ULL, val_len > 0u ? (mem + val_ptr) : NULL, val_len);
            return 0;
        }
        default:
            return trap_failure();
    }
}

void oxih_t_trap(int32_t kind, uint32_t guest_raw) {
    switch (kind) {
        case OXI_TRAP_UNREACHABLE:
            if (guest_raw == 0u) {
                puts("trap OXS-E0425 unreachable guest=none");
            } else if (guest_raw <= 10u) {
                printf("trap OXS-E0425 unreachable guest=%s\n", GUEST_KIND[guest_raw]);
            } else {
                printf("trap OXS-E0425 unreachable guest=unknown(%u)\n", (unsigned)guest_raw);
            }
            break;
        case OXI_TRAP_DIV_BY_ZERO:
            puts("trap OXS-E0428 engine=div_by_zero");
            break;
        case OXI_TRAP_INT_OVERFLOW:
            puts("trap OXS-E0428 engine=int_overflow");
            break;
        case OXI_TRAP_BAD_CONVERSION:
            puts("trap OXS-E0428 engine=bad_conversion");
            break;
        case OXI_TRAP_ALLOC_FAILED:
            puts("trap OXS-E0428 engine=alloc_failed");
            break;
        case OXI_TRAP_MEMORY_OOB:
            puts("trap OXS-E0422 memory_out_of_bounds");
            break;
        case OXI_TRAP_TABLE_OOB:
            puts("trap OXS-E0428 engine=table_out_of_bounds");
            break;
        case OXI_TRAP_UNINIT_ELEMENT:
            puts("trap OXS-E0428 engine=uninitialized_element");
            break;
        case OXI_TRAP_INDIRECT_MISMATCH:
            puts("trap OXS-E0428 engine=indirect_call_type_mismatch");
            break;
        case OXI_TRAP_STACK_OVERFLOW:
            puts("trap OXS-E0421 stack_overflow");
            break;
        case OXI_TRAP_HOST:
            if (g_pending_kind == PENDING_BAD_ARG) {
                puts("trap OXS-E0423 host_bad_argument");
            } else if (g_pending_kind == PENDING_DENIED) {
                printf("trap OXS-E0424 host_denied %s.%s\n", g_pending_iface, g_pending_func);
            } else {
                puts("trap OXS-E0428 host_failure");
            }
            g_pending_kind = PENDING_NONE;
            break;
        default:
            puts("trap OXS-E0428 engine=other");
            break;
    }
}

static void print_value(uint8_t ty, uint64_t bits) {
    switch (ty) {
        case OXI_I32:
            printf("i32:%d", (int)(uint32_t)bits);
            break;
        case OXI_I64:
            printf("i64:%lld", (long long)(int64_t)bits);
            break;
        case OXI_F32: {
            uint32_t b = (uint32_t)bits;
            if ((b & 0x7f800000u) == 0x7f800000u && (b & 0x007fffffu)) printf("f32:nan");
            else printf("f32:0x%08lx", (unsigned long)b);
            break;
        }
        default:
            if ((bits & 0x7ff0000000000000ull) == 0x7ff0000000000000ull && (bits & 0x000fffffffffffffull)) {
                printf("f64:nan");
            } else {
                printf("f64:0x%08lx%08lx", (unsigned long)(bits >> 32), (unsigned long)(bits & 0xffffffffu));
            }
            break;
    }
}

void oxih_t_ret(const char* name, uint8_t ty, uint64_t bits) {
    printf("ret %s ", name);
    print_value(ty, bits);
    putchar('\n');
}

void oxih_t_void(const char* name) { printf("ret %s void\n", name); }
void oxih_t_deinit(int32_t live) { printf("deinit live=%d\n", (int)live); }
void oxih_t_reject(const char* code) { printf("reject %s\n", code); }
void oxih_t_print(void) { fflush(stdout); }
