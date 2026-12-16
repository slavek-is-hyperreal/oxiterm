/* Interface between the fixed C driver (oxihost.c), the per-module generated glue (oxi_glue.c)
 * and the Rust host library (oxiscript-native-host, libiscript_native_host.a). */
#ifndef OXIHOST_H
#define OXIHOST_H

#include <stdint.h>

/* Value types of exported-function arguments and results. */
#define OXI_I32 0
#define OXI_I64 1
#define OXI_F32 2
#define OXI_F64 3
#define OXI_VOID 255

typedef struct OxiArg {
    uint8_t ty;
    uint64_t bits; /* i32 zero-extended, f32/f64 as bit patterns */
} OxiArg;

/* Engine trap ids (the numbering of oxiscript-native-host, not w2c2's enum). */
#define OXI_TRAP_UNREACHABLE 0
#define OXI_TRAP_DIV_BY_ZERO 1
#define OXI_TRAP_INT_OVERFLOW 2
#define OXI_TRAP_BAD_CONVERSION 3
#define OXI_TRAP_ALLOC_FAILED 4
#define OXI_TRAP_MEMORY_OOB 6
#define OXI_TRAP_TABLE_OOB 7
#define OXI_TRAP_UNINIT_ELEMENT 8
#define OXI_TRAP_INDIRECT_MISMATCH 9
#define OXI_TRAP_STACK_OVERFLOW 100
#define OXI_TRAP_HOST 102
#define OXI_TRAP_OTHER 103

/* ---- Rust host library ---- */
int oxih_open(const char* const* needs, uint32_t n_needs, const char* const* imp_mod, const char* const* imp_name,
              uint32_t n_imps, uint32_t* handles, uint32_t* imp_ids);
int oxih_open_clock(const char* const* needs, uint32_t n_needs, const char* const* imp_mod, const char* const* imp_name,
                    uint32_t n_imps, uint32_t* handles, uint32_t* imp_ids, int virtual_clock);
void oxih_begin_turn(void);
void oxih_end_turn(void);
int oxih_call(uint32_t imp_id, uint8_t* mem, uint64_t mem_len, const uint64_t* args, uint32_t nargs, uint64_t* res,
              uint32_t nres);
void oxih_t_trap(int32_t kind, uint32_t guest_raw);
void oxih_t_ret(const char* name, uint8_t ty, uint64_t bits);
void oxih_t_void(const char* name);
void oxih_t_deinit(int32_t live);
void oxih_t_reject(const char* code);
void oxih_t_error(const char* code);
void oxih_t_print(void);
void oxih_set_mode(int stream, int collect);
void oxih_set_budget_ptr(int64_t* ptr);
void oxih_reset_budget(int64_t budget);
void oxih_set_depth_ptr(int32_t* ptr);
void oxih_reset_depth(void);
void oxih_set_unlimited_ptr(int32_t* ptr);
void oxih_set_unlimited(int enable);
uint64_t oxih_take_fuel_used(void);
void oxih_set_report_fuel(int enable);
void oxih_t_fuel(const char* what, uint64_t used);
/* Housekeeping state machine (BA-2b2-09). */
#define OXI_HK_DONE 0
#define OXI_HK_STAT 1
#define OXI_HK_STEP 2
void oxih_hk_init(uint32_t init_pages);
void oxih_set_bench_limits(uint32_t max_pages);
int oxih_hk_begin(uint32_t pages, int32_t* out_arg, uint64_t* out_fuel);
int oxih_hk_step(int32_t ret, uint64_t fuel_used, uint32_t pages, int32_t* out_arg, uint64_t* out_fuel);
void oxih_reset_internal_budget(uint64_t budget);
uint64_t oxih_take_internal_fuel_used(void);
/* Async scheduler pump & timer coordination (stage 8.4 native pump). */
#define OXI_CB_MAX_ARGS 16
#define OXI_PUMP_DONE 0
#define OXI_PUMP_RELEASE 1
#define OXI_PUMP_CALL 2
#define OXI_TURN_DONE 0
#define OXI_TURN_CONTINUE 1
#define OXI_TURN_SLEEP 2
void oxih_set_cb_exports(const char* const* names, uint32_t n_cbs);
int oxih_pump_begin(uint8_t* mem, uint64_t mem_len, uint32_t scratch_ptr, uint32_t scratch_cap,
                    uint32_t* out_ptr, const char** out_cb_name, OxiArg* out_args, uint32_t max_args,
                    uint32_t* out_nargs);
int oxih_pump_step(uint64_t last_fuel_used, uint8_t* mem, uint64_t mem_len, uint32_t scratch_ptr, uint32_t scratch_cap,
                   uint32_t* out_ptr, const char** out_cb_name, OxiArg* out_args, uint32_t max_args,
                   uint32_t* out_nargs);
int oxih_pump_step_rc(uint64_t last_fuel_used, int last_rc, uint8_t* mem, uint64_t mem_len, uint32_t scratch_ptr,
                      uint32_t scratch_cap, uint32_t* out_ptr, const char** out_cb_name, OxiArg* out_args,
                      uint32_t max_args, uint32_t* out_nargs);
