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
void oxih_begin_turn(void);
void oxih_end_turn(void);
int oxih_call(uint32_t imp_id, uint8_t* mem, uint64_t mem_len, const uint64_t* args, uint32_t nargs, uint64_t* res,
              uint32_t nres);
void oxih_t_trap(int32_t kind, uint32_t guest_raw);
void oxih_t_ret(const char* name, uint8_t ty, uint64_t bits);
void oxih_t_void(const char* name);
void oxih_t_deinit(int32_t live);
void oxih_t_reject(const char* code);
void oxih_t_print(void);
void oxih_set_mode(int stream, int collect);

/* ---- driver (oxihost.c), called by the glue's import wrappers ---- */
void oxi_trap_host(void) __attribute__((noreturn));

/* ---- generated glue (oxi_glue.c) ---- */
extern const char* const oxi_needs[];
extern const uint32_t oxi_n_needs;
extern const char* const oxi_imp_mod[];
extern const char* const oxi_imp_name[];
extern const uint32_t oxi_n_imps;
extern uint32_t oxi_imp_id[];
extern const uint32_t oxi_initial_pages; /* initial size of the module's memory, checked before allocating */

struct OxiInst; /* opaque: the glue casts to m3_oxiInstance */
void* oxi_glue_new(void);                                   /* calloc'd instance */
void oxi_glue_instantiate(void* inst);                      /* m3_oxiInstantiate(inst, NULL); may trap */
void oxi_glue_free(void* inst);                             /* m3_oxiFreeInstance + free */
void oxi_glue_init(void* inst, const uint32_t* handles);    /* oxi_init(handles...) */
uint32_t oxi_glue_memory_pages(void* inst);
void oxi_glue_clamp_memory(void* inst, uint32_t max_pages); /* memory.grow stops at max_pages */
uint32_t oxi_glue_trap_kind(void* inst);                    /* value of the exported global oxi_trap_kind */
/* 0 ok, 1 no such exported function, 2 argument types/count do not match */
int oxi_glue_call(void* inst, const char* name, const OxiArg* args, uint32_t nargs, uint8_t* ty, uint64_t* bits);
/* Deinit sequence of Runtime::deinit, one guest entry per step: 0 oxi_deinit, 1 oxi_collect_cycles,
 * 2 oxi_live_objects (result in *live). Returns 1 when the module does not export the function. */
int oxi_glue_deinit_step(void* inst, int step, int32_t* live);

#endif
