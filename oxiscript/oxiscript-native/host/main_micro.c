/* ESP-IDF application driver for OxiScript `--target micro` (ESP32-S3 / FreeRTOS).
 *
 * Lifecycle:
 *   1. Check memory placement (PSRAM by default via CONFIG_SPIRAM_USE_MALLOC + 4 KiB internal
 *      threshold) and verify `@limits(memory)` / `oxi_initial_pages` against free PSRAM/RAM
 *      BEFORE `oxi_glue_instantiate` (since w2c2 calls `abort()` on OOM).
 *   2. Open capabilities (`host:log@1`, `host:state@1`; refuse others).
 *   3. Start `esp_timer` wall-clock timeout (`OXI_MICRO_TIMEOUT_MS`, default 60000 ms) and arm
 *      the task stack guard (`OXI_STACK_REDZONE`) so runaway loops (exit=124) and runaway
 *      recursion (exit=125) trap cleanly via `longjmp` without hanging or panicking FreeRTOS.
 *   4. Instantiate, clamp `maxPages`, run `oxi_init` (which executes the program's `main`),
 *      run optional weak `oxi_micro_run_calls` test hook, run `deinit` steps, flush transcript.
 */
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "esp_heap_caps.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "w2c2_base.h"
#include "oxihost.h"
#include "oxi_micro.h"

#ifndef OXI_MICRO_TIMEOUT_MS
#define OXI_MICRO_TIMEOUT_MS 60000ULL
#endif

#ifndef OXI_MICRO_MAX_PAGES
#define OXI_MICRO_MAX_PAGES 256u
#endif

#ifndef OXI_MICRO_MEM_INTERNAL
#define OXI_MICRO_MEM_INTERNAL 0
#endif

#ifndef OXI_MICRO_TABLE_BYTES
#define OXI_MICRO_TABLE_BYTES 0ULL
#endif

/* 64 KiB task stack with 16 KiB redzone (BA-S3-02): leaves 48 KiB usable guest stack while
 * guaranteeing any single function frame within `MICRO_MAX_FRAME_VALUES` (1024 at -O1..-O3/-Os/-Oz,
 * 512 at -O0) stays strictly above `stack_base` when `__cyg_profile_func_enter` runs. */
#define OXI_TASK_STACK 65536u
#define OXI_STACK_REDZONE 16384u
#define OXI_PREFLIGHT_HEADROOM 8192ULL

static jmp_buf g_jb;
static volatile int g_kind = 0;
static volatile int g_guard = 0;
static uintptr_t g_stack_guard_addr = 0;
static uint32_t g_handles[32];
static esp_timer_handle_t g_timer = NULL;
static TaskHandle_t g_main_task = NULL;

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

void oxi_micro_timeout_trap(void) {
    g_kind = OXI_TRAP_TIMEOUT;
    g_oxi_timed_out = 0;
    if (!g_guard) {
        puts("oxiesp: timeout outside a guest entry");
        abort();
    }
    longjmp(g_jb, 1);
}

void oxi_micro_stack_trap(void) {
    g_kind = OXI_TRAP_STACK_OVERFLOW;
    g_oxi_stack_limit = 0;
    if (!g_guard) {
        puts("oxiesp: stack overflow outside a guest entry");
        abort();
    }
    longjmp(g_jb, 1);
}

static void on_timeout_cb(void* arg) {
    (void)arg;
    g_oxi_timed_out = 1;
}

typedef void (*GuardedFn)(void*);
static int run_guarded(GuardedFn fn, void* ctx) {
    oxih_begin_turn();
    g_guard = 1;
    g_oxi_stack_limit = g_stack_guard_addr;
    if (setjmp(g_jb) == 0) {
        fn(ctx);
        g_oxi_stack_limit = 0;
        g_guard = 0;
        oxih_end_turn();
        return 0;
    }
    g_oxi_stack_limit = 0;
    g_guard = 0;
    oxih_end_turn();
    return 1;
}