int oxih_pump_did_work(void);
int oxih_deinit_next_release(uint32_t* out_ptr);
int64_t oxih_timer_now_ms(void);
int oxih_timer_after_turn(int64_t now_ms, int64_t next_tick, uint64_t* out_wait_ms);
int oxih_resolve_limits(
    uint8_t req_has_fuel, uint64_t req_fuel,
    uint8_t req_has_pump, uint64_t req_pump,
    uint8_t req_has_mem_mib, uint32_t req_mem_mib,
    uint64_t host_fuel, uint32_t host_max_pages, uint64_t host_max_fuel,
    int allow_unlimited, int unlimited_fuel, int policy_mode, int ignore_limits, int has_timeout,
    int fuel_enabled,
    uint64_t* out_fuel, uint64_t* out_pump_fuel, int* out_unlimited, uint32_t* out_max_pages);

/* ---- driver (oxihost.c), called by the glue's import wrappers ---- */
void oxi_trap_host(void) __attribute__((noreturn));

/* ---- generated glue (oxi_glue.c) ---- */
extern const char* const oxi_needs[];
extern const uint32_t oxi_n_needs;
extern const char* const oxi_imp_mod[];
extern const char* const oxi_imp_name[];
extern const uint32_t oxi_n_imps;
extern uint32_t oxi_imp_id[];
extern const char* const oxi_cb_names[];
extern const uint32_t oxi_n_cbs;
extern const uint32_t oxi_initial_pages; /* initial size of the module's memory, checked before allocating */
extern const uint8_t oxi_fuel_enabled; /* 1 when built with fuel=on (meter + verify), 0 when built with fuel=off */
extern const uint8_t oxi_req_has_fuel;
extern const uint64_t oxi_req_fuel;
extern const uint8_t oxi_req_has_pump_fuel;
extern const uint64_t oxi_req_pump_fuel;
extern const uint8_t oxi_req_has_memory_mib;
extern const uint32_t oxi_req_memory_mib;

struct OxiInst; /* opaque: the glue casts to m3_oxiInstance */
void* oxi_glue_new(void);                                   /* calloc'd instance */
void oxi_glue_instantiate(void* inst);                      /* m3_oxiInstantiate(inst, NULL); may trap */
void oxi_glue_free(void* inst);                             /* m3_oxiFreeInstance + free */
void oxi_glue_init(void* inst, const uint32_t* handles);    /* oxi_init(handles...) */
uint32_t oxi_glue_memory_pages(void* inst);
void oxi_glue_clamp_memory(void* inst, uint32_t max_pages); /* memory.grow stops at max_pages */
uint32_t oxi_glue_trap_kind(void* inst);                    /* value of the exported global oxi_trap_kind */
int oxi_glue_has_budget(void* inst);                        /* 1 when module exports mutable i64 oxi_budget */
int64_t* oxi_glue_budget_ptr(void* inst);                   /* pointer to oxi_budget inside instance, or NULL */
int oxi_glue_has_depth(void* inst);                         /* 1 when module exports mutable i32 oxi_depth */
int32_t* oxi_glue_depth_ptr(void* inst);                    /* pointer to oxi_depth inside instance, or NULL */
int oxi_glue_has_unlimited(void* inst);                     /* 1 when module exports mutable i32 oxi_unlimited */
int32_t* oxi_glue_unlimited_ptr(void* inst);                /* pointer to oxi_unlimited inside instance, or NULL */
/* 0 ok, 1 no such exported function, 2 argument types/count do not match */
int oxi_glue_call(void* inst, const char* name, const OxiArg* args, uint32_t nargs, uint8_t* ty, uint64_t* bits);
/* Deinit sequence of Runtime::deinit, one guest entry per step: 0 oxi_deinit, 1 oxi_collect_cycles,
 * 2 oxi_live_objects (result in *live). Returns 1 when the module does not export the function. */
int oxi_glue_deinit_step(void* inst, int step, int32_t* live);
/* Optional incremental cycle collector exports (`oxi_collect_step`, `oxi_collect_stat`). */
int oxi_glue_has_collector(void* inst);
int32_t oxi_glue_collect_step(void* inst, int32_t units);
int32_t oxi_glue_collect_stat(void* inst, int32_t key);
/* Scheduler pump / callback exports (`oxi_tick`, `oxi_release`, `oxi_scratch_*`, `cb:...`). */
int oxi_glue_has_tick(void* inst);
int64_t oxi_glue_tick(void* inst, int64_t now_ms);
int oxi_glue_has_release(void* inst);
void oxi_glue_release(void* inst, uint32_t ptr);
void oxi_glue_scratch(void* inst, uint8_t** mem, uint64_t* mem_len, uint32_t* scratch_ptr, uint32_t* scratch_cap);
/* 0 ok, 1 no such callback export, 2 argument types/count do not match */
int oxi_glue_call_cb(void* inst, const char* name, const OxiArg* args, uint32_t nargs);

#endif
