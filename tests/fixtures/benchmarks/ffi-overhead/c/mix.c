// The C function both sides call once per element: the cost measured is
// the call across the FFI boundary (no LTO, so it is never inlined).
#include <stdint.h>

int64_t mix(int64_t x) { return (x * 31 + 7) % 1009; }
