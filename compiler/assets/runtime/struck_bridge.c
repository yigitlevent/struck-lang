/* The helper an interpreted run calls C through (04 §12.05 "C calls from
 * the interpreter"). `struck run --interpreted` builds it from this file,
 * the project's C code and a stub per C function, written in the LLVM text
 * the native backend writes for that call, and talks to it over its
 * standard input and output:
 *
 *   interpreter -> helper   'C' call, 'K' a block asked for, 'A' a
 *                           callback's answer, 'Q' the end
 *   helper -> interpreter   'G' ask for a block, 'R' a call's result,
 *                           'B' a call of a Struck `export` function
 *
 * Numbers are little-endian. An interpreter address is its block's number
 * plus one, shifted 32 bits, plus the offset; the helper keeps a copy of
 * each block C was given (a mirror) at a fixed address, and the two sides
 * send each other every mirror's bytes around each call and callback. A
 * pointer C returns that is in no mirror is C's memory: the interpreter
 * gets a stand-in address it can pass back. The C code's standard output
 * and standard error go to files the helper sends after each call, so they
 * stand in order with the interpreter's own output. */

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#define bridge_dup _dup
#define bridge_dup2 _dup2
#define bridge_read(fd, buffer, count) _read(fd, buffer, (unsigned)(count))
#define bridge_write(fd, buffer, count) _write(fd, buffer, (unsigned)(count))
#define bridge_seek _lseeki64
#define bridge_truncate(fd) _chsize_s(fd, 0)
#define bridge_null "NUL"
#define bridge_open _open
#define BRIDGE_READ_ONLY _O_RDONLY
#else
#include <fcntl.h>
#include <unistd.h>
#define bridge_dup dup
#define bridge_dup2 dup2
#define bridge_read read
#define bridge_write write
#define bridge_seek lseek
#define bridge_truncate(fd) ftruncate(fd, 0)
#define bridge_null "/dev/null"
#define bridge_open open
#define BRIDGE_READ_ONLY O_RDONLY
#endif

typedef void (*struck_bridge_stub)(uint8_t *slots, uint8_t *result);

/* From the generated stubs: each C function's stub, and per function and
 * per Struck `export` its kinds: one letter a parameter, `p` for one whose
 * first word is a pointer and `v` for any other, then `>` and the result's
 * (`p`, `v`, or `u` for none). */
extern const uint32_t struck_bridge_import_count;
extern const struck_bridge_stub struck_bridge_imports[];
extern const char *const struck_bridge_import_kinds[];
extern const char *const struck_bridge_export_kinds[];

#define SLOT 16
/* Stand-in addresses for C's memory start at this block number. */
#define FOREIGN_BASE 0xF0000000u

typedef struct {
  uint8_t *base;
  uint64_t size;
  int live;
} Mirror;

static Mirror *mirrors;
static uint32_t mirror_count;
static uint64_t *foreign;
static uint32_t foreign_count;
static int proto_in;
static int proto_out;
/* The helper's own standard error, which C's writes don't go to. */
static int report = 2;

static void fail(const char *what) {
  char line[512];
  int length = snprintf(line, sizeof line, "struck bridge: %s\n", what);

  if (length > 0) {
    bridge_write(report, line, (unsigned)length);
  }

  exit(3);
}

static void read_exact(void *into, uint64_t count) {
  uint8_t *at = (uint8_t *)into;

  while (count > 0) {
    long got = (long)bridge_read(proto_in, at, count > 65536 ? 65536 : count);

    if (got <= 0) {
      /* The interpreter is gone: so is the run. */
      exit(0);
    }

    at += got;
    count -= (uint64_t)got;
  }
}

/* What the helper sends, gathered and written at once. */
typedef struct {
  uint8_t *bytes;
  uint64_t length;
  uint64_t capacity;
} Message;

static void put(Message *message, const void *bytes, uint64_t count) {
  if (message->length + count > message->capacity) {
    uint64_t capacity = message->capacity * 2 + count + 64;
    message->bytes = (uint8_t *)realloc(message->bytes, capacity);

    if (message->bytes == NULL) {
      fail("out of memory");
    }

    message->capacity = capacity;
  }

  memcpy(message->bytes + message->length, bytes, count);
  message->length += count;
}

static void put_u8(Message *message, uint8_t value) { put(message, &value, 1); }
static void put_u32(Message *message, uint32_t value) { put(message, &value, 4); }
static void put_u64(Message *message, uint64_t value) { put(message, &value, 8); }

static void send(Message *message) {
  uint8_t *at = message->bytes;
  uint64_t count = message->length;

  while (count > 0) {
    long wrote = (long)bridge_write(proto_out, at, count > 65536 ? 65536 : count);

    if (wrote <= 0) {
      exit(0);
    }

    at += wrote;
    count -= (uint64_t)wrote;
  }

  free(message->bytes);
  message->bytes = NULL;
  message->length = 0;
  message->capacity = 0;
}