static void do_instantiate(void* p) { oxi_glue_instantiate(p); }
static void do_init(void* p) { oxi_glue_init(p, g_handles); }

typedef struct {
    void* inst;
    const char* name;
    const OxiArg* args;
    uint32_t nargs;
    uint8_t ty;
    uint64_t bits;
    int rc;
} CallCtx;

static void do_call(void* p) {
    CallCtx* c = (CallCtx*)p;
    c->rc = oxi_glue_call(c->inst, c->name, c->args, c->nargs, &c->ty, &c->bits);
}

typedef struct {
    void* inst;
    int step;
    int32_t live;
    int rc;
} DeinitCtx;

static void do_deinit(void* p) {
    DeinitCtx* c = (DeinitCtx*)p;
    c->rc = oxi_glue_deinit_step(c->inst, c->step, &c->live);
}

static void report_trap(void* inst) {
    oxih_t_trap(g_kind, oxi_glue_trap_kind(inst));
}

typedef int (*OxiRunCallFn)(void* inst, const char* name, const OxiArg* args, uint32_t nargs);

static int invoke_export_call(void* inst, const char* name, const OxiArg* args, uint32_t nargs) {
    CallCtx c;
    memset(&c, 0, sizeof c);
    c.inst = inst;
    c.name = name;
    c.args = args;
    c.nargs = nargs;
    if (run_guarded(do_call, &c)) {
        if (g_kind == OXI_TRAP_TIMEOUT) {
            puts("oxiesp: wall-clock timeout (OXS-E0443)");
            return 124;
        }
        if (g_kind == OXI_TRAP_STACK_OVERFLOW) {
            puts("oxiesp: native stack overflow (OXS-E0421)");
            return 125;
        }
        report_trap(inst);
        return 1;
    }
    if (c.rc != 0) {
        printf("oxiesp: call `%s`: %s\n", name, c.rc == 1 ? "no such export" : "argument types do not match");
        return 2;
    }
    if (c.ty == OXI_VOID) oxih_t_void(c.name);
    else oxih_t_ret(c.name, c.ty, c.bits);
    return 0;
}

/* Optional test-harness hook (enabled only when `oxi_test_calls.c` is present in `main/`). */
#ifdef OXI_HAS_TEST_CALLS
extern int oxi_micro_run_calls(void* inst, OxiRunCallFn run_call);
#else
static int oxi_micro_run_calls(void* inst, OxiRunCallFn run_call) {
    (void)inst;
    (void)run_call;
    return 0;
}
#endif

