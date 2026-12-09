"""Write script.h for the ESP32-S3 driver from `--call NAME ARG...` words (the oxi-native run syntax)."""
import sys

out, words = sys.argv[1], sys.argv[2:]
calls, cur = [], None
for w in words:
    if w == "--call":
        cur = []
        calls.append(cur)
    elif w.startswith("--"):
        continue  # --diff etc.
    elif cur is not None:
        cur.append(w)
lines = ["#define OXI_TASK_STACK 49152", "static const struct { const char* name; uint32_t nargs; OxiArg args[8]; } oxi_script[] = {"]
for c in calls:
    name, args = c[0], c[1:]
    items = []
    for a in args:
        ty, v = a.split(":", 1)
        if ty == "i32":
            items.append("{OXI_I32, 0x%xull}" % (int(v) & 0xFFFFFFFF))
        elif ty == "i64":
            items.append("{OXI_I64, 0x%xull}" % (int(v) & 0xFFFFFFFFFFFFFFFF))
        elif ty == "f32":
            items.append("{OXI_F32, %sull}" % v)
        else:
            items.append("{OXI_F64, %sull}" % v)
    lines.append('  {"%s", %d, {%s}},' % (name, len(args), ", ".join(items)))
if not calls:
    lines.append('  {"", 0, {{0, 0}}},')
lines.append("};")
open(out, "w").write("\n".join(lines) + "\n")
