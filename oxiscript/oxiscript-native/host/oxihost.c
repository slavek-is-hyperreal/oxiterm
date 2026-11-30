/* Fixed C driver of OxiScript native executables (stage 8.2b, slice 1).
 *
 * Linked with the C that w2c2 generated from a module, the per-module glue (oxi_glue.c) and the Rust
 * host library. It owns what only C can do: the w2c2 `trap` function (a longjmp back to the guest
 * entry that is running), a wall-clock timer, a stack-overflow handler, and two command-line modes:
 *
 *   run   [--max-pages N] [--timeout-ms N] [--call NAME [TY:VAL ...]]... [--deinit]
 *         instantiate, oxi_init, call exports, print the transcript (see oxiscript-native-host).
 *   bench [--max-pages N] [--timeout-ms N] EXPORT N WARMUP ITERS MIN_ITER_MS
 *         the measuring loop of oxiperf's child.rs (cold call, warm-up, timed iterations of
 *         inner_reps calls; a fresh instance, untimed, before every call); one JSON line.
 *
 * Exit codes: 0 done (a trap is part of the transcript, not an error), 2 usage, 3 the module needs a
 * host interface this driver does not provide, 124 wall-clock timeout, 125 crash (SIGSEGV: native
 * stack overflow; wasmi stops at 512 frames, this build stops at the C stack size).
 *
 * There is no fuel here: a runaway loop is stopped only by the wall-clock timer (slice 2 adds budget
 * checks, roadmap R3-166). Never claim fuel numbers for this engine. */
#define _GNU_SOURCE
#include <errno.h>
#include <math.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#include "w2c2_base.h"
#include "oxihost.h"

/* ------------------------------------------------------------------ traps */

static jmp_buf g_jb;
static volatile int g_kind;
static volatile int g_guard;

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
        fputs("oxinative: trap outside a guest entry\n", stderr);
        _exit(125);
    }
    longjmp(g_jb, 1);
}

void oxi_trap_host(void) {
    g_kind = OXI_TRAP_HOST;
    if (!g_guard) {
        fputs("oxinative: host trap outside a guest entry\n", stderr);
        _exit(125);
    }
    longjmp(g_jb, 1);
}

typedef void (*GuardedFn)(void*);

/* One guest entry: capability turn budgets reset, the call runs, new log lines are collected.
 * Returns 0, or 1 when the entry trapped (g_kind says how). */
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

/* ------------------------------------------------------------------ signals */

static void on_alarm(int sig) {
    static const char msg[] = "oxinative: wall-clock timeout\n";
    (void)sig;
    if (write(2, msg, sizeof msg - 1) < 0) { /* nothing to do */ }
    _exit(124);
}

static void on_segv(int sig) {
    static const char msg[] = "oxinative: crash (SIGSEGV: native stack overflow or a bug)\n";
    (void)sig;
    if (write(2, msg, sizeof msg - 1) < 0) { /* nothing to do */ }
    _exit(125);
}

static void install_signals(long timeout_ms) {
    static char altstack[1 << 16];
    stack_t ss;
    struct sigaction sa;
    ss.ss_sp = altstack;
    ss.ss_size = sizeof altstack;
    ss.ss_flags = 0;
    sigaltstack(&ss, NULL);
    memset(&sa, 0, sizeof sa);
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_ONSTACK;
    sa.sa_handler = on_segv;
    sigaction(SIGSEGV, &sa, NULL);
    sigaction(SIGBUS, &sa, NULL);
    if (timeout_ms > 0) {
        struct itimerval it;
        sa.sa_flags = 0;
        sa.sa_handler = on_alarm;
        sigaction(SIGALRM, &sa, NULL);
        it.it_interval.tv_sec = 0;
        it.it_interval.tv_usec = 0;
        it.it_value.tv_sec = timeout_ms / 1000;
        it.it_value.tv_usec = (timeout_ms % 1000) * 1000;
        setitimer(ITIMER_REAL, &it, NULL);
    }
}

/* ------------------------------------------------------------------ instance lifecycle */

static uint32_t g_handles[64];
static uint32_t g_max_pages = 256;

typedef struct { void* inst; } InitCtx;
static void do_init(void* p) { oxi_glue_init(((InitCtx*)p)->inst, g_handles); }

static void do_instantiate(void* p) { oxi_glue_instantiate(p); }

/* 0 ok, 1 refused (memory above the limit, instantiation trapped: a reject line is printed),
 * 2 oxi_init trapped (the instance is returned so the trap can be reported) */
static int make_instance(void** out) {
    InitCtx c;
    void* inst;
    if (oxi_initial_pages > g_max_pages) {
        oxih_t_reject("OXS-E0409");
        return 1;
    }
    inst = oxi_glue_new();
    if (run_guarded(do_instantiate, inst)) {
        oxih_t_reject("OXS-E0409");
        oxi_glue_free(inst);
        return 1;
    }
    oxi_glue_clamp_memory(inst, g_max_pages);
    c.inst = inst;
    *out = inst;
    return run_guarded(do_init, &c) ? 2 : 0;
}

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

