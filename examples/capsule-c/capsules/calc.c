/* A small C module for the OxiCapsule example. Freestanding: no libc, no host imports.
   Build: ./build.sh (clang with the wasm32 target + wasm-ld). The exports follow the Component Model
   canonical ABI for calc.wit: strings and lists are (pointer, length), a string result is returned as a
   pointer to a (pointer, length) pair, and `cabi_realloc` places the arguments. */

typedef unsigned char u8;
typedef unsigned int u32;

static u8 heap[16384];
static u32 heap_top;
static u32 counter;
static u32 ret_area[2];

#define EXPORT(n) __attribute__((export_name(n)))

EXPORT("cabi_realloc") void *cabi_realloc(void *old, u32 old_size, u32 align, u32 size) {
  (void)old; (void)old_size;
  u32 at = (heap_top + align - 1) & ~(align - 1);
  if (at + size > sizeof heap) return 0;
  heap_top = at + size;
  return heap + at;
}

EXPORT("add") int add(int a, int b) { return a + b; }

EXPORT("bump") int bump(void) { return (int)++counter; }

EXPORT("checksum") u32 checksum(const u8 *p, u32 n) {
  u32 h = 2166136261u; /* FNV-1a */
  for (u32 i = 0; i < n; i++) h = (h ^ p[i]) * 16777619u;
  return h;
}

EXPORT("greet") u32 *greet(const u8 *name, u32 n) {
  static const char hello[] = "Hello, ";
  u32 hl = sizeof hello - 1;
  u8 *out = cabi_realloc(0, 0, 1, hl + n + 1);
  if (!out) __builtin_trap();
  for (u32 i = 0; i < hl; i++) out[i] = (u8)hello[i];
  for (u32 i = 0; i < n; i++) out[hl + i] = name[i];
  out[hl + n] = '!';
  ret_area[0] = (u32)out;
  ret_area[1] = hl + n + 1;
  return ret_area;
}

/* A bug: reads far outside linear memory. In a capsule this is a trap, not a crash of the program. */
EXPORT("crash") int crash(void) {
  volatile int *p = (volatile int *)0x7ffffff0u;
  return *p;
}

EXPORT("spin") void spin(void) {
  for (;;) { __asm__ volatile(""); }
}
