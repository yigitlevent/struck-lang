/* The C side of orrery's FFI: a digest of a run's summary. The record's
   layout is `Summary`'s in types/world.srd, which is `@repr(C)`. */
#include <math.h>
#include <stdint.h>

struct Summary {
    uint32_t bodies;
    uint32_t ticks;
    uint32_t events;
    double energy;
};

static uint64_t mix(uint64_t hash, uint64_t value) {
    return (hash ^ value) * 1099511628211ull;
}

int64_t orrery_digest(const struct Summary *summary) {
    uint64_t hash = 14695981039346656037ull;
    hash = mix(hash, summary->bodies);
    hash = mix(hash, summary->ticks);
    hash = mix(hash, summary->events);
    hash = mix(hash, (uint64_t)llround(summary->energy * 100.0));
    return (int64_t)(hash % 1000000007ull);
}
