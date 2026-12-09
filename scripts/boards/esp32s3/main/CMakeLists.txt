# OXI_GEN_DIR: the directory `oxi-native emit-c` filled (oxi.h, oxi*.c, oxi_glue.c, oxihost.h; oxihost.c is the POSIX driver and is NOT used here).
# OXI_W2C2_SRC: the w2c2 checkout (w2c2_base.h, the runtime header the generated C includes).
set(OXI_GEN_DIR "$ENV{OXI_GEN_DIR}")
set(OXI_W2C2_SRC "$ENV{OXI_W2C2_SRC}")
if(NOT OXI_GEN_DIR OR NOT OXI_W2C2_SRC)
  message(FATAL_ERROR "set OXI_GEN_DIR and OXI_W2C2_SRC (scripts/boards/run-esp32.sh does)")
endif()
file(GLOB OXI_GEN_SRCS "${OXI_GEN_DIR}/oxi*.c")
list(FILTER OXI_GEN_SRCS EXCLUDE REGEX "oxihost\\.c$")
idf_component_register(
  SRCS "main.c" "oxih_min.c" ${OXI_GEN_SRCS}
  INCLUDE_DIRS "." "${OXI_GEN_DIR}" "${OXI_W2C2_SRC}/w2c2")
# The checks of the native path (memory, table and indirect-call traps), same flags as oxiscript_native::tool::cc_flags.
target_compile_options(${COMPONENT_LIB} PRIVATE -O2 -ffp-contract=off -fno-strict-aliasing -w -DW2C2_RUNTIME_CHECKS=1)
