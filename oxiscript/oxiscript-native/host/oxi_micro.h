/* Internal micro-target coordination between main_micro.c and oxih_micro.c. */
#ifndef OXI_MICRO_H
#define OXI_MICRO_H

#include <stdint.h>

#define OXI_TRAP_TIMEOUT 104

extern volatile int g_oxi_timed_out;
extern volatile uintptr_t g_oxi_stack_limit;

void oxi_micro_timeout_trap(void) __attribute__((noreturn));
void oxi_micro_stack_trap(void) __attribute__((noreturn));
void oxih_micro_reset(void);

#endif
