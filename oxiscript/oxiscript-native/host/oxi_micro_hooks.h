/* Micro-target hooks force-included into w2c2-generated C sources (`oxi.c`, `oxi.s*.c`). */
#ifndef OXI_MICRO_HOOKS_H
#define OXI_MICRO_HOOKS_H

extern volatile int g_oxi_timed_out;
void oxi_micro_timeout_trap(void) __attribute__((noreturn));

/* Checked at every Wasm `loop` header emitted by w2c2 so an infinite loop stops promptly without fuel. */
#define W2C2_LOOP_START                                         \
    if (__builtin_expect(g_oxi_timed_out != 0, 0)) {            \
        oxi_micro_timeout_trap();                               \
    }

#endif