static uint8_t read_u8(void) {
  uint8_t value;
  read_exact(&value, 1);
  return value;
}

static uint32_t read_u32(void) {
  uint32_t value;
  read_exact(&value, 4);
  return value;
}

static uint64_t read_u64(void) {
  uint64_t value;
  read_exact(&value, 8);
  return value;
}

static Mirror *mirror_slot(uint32_t id) {
  if (id >= mirror_count) {
    uint32_t count = id + 1 > mirror_count * 2 ? id + 1 : mirror_count * 2;
    mirrors = (Mirror *)realloc(mirrors, sizeof(Mirror) * count);

    if (mirrors == NULL) {
      fail("out of memory");
    }

    memset(mirrors + mirror_count, 0, sizeof(Mirror) * (count - mirror_count));
    mirror_count = count;
  }

  return &mirrors[id];
}

/* The bytes of block `id`, `size` long, into its mirror: a new mirror, or
 * a new place for one whose block now has another size. */
static void fill_mirror(uint32_t id, uint64_t size) {
  Mirror *mirror = mirror_slot(id);

  if (!mirror->live || mirror->size != size) {
    free(mirror->base);
    mirror->base = (uint8_t *)malloc(size > 0 ? size : 1);

    if (mirror->base == NULL) {
      fail("out of memory");
    }

    mirror->size = size;
    mirror->live = 1;
  }

  read_exact(mirror->base, size);
}

/* `u32 count`, then each block's `u32 id`, `u64 size` and bytes; a block
 * the interpreter freed comes with the size `u64` max, and its mirror goes. */
static void read_sync(void) {
  uint32_t count = read_u32();

  for (uint32_t index = 0; index < count; index++) {
    uint32_t id = read_u32();
    uint64_t size = read_u64();

    if (size == UINT64_MAX) {
      Mirror *mirror = mirror_slot(id);
      free(mirror->base);
      mirror->base = NULL;
      mirror->live = 0;
    }
    else {
      fill_mirror(id, size);
    }
  }
}

static void put_sync(Message *message) {
  uint32_t count = 0;

  for (uint32_t id = 0; id < mirror_count; id++) {
    count += mirrors[id].live ? 1 : 0;
  }

  put_u32(message, count);

  for (uint32_t id = 0; id < mirror_count; id++) {
    if (mirrors[id].live) {
      put_u32(message, id);
      put_u64(message, mirrors[id].size);
      put(message, mirrors[id].base, mirrors[id].size);
    }
  }
}

/* What C wrote to a captured stream since the last look: `u64 length` and
 * the bytes; the file is emptied. */
static void put_captured(Message *message, int fd) {
  long long end = (long long)bridge_seek(fd, 0, SEEK_END);

  if (end <= 0) {
    put_u64(message, 0);
    return;
  }

  bridge_seek(fd, 0, SEEK_SET);
  uint8_t *bytes = (uint8_t *)malloc((size_t)end);

  if (bytes == NULL) {
    fail("out of memory");
  }

  long long got = 0;

  while (got < end) {
    long part = (long)bridge_read(fd, bytes + got, (uint64_t)(end - got));

    if (part <= 0) {
      break;
    }

    got += part;
  }

  put_u64(message, (uint64_t)got);
  put(message, bytes, (uint64_t)got);
  free(bytes);
  bridge_truncate(fd);
  bridge_seek(fd, 0, SEEK_SET);
}

static void put_output(Message *message) {
  fflush(stdout);
  fflush(stderr);
  put_captured(message, 1);
  put_captured(message, 2);
}

/* An interpreter address as C's: a mirror's byte, asking for the block
 * first; C's memory for a stand-in; any other number as it is. */
static uint64_t to_native(uint64_t address) {
  uint64_t high = address >> 32;
  uint64_t offset = address & 0xffffffffu;

  if (high == 0) {
    return address;
  }

  if (high >= FOREIGN_BASE) {
    uint64_t index = high - FOREIGN_BASE;
    return index < foreign_count ? foreign[index] + offset : address;
  }

  uint32_t id = (uint32_t)(high - 1);

  if (id >= mirror_count || !mirrors[id].live) {
    Message ask = {0};
    put_u8(&ask, 'G');
    put_u32(&ask, id);
    send(&ask);

    if (read_u8() != 'K' || read_u32() != id) {
      fail("the interpreter answered a block request with something else");
    }

    fill_mirror(id, read_u64());
  }

  return (uint64_t)(uintptr_t)mirrors[id].base + offset;
}

/* A C address as the interpreter's: a mirror's byte, or a stand-in for C's
 * memory, the same one each time. */
