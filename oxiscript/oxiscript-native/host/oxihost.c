/* Fixed C driver of OxiScript native executables (stage 8.2b, slice 1).
 *
 * Linked with the C that w2c2 generated from a module, the per-module glue (oxi_glue.c) and the Rust
 * host library. It owns what only C can do: the w2c2 `trap` function (a longjmp back to the guest
 * entry that is running), a wall-clock timer, a stack-overflow handler, and two command-line modes:
 *
 *   run   [--max-pages N] [--timeout-ms N] [--fuel N] [--max-fuel N] [--unlimited-fuel]
 *         [--allow-unlimited] [--limits-mode refuse|grant-less|grant] [--ignore-limits]
 *         [--report-fuel] [--virtual-clock] [--max-pump-turns N] [--call NAME [TY:VAL ...]]... [--deinit]
 *         instantiate, resolve @limits, oxi_init, call exports, pump async tasks/timers, print the transcript.
 *   bench [--max-pages N] [--timeout-ms N] [--fuel-mode on|off] EXPORT N WARMUP ITERS MIN_ITER_MS
 *         the measuring loop of oxiperf's child.rs (cold call, warm-up, timed iterations of
 *         inner_reps calls; a fresh instance, untimed, before every call); one JSON line.
 *
 * Exit codes: 0 done (a trap is part of the transcript, not an error), 2 usage (every malformed or out of
 * range argument), 3 the module needs a host interface this driver does not provide, 4 (bench) the module
 * was refused before it ran (a `reject` line was printed), 5 (bench) oxi_init trapped, 124 wall-clock
 * timeout, 125 the C stack overflowed (SIGSEGV in or just below the stack; wasmi stops at 512 frames, this
 * build at the C stack size), 126 any other memory fault (a bug, or an access out of bounds in an
 * unchecked build), 127 a trap outside a guest entry. Transcript lines are printed as they happen.
 *
 * There is no fuel here: a runaway loop is stopped only by the wall-clock timer (slice 2 adds budget
 * checks, roadmap R3-166). Never claim fuel numbers for this engine. */
#define _GNU_SOURCE
#include <errno.h>
#include <limits.h>
#include <math.h>
#include <setjmp.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/time.h>
#include <time.h>
#include <pthread.h>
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
        _exit(127);
    }
    longjmp(g_jb, 1);
}