static void oxi_task(void* stack_base_arg) {
    void* inst = NULL;
    int instantiated = 0;
    int step;
    int exit_code = 0;
    const uint8_t* stack_base = (const uint8_t*)stack_base_arg;
    uint32_t cap = OXI_MICRO_MEM_INTERNAL ? MALLOC_CAP_INTERNAL : MALLOC_CAP_SPIRAM;
    const char* place = OXI_MICRO_MEM_INTERNAL ? "internal RAM" : "PSRAM";
    size_t free_internal;
    size_t free_psram;
    size_t free_target;
    size_t largest_block;
    uint32_t avail_pages;
    uint32_t board_max_pages;
    uint32_t eff_max_pages;
    uint64_t need_bytes = (uint64_t)oxi_initial_pages * 65536ULL;
    uint64_t instantiate_bytes = need_bytes + (uint64_t)OXI_MICRO_TABLE_BYTES + OXI_PREFLIGHT_HEADROOM;

    g_stack_guard_addr = (uintptr_t)stack_base_arg + OXI_STACK_REDZONE;
    g_oxi_timed_out = 0;

    puts("OXI-ESP-BEGIN");

    /* Open host capabilities and allocate the module instance struct BEFORE measuring free heap
     * (BA-S3-03): matches oxihost.c error precedence (exit=3 on unsupported interface) and ensures
     * StateStore (~11 KiB in PSRAM) and m3_oxiInstance are already accounted for in `largest_block`. */
    if (oxih_open(oxi_needs, oxi_n_needs, oxi_imp_mod, oxi_imp_name, oxi_n_imps, g_handles, oxi_imp_id) != 0) {
        puts("oxiesp: the module needs a host interface micro does not provide (supported: host:log@1, host:state@1)");
        exit_code = 3;
        goto done;
    }

    inst = oxi_glue_new();
    if (!inst) {
        puts("oxiesp: failed to allocate module instance");
        oxih_t_reject("OXS-E0409");
        goto done;
    }

    free_internal = heap_caps_get_free_size(MALLOC_CAP_INTERNAL);
    free_psram = heap_caps_get_free_size(MALLOC_CAP_SPIRAM);
    free_target = heap_caps_get_free_size(cap);
    largest_block = heap_caps_get_largest_free_block(cap);
    avail_pages = (uint32_t)(largest_block / 65536u);
    board_max_pages = (OXI_MICRO_MAX_PAGES < avail_pages) ? OXI_MICRO_MAX_PAGES : avail_pages;
    eff_max_pages = board_max_pages;

    printf("oxiesp: placement=%s; initial=%u page(s) (%llu bytes, table=%llu bytes); free internal=%u, free PSRAM=%u, largest %s block=%u (%u pages max)\n",
           place, (unsigned)oxi_initial_pages, (unsigned long long)need_bytes,
           (unsigned long long)OXI_MICRO_TABLE_BYTES,
           (unsigned)free_internal, (unsigned)free_psram, place,
           (unsigned)largest_block, (unsigned)board_max_pages);

    if (oxi_req_has_fuel || oxi_req_has_pump_fuel) {
        puts("oxiesp: warning[OXS-W0431]: fuel not enforced in this micro build");
    }
    if (oxi_req_has_memory_mib) {
        uint64_t req_pages64 = (uint64_t)oxi_req_memory_mib * 16ULL;
        if (req_pages64 > (uint64_t)board_max_pages) {
            printf("oxiesp: memory request %u MiB (%llu pages) exceeds available %s (%u pages max, largest block %u bytes)\n",
                   (unsigned)oxi_req_memory_mib, (unsigned long long)req_pages64, place,
                   (unsigned)board_max_pages, (unsigned)largest_block);
            oxih_t_reject("OXS-E0432");
            goto done;
        }
        eff_max_pages = (uint32_t)req_pages64;
    }
    if (oxi_initial_pages > eff_max_pages
        || (need_bytes > 0ULL && instantiate_bytes > (uint64_t)largest_block)
        || (instantiate_bytes > (uint64_t)free_target)) {
        printf("oxiesp: insufficient %s for initial memory/tables: needs %u pages (%llu bytes + %llu table bytes), limit %u pages, largest free block %u bytes\n",
               place, (unsigned)oxi_initial_pages, (unsigned long long)need_bytes,
               (unsigned long long)OXI_MICRO_TABLE_BYTES,
               (unsigned)eff_max_pages, (unsigned)largest_block);
        oxih_t_reject("OXS-E0409");
        goto done;
    }
    if (run_guarded(do_instantiate, inst)) {
        oxih_t_reject("OXS-E0409");
        goto done;
    }
    instantiated = 1;
    oxi_glue_clamp_memory(inst, eff_max_pages);
    printf("oxiesp: after instantiate: free internal=%u, free PSRAM=%u, pages=%u/%u\n",
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
           (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
           (unsigned)oxi_glue_memory_pages(inst), (unsigned)eff_max_pages);

    if (OXI_MICRO_TIMEOUT_MS > 0ULL) {
        const esp_timer_create_args_t targs = {
            .callback = on_timeout_cb,
            .arg = NULL,
            .dispatch_method = ESP_TIMER_TASK,
            .name = "oxi_wdt"
        };
        if (esp_timer_create(&targs, &g_timer) != ESP_OK
            || esp_timer_start_once(g_timer, (uint64_t)OXI_MICRO_TIMEOUT_MS * 1000ULL) != ESP_OK) {
            puts("oxiesp: failed to arm wall-clock timer (fail-closed)");
            oxih_t_reject("OXS-E0409");
            exit_code = 1;
            goto done;
        }
    }

    if (run_guarded(do_init, inst)) {
        if (g_kind == OXI_TRAP_TIMEOUT) {
            puts("oxiesp: wall-clock timeout (OXS-E0443)");
            exit_code = 124;
        } else if (g_kind == OXI_TRAP_STACK_OVERFLOW) {
            puts("oxiesp: native stack overflow (OXS-E0421)");
            exit_code = 125;
        } else {
            report_trap(inst);
        }
        goto done;
    }

    {
        int call_rc = oxi_micro_run_calls(inst, invoke_export_call);
        if (call_rc != 0) {
            if (call_rc == 124 || call_rc == 125 || call_rc == 2) exit_code = call_rc;
            goto done;
        }
    }

    for (step = 0; step < 3; step++) {
        DeinitCtx d;
        memset(&d, 0, sizeof d);
        d.inst = inst;
        d.step = step;
        if (run_guarded(do_deinit, &d)) {
            if (g_kind == OXI_TRAP_TIMEOUT) {
                puts("oxiesp: wall-clock timeout (OXS-E0443)");
                exit_code = 124;
            } else if (g_kind == OXI_TRAP_STACK_OVERFLOW) {
                puts("oxiesp: native stack overflow (OXS-E0421)");
                exit_code = 125;
            } else {
                report_trap(inst);
            }
            goto done;
        }
        if (d.rc != 0) goto done;
        if (step == 2) oxih_t_deinit(d.live);
    }

done:
    if (g_timer) {
        esp_timer_stop(g_timer);
        esp_timer_delete(g_timer);
        g_timer = NULL;
    }
    g_oxi_timed_out = 0;
    g_oxi_stack_limit = 0;
    if (inst) {
        if (instantiated) {
            printf("oxiesp: before free: free internal=%u, free PSRAM=%u, pages=%u\n",
                   (unsigned)heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
                   (unsigned)heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
                   (unsigned)oxi_glue_memory_pages(inst));
            oxi_glue_free(inst);
        } else {
            free(inst);
        }
        inst = NULL;
    }
    {
        /* Verify the bottom 64 bytes of the static task stack still contain FreeRTOS's 0xa5 fill byte. */
        int breached = 0;
        for (size_t k = 0; k < 64u; k++) {
            if (stack_base[k] != 0xa5u) {
                breached = 1;
                break;
            }
        }
        if (breached) {
            puts("oxiesp: CRITICAL stack bottom canary breached");
            exit_code = 125;
        }
    }
    oxih_micro_reset();
    oxih_t_print();
    printf("oxiesp: exit=%d\n", exit_code);
    puts("OXI-ESP-DONE");
    fflush(stdout);
    if (g_main_task) xTaskNotifyGive(g_main_task);
    for (;;) vTaskDelay(pdMS_TO_TICKS(1000));
}

void app_main(void) {
    /* Allocate task stack in internal DRAM so we know its exact lowest address for stack overflow checks. */
    StackType_t* stack_buf = (StackType_t*)heap_caps_malloc(OXI_TASK_STACK, MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    StaticTask_t* task_tcb = (StaticTask_t*)heap_caps_malloc(sizeof(StaticTask_t), MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    if (!stack_buf || !task_tcb) {
        puts("OXI-ESP-BEGIN");
        puts("oxiesp: failed to allocate internal DRAM for guest task stack");
        oxih_t_reject("OXS-E0409");
        puts("oxiesp: exit=1");
        puts("OXI-ESP-DONE");
        fflush(stdout);
        return;
    }
    g_main_task = xTaskGetCurrentTaskHandle();
    xTaskCreateStatic(oxi_task, "oxi", OXI_TASK_STACK, stack_buf, 5, stack_buf, task_tcb);
    ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
}
