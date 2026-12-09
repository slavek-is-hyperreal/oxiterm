/* Driver of the OxiScript-on-ESP32-S3 test app: the run flow of oxiscript-native/host/oxihost.c (instantiate, oxi_init, the
 * calls of the script, deinit) without POSIX signals, timers or argv. The script comes from script.h (written by
 * scripts/boards/run-esp32.sh). Ends with the sentinel line OXI-ESP-DONE so the runner can stop QEMU.
 * Traps: w2c2's `trap` longjmps back here, as in the POSIX driver. A runaway loop or a native stack overflow is NOT caught
 * (no timer, no guard): that is the part of the micro target the budget checks of 8.2b slice 2 are for. */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "esp_heap_caps.h"
#include "esp_system.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "w2c2_base.h"
#include "oxihost.h"
#include "script.h"

static jmp_buf g_jb;
static volatile int g_kind;
static volatile int g_guard;
static uint32_t g_handles[8];

void trap(Trap t) {
    switch (t) {
        case trapUnreachable: g_kind = OXI_TRAP_UNREACHABLE; break;
        case trapDivByZero: g_kind = OXI_TRAP_DIV_BY_ZERO; break;
        case trapIntOverflow: g_kind = OXI_TRAP_INT_OVERFLOW; break;
        case trapInvalidConversion: g_kind = OXI_TRAP_BAD_CONVERSION; break;
        case trapAllocationFailed: g_kind = OXI_TRAP_ALLOC_FAILED; break;
        case trapMemoryOutOfBounds: g_kind = OXI_TRAP_MEMORY_OOB; break;
        case trapTableOutOfBounds: g_kind = OXI_TRAP_TABLE_OOB; break;
        case trapUninitializedElement: g_kind = OXI_TRAP_UNINIT_ELEMENT; break;
        case trapIndirectCallTypeMismatch: g_kind = OXI_TRAP_INDIRECT_MISMATCH; break;
        default: g_kind = OXI_TRAP_OTHER; break;
    }
    if (!g_guard) {
        puts("oxiesp: trap outside a guest entry");
        abort();
    }
    longjmp(g_jb, 1);
}

void oxi_trap_host(void) {
    g_kind = OXI_TRAP_HOST;
    if (!g_guard) abort();
    longjmp(g_jb, 1);
}

typedef void (*GuardedFn)(void*);
static int run_guarded(GuardedFn fn, void* ctx) {
    oxih_begin_turn();
    g_guard = 1;
    if (setjmp(g_jb) == 0) {
        fn(ctx);
        g_guard = 0;
        oxih_end_turn();
        return 0;
    }
    g_guard = 0;
    oxih_end_turn();
    return 1;
}

static void do_instantiate(void* p) { oxi_glue_instantiate(p); }
static void do_init(void* p) { oxi_glue_init(p, g_handles); }
typedef struct { void* inst; const char* name; const OxiArg* args; uint32_t nargs; uint8_t ty; uint64_t bits; int rc; } CallCtx;
static void do_call(void* p) {
    CallCtx* c = (CallCtx*)p;
    c->rc = oxi_glue_call(c->inst, c->name, c->args, c->nargs, &c->ty, &c->bits);
}
typedef struct { void* inst; int step; int32_t live; int rc; } DeinitCtx;
static void do_deinit(void* p) {
    DeinitCtx* c = (DeinitCtx*)p;
    c->rc = oxi_glue_deinit_step(c->inst, c->step, &c->live);
}

static void report_trap(void* inst) { oxih_t_trap(g_kind, oxi_glue_trap_kind(inst)); }

static void oxi_task(void* unused) {
    void* inst;
    size_t i;
    int step;
    (void)unused;
    printf("oxiesp: module needs %u page(s) initially; free heap %u, free PSRAM %u\n", (unsigned)oxi_initial_pages,
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL), (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM));
    puts("OXI-ESP-BEGIN");
    if (oxih_open(oxi_needs, oxi_n_needs, oxi_imp_mod, oxi_imp_name, oxi_n_imps, g_handles, oxi_imp_id) != 0) {
        puts("oxiesp: the module needs a host interface this shim does not provide (host:log@1 only)");
        goto done;
    }
    inst = oxi_glue_new();
    if (run_guarded(do_instantiate, inst)) {
        oxih_t_reject("OXS-E0409");
        goto done;
    }
    printf("oxiesp: after instantiate: free internal %u, free PSRAM %u\n", (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL), (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM));
    if (run_guarded(do_init, inst)) {
        report_trap(inst);
        goto done;
    }
    for (i = 0; i < sizeof oxi_script / sizeof oxi_script[0]; i++) {
        CallCtx c;
        memset(&c, 0, sizeof c);
        c.inst = inst;
        c.name = oxi_script[i].name;
        c.args = oxi_script[i].args;
        c.nargs = oxi_script[i].nargs;
        if (run_guarded(do_call, &c)) {
            report_trap(inst);
            goto done;
        }
        if (c.rc != 0) {
            printf("oxiesp: call `%s`: %s\n", c.name, c.rc == 1 ? "no such export" : "argument types do not match");
            goto done;
        }
        if (c.ty == OXI_VOID) oxih_t_void(c.name);
        else oxih_t_ret(c.name, c.ty, c.bits);
    }
    for (step = 0; step < 3; step++) {
        DeinitCtx d;
        memset(&d, 0, sizeof d);
        d.inst = inst;
        d.step = step;
        if (run_guarded(do_deinit, &d)) {
            report_trap(inst);
            goto done;
        }
        if (d.rc != 0) goto done; /* module without the deinit exports: no line, like the reference */
        if (step == 2) oxih_t_deinit(d.live);
    }
done:
    oxih_t_print();
    puts("OXI-ESP-DONE");
    fflush(stdout);
    for (;;) vTaskDelay(pdMS_TO_TICKS(1000));
}

void app_main(void) {
    /* A task of our own: the guest's C stack is this one (w2c2 keeps wasm frames on the C stack). */
    xTaskCreate(oxi_task, "oxi", OXI_TASK_STACK, NULL, 5, NULL);
}