static int open_host(void) {
    int rc = oxih_open(oxi_needs, oxi_n_needs, oxi_imp_mod, oxi_imp_name, oxi_n_imps, g_handles, oxi_imp_id);
    if (rc != 0) {
        fprintf(stderr, "oxinative: the module needs a host interface this driver does not provide (code %d)\n", rc);
        return 3;
    }
    return 0;
}

/* ------------------------------------------------------------------ run mode */

static int parse_arg(const char* s, OxiArg* a) {
    char* end = NULL;
    if (strncmp(s, "i32:", 4) == 0) {
        long long v = strtoll(s + 4, &end, 10);
        if (*end != '\0') return 1;
        a->ty = OXI_I32;
        a->bits = (uint64_t)(uint32_t)(int32_t)v;
    } else if (strncmp(s, "i64:", 4) == 0) {
        long long v = strtoll(s + 4, &end, 10);
        if (*end != '\0') return 1;
        a->ty = OXI_I64;
        a->bits = (uint64_t)v;
    } else if (strncmp(s, "f32:0x", 6) == 0) {
        a->ty = OXI_F32;
        a->bits = strtoull(s + 6, &end, 16);
        if (*end != '\0') return 1;
    } else if (strncmp(s, "f64:0x", 6) == 0) {
        a->ty = OXI_F64;
        a->bits = strtoull(s + 6, &end, 16);
        if (*end != '\0') return 1;
    } else {
        return 1;
    }
    return 0;
}

static int run_mode(int argc, char** argv) {
    void* inst = NULL;
    int i, st, did_deinit = 0;
    long timeout_ms = 0;
    for (i = 2; i < argc; i++) {
        if (strcmp(argv[i], "--max-pages") == 0 && i + 1 < argc) g_max_pages = (uint32_t)strtoul(argv[++i], NULL, 10);
        else if (strcmp(argv[i], "--timeout-ms") == 0 && i + 1 < argc) timeout_ms = strtol(argv[++i], NULL, 10);
    }
    install_signals(timeout_ms);
    st = open_host();
    if (st) return st;
    st = make_instance(&inst);
    if (st == 1) goto done;
    if (st == 2) {
        report_trap(inst);
        goto done;
    }
    for (i = 2; i < argc; i++) {
        if (strcmp(argv[i], "--call") == 0 && i + 1 < argc) {
            OxiArg args[8];
            CallCtx c;
            uint32_t n = 0;
            const char* name = argv[++i];
            while (i + 1 < argc && strncmp(argv[i + 1], "--", 2) != 0) {
                if (n >= 8 || parse_arg(argv[i + 1], &args[n])) {
                    fprintf(stderr, "oxinative: bad argument `%s`\n", argv[i + 1]);
                    return 2;
                }
                n++;
                i++;
            }
            memset(&c, 0, sizeof c);
            c.inst = inst;
            c.name = name;
            c.args = args;
            c.nargs = n;
            if (run_guarded(do_call, &c)) {
                report_trap(inst);
                goto done;
            }
            if (c.rc != 0) {
                fprintf(stderr, "oxinative: call `%s`: %s\n", name, c.rc == 1 ? "no such export" : "argument types do not match");
                return 2;
            }
            if (c.ty == OXI_VOID) oxih_t_void(name);
            else oxih_t_ret(name, c.ty, c.bits);
        } else if (strcmp(argv[i], "--deinit") == 0) {
            did_deinit = 1;
        } else if ((strcmp(argv[i], "--max-pages") == 0 || strcmp(argv[i], "--timeout-ms") == 0) && i + 1 < argc) {
            i++;
        }
    }
    if (did_deinit) {
        DeinitCtx d;
        int step;
        memset(&d, 0, sizeof d);
        d.inst = inst;
        for (step = 0; step < 3; step++) {
            d.step = step;
            if (run_guarded(do_deinit, &d)) {
                report_trap(inst);
                goto done;
            }
            if (d.rc != 0) goto done; /* module without the deinit exports: no line, like the reference */
        }
        oxih_t_deinit(d.live);
    }
done:
    oxih_t_print();
    return 0;
}

/* ------------------------------------------------------------------ bench mode */

static double now_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
}

static unsigned long peak_rss_kib(void) {
    FILE* f = fopen("/proc/self/status", "r");
    char line[256];
    unsigned long v = 0;
    if (!f) return 0;
    while (fgets(line, sizeof line, f)) {
        if (strncmp(line, "VmHWM:", 6) == 0) {
            v = strtoul(line + 6, NULL, 10);
            break;
        }
    }
    fclose(f);
    return v;
}

static void* g_bench_inst = NULL;