static uint64_t to_interpreter(uint64_t address) {
  if (address == 0) {
    return 0;
  }

  for (uint32_t id = 0; id < mirror_count; id++) {
    uint64_t base = (uint64_t)(uintptr_t)mirrors[id].base;

    if (mirrors[id].live && address >= base && address <= base + mirrors[id].size) {
      return ((uint64_t)id + 1) << 32 | (address - base);
    }
  }

  for (uint32_t index = 0; index < foreign_count; index++) {
    if (foreign[index] == address) {
      return ((uint64_t)FOREIGN_BASE + index) << 32;
    }
  }

  foreign = (uint64_t *)realloc(foreign, sizeof(uint64_t) * (foreign_count + 1));

  if (foreign == NULL) {
    fail("out of memory");
  }

  foreign[foreign_count] = address;
  foreign_count++;
  return ((uint64_t)FOREIGN_BASE + foreign_count - 1) << 32;
}

static void translate(uint8_t *slots, const char *kinds, int inward) {
  for (uint32_t index = 0; kinds[index] != '>' && kinds[index] != 0; index++) {
    if (kinds[index] == 'p') {
      uint64_t word;
      memcpy(&word, slots + SLOT * index, 8);
      word = inward ? to_native(word) : to_interpreter(word);
      memcpy(slots + SLOT * index, &word, 8);
    }
  }
}

static char result_kind(const char *kinds) {
  const char *arrow = strchr(kinds, '>');
  return arrow != NULL ? arrow[1] : 'u';
}

static uint32_t slot_count(const char *kinds) {
  const char *arrow = strchr(kinds, '>');
  return arrow != NULL ? (uint32_t)(arrow - kinds) : (uint32_t)strlen(kinds);
}

static void serve(uint8_t *answer);

/* `'C' u32 function, sync, u32 slots, the slots`: the call, then `'R'`,
 * sync, the 16 bytes of the result, and what C wrote. */
static void call(void) {
  uint32_t function = read_u32();
  read_sync();
  uint32_t count = read_u32();
  uint8_t *slots = (uint8_t *)calloc(count > 0 ? count : 1, SLOT);

  if (slots == NULL) {
    fail("out of memory");
  }

  read_exact(slots, (uint64_t)count * SLOT);

  if (function >= struck_bridge_import_count) {
    fail("the interpreter called a function the helper doesn't have");
  }

  const char *kinds = struck_bridge_import_kinds[function];
  translate(slots, kinds, 1);
  uint8_t result[SLOT];
  memset(result, 0, SLOT);
  struck_bridge_imports[function](slots, result);
  free(slots);

  if (result_kind(kinds) == 'p') {
    uint64_t word;
    memcpy(&word, result, 8);
    word = to_interpreter(word);
    memcpy(result, &word, 8);
  }

  Message reply = {0};
  put_u8(&reply, 'R');
  put_sync(&reply);
  put(&reply, result, SLOT);
  put_output(&reply);
  send(&reply);
}

/* A Struck `export` function C called: `'B' u32 export, sync, what C
 * wrote, u32 slots, the slots`; the interpreter runs it, calling C again as
 * it likes, and answers `'A'`, sync, the 16 bytes of the result. */
void struck_bridge_callback(uint32_t index, uint8_t *slots, uint8_t *result) {
  const char *kinds = struck_bridge_export_kinds[index];
  uint32_t count = slot_count(kinds);
  translate(slots, kinds, 0);
  Message message = {0};
  put_u8(&message, 'B');
  put_u32(&message, index);
  put_sync(&message);
  put_output(&message);
  put_u32(&message, count);
  put(&message, slots, (uint64_t)count * SLOT);
  send(&message);
  serve(result);

  if (result_kind(kinds) == 'p') {
    uint64_t word;
    memcpy(&word, result, 8);
    word = to_native(word);
    memcpy(result, &word, 8);
  }
}

/* Messages until `'Q'`, or with `answer` until the callback's `'A'`. */
static void serve(uint8_t *answer) {
  for (;;) {
    uint8_t tag = read_u8();

    if (tag == 'C') {
      call();
    }
    else if (tag == 'A' && answer != NULL) {
      read_sync();
      read_exact(answer, SLOT);
      return;
    }
    else if (tag == 'Q') {
      exit(0);
    }
    else {
      fail("the interpreter sent a message the helper doesn't know");
    }
  }
}

int main(void) {
  proto_in = bridge_dup(0);
  proto_out = bridge_dup(1);
  report = bridge_dup(2);

#ifdef _WIN32
  _setmode(proto_in, _O_BINARY);
  _setmode(proto_out, _O_BINARY);
#endif

  /* C reads no input: the protocol has standard input. */
  int none = bridge_open(bridge_null, BRIDGE_READ_ONLY);

  if (none >= 0) {
    bridge_dup2(none, 0);
  }

  FILE *out = tmpfile();
  FILE *err = tmpfile();

  if (out == NULL || err == NULL) {
    fail("couldn't make the files C writes to");
  }

  fflush(stdout);
  fflush(stderr);
  bridge_dup2(fileno(out), 1);
  bridge_dup2(fileno(err), 2);
  serve(NULL);
  return 0;
}
