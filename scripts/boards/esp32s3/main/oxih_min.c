/* Minimal host shim for OxiScript on a microcontroller: the `oxih_*` interface of oxiscript-native/host/oxihost.h without Rust.
 * Only `host:log` is provided; a module that needs another host interface is refused (oxih_open returns non-zero).
 * Transcript lines are the same as the ones of the POSIX driver and of the wasmi reference (oxiscript-native-host: log_line,
 * format_value, describe_trap), so the output can be diffed against them. Simplifications, all marked:
 *   - the log text is cut at 1024 bytes and control characters other than \t become '?' (the reference uses
 *     oxiscript_abi::sanitize; programs that log plain ASCII are unaffected);
 *   - no per-turn line/byte budget (the reference drops lines over its budget); the compared programs stay below it. */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "oxihost.h"

#define MAX_LINE 1024

static const char* const GUEST_KIND[] = {"none", "unreachable", "overflow", "div_by_zero", "bounds", "bad_cast", "null_deref", "out_of_memory", "assert", "bad_utf8", "panic"};
static int g_log_imp = -1; /* import index of host:log.write, -1 when the module does not import it */

int oxih_open(const char* const* needs, uint32_t n_needs, const char* const* imp_mod, const char* const* imp_name, uint32_t n_imps, uint32_t* handles, uint32_t* imp_ids) {
    uint32_t i;
    for (i = 0; i < n_needs; i++) {
        if (strcmp(needs[i], "host:log@1") != 0) return 2; /* not provided by this shim */
        handles[i] = 0x1001u + i;                          /* any non-zero value: the shim checks it in oxih_call */
    }
    for (i = 0; i < n_imps; i++) {
        if (strcmp(imp_mod[i], "host:log@1") != 0 || strcmp(imp_name[i], "write") != 0) return 5;
        g_log_imp = (int)i;
        imp_ids[i] = i;
    }
    return 0;
}

void oxih_begin_turn(void) {}
void oxih_end_turn(void) {}
void oxih_set_mode(int stream, int collect) { (void)stream; (void)collect; }

/* args: handle, level, ptr, len (log.write(level: u8, msg: str)). Returns 0, or 1 for a host trap. */
int oxih_call(uint32_t imp_id, uint8_t* mem, uint64_t mem_len, const uint64_t* args, uint32_t nargs, uint64_t* res, uint32_t nres) {
    uint32_t level, ptr, len, i;
    char buf[MAX_LINE + 1];
    (void)res; (void)nres;
    if ((int)imp_id != g_log_imp || nargs != 4) return 1;
    level = (uint32_t)args[1];
    ptr = (uint32_t)args[2];
    len = (uint32_t)args[3];
    if ((uint64_t)ptr + len > mem_len) return 1;
    if (len > MAX_LINE) len = MAX_LINE;
    for (i = 0; i < len; i++) {
        uint8_t c = mem[ptr + i];
        buf[i] = (c < 0x20 && c != '\t') || c == 0x7f ? '?' : (char)c;
    }
    buf[len] = 0;
    printf("log %u %s\n", (unsigned)level, buf);
    return 0;
}

void oxih_t_trap(int32_t kind, uint32_t guest_raw) {
    switch (kind) {
        case OXI_TRAP_UNREACHABLE:
            printf("trap OXS-E0425 unreachable guest=%s\n", guest_raw == 0 ? "none" : guest_raw <= 10 ? GUEST_KIND[guest_raw] : "unknown");
            break;
        case OXI_TRAP_DIV_BY_ZERO: puts("trap OXS-E0428 engine=div_by_zero"); break;
        case OXI_TRAP_INT_OVERFLOW: puts("trap OXS-E0428 engine=int_overflow"); break;
        case OXI_TRAP_BAD_CONVERSION: puts("trap OXS-E0428 engine=bad_conversion"); break;
        case OXI_TRAP_ALLOC_FAILED: puts("trap OXS-E0428 engine=alloc_failed"); break;
        case OXI_TRAP_MEMORY_OOB: puts("trap OXS-E0422 memory_out_of_bounds"); break;
        case OXI_TRAP_TABLE_OOB: puts("trap OXS-E0428 engine=table_out_of_bounds"); break;
        case OXI_TRAP_UNINIT_ELEMENT: puts("trap OXS-E0428 engine=uninitialized_element"); break;
        case OXI_TRAP_INDIRECT_MISMATCH: puts("trap OXS-E0428 engine=indirect_call_type_mismatch"); break;
        case OXI_TRAP_STACK_OVERFLOW: puts("trap OXS-E0421 stack_overflow"); break;
        case OXI_TRAP_HOST: puts("trap OXS-E0428 host_failure"); break;
        default: puts("trap OXS-E0428 engine=other"); break;
    }
}

static void print_value(uint8_t ty, uint64_t bits) {
    switch (ty) {
        case OXI_I32: printf("i32:%d", (int)(uint32_t)bits); break;
        case OXI_I64: printf("i64:%lld", (long long)(int64_t)bits); break;
        case OXI_F32: {
            uint32_t b = (uint32_t)bits;
            if ((b & 0x7f800000u) == 0x7f800000u && (b & 0x007fffffu)) printf("f32:nan");
            else printf("f32:0x%08lx", (unsigned long)b);
            break;
        }
        default:
            if ((bits & 0x7ff0000000000000ull) == 0x7ff0000000000000ull && (bits & 0x000fffffffffffffull)) printf("f64:nan");
            else printf("f64:0x%08lx%08lx", (unsigned long)(bits >> 32), (unsigned long)(bits & 0xffffffffu));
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