static int bench_prepare(void) {
    if (g_bench_inst) {
        oxi_glue_free(g_bench_inst);
        g_bench_inst = NULL;
    }
    return make_instance(&g_bench_inst);
}

static int bench_call(const char* name, const OxiArg* arg, uint32_t* out) {
    CallCtx c;
    memset(&c, 0, sizeof c);
    c.inst = g_bench_inst;
    c.name = name;
    c.args = arg;
    c.nargs = 1;
    if (run_guarded(do_call, &c)) {
        oxih_t_trap(g_kind, oxi_glue_trap_kind(g_bench_inst));
        oxih_t_print();
        return 1;
    }
    if (c.rc != 0 || c.ty != OXI_I32) {
        fprintf(stderr, "oxinative: bench export `%s` must be (i32) -> i32\n", name);
        return 2;
    }
    *out = (uint32_t)c.bits;
    return 0;
}

/* prepare (untimed) + one timed call; same split as child.rs timed_call */
static int timed_call(const char* name, const OxiArg* arg, uint32_t* out, double* ns) {
    double t;
    int rc = bench_prepare();
    if (rc) return rc;
    t = now_ns();
    rc = bench_call(name, arg, out);
    *ns = now_ns() - t;
    return rc;
}

static int bench_mode(int argc, char** argv) {
    const char* name;
    OxiArg arg;
    int warmup, iters, i, rc, stable = 1;
    double min_ms, load_ns, cold_ns, last, total, *ns;
    uint32_t expect, got;
    unsigned long reps, r;
    long timeout_ms = 0;
    int pos = 2;
    while (pos + 1 < argc && strncmp(argv[pos], "--", 2) == 0) {
        if (strcmp(argv[pos], "--max-pages") == 0) g_max_pages = (uint32_t)strtoul(argv[pos + 1], NULL, 10);
        else if (strcmp(argv[pos], "--timeout-ms") == 0) timeout_ms = strtol(argv[pos + 1], NULL, 10);
        pos += 2;
    }
    if (argc - pos != 5) {
        fputs("usage: bench [--max-pages N] [--timeout-ms N] EXPORT N WARMUP ITERS MIN_ITER_MS\n", stderr);
        return 2;
    }
    name = argv[pos];
    arg.ty = OXI_I32;
    arg.bits = (uint64_t)(uint32_t)(int32_t)strtol(argv[pos + 1], NULL, 10);
    warmup = atoi(argv[pos + 2]);
    iters = atoi(argv[pos + 3]);
    min_ms = atof(argv[pos + 4]);
    install_signals(timeout_ms);
    rc = open_host();
    if (rc) return rc;
    ns = (double*)malloc(sizeof(double) * (size_t)(iters > 0 ? iters : 1));
    if (!ns) return 2;

    load_ns = now_ns();
    rc = bench_prepare();
    load_ns = now_ns() - load_ns;
    if (rc) return rc == 2 ? 1 : 3;
    cold_ns = now_ns();
    rc = bench_call(name, &arg, &expect);
    cold_ns = now_ns() - cold_ns;
    if (rc) return rc;
    last = cold_ns;
    for (i = 0; i < warmup; i++) {
        rc = timed_call(name, &arg, &got, &last);
        if (rc) return rc;
        stable &= got == expect;
    }
    reps = (unsigned long)(min_ms * 1e6 / (last > 1.0 ? last : 1.0)) + 1;
    for (i = 0; i < iters; i++) {
        double t = 0.0, one = 0.0;
        for (r = 0; r < reps; r++) {
            rc = timed_call(name, &arg, &got, &one);
            if (rc) return rc;
            stable &= got == expect;
            t += one;
        }
        ns[i] = floor(t / (double)reps * 10.0 + 0.5) / 10.0;
    }
    printf("{\"checksum\":%u,\"checksum_stable\":%s,\"load_ns\":%.1f,\"cold_ns\":%.1f,\"warmup\":%d,\"inner_reps\":%lu,"
           "\"peak_rss_kib\":%lu,\"wasm_pages\":%u,\"iter_ns\":[",
           expect, stable ? "true" : "false", load_ns, cold_ns, warmup, reps, peak_rss_kib(),
           oxi_glue_memory_pages(g_bench_inst));
    for (i = 0; i < iters; i++) printf("%s%.1f", i ? "," : "", ns[i]);
    printf("]}\n");
    free(ns);
    return 0;
}

int main(int argc, char** argv) {
    if (argc >= 2 && strcmp(argv[1], "run") == 0) return run_mode(argc, argv);
    if (argc >= 2 && strcmp(argv[1], "bench") == 0) return bench_mode(argc, argv);
    fputs("usage: <exe> run [--max-pages N] [--timeout-ms N] [--call NAME [TY:VAL ...]]... [--deinit]\n"
          "       <exe> bench [--max-pages N] [--timeout-ms N] EXPORT N WARMUP ITERS MIN_ITER_MS\n",
          stderr);
    return 2;
}