void oxi_trap_host(void) {
    g_kind = OXI_TRAP_HOST;
    if (!g_guard) {
        fputs("oxinative: host trap outside a guest entry\n", stderr);
        _exit(127);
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

/* Internal host maintenance entry (housekeeping): does not reset capability turn budgets. */
static int run_guarded_internal(GuardedFn fn, void* ctx) {
    g_guard = 1;
    if (setjmp(g_jb) == 0) {
        fn(ctx);
        g_guard = 0;
        return 0;
    }
    g_guard = 0;
    return 1;
}

/* ------------------------------------------------------------------ signals */

static void on_alarm(int sig) {
    static const char msg[] = "oxinative: wall-clock timeout\n";
    (void)sig;
    if (write(2, msg, sizeof msg - 1) < 0) { /* nothing to do */ }
    _exit(124);
}

/* Bounds of the main thread's stack, taken at startup. A fault in the stack or in the guard gap below it
 * (the kernel keeps 1 MiB free under the stack) is the guest overflowing the C stack; any other fault is a bug
 * or, in an unchecked build, a wild access. */
static char* g_stack_lo;
static char* g_stack_hi;

static void find_stack(void) {
    pthread_attr_t a;
    void* addr = NULL;
    size_t size = 0;
    if (pthread_getattr_np(pthread_self(), &a) == 0) {
        if (pthread_attr_getstack(&a, &addr, &size) == 0) {
            g_stack_lo = (char*)addr;
            g_stack_hi = (char*)addr + size;
        }
        pthread_attr_destroy(&a);
    }
}

static void on_fault(int sig, siginfo_t* si, void* uc) {
    static const char so[] = "oxinative: native stack overflow\n";
    static const char other[] = "oxinative: memory fault outside the stack (a bug, or a wild access in an unchecked build)\n";
    char* a = (char*)si->si_addr;
    (void)sig;
    (void)uc;
    if (g_stack_lo && a >= g_stack_lo - (1 << 20) && a < g_stack_hi) {
        if (write(2, so, sizeof so - 1) < 0) { /* nothing to do */ }
        _exit(125);
    }
    if (write(2, other, sizeof other - 1) < 0) { /* nothing to do */ }
    _exit(126);
}

/* BA-2b2r2-04: an inherited `ulimit -s unlimited` let a runaway recursion of a fuel=off build grow the C stack
 * to gigabytes (outside --max-pages) before the guard fired. Only an infinite soft limit is lowered; a finite
 * one the operator chose is kept. Must run before find_stack: glibc derives the main thread's stack bounds from
 * the limit, and the kernel checks it on every stack growth. */
#define OXI_STACK_CAP ((rlim_t)64 << 20)
static void clamp_stack(void) {
    struct rlimit rl;
    if (getrlimit(RLIMIT_STACK, &rl) == 0 && rl.rlim_cur == RLIM_INFINITY) {
        rl.rlim_cur = OXI_STACK_CAP;
        if (setrlimit(RLIMIT_STACK, &rl) == 0) {
            static const char msg[] = "oxinative: unlimited stack size inherited; the C stack is capped at 64 MiB\n";
            if (write(2, msg, sizeof msg - 1) < 0) { /* nothing to do */ }
        }
    }
}

static void install_signals(long timeout_ms) {
    static char altstack[1 << 16];
    stack_t ss;
    struct sigaction sa;
    sigset_t unblock;
    /* BA-2b2r2-03: the signal mask survives exec. A launcher that blocks SIGALRM (a server that handles signals
     * on one thread, `sigprocmask` before `exec`) disabled the wall clock, the only bound of a fuel=off build
     * and of granted unlimited fuel; blocked SIGSEGV/SIGBUS turned exit 125 into a plain kill. */
    sigemptyset(&unblock);
    sigaddset(&unblock, SIGALRM);
    sigaddset(&unblock, SIGSEGV);
    sigaddset(&unblock, SIGBUS);
    sigprocmask(SIG_UNBLOCK, &unblock, NULL);
    /* an ignored signal also survives exec (a launcher started as a background job ignores SIGINT): the front end
     * that forwards Ctrl-C / `kill` to this process (oxi-native, T9) must be able to end it */
    signal(SIGINT, SIG_DFL);
    signal(SIGTERM, SIG_DFL);
    clamp_stack();
    ss.ss_sp = altstack;
    ss.ss_size = sizeof altstack;
    ss.ss_flags = 0;
    sigaltstack(&ss, NULL);
    memset(&sa, 0, sizeof sa);
    sigemptyset(&sa.sa_mask);
    find_stack();
    sa.sa_flags = SA_ONSTACK | SA_SIGINFO;
    sa.sa_sigaction = on_fault;
    sigaction(SIGSEGV, &sa, NULL);
    sigaction(SIGBUS, &sa, NULL);
    if (timeout_ms > 0) {
        struct itimerval it;
        /* on the alternate stack: an alarm that lands on a nearly exhausted C stack must still end in 124, not 125 */
        sa.sa_flags = SA_ONSTACK;
        sa.sa_handler = on_alarm;
        sigaction(SIGALRM, &sa, NULL);
        it.it_interval.tv_sec = 0;
        it.it_interval.tv_usec = 0;
        it.it_value.tv_sec = timeout_ms / 1000;
        it.it_value.tv_usec = (timeout_ms % 1000) * 1000;
        if (setitimer(ITIMER_REAL, &it, NULL) != 0) {
            fputs("oxinative: failed to arm wall-clock timer\n", stderr);
            _exit(2);
        }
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
static int make_instance(void** out, int64_t init_budget, int attach_budget, int unlimited) {
    InitCtx c;
    void* inst;
    if (oxi_initial_pages > g_max_pages) {
        oxih_t_reject("OXS-E0409");
        return 1;
    }
    inst = oxi_glue_new();
    if (!inst) {
        oxih_t_reject("OXS-E0409");
        return 1;
    }
    if (run_guarded(do_instantiate, inst)) {
        oxih_t_reject("OXS-E0409");
        oxi_glue_free(inst);
        return 1;
    }
    oxi_glue_clamp_memory(inst, g_max_pages);
    if (attach_budget) {
        if (oxi_fuel_enabled) {
            if (!oxi_glue_has_budget(inst) || !oxi_glue_has_depth(inst)) {
                oxih_t_reject("OXS-E0408");
                oxi_glue_free(inst);
                return 1;
            }
            oxih_set_budget_ptr(oxi_glue_budget_ptr(inst));
            oxih_reset_budget(init_budget);
            oxih_set_unlimited_ptr(oxi_glue_unlimited_ptr(inst));
            oxih_set_unlimited(unlimited);
            oxih_set_depth_ptr(oxi_glue_depth_ptr(inst));
            oxih_reset_depth();
        } else {
            oxih_set_budget_ptr(NULL);
            oxih_set_unlimited_ptr(NULL);
            oxih_set_unlimited(0);
            oxih_set_depth_ptr(NULL);
        }
        oxih_hk_init(oxi_glue_memory_pages(inst));
    } else {
        int64_t* bp = oxi_glue_budget_ptr(inst);
        int32_t* up = oxi_glue_unlimited_ptr(inst);
        int32_t* dp = oxi_glue_depth_ptr(inst);
        if (bp) *bp = (INT64_MAX / 4);
        if (up) *up = oxi_fuel_enabled ? unlimited : 1;
        if (dp) *dp = 0;
    }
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

typedef struct {
    void* inst;
    int op;
    int32_t arg;
    int32_t ret;
} HkCtx;
static void do_hk(void* p) {
    HkCtx* h = (HkCtx*)p;
    if (h->op == OXI_HK_STAT) {
        h->ret = oxi_glue_collect_stat(h->inst, h->arg);
    } else {
        h->ret = oxi_glue_collect_step(h->inst, h->arg);
    }
}

/* Incremental host-driven cycle collection between calls (BA-2b2-09), matching
 * Runtime::maybe_collect_cycles. Returns 0 on success, 1 if a collector step trapped. */
static int run_housekeeping(void* inst, int eff_unlimited) {
    int32_t arg = 0;
    uint64_t fuel = 0;
    int op;
    if (!oxi_glue_has_collector(inst)) return 0;
    op = oxih_hk_begin(oxi_glue_memory_pages(inst), &arg, &fuel);
    while (op != OXI_HK_DONE) {
        HkCtx hc;
        uint64_t used;
        hc.inst = inst;
        hc.op = op;
        hc.arg = arg;
        hc.ret = 0;
        oxih_set_unlimited(0);
        oxih_reset_internal_budget(fuel);
        oxih_reset_depth();
        if (run_guarded_internal(do_hk, &hc)) {
            oxih_set_unlimited(eff_unlimited);
            return 1;
        }
        used = oxih_take_internal_fuel_used();
        op = oxih_hk_step(hc.ret, used, oxi_glue_memory_pages(inst), &arg, &fuel);
    }
    oxih_set_unlimited(eff_unlimited);
    return 0;
}

static void report_trap(void* inst) {
    oxih_t_trap(g_kind, oxi_glue_trap_kind(inst));
}

typedef struct {
    void* inst;
    uint32_t ptr;
} ReleaseCtx;
static void do_release(void* p) {
    ReleaseCtx* r = (ReleaseCtx*)p;
    oxi_glue_release(r->inst, r->ptr);
}

typedef struct {
    void* inst;
    const char* name;
    const OxiArg* args;
    uint32_t nargs;
    int rc;
} CbCtx;
static void do_cb(void* p) {
    CbCtx* c = (CbCtx*)p;
    c->rc = oxi_glue_call_cb(c->inst, c->name, c->args, c->nargs);
}

typedef struct {
    void* inst;
    int64_t now_ms;
    int64_t next_tick;
} TickCtx;
static void do_tick(void* p) {
    TickCtx* t = (TickCtx*)p;
    t->next_tick = oxi_glue_tick(t->inst, t->now_ms);
}

/* Drain one pump() batch (releases alternating with callbacks), stopping on pump_fuel or wall cap
 * inside oxih_pump_step. Runs housekeeping once if any work occurred. Returns 0 ok, 1 on trap. */
static int run_pump_once(void* inst, int64_t turn_budget, int eff_unlimited) {
    uint8_t* mem = NULL;
    uint64_t mem_len = 0;
    uint32_t scratch_ptr = 0, scratch_cap = 0;
    uint32_t rel_ptr = 0, nargs = 0;
    const char* cb_name = NULL;
    OxiArg cb_args[OXI_CB_MAX_ARGS];
    int op;

    oxi_glue_scratch(inst, &mem, &mem_len, &scratch_ptr, &scratch_cap);
    op = oxih_pump_begin(mem, mem_len, scratch_ptr, scratch_cap, &rel_ptr, &cb_name, cb_args, OXI_CB_MAX_ARGS, &nargs);
    while (op != OXI_PUMP_DONE) {
        uint64_t step_fuel = 0;
        int step_rc = 0;
        if (op == OXI_PUMP_RELEASE) {
            if (oxi_glue_has_release(inst)) {
                ReleaseCtx r;
                r.inst = inst;
                r.ptr = rel_ptr;
                oxih_reset_budget(turn_budget);
                oxih_set_unlimited(eff_unlimited);
                oxih_reset_depth();
                if (run_guarded(do_release, &r)) {
                    report_trap(inst);
                    return 1;
                }
                step_fuel = oxih_take_fuel_used();
            } else {
                step_rc = 1;
            }
        } else if (op == OXI_PUMP_CALL) {
            CbCtx c;
            c.inst = inst;
            c.name = cb_name;
            c.args = cb_args;
            c.nargs = nargs;
            c.rc = 0;
            oxih_reset_budget(turn_budget);
            oxih_set_unlimited(eff_unlimited);
            oxih_reset_depth();
            if (run_guarded(do_cb, &c)) {
                report_trap(inst);
                return 1;
            }
            step_rc = c.rc;
            if (step_rc == 0) {
                step_fuel = oxih_take_fuel_used();
            }
        }
        oxi_glue_scratch(inst, &mem, &mem_len, &scratch_ptr, &scratch_cap);
        op = oxih_pump_step_rc(step_fuel, step_rc, mem, mem_len, scratch_ptr, scratch_cap, &rel_ptr, &cb_name,
                               cb_args, OXI_CB_MAX_ARGS, &nargs);
    }
    if (oxih_pump_did_work()) {
        if (run_housekeeping(inst, eff_unlimited)) {
            report_trap(inst);
            return 1;
        }
    }
    return 0;
}

/* Drive pump() + oxi_tick() until quiescent and no future timer/task wakeups remain, or turn cap
 * is hit (OXS-E0427). Returns 0 when finished (including turn limit), 1 when a guest entry trapped. */
static int run_pump_loop(void* inst, int64_t turn_budget, int eff_unlimited, uint32_t max_pump_turns) {
    uint32_t turns = 0;
    for (;;) {
        int64_t now_ms, next_tick = -1;
        uint64_t wait_ms = 0;
        int action;
        if (max_pump_turns > 0 && turns >= max_pump_turns) {
            oxih_t_error("OXS-E0427");
            return 0;
        }
        if (run_pump_once(inst, turn_budget, eff_unlimited)) return 1;
        now_ms = oxih_timer_now_ms();
        if (oxi_glue_has_tick(inst)) {
            TickCtx t;
            t.inst = inst;
            t.now_ms = now_ms;
            t.next_tick = -1;
            oxih_reset_budget(turn_budget);
            oxih_set_unlimited(eff_unlimited);
            oxih_reset_depth();
            if (run_guarded(do_tick, &t)) {
                report_trap(inst);
                return 1;
            }
            if (run_housekeeping(inst, eff_unlimited)) {
                report_trap(inst);
                return 1;
            }
            next_tick = t.next_tick;
        }
        turns++;
        action = oxih_timer_after_turn(now_ms, next_tick, &wait_ms);
        if (action == OXI_TURN_DONE) break;
        /* BA-NP-06: sleep in bounded 50 ms chunks until the wakeup deadline is actually reached
         * (or a timer becomes due), without burning max_pump_turns or calling spurious oxi_tick(). */
        while (action == OXI_TURN_SLEEP && wait_ms > 0) {
            struct timespec ts;
            if (wait_ms > 50ULL) wait_ms = 50ULL;
            ts.tv_sec = (time_t)(wait_ms / 1000ULL);
            ts.tv_nsec = (long)((wait_ms % 1000ULL) * 1000000ULL);
            while (nanosleep(&ts, &ts) == -1 && errno == EINTR) {}
            now_ms = oxih_timer_now_ms();
            action = oxih_timer_after_turn(now_ms, next_tick, &wait_ms);
        }
        if (action == OXI_TURN_DONE) break;
    }
    return 0;
}

static int open_host(int virtual_clock) {
    int rc;
    if (oxi_n_needs > (uint32_t)(sizeof(g_handles) / sizeof(g_handles[0]))) {
        fputs("oxinative: module declares too many needs\n", stderr);
        return 3;
    }
    rc = oxih_open_clock(oxi_needs, oxi_n_needs, oxi_imp_mod, oxi_imp_name, oxi_n_imps, g_handles, oxi_imp_id,
                         virtual_clock);
    if (rc != 0) {
        fprintf(stderr, "oxinative: the module needs a host interface this driver does not provide (code %d)\n", rc);
        return 3;
    }
    oxih_set_cb_exports(oxi_cb_names, oxi_n_cbs);
    return 0;
}

/* ------------------------------------------------------------------ strict command line */

/* Decimal integer, whole string, no blanks, no sign other than '-', within [lo, hi]. */
static int parse_int(const char* s, long long lo, long long hi, long long* out) {
    char* end = NULL;
    long long v;
    if (!(s[0] == '-' || (s[0] >= '0' && s[0] <= '9'))) return 1;
    errno = 0;
    v = strtoll(s, &end, 10);
    if (errno != 0 || end == s || *end != '\0' || v < lo || v > hi) return 1;
    *out = v;
    return 0;
}

/* Hexadecimal digits only (the "0x" is already stripped), 1..maxdigits of them. */
static int parse_hex(const char* s, size_t maxdigits, uint64_t* out) {
    size_t n = 0;
    uint64_t v = 0;
    for (; s[n]; n++) {
        char c = s[n];
        int d;
        if (c >= '0' && c <= '9') d = c - '0';
        else if (c >= 'a' && c <= 'f') d = c - 'a' + 10;
        else if (c >= 'A' && c <= 'F') d = c - 'A' + 10;
        else return 1;
        if (n >= maxdigits) return 1;
        v = (v << 4) | (uint64_t)d;
    }
    if (n == 0) return 1;
    *out = v;
    return 0;
}

static int parse_arg(const char* s, OxiArg* a) {
    long long v;
    uint64_t u;
    if (strncmp(s, "i32:", 4) == 0) {
        if (parse_int(s + 4, -2147483648LL, 2147483647LL, &v)) return 1;
        a->ty = OXI_I32;
        a->bits = (uint64_t)(uint32_t)(int32_t)v;
    } else if (strncmp(s, "i64:", 4) == 0) {
        if (parse_int(s + 4, LLONG_MIN, LLONG_MAX, &v)) return 1;
        a->ty = OXI_I64;
        a->bits = (uint64_t)v;
    } else if (strncmp(s, "f32:0x", 6) == 0) {
        if (parse_hex(s + 6, 8, &u)) return 1;
        a->ty = OXI_F32;
        a->bits = u;
    } else if (strncmp(s, "f64:0x", 6) == 0) {
        if (parse_hex(s + 6, 16, &u)) return 1;
        a->ty = OXI_F64;
        a->bits = u;
    } else {
        return 1;
    }
    return 0;
}

static int usage_error(const char* what, const char* arg) {
    fprintf(stderr, "oxinative: %s `%s`\n", what, arg);
    return 2;
}

typedef struct {
    long timeout_ms;
    uint64_t host_fuel;
    uint64_t host_max_fuel;
    uint32_t host_max_pages;
    int allow_unlimited;
    int unlimited_fuel;
    int policy_mode;
    int ignore_limits;
    int report_fuel;
    int virtual_clock;
    int has_max_pump_turns;
    uint32_t max_pump_turns;
    int req_fuel_mode; /* -1 = artifact default, 0 = off, 1 = on */
} RunOpts;

/* Limit and budget CLI options. Returns 0 when argv[*i] was one of them (and advances *i),
 * 1 when it was not, 2 when it was malformed (a message is printed). */
static int limit_option(int argc, char** argv, int* i, RunOpts* o) {
    long long v;
    if (strcmp(argv[*i], "--max-pages") == 0) {
        if (*i + 1 >= argc || parse_int(argv[*i + 1], 1, 65536, &v)) return usage_error("--max-pages needs a number 1..65536, got", *i + 1 < argc ? argv[*i + 1] : "(nothing)");
        o->host_max_pages = (uint32_t)v;
        g_max_pages = (uint32_t)v;
        (*i)++;
        return 0;
    }
    if (strcmp(argv[*i], "--timeout-ms") == 0) {
        if (*i + 1 >= argc || parse_int(argv[*i + 1], 0, 2147483647LL, &v)) return usage_error("--timeout-ms needs a number 0..2147483647, got", *i + 1 < argc ? argv[*i + 1] : "(nothing)");
        o->timeout_ms = (long)v;
        (*i)++;
        return 0;
    }
    if (strcmp(argv[*i], "--fuel") == 0) {
        if (*i + 1 >= argc || parse_int(argv[*i + 1], 1, LLONG_MAX, &v)) return usage_error("--fuel needs a positive integer, got", *i + 1 < argc ? argv[*i + 1] : "(nothing)");
        o->host_fuel = (uint64_t)v;
        (*i)++;
        return 0;
    }
    if (strcmp(argv[*i], "--max-fuel") == 0) {
        if (*i + 1 >= argc || parse_int(argv[*i + 1], 1, LLONG_MAX, &v)) return usage_error("--max-fuel needs a positive integer, got", *i + 1 < argc ? argv[*i + 1] : "(nothing)");
        o->host_max_fuel = (uint64_t)v;
        (*i)++;
        return 0;
    }
    if (strcmp(argv[*i], "--limits-mode") == 0) {
        const char* m;
        if (*i + 1 >= argc) return usage_error("--limits-mode needs refuse|grant-less|grant, got", "(nothing)");
        m = argv[*i + 1];
        if (strcmp(m, "refuse") == 0) o->policy_mode = 0;
        else if (strcmp(m, "grant-less") == 0) o->policy_mode = 1;
        else if (strcmp(m, "grant") == 0) o->policy_mode = 2;
        else return usage_error("--limits-mode needs refuse|grant-less|grant, got", m);
        (*i)++;
        return 0;
    }
    if (strcmp(argv[*i], "--allow-unlimited") == 0) {
        o->allow_unlimited = 1;
        return 0;
    }
    if (strcmp(argv[*i], "--unlimited-fuel") == 0) {
        o->unlimited_fuel = 1;
        return 0;
    }
    if (strcmp(argv[*i], "--ignore-limits") == 0) {
        o->ignore_limits = 1;
        return 0;
    }
    if (strcmp(argv[*i], "--report-fuel") == 0) {
        o->report_fuel = 1;
        return 0;
    }
    if (strcmp(argv[*i], "--fuel-mode") == 0) {
        const char* m;
        if (*i + 1 >= argc) return usage_error("--fuel-mode needs on|off, got", "(nothing)");
        m = argv[*i + 1];
        if (strcmp(m, "on") == 0) o->req_fuel_mode = 1;
        else if (strcmp(m, "off") == 0) o->req_fuel_mode = 0;
        else return usage_error("--fuel-mode needs on|off, got", m);
        (*i)++;
        return 0;
    }
    return 1;
}

static int64_t clamp_budget(uint64_t u) {
    if (u > (uint64_t)INT64_MAX) return INT64_MAX;
    return (int64_t)u;
}

/* ------------------------------------------------------------------ run mode */

static int run_mode(int argc, char** argv) {
    void* inst = NULL;
    int i, st, did_deinit = 0;
    RunOpts opts;
    uint64_t eff_fuel = 0, eff_pump_fuel = 0;
    int eff_unlimited = 0;
    uint32_t eff_max_pages = 256;
    int64_t turn_budget = 0, deinit_budget = 0;
    memset(&opts, 0, sizeof opts);
    opts.req_fuel_mode = -1;
    /* first pass: every option and every argument is validated before anything runs */
    for (i = 2; i < argc; i++) {
        int r = limit_option(argc, argv, &i, &opts);
        if (r == 2) return 2;
        if (r == 0) continue;
        if (strcmp(argv[i], "--call") == 0) {
            OxiArg tmp;
            uint32_t n = 0;
            if (i + 1 >= argc) return usage_error("--call needs an export name", "(nothing)");
            i++;
            while (i + 1 < argc && strncmp(argv[i + 1], "--", 2) != 0) {
                if (n >= 8 || parse_arg(argv[i + 1], &tmp)) return usage_error("bad argument", argv[i + 1]);
                n++;
                i++;
            }
        } else if (strcmp(argv[i], "--deinit") == 0) {
            did_deinit = 1;
        } else if (strcmp(argv[i], "--virtual-clock") == 0) {
            opts.virtual_clock = 1;
        } else if (strcmp(argv[i], "--max-pump-turns") == 0) {
            long long v;
            if (i + 1 >= argc || parse_int(argv[i + 1], 0, 2147483647LL, &v)) {
                return usage_error("--max-pump-turns needs a number 0..2147483647, got",
                                   i + 1 < argc ? argv[i + 1] : "(nothing)");
            }
            opts.has_max_pump_turns = 1;
            opts.max_pump_turns = (uint32_t)v;
            i++;
        } else {
            return usage_error("unknown option", argv[i]);
        }
    }
    if (!opts.has_max_pump_turns) opts.max_pump_turns = 100000;
    if (opts.req_fuel_mode == 1 && !oxi_fuel_enabled) {
        fputs("oxinative: executable was built with fuel=off; refusing --fuel-mode on\n", stderr);
        return 2;
    }
    if (opts.req_fuel_mode == 0 && oxi_fuel_enabled) {
        fputs("oxinative: executable was built with fuel=on; refusing --fuel-mode off\n", stderr);
        return 2;
    }
    if (!oxi_fuel_enabled && (opts.host_fuel > 0 || opts.host_max_fuel > 0 || opts.report_fuel)) {
        fputs("oxinative: --fuel, --max-fuel and --report-fuel require a fuel=on build (--fuel-mode on)\n", stderr);
        return 2;
    }
    /* BA-2b2-08 / D-50: the operator's --unlimited-fuel and fuel=off builds never run without a
     * wall clock (60 s default, matching Limits::unlimited_wall_micros, when timeout_ms is 0). */
    if ((!oxi_fuel_enabled || opts.unlimited_fuel) && opts.timeout_ms == 0) opts.timeout_ms = 60000;
    install_signals(opts.timeout_ms);
    st = open_host(opts.virtual_clock);
    if (st) return st;
    oxih_set_mode(1, 1); /* after the open: it creates the host state, the mode lives in it */
    if (oxih_resolve_limits(
            oxi_req_has_fuel, oxi_req_fuel,
            oxi_req_has_pump_fuel, oxi_req_pump_fuel,
            oxi_req_has_memory_mib, oxi_req_memory_mib,
            opts.host_fuel, opts.host_max_pages, opts.host_max_fuel,
            opts.allow_unlimited, opts.unlimited_fuel, opts.policy_mode, opts.ignore_limits,
            opts.timeout_ms > 0 ? 1 : 0, (int)oxi_fuel_enabled,
            &eff_fuel, &eff_pump_fuel, &eff_unlimited, &eff_max_pages) != 0) {
        goto done;
    }
    g_max_pages = eff_max_pages;
    turn_budget = eff_unlimited ? (INT64_MAX / 2) : clamp_budget(eff_fuel);
    /* BA-2b2-06: Runtime::deinit enters oxi_deinit, oxi_collect_cycles and oxi_live_objects through
     * `invoke`, each with the per-call budget (not the pump budget) */
    deinit_budget = turn_budget;
    st = make_instance(&inst, turn_budget, 1, eff_unlimited);
    if (st == 1) goto done;
    if (st == 2) {
        report_trap(inst);
        if (opts.report_fuel) oxih_t_fuel("init", oxih_take_fuel_used());
        goto done;
    }
    if (opts.report_fuel) oxih_t_fuel("init", oxih_take_fuel_used());
    if (run_pump_loop(inst, turn_budget, eff_unlimited, opts.max_pump_turns)) {
        goto done;
    }
    for (i = 2; i < argc; i++) {
        if (strcmp(argv[i], "--call") == 0 && i + 1 < argc) {
            OxiArg args[8];
            CallCtx c;
            uint32_t n = 0;
            const char* name = argv[++i];
            while (i + 1 < argc && strncmp(argv[i + 1], "--", 2) != 0) {
                parse_arg(argv[i + 1], &args[n]); /* validated in the first pass */
                n++;
                i++;
            }
            memset(&c, 0, sizeof c);
            c.inst = inst;
            c.name = name;
            c.args = args;
            c.nargs = n;
            oxih_reset_budget(turn_budget);
            oxih_set_unlimited(eff_unlimited);
            oxih_reset_depth();
            if (run_guarded(do_call, &c)) {
                report_trap(inst);
                if (opts.report_fuel) oxih_t_fuel(name, oxih_take_fuel_used());
                goto done;
            }
            if (c.rc != 0) {
                fprintf(stderr, "oxinative: call `%s`: %s\n", name, c.rc == 1 ? "no such export" : "argument types do not match");
                oxih_set_budget_ptr(NULL);
                oxih_set_unlimited_ptr(NULL);
                oxih_set_depth_ptr(NULL);
                if (inst) oxi_glue_free(inst);
                return 2;
            }
            {
                uint64_t user_fuel = oxih_take_fuel_used();
                if (run_housekeeping(inst, eff_unlimited)) {
                    report_trap(inst);
                    if (opts.report_fuel) oxih_t_fuel(name, user_fuel);
                    goto done;
                }
                if (c.ty == OXI_VOID) oxih_t_void(name);
                else oxih_t_ret(name, c.ty, c.bits);
                if (opts.report_fuel) oxih_t_fuel(name, user_fuel);
                if (run_pump_loop(inst, turn_budget, eff_unlimited, opts.max_pump_turns)) {
                    goto done;
                }
            }
        } else if (strcmp(argv[i], "--deinit") == 0 || strcmp(argv[i], "--virtual-clock") == 0) {
            if (strcmp(argv[i], "--deinit") == 0) did_deinit = 1;
        } else if (strcmp(argv[i], "--max-pages") == 0 || strcmp(argv[i], "--timeout-ms") == 0 || strcmp(argv[i], "--fuel") == 0 || strcmp(argv[i], "--max-fuel") == 0 || strcmp(argv[i], "--limits-mode") == 0 || strcmp(argv[i], "--fuel-mode") == 0 || strcmp(argv[i], "--max-pump-turns") == 0) {
            i++;
        }
    }
    if (did_deinit) {
        DeinitCtx d;
        memset(&d, 0, sizeof d);
        d.inst = inst;
        d.step = 0;
        oxih_reset_budget(deinit_budget);
        oxih_set_unlimited(eff_unlimited);
        oxih_reset_depth();
        if (run_guarded(do_deinit, &d)) {
            report_trap(inst);
            goto done;
        }
        if (d.rc != 0) goto done; /* module without the deinit exports: no line, like the reference */
        if (oxi_glue_has_release(inst)) {
            uint32_t rel_ptr = 0;
            while (oxih_deinit_next_release(&rel_ptr)) {
                ReleaseCtx r;
                r.inst = inst;
                r.ptr = rel_ptr;
                oxih_reset_budget(deinit_budget);
                oxih_set_unlimited(eff_unlimited);
                oxih_reset_depth();
                if (run_guarded(do_release, &r)) {
                    report_trap(inst);
                    goto done;
                }
            }
        }
        {
            int step;
            for (step = 1; step < 3; step++) {
                d.step = step;
                oxih_reset_budget(deinit_budget);
                oxih_set_unlimited(eff_unlimited);
                oxih_reset_depth();
                if (run_guarded(do_deinit, &d)) {
                    report_trap(inst);
                    goto done;
                }
                if (d.rc != 0) goto done;
            }
        }
        oxih_t_deinit(d.live);
    }
done:
    oxih_set_budget_ptr(NULL);
    oxih_set_unlimited_ptr(NULL);
    oxih_set_depth_ptr(NULL);
    if (inst) oxi_glue_free(inst);
    oxih_t_print(); /* nothing left to print: lines were streamed */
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

/* the same guard as child.rs MAX_PUMP_TURNS */
#define BENCH_MAX_PUMP_TURNS 10000000u
/* oxi_tick returns this very value while a task is still ready (child.rs ASYNC_NOW_MS) */
#define BENCH_ASYNC_NOW_MS 1000000

static void* g_bench_inst = NULL;

static int bench_prepare(void) {
    if (g_bench_inst) {
        oxi_glue_free(g_bench_inst);
        g_bench_inst = NULL;
    }
    {
        int rc = make_instance(&g_bench_inst, (INT64_MAX / 4), 0, 0);
        /* the cycle-collector housekeeping of the async path below (untimed; the synchronous path never runs it) */
        /* bench mode never runs oxih_resolve_limits: give the housekeeping policy the harness limits wasmi uses */
        oxih_set_bench_limits(g_max_pages);
        if (rc == 0) oxih_hk_init(oxi_glue_memory_pages(g_bench_inst));
        return rc;
    }
}

static int bench_call(const char* name, const OxiArg* arg, uint32_t* out, uint64_t* out_fuel) {
    CallCtx c;
    int64_t* bp = oxi_glue_budget_ptr(g_bench_inst);
    int32_t* up = oxi_glue_unlimited_ptr(g_bench_inst);
    int32_t* dp = oxi_glue_depth_ptr(g_bench_inst);
    if (bp) *bp = (INT64_MAX / 4);
    if (up) *up = 0;
    if (dp) *dp = 0;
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
    if (c.rc == 0 && c.ty == OXI_VOID) {
        /* An async workload (`@host export async function run(n): void` + `export function result(): u32`):
         * the same timed region as child.rs `Wasmi::call`: `run`, then `oxi_tick(BENCH_ASYNC_NOW_MS)` until it
         * returns something else (nothing ready; no timers exist), then `result()`. No host pump, no clock.
         * Like wasmi's call_export and tick, every guest entry is followed by one housekeeping turn
         * (run_housekeeping: the collector's stat call, a step only on memory growth or pressure).
         * The harness grants the large per-call budget on every entry. Fuel is not reported for these. */
        CallCtx r;
        unsigned long turns;
        int settled = 0;
        if (oxi_fuel_enabled) {
            fprintf(stderr, "oxinative: bench export `%s` is async; async workloads are not measured with fuel metering\n", name);
            return 2;
        }
        if (run_housekeeping(g_bench_inst, 0)) {
            report_trap(g_bench_inst);
            oxih_t_print();
            return 1;
        }
        for (turns = 0; turns < BENCH_MAX_PUMP_TURNS && !settled; turns++) {
            TickCtx t;
            t.inst = g_bench_inst;
            t.now_ms = BENCH_ASYNC_NOW_MS;
            t.next_tick = -1;
            oxih_reset_budget(INT64_MAX / 4);
            oxih_set_unlimited(0);
            oxih_reset_depth();
            if (run_guarded(do_tick, &t) || run_housekeeping(g_bench_inst, 0)) {
                report_trap(g_bench_inst);
                oxih_t_print();
                return 1;
            }
            settled = t.next_tick != BENCH_ASYNC_NOW_MS;
        }
        if (!settled) {
            fprintf(stderr, "oxinative: async bench export `%s`: the scheduler never settled\n", name);
            return 2;
        }
        memset(&r, 0, sizeof r);
        r.inst = g_bench_inst;
        r.name = "result";
        r.args = NULL;
        r.nargs = 0;
        if (bp) *bp = (INT64_MAX / 4);
        if (dp) *dp = 0;
        if (run_guarded(do_call, &r) || run_housekeeping(g_bench_inst, 0)) {
            oxih_t_trap(g_kind, oxi_glue_trap_kind(g_bench_inst));
            oxih_t_print();
            return 1;
        }
        if (r.rc != 0 || r.ty != OXI_I32) {
            fprintf(stderr, "oxinative: async bench export `%s` needs `result(): u32`\n", name);
            return 2;
        }
        *out = (uint32_t)r.bits;
        if (out_fuel) *out_fuel = 0;
        return 0;
    }
    if (c.rc != 0 || c.ty != OXI_I32) {
        fprintf(stderr, "oxinative: bench export `%s` must be (i32) -> i32 or an async `run(i32): void` with `result(): u32`\n", name);
        return 2;
    }
    *out = (uint32_t)c.bits;
    if (out_fuel) {
        if (oxi_fuel_enabled && bp && *bp >= 0) {
            *out_fuel = (uint64_t)((INT64_MAX / 4) - *bp);
        } else {
            *out_fuel = 0;
        }
    }
    return 0;
}

/* prepare (untimed) + one timed call; same split as child.rs timed_call */
static int timed_call(const char* name, const OxiArg* arg, uint32_t* out, uint64_t* out_fuel, double* ns) {
    double t;
    int rc = bench_prepare();
    if (rc) return rc;
    t = now_ns();
    rc = bench_call(name, arg, out, out_fuel);
    *ns = now_ns() - t;
    return rc;
}

static int bench_mode(int argc, char** argv) {
    const char* name;
    OxiArg arg;
    int warmup, iters, i, rc, stable = 1, fuel_stable = 1;
    double min_ms, load_ns, cold_ns, last, *ns;
    uint32_t expect, got;
    uint64_t first_fuel = 0, call_fuel = 0;
    unsigned long reps, r;
    RunOpts opts;
    int pos = 2;
    long long v;
    memset(&opts, 0, sizeof opts);
    opts.req_fuel_mode = -1;
    while (pos < argc && strncmp(argv[pos], "--", 2) == 0) {
        int lr = limit_option(argc, argv, &pos, &opts);
        if (lr == 2) return 2;
        if (lr == 1) return usage_error("unknown option", argv[pos]);
        pos++;
    }
    /* BA-2b2r2-07: a measurement says which mode it measured; the artifact must agree */
    if (opts.req_fuel_mode >= 0 && opts.req_fuel_mode != (int)oxi_fuel_enabled) {
        fprintf(stderr, "oxinative: executable was built with fuel=%s; refusing --fuel-mode %s\n", oxi_fuel_enabled ? "on" : "off", opts.req_fuel_mode ? "on" : "off");
        return 2;
    }
    if (argc - pos != 5) {
        fputs("usage: bench [--max-pages N] [--timeout-ms N] [--fuel-mode on|off] EXPORT N WARMUP ITERS MIN_ITER_MS\n", stderr);
        return 2;
    }
    name = argv[pos];
    arg.ty = OXI_I32;
    if (parse_int(argv[pos + 1], -2147483648LL, 2147483647LL, &v)) return usage_error("bad N", argv[pos + 1]);
    arg.bits = (uint64_t)(uint32_t)(int32_t)v;
    if (parse_int(argv[pos + 2], 0, 1000000, &v)) return usage_error("bad WARMUP", argv[pos + 2]);
    warmup = (int)v;
    if (parse_int(argv[pos + 3], 0, 1000000, &v)) return usage_error("bad ITERS", argv[pos + 3]);
    iters = (int)v;
    min_ms = strtod(argv[pos + 4], NULL);
    if (!(min_ms >= 0.0 && min_ms < 1e9)) return usage_error("bad MIN_ITER_MS", argv[pos + 4]);
    /* BA-2b2r2-13: bench of a fuel=off executable gets the same 60 s default wall clock as run
     * when --timeout-ms is omitted (or 0). */
    if (!oxi_fuel_enabled && opts.timeout_ms == 0) opts.timeout_ms = 60000;
    install_signals(opts.timeout_ms);
    rc = open_host(0);
    if (rc) return rc;
    oxih_set_mode(1, 0); /* print reject/trap lines at once; collect no log transcript in the timed calls */
    ns = (double*)malloc(sizeof(double) * (size_t)(iters > 0 ? iters : 1));
    if (!ns) return 2;

    load_ns = now_ns();
    rc = bench_prepare();
    load_ns = now_ns() - load_ns;
    if (rc == 1) { rc = 4; goto bench_done; } /* refused before it ran: the reject line is printed */
    if (rc == 2) {
        report_trap(g_bench_inst);
        rc = 5;
        goto bench_done;
    }
    cold_ns = now_ns();
    rc = bench_call(name, &arg, &expect, &first_fuel);
    cold_ns = now_ns() - cold_ns;
    if (rc) goto bench_done;
    last = cold_ns;
    for (i = 0; i < warmup; i++) {
        rc = timed_call(name, &arg, &got, &call_fuel, &last);
        if (rc) goto bench_done;
        stable &= got == expect;
        fuel_stable &= call_fuel == first_fuel;
    }
    reps = (unsigned long)(min_ms * 1e6 / (last > 1.0 ? last : 1.0)) + 1;
    for (i = 0; i < iters; i++) {
        double t = 0.0, one = 0.0;
        for (r = 0; r < reps; r++) {
            rc = timed_call(name, &arg, &got, &call_fuel, &one);
            if (rc) goto bench_done;
            stable &= got == expect;
            fuel_stable &= call_fuel == first_fuel;
            t += one;
        }
        ns[i] = floor(t / (double)reps * 10.0 + 0.5) / 10.0;
    }
    printf("{\"checksum\":%u,\"checksum_stable\":%s,\"load_ns\":%.1f,\"cold_ns\":%.1f,\"warmup\":%d,\"inner_reps\":%lu,"
           "\"peak_rss_kib\":%lu,\"wasm_pages\":%u,",
           expect, stable ? "true" : "false", load_ns, cold_ns, warmup, reps, peak_rss_kib(),
           oxi_glue_memory_pages(g_bench_inst));
    if (oxi_fuel_enabled && first_fuel > 0) {
        printf("\"fuel\":%llu,\"fuel_stable\":%s,", (unsigned long long)first_fuel, fuel_stable ? "true" : "false");
    }
    printf("\"iter_ns\":[");
    for (i = 0; i < iters; i++) printf("%s%.1f", i ? "," : "", ns[i]);
    printf("]}\n");
    rc = 0;
bench_done:
    if (g_bench_inst) {
        oxi_glue_free(g_bench_inst);
        g_bench_inst = NULL;
    }
    free(ns);
    return rc;
}

/* BA-2b2r2-08: the guest runs on a thread whose stack is sized for the deepest legal recursion: 512 frames of the
 * largest frame the loader admits (OXS-E0434), times a safety factor for the C compiler (glue.rs emits the figure
 * from the ABI constants). The main thread's stack is whatever `ulimit -s` says, which neither promised that nor
 * could be raised after startup. Everything of the driver runs on this one thread: the Rust host's thread-locals,
 * the longjmp of a trap, the alternate signal stack and the stack bounds of the fault handler are all per thread. */
extern const unsigned long oxi_guest_stack_bytes;
extern const unsigned long oxi_guest_guard_bytes;

typedef struct { int argc; char** argv; int rc; } MainArgs;

static int driver_main(int argc, char** argv) {
    if (argc >= 2 && strcmp(argv[1], "run") == 0) return run_mode(argc, argv);
    if (argc >= 2 && strcmp(argv[1], "bench") == 0) return bench_mode(argc, argv);
    fputs("usage: <exe> run [--max-pages N] [--timeout-ms N] [--call NAME [TY:VAL ...]]... [--deinit]\n"
          "       <exe> bench [--max-pages N] [--timeout-ms N] [--fuel-mode on|off] EXPORT N WARMUP ITERS MIN_ITER_MS\n",
          stderr);
    return 2;
}

static void* driver_thread(void* p) {
    MainArgs* m = (MainArgs*)p;
    m->rc = driver_main(m->argc, m->argv);
    return NULL;
}

int main(int argc, char** argv) {
    MainArgs m;
    pthread_attr_t a;
    pthread_t t;
    m.argc = argc;
    m.argv = argv;
    m.rc = 2;
    if (pthread_attr_init(&a) == 0) {
        if (pthread_attr_setstacksize(&a, (size_t)oxi_guest_stack_bytes) == 0 &&
            pthread_attr_setguardsize(&a, (size_t)oxi_guest_guard_bytes) == 0 &&
            pthread_create(&t, &a, driver_thread, &m) == 0) {
            pthread_attr_destroy(&a);
            pthread_join(t, NULL);
            return m.rc;
        }
        pthread_attr_destroy(&a);
    }
    /* no thread (address space or a limit): refuse rather than run on a stack nobody sized */
    fputs("oxinative: cannot create the guest thread with a " "stack of the size this module needs\n", stderr);
    return 2;
}
