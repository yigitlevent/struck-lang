/* The C side of orrery's FFI: a digest of a run. `Summary` is
   types/world.srd's `@repr(C)` record; `BodyColumns` is the record the
   compiler passes for a `Table<Body>` (04 §12.06), as `layout.inspect`
   writes it. `name` is a `String`, so it isn't there. */
#include <math.h>
#include <stddef.h>
#include <stdint.h>

struct Summary {
    uint32_t ticks;
    uint32_t events;
    double energy;
};

typedef struct struck_handles struck_handles;

typedef struct {
    const double *position_x;
    const double *position_y;
    const double *velocity_x;
    const double *velocity_y;
    const double *mass;
    const uint8_t *kind;
    size_t count;
    const struck_handles *handles;
} BodyColumns;

static uint64_t mix(uint64_t hash, uint64_t value) {
    return (hash ^ value) * 1099511628211ull;
}

int64_t orrery_digest(const struct Summary *summary, const BodyColumns *bodies) {
    uint64_t hash = 14695981039346656037ull;
    hash = mix(hash, bodies->count);
    hash = mix(hash, summary->ticks);
    hash = mix(hash, summary->events);
    hash = mix(hash, (uint64_t)llround(summary->energy * 100.0));
    for (size_t i = 0; i < bodies->count; i++) {
        hash = mix(hash, bodies->kind[i]);
        hash = mix(hash, (uint64_t)llround(bodies->mass[i] * 100.0));
    }
    return (int64_t)(hash % 1000000007ull);
}
