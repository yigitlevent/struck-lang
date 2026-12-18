/* The Struck native runtime (04 §11.02 Native backend contract).
 *
 * It holds the process entry point, the abort report hook and the writers.
 * The compiler generates `struck_entry`, which runs the program's entry
 * function, writes its result and returns its exit status, and a routine
 * per type that writes a value through the writers. The written form is
 * for the test harness, which renders it as the interpreter does
 * (src/native). Built with `STRUCK_STANDALONE` (`struck build`), the
 * writers are silent, `print` writes plain lines and the exit status is
 * `main`'s value.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <execinfo.h>
#include <inttypes.h>
#include <limits.h>
#include <math.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/random.h>
#include <sys/ucontext.h>
#include <unistd.h>

int32_t struck_entry(void);

/* The abort kinds, indexed by the code the compiler passes (src/llvm). */
static const char *const abort_names[] = {
    "overflow",
    "division by zero",
    "index out of bounds",
    "panic",
    "unreachable",
    "out of memory",
    "panic",
    "assert failed",
};

/* With `STRUCK_BACKTRACE` set (and not `0`), writes the calls that led to
 * an abort after its report: one line per frame, `  #N 0xADDRESS`, the
 * address inside the executable of the call, which its debug information
 * maps to a function and a Struck line (`native::backtrace`). */
static void write_backtrace(void)
{
  const char *wanted = getenv("STRUCK_BACKTRACE");
  if (wanted == NULL || wanted[0] == '\0' || strcmp(wanted, "0") == 0)
    return;
  Dl_info program;
  if (dladdr((void *)write_backtrace, &program) == 0)
    return;
  void *frames[64];
  int count = backtrace(frames, 64);
  /* Frame 0 is this function and frame 1 `struck_abort`; frames outside
   * the executable (the C library's start code) are left out. */
  int shown = 0;
  for (int i = 2; i < count; i++)
  {
    Dl_info info;
    if (dladdr(frames[i], &info) == 0 || info.dli_fbase != program.dli_fbase)
      continue;
    /* A return address: the call is the byte before it. */
    uintptr_t at = (uintptr_t)frames[i] - (uintptr_t)info.dli_fbase - 1;
    fprintf(stderr, "  #%d 0x%" PRIxPTR "\n", shown++, at);
  }
}

/* Set by the first thread that aborts (03 §10.01). */
static int aborting;

/* Reports an abort on stderr, in the interpreter's format, and exits with
 * status 101. Nothing unwinds and no destructor runs. When two threads
 * abort at once, the first reports and the second waits for the process
 * to end. */
_Noreturn void struck_abort(int32_t kind, const char *at, const char *message,
                            int64_t message_length, uint64_t index, uint64_t length)
{
  if (__atomic_exchange_n(&aborting, 1, __ATOMIC_SEQ_CST))
    for (;;)
      pause();
  fflush(stdout);
  const char *what = kind >= 0 && kind < 8 ? abort_names[kind] : "abort";
  fprintf(stderr, "%s at %s", what, at);
  if (kind == 3)
  {
    fputs(": ", stderr);
    fwrite(message, 1, (size_t)message_length, stderr);
  }
  else if (kind == 6)
  {
    fprintf(stderr, ": byte %" PRIu64 " is not on a character boundary", index);
  }
  else if (kind == 2)
  {
    fprintf(stderr, ": index %" PRIu64 ", length %" PRIu64, index, length);
  }
  fputc('\n', stderr);
  write_backtrace();
  fflush(stderr);
  _Exit(101);
}

/* A stack overflow (03 §09.05). Each thread runs its signal handlers on a
 * stack of its own, so a fault past the end of its stack still reaches
 * `stack_fault`. A fault within `STACK_FAULT_REACH` of the stack pointer
 * is an overflow: reported as an abort, status 101. Any other fault, or
 * one on a platform whose stack pointer the handler can't read, ends the
 * program as it would without the handler. */
#define SIGNAL_STACK_SIZE 65536
#define STACK_FAULT_REACH 65536

static uintptr_t fault_stack_pointer(void *context)
{
  ucontext_t *state = context;
#if defined(__linux__) && defined(__x86_64__)
  return (uintptr_t)state->uc_mcontext.gregs[REG_RSP];
#elif defined(__linux__) && defined(__aarch64__)
  return (uintptr_t)state->uc_mcontext.sp;
#elif defined(__APPLE__) && defined(__aarch64__)
  return (uintptr_t)state->uc_mcontext->__ss.__sp;
#elif defined(__APPLE__) && defined(__x86_64__)
  return (uintptr_t)state->uc_mcontext->__ss.__rsp;
#else
  (void)state;
  return 0;
#endif
}

static void stack_fault(int signal_number, siginfo_t *info, void *context)
{
  uintptr_t pointer = fault_stack_pointer(context);
  uintptr_t at = (uintptr_t)info->si_addr;
  if (pointer != 0 && at + STACK_FAULT_REACH >= pointer && at <= pointer + STACK_FAULT_REACH)
  {
    if (__atomic_exchange_n(&aborting, 1, __ATOMIC_SEQ_CST))
      for (;;)
        pause();
    fflush(stdout);
    static const char report[] = "stack overflow\n";
    ssize_t written = write(STDERR_FILENO, report, sizeof report - 1);
    (void)written;
    _Exit(101);
  }
  signal(signal_number, SIG_DFL);
}

/* Gives the running thread a stack for its signal handlers; the thread
 * frees it with `signal_stack_end` before it ends. */
static void *signal_stack_begin(void)
{
  stack_t given = {.ss_sp = malloc(SIGNAL_STACK_SIZE), .ss_size = SIGNAL_STACK_SIZE, .ss_flags = 0};
  if (given.ss_sp != NULL && sigaltstack(&given, NULL) != 0)
  {
    free(given.ss_sp);
    return NULL;
  }
  return given.ss_sp;
}

static void signal_stack_end(void *memory)
{
  if (memory == NULL)
    return;
  stack_t off = {.ss_sp = NULL, .ss_size = 0, .ss_flags = SS_DISABLE};
  sigaltstack(&off, NULL);
  free(memory);
}

/* Sends a fault on any thread to `stack_fault`, on that thread's signal
 * stack. */
static void stack_fault_catch(void)
{
  struct sigaction action;
  memset(&action, 0, sizeof action);
  action.sa_sigaction = stack_fault;
  action.sa_flags = SA_SIGINFO | SA_ONSTACK;
  sigemptyset(&action.sa_mask);
  sigaction(SIGSEGV, &action, NULL);
  sigaction(SIGBUS, &action, NULL);
}

/* Where the latest indirect call was made, set by a module that uses
 * `panic` as a value: that panic reports the place that called it. Each
 * thread has its own. */
_Thread_local const char *struck_call_site = "?";

_Noreturn void struck_panic_value(const char *message, int64_t message_length)
{
  struck_abort(3, struck_call_site, message, message_length, 0, 0);
}

/* Where the program called the standard library function now running, set
 * at each such call: an allocation that fails inside one reports it. Each
 * thread has its own. */
_Thread_local const char *struck_alloc_site = "?";

/* The allocation budget (`STRUCK_BUDGET`, set only by tests): at most that
 * many live allocations, as the interpreter counts them. A box is one; a
 * collection's buffer is one from its first slot until it is freed,
 * however often it grows; an arena's allocations count until the arena is
 * destroyed. Past the budget an allocation fails, as when `malloc` does. */
static int64_t budget = -1;
/* Shared by all threads, so changed atomically, and only with a budget:
 * one counter that every thread writes on every allocation would make
 * threads that allocate wait on each other. */
static uint64_t live;

/* Set while the program works on memory the interpreter doesn't count:
 * `sortBy`'s scratch keys and indexes. Nothing is counted or refused for
 * the budget. */
static _Thread_local int uncounted;

void struck_uncounted(int32_t on) { uncounted = on; }

static int over_budget(void)
{
  return !uncounted && budget >= 0 && __atomic_load_n(&live, __ATOMIC_RELAXED) >= (uint64_t)budget;
}

static void count_one(void)
{
  if (!uncounted && budget >= 0)
    __atomic_fetch_add(&live, 1, __ATOMIC_RELAXED);
}

static void uncount_one(void)
{
  if (!uncounted && budget >= 0)
    __atomic_fetch_sub(&live, 1, __ATOMIC_RELAXED);
}

/* One block `struck_reserve` set aside for the allocation that follows it
 * (a `try` box): taken by the next `struck_alloc` of its size. */
static _Thread_local void *reserved;
static _Thread_local uint64_t reserved_size;
static _Thread_local int has_reserved;

/* Memory for `size` bytes at `align`, or NULL. Not counted. */
static void *raw_alloc(uint64_t size, uint64_t align)
{
  if (size == 0)
    return (void *)(uintptr_t)align;
  return align <= 16 ? malloc(size) : aligned_alloc(align, (size + align - 1) / align * align);
}

/* The global allocator (02 §06.03). A value of size 0 takes no memory: its
 * address is its alignment, which is never null and never freed. Running
 * out of memory is an abort at `at`, as in the interpreter. */
void *struck_alloc(uint64_t size, uint64_t align, const char *at)
{
  if (has_reserved && reserved_size == size)
  {
    has_reserved = 0;
    return reserved;
  }
  void *memory = over_budget() ? NULL : raw_alloc(size, align);
  if (memory == NULL)
    struck_abort(5, at, NULL, 0, 0, 0);
  count_one();
  return memory;
}

/* A `try` allocation's test: sets aside a block of `size` bytes for the
 * `struck_alloc` that follows, or says there is no memory (0). */
int8_t struck_reserve(uint64_t size, uint64_t align)
{
  if (over_budget())
    return 0;
  void *memory = raw_alloc(size, align);
  if (memory == NULL)
    return 0;
  count_one();
  reserved = memory;
  reserved_size = size;
  has_reserved = 1;
  return 1;
}

void struck_free(void *memory, uint64_t size, uint64_t align)
{
  (void)align;
  uncount_one();
  if (size != 0)
    free(memory);
}

/* The length of the part of `text` from byte `*index` up to the next
 * `separator`, moving the index past that separator; with none left, the
 * part runs to the end and the index moves one past it (02 §07.06.15). The
 * separator is not empty. */
uint64_t struck_text_part(const uint8_t *text, int64_t length, const uint8_t *separator,
                          int64_t separator_length, uint64_t *index)
{
  uint64_t start = *index;
  uint64_t end = (uint64_t)length;
  uint64_t n = (uint64_t)separator_length;
  for (uint64_t at = start; at + n <= end; at++)
  {
    if (memcmp(text + at, separator, n) == 0)
    {
      *index = at + n;
      return at - start;
    }
  }
  *index = end + 1;
  return end - start;
}

/* The length of the line of `text` from byte `*index`, without its line
 * feed or a carriage return before it, moving the index past the line
 * feed or to the end (02 §07.06.15). */
uint64_t struck_text_line(const uint8_t *text, int64_t length, uint64_t *index)
{
  uint64_t start = *index;
  uint64_t end = (uint64_t)length;
  for (uint64_t at = start; at < end; at++)
  {
    if (text[at] == '\n')
    {
      *index = at + 1;
      if (at > start && text[at - 1] == '\r')
        return at - 1 - start;
      return at - start;
    }
  }
  *index = end;
  return end - start;
}

/* Whether `scientific`, a `%e` text, reads back as `x`, a float of `bits`
 * bits. */
static int float_text_reads_back(const char *scientific, double x, uint8_t bits)
{
  return bits == 32 ? strtof(scientific, NULL) == (float)x
                    : strtod(scientific, NULL) == x;
}

/* Moves the last digit of the `%e` text `scientific` one up (`step` 1) or
 * down (-1), carrying; 0 when the first digit would change its count. */
static int float_text_step(char *scientific, int step)
{
  char *end = strchr(scientific, 'e');
  for (char *c = end - 1; c >= scientific; c--)
  {
    if (*c == '.')
      continue;
    if (step > 0 && *c < '9')
    {
      (*c)++;
      return 1;
    }
    if (step < 0 && *c > '0')
    {
      (*c)--;
      return c != scientific || *c != '0';
    }
    *c = step > 0 ? '0' : '9';
  }
  return 0;
}

/* `x` with `decimals` digits after the point (02 §07.06.14), rounded half
 * to even from its exact binary value: `%.*f` rounds so in the default
 * rounding mode. Past 1074 decimals, where an `f64`'s exact value ends,
 * the digits are zeros. `nan`, `inf` and `-inf` as `struck_float_text`
 * writes them. The caller reserves 330 bytes and `decimals`; gives the
 * length. */
uint64_t struck_fixed_text(uint8_t *out, double x, uint64_t decimals)
{
  char *text = (char *)out;
  if (isnan(x))
  {
    memcpy(text, "nan", 3);
    return 3;
  }
  if (isinf(x))
  {
    if (x < 0)
    {
      memcpy(text, "-inf", 4);
      return 4;
    }
    memcpy(text, "inf", 3);
    return 3;
  }
  uint64_t exact = decimals < 1074 ? decimals : 1074;
  int n = snprintf(text, 330 + exact + 1, "%.*f", (int)exact, x);
  memset(text + n, '0', decimals - exact);
  return (uint64_t)n + (decimals - exact);
}

/* A float's text (02 §07.06): the shortest digits that read back as the
 * same value of its type (`bits` is 32 or 64), tried from 1 digit up,
 * written plain for a decimal exponent from -5 to 16 and as
 * `d.ddde<exponent>` outside. At most 24 bytes; gives the length. */
uint64_t struck_float_text(uint8_t *out, double x, uint8_t bits)
{
  char *text = (char *)out;
  uint64_t n = 0;
  if (isnan(x))
  {
    memcpy(text, "nan", 3);
    return 3;
  }
  if (signbit(x))
  {
    text[n++] = '-';
    x = -x;
  }
  if (isinf(x))
  {
    memcpy(text + n, "inf", 3);
    return n + 3;
  }
  char scientific[40];
  for (int precision = 0; precision < 17; precision++)
  {
    snprintf(scientific, sizeof scientific, "%.*e", precision, x);
    if (float_text_reads_back(scientific, x, bits))
      break;
    /* The nearest digits may miss when `x` is a power of two, whose
     * neighbor below is nearer than the one above: the next digits on the
     * other side may still read back. */
    char other[40];
    int found = 0;
    for (int step = -1; step <= 1 && !found; step += 2)
    {
      memcpy(other, scientific, sizeof other);
      found = float_text_step(other, step) && float_text_reads_back(other, x, bits);
    }
    if (found)
    {
      memcpy(scientific, other, sizeof other);
      break;
    }
  }
  char digits[24];
  int count = 0;
  const char *c = scientific;
  for (; *c != 'e'; c++)
    if (*c >= '0' && *c <= '9')
      digits[count++] = *c;
  int exponent = atoi(c + 1);
  while (count > 1 && digits[count - 1] == '0')
    count--;
  if (exponent < -5 || exponent >= 17)
  {
    text[n++] = digits[0];
    text[n++] = '.';
    if (count == 1)
      text[n++] = '0';
    for (int i = 1; i < count; i++)
      text[n++] = digits[i];
    n += (uint64_t)snprintf(text + n, 8, "e%d", exponent);
    return n;
  }
  if (exponent < 0)
  {
    text[n++] = '0';
    text[n++] = '.';
    for (int i = 0; i < -exponent - 1; i++)
      text[n++] = '0';
    for (int i = 0; i < count; i++)
      text[n++] = digits[i];
    return n;
  }
  int whole = exponent + 1;
  for (int i = 0; i < whole; i++)
    text[n++] = i < count ? digits[i] : '0';
  text[n++] = '.';
  if (count <= whole)
    text[n++] = '0';
  for (int i = whole; i < count; i++)
    text[n++] = digits[i];
  return n;
}

/* A standard collection's buffer (`resize` in the IR): from `old` slots
 * of `size` bytes to `new`, keeping the first of them. From 0 slots it
 * allocates, to 0 it frees; an empty buffer's address is `align`. A size
 * past the address space is out of memory, as a failed allocation is.
 * NULL when it fails; the buffer is then unchanged. */
static void *resize(void *memory, uint64_t old, uint64_t new, uint64_t size, uint64_t align)
{
  uint64_t old_bytes = old * size, new_bytes;
  if (__builtin_mul_overflow(new, size, &new_bytes))
    return NULL;
  if (new == 0)
  {
    if (old != 0)
      struck_free(memory, old_bytes, align);
    return (void *)(uintptr_t)align;
  }
  if (old == 0)
  {
    void *fresh = over_budget() ? NULL : raw_alloc(new_bytes, align);
    if (fresh != NULL)
      count_one();
    return fresh;
  }
  if (new_bytes == 0 || old_bytes == 0)
    return new_bytes == 0 ? (void *)(uintptr_t)align : raw_alloc(new_bytes, align);
  if (align <= 16)
    return realloc(memory, new_bytes);
  void *moved = raw_alloc(new_bytes, align);
  if (moved == NULL)
    return NULL;
  memcpy(moved, memory, old_bytes < new_bytes ? old_bytes : new_bytes);
  free(memory);
  return moved;
}

void *struck_resize(void *memory, uint64_t old, uint64_t new, uint64_t size, uint64_t align, const char *at)
{
  void *moved = resize(memory, old, new, size, align);
  if (moved == NULL)
    struck_abort(5, at, NULL, 0, 0, 0);
  return moved;
}

/* `resize` for a `try` form: writes the buffer and gives 1, or leaves it
 * unchanged and gives 0. */
int8_t struck_try_resize(void **buffer, uint64_t old, uint64_t new, uint64_t size, uint64_t align)
{
  void *moved = resize(*buffer, old, new, size, align);
  if (moved == NULL)
    return 0;
  *buffer = moved;
  return 1;
}

/* An arena (02 §06.03): a growable bump allocator. Its memory is a list of
 * chunks, each starting with a pointer to the one before; values in it are
 * never freed one by one, and destroying it frees every chunk. Its layout
 * is the prelude's `Arena` record, field by field. */
typedef struct
{
  char *chunk;    /* the newest chunk, or the alignment of nothing */
  uint64_t used;  /* bytes of it in use, its header included */
  uint64_t size;  /* its size */
  uint64_t count; /* allocations made in it, counted until it is gone */
} struck_arena;

#define ARENA_CHUNK 4096

/* Room for `size` bytes at `align` in the newest chunk: its offset, after
 * adding a chunk when needed; -1 when there is no memory. */
static int64_t arena_room(struck_arena *arena, uint64_t size, uint64_t align)
{
  uint64_t header = sizeof(char *);
  if (arena->size != 0)
  {
    uint64_t at = (arena->used + align - 1) / align * align;
    if (at + size <= arena->size)
      return (int64_t)at;
  }
  uint64_t want = header + align + size;
  uint64_t chunk_size = want > ARENA_CHUNK ? want : ARENA_CHUNK;
  if (arena->size != 0 && arena->size * 2 > chunk_size)
    chunk_size = arena->size * 2;
  char *chunk = malloc(chunk_size);
  if (chunk == NULL)
    return -1;
  *(char **)chunk = arena->size != 0 ? arena->chunk : NULL;
  arena->chunk = chunk;
  arena->size = chunk_size;
  arena->used = header;
  uint64_t start = (uintptr_t)chunk + header;
  uint64_t aligned = (start + align - 1) / align * align;
  return (int64_t)(aligned - (uintptr_t)chunk);
}

/* A value in the arena, counted against the budget until the arena is
 * destroyed; NULL when there is no memory. */
static void *arena_alloc(struck_arena *arena, uint64_t size, uint64_t align)
{
  if (over_budget())
    return NULL;
  int64_t at = arena_room(arena, size, align);
  if (at < 0)
    return NULL;
  arena->used = (uint64_t)at + size;
  arena->count++;
  count_one();
  return arena->chunk + at;
}

void *struck_arena_alloc(struck_arena *arena, uint64_t size, uint64_t align, const char *at)
{
  void *memory = arena_alloc(arena, size, align);
  if (memory == NULL)
    struck_abort(5, at, NULL, 0, 0, 0);
  return memory;
}

/* `struck_reserve` in an arena: room for the allocation that follows. */
int8_t struck_arena_reserve(struck_arena *arena, uint64_t size, uint64_t align)
{
  if (over_budget())
    return 0;
  int64_t at = arena_room(arena, size, align);
  if (at < 0)
    return 0;
  return 1;
}

/* A collection's buffer in an arena: growing copies it to new memory there
 * and leaves the old; it is counted once, from its first slot. */
static void *arena_resize(struck_arena *arena, void *memory, uint64_t old, uint64_t new, uint64_t size, uint64_t align)
{
  uint64_t new_bytes;
  if (__builtin_mul_overflow(new, size, &new_bytes))
    return NULL;
  if (new == 0)
    return (void *)(uintptr_t)align;
  if (old == 0)
    return arena_alloc(arena, new_bytes, align);
  int64_t at = arena_room(arena, new_bytes, align);
  if (at < 0)
    return NULL;
  arena->used = (uint64_t)at + new_bytes;
  char *moved = arena->chunk + at;
  uint64_t old_bytes = old * size;
  memcpy(moved, memory, old_bytes < new_bytes ? old_bytes : new_bytes);
  return moved;
}

void *struck_arena_resize(struck_arena *arena, void *memory, uint64_t old, uint64_t new, uint64_t size, uint64_t align, const char *at)
{
  void *moved = arena_resize(arena, memory, old, new, size, align);
  if (moved == NULL)
    struck_abort(5, at, NULL, 0, 0, 0);
  return moved;
}

int8_t struck_arena_try_resize(struck_arena *arena, void **buffer, uint64_t old, uint64_t new, uint64_t size, uint64_t align)
{
  void *moved = arena_resize(arena, *buffer, old, new, size, align);
  if (moved == NULL)
    return 0;
  *buffer = moved;
  return 1;
}

/* Destroying an arena frees its chunks, newest first. */
void struck_arena_free(struck_arena *arena)
{
  char *chunk = arena->size != 0 ? arena->chunk : NULL;
  while (chunk != NULL)
  {
    char *before = *(char **)chunk;
    free(chunk);
    chunk = before;
  }
  if (budget >= 0)
    __atomic_fetch_sub(&live, arena->count, __ATOMIC_RELAXED);
}

/* A table (02 §07.01, 04 §11.02) is one allocation holding a column per
 * field of its row type, each `capacity` slots long: column j starts where
 * column j - 1 ends, rounded up to its alignment. `layout` holds each
 * column's size, then its alignment. Like a collection's buffer, it counts
 * once against the budget from its first row of capacity until it is
 * freed. */
static uint64_t align_up(uint64_t value, uint64_t align) { return (value + align - 1) / align * align; }

/* Column `column`'s offset, or the bytes of every column for `n`; 0 with
 * `*overflow` set when it doesn't fit the address space. */
static uint64_t column_at(const uint64_t *layout, uint64_t column, uint64_t capacity, int *overflow)
{
  uint64_t offset = 0, bytes;
  for (uint64_t k = 0; k < column; k++)
  {
    offset = align_up(offset, layout[2 * k + 1]);
    if (__builtin_mul_overflow(capacity, layout[2 * k], &bytes) || __builtin_add_overflow(offset, bytes, &offset))
    {
      *overflow = 1;
      return 0;
    }
  }
  return offset;
}

static int table_resize(void **columns, struck_arena *arena, uint64_t count, uint64_t old, uint64_t new, const uint64_t *layout, uint64_t n)
{
  uint64_t align = 1;
  for (uint64_t k = 0; k < n; k++)
    if (layout[2 * k + 1] > align)
      align = layout[2 * k + 1];
  int overflow = 0;
  uint64_t old_bytes = column_at(layout, n, old, &overflow);
  uint64_t new_bytes = column_at(layout, n, new, &overflow);
  if (overflow)
    return 0;
  void *fresh;
  if (new == 0)
    fresh = (void *)(uintptr_t)align;
  else if (arena != NULL)
  {
    if (old == 0)
      fresh = arena_alloc(arena, new_bytes, align);
    else
    {
      int64_t at = arena_room(arena, new_bytes, align);
      fresh = at < 0 ? NULL : arena->chunk + at;
      if (fresh != NULL)
        arena->used = (uint64_t)at + new_bytes;
    }
  }
  else if (old == 0)
  {
    fresh = over_budget() ? NULL : raw_alloc(new_bytes, align);
    if (fresh != NULL)
      count_one();
  }
  else
    fresh = raw_alloc(new_bytes, align);
  if (fresh == NULL)
    return 0;
  if (new != 0 && count != 0)
    for (uint64_t k = 0; k < n; k++)
      memcpy((char *)fresh + column_at(layout, k, new, &overflow), (char *)*columns + column_at(layout, k, old, &overflow), count * layout[2 * k]);
  if (arena == NULL && old != 0)
  {
    if (old_bytes != 0)
      free(*columns);
    if (new == 0)
      uncount_one();
  }
  *columns = fresh;
  return 1;
}

void struck_table_resize(void **columns, struck_arena *arena, uint64_t count, uint64_t old, uint64_t new, const uint64_t *layout, uint64_t n, const char *at)
{
  if (!table_resize(columns, arena, count, old, new, layout, n))
    struck_abort(5, at, NULL, 0, 0, 0);
}

int8_t struck_table_try_resize(void **columns, struck_arena *arena, uint64_t count, uint64_t old, uint64_t new, const uint64_t *layout, uint64_t n)
{
  return (int8_t)table_resize(columns, arena, count, old, new, layout, n);
}

/* The writers. The program's output for the harness is a stream of
 * entries: 0x02, a kind byte ('R' a result, 'D' a value being destroyed,
 * 'P' a printed message, 'L' and 'G' a false assert's two sides),
 * the value's text, then 0x03. Text the Rust side must render the way the
 * interpreter does is escaped with 0x01 and a letter: 'd' and 16 hex
 * digits (an f64's bits), 'f' and 8 (an f32's), 'c', a decimal code point
 * and ';' (a char), 's', a decimal length, ':' and the bytes (a str), and
 * 'b' as 's' for text shown as written, unquoted. */
#ifdef STRUCK_STANDALONE
/* A standalone program (`struck build`) writes no harness entries: only
 * `print` reaches standard output. */
#define HARNESS_ONLY return
#else
#define HARNESS_ONLY (void)0
#endif

void struck_w_begin(int32_t kind)
{
  HARNESS_ONLY;
  putchar(2);
  putchar(kind);
}

void struck_w_end(void)
{
  HARNESS_ONLY;
  putchar(3);
}

void struck_w_bytes(const char *text, int64_t length)
{
  HARNESS_ONLY;
  fwrite(text, 1, (size_t)length, stdout);
}

void struck_w_int(__int128 value, int32_t is_signed)
{
  HARNESS_ONLY;
  char digits[48];
  int at = (int)sizeof digits - 1;
  digits[at] = '\0';
  unsigned __int128 magnitude = (unsigned __int128)value;
  int negative = is_signed && value < 0;
  if (negative)
  {
    magnitude = (unsigned __int128)0 - magnitude;
  }
  do
  {
    digits[--at] = (char)('0' + (int)(magnitude % 10));
    magnitude /= 10;
  } while (magnitude != 0);
  if (negative)
  {
    digits[--at] = '-';
  }
  fputs(digits + at, stdout);
}

void struck_w_f64(double value)
{
  HARNESS_ONLY;
  uint64_t bits;
  memcpy(&bits, &value, sizeof bits);
  printf("\001d%016" PRIx64, bits);
}

void struck_w_f32(float value)
{
  HARNESS_ONLY;
  uint32_t bits;
  memcpy(&bits, &value, sizeof bits);
  printf("\001f%08" PRIx32, bits);
}

void struck_w_bool(int32_t value)
{
  HARNESS_ONLY;
  fputs(value ? "true" : "false", stdout);
}

void struck_w_char(uint32_t value)
{
  HARNESS_ONLY;
  printf("\001c%" PRIu32 ";", value);
}

void struck_w_str(const char *text, int64_t length)
{
  HARNESS_ONLY;
  printf("\001s%" PRId64 ":", length);
  fwrite(text, 1, (size_t)length, stdout);
}

/* `print(message)`: one 'P' entry holding the bytes as written; in a
 * standalone program, the message and a newline. */
void struck_print(const char *text, int64_t length)
{
#ifdef STRUCK_STANDALONE
  fwrite(text, 1, (size_t)length, stdout);
  putchar('\n');
  return;
#endif
  printf("\002P\001b%" PRId64 ":", length);
  fwrite(text, 1, (size_t)length, stdout);
  putchar(3);
}

/* The console (02 §07.06.09). Standard input is read a block at a time
 * into a buffer of its own, with `read`, which gives what a line or a pipe
 * holds without waiting for the block to fill; a byte comes from the
 * buffer. Standard output is written through the C library's buffer, the
 * one `print` writes to, so the two keep their order. A harness build
 * writes each output byte and each error line as an entry instead. */
static unsigned char console_input[4096];
static size_t console_at;
static size_t console_filled;

int32_t struck_console_read_byte(void)
{
  if (console_at == console_filled)
  {
    /* What was written, a question for the user say, shows before the
     * wait. */
    fflush(stdout);
    ssize_t count;
    do
    {
      count = read(0, console_input, sizeof console_input);
    } while (count < 0 && errno == EINTR);
    if (count == 0)
    {
      return -1;
    }
    if (count < 0)
    {
      return -1 - errno;
    }
    console_at = 0;
    console_filled = (size_t)count;
  }
  return console_input[console_at++];
}

uint64_t struck_console_buffered(void) { return (uint64_t)(console_filled - console_at); }

void struck_console_write_byte(uint8_t byte)
{
#ifdef STRUCK_STANDALONE
  putchar(byte);
  return;
#endif
  /* Its value in digits: a character's bytes, one entry each, would not
   * be text on their own. */
  printf("\002O%u\003", (unsigned)byte);
}

void struck_console_flush(void) { fflush(stdout); }

void struck_console_error(const char *text, int64_t length)
{
#ifdef STRUCK_STANDALONE
  fflush(stdout);
  fwrite(text, 1, (size_t)length, stderr);
  fputc('\n', stderr);
  return;
#endif
  printf("\002E\001b%" PRId64 ":", length);
  fwrite(text, 1, (size_t)length, stdout);
  putchar(3);
}

/* Files (02 §07.06.21). A handle is the address of a record holding the C
 * library's `FILE`, which buffers reads and writes, and the direction of
 * the last transfer: the library needs a seek between a write and a read.
 * A failure keeps its kind for `struck_file_last_error`. */
#include <sys/stat.h>

struct struck_file
{
  FILE *stream;
  int writing;
};

static _Thread_local int32_t file_last_error;

static int32_t file_fail(void)
{
  switch (errno)
  {
  case ENOENT:
  case ENOTDIR:
    file_last_error = 1;
    break;
  case EACCES:
  case EPERM:
    file_last_error = 2;
    break;
  case EEXIST:
    file_last_error = 3;
    break;
  case EISDIR:
    file_last_error = 4;
    break;
  case EINTR:
    file_last_error = 5;
    break;
  default:
    file_last_error = 1000 + errno;
  }
  return -1;
}

/* A copy of `length` bytes of `text`, ended by a zero; NULL, with `errno`
 * set, when there is no memory for it. */
static char *file_path(const char *text, int64_t length)
{
  char *path = malloc((size_t)length + 1);
  if (path == NULL)
  {
    return NULL;
  }
  memcpy(path, text, (size_t)length);
  path[length] = '\0';
  return path;
}

int64_t struck_file_open(const char *text, int64_t length, uint32_t mode)
{
  static const char *const modes[] = {"rb", "wb", "ab", "r+b"};
  if (mode > 3)
  {
    errno = EINVAL;
    return file_fail();
  }
  char *path = file_path(text, length);
  if (path == NULL)
  {
    return file_fail();
  }
  FILE *stream = fopen(path, modes[mode]);
  free(path);
  if (stream == NULL)
  {
    return file_fail();
  }
  struct stat facts;
  if (fstat(fileno(stream), &facts) == 0 && S_ISDIR(facts.st_mode))
  {
    fclose(stream);
    errno = EISDIR;
    return file_fail();
  }
  struct struck_file *file = malloc(sizeof *file);
  if (file == NULL)
  {
    fclose(stream);
    errno = ENOMEM;
    return file_fail();
  }
  file->stream = stream;
  file->writing = mode == 1 || mode == 2;
  return (int64_t)(intptr_t)file;
}

static struct struck_file *file_of(int64_t handle) { return (struct struck_file *)(intptr_t)handle; }

/* Turns the stream to reading or to writing. */
static void file_turn(struct struck_file *file, int writing)
{
  if (file->writing != writing)
  {
    fseek(file->stream, 0, SEEK_CUR);
    file->writing = writing;
  }
}

int32_t struck_file_read_byte(int64_t handle)
{
  struct struck_file *file = file_of(handle);
  file_turn(file, 0);
  int byte = getc(file->stream);
  if (byte != EOF)
  {
    return byte;
  }
  if (ferror(file->stream))
  {
    clearerr(file->stream);
    file_fail();
    return -2;
  }
  return -1;
}

int32_t struck_file_write_byte(int64_t handle, uint8_t byte)
{
  struct struck_file *file = file_of(handle);
  file_turn(file, 1);
  return putc(byte, file->stream) == EOF ? file_fail() : 0;
}

int32_t struck_file_seek(int64_t handle, uint64_t position)
{
  struct struck_file *file = file_of(handle);
  if (position > (uint64_t)INT64_MAX || fseeko(file->stream, (off_t)position, SEEK_SET) != 0)
  {
    return file_fail();
  }
  return 0;
}

int64_t struck_file_position(int64_t handle)
{
  off_t at = ftello(file_of(handle)->stream);
  return at < 0 ? file_fail() : (int64_t)at;
}

int32_t struck_file_flush(int64_t handle) { return fflush(file_of(handle)->stream) == 0 ? 0 : file_fail(); }

int32_t struck_file_sync(int64_t handle)
{
  FILE *stream = file_of(handle)->stream;
  if (fflush(stream) != 0 || fsync(fileno(stream)) != 0)
  {
    return file_fail();
  }
  return 0;
}

int32_t struck_file_close(int64_t handle)
{
  struct struck_file *file = file_of(handle);
  int closed = fclose(file->stream);
  free(file);
  return closed == 0 ? 0 : file_fail();
}

int32_t struck_file_rename(const char *source, int64_t source_length, const char *target,
                           int64_t target_length)
{
  char *from = file_path(source, source_length);
  char *to = file_path(target, target_length);
  int renamed = from != NULL && to != NULL ? rename(from, to) : -1;
  free(from);
  free(to);
  return renamed == 0 ? 0 : file_fail();
}

int32_t struck_file_remove(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  int removed = path != NULL ? remove(path) : -1;
  free(path);
  return removed == 0 ? 0 : file_fail();
}

int32_t struck_file_last_error(void) { return file_last_error; }

/* Paths and folders (02 §07.06.23). Each call gives -1 when it failed, with
 * its kind kept for `struck_file_last_error`. `struck_file_list`,
 * `struck_file_current` and `struck_file_canonical` keep a list of names
 * for the thread, which `struck_file_name_length` and `struck_file_name_byte`
 * read: a folder's names sorted bytewise, the working folder, or the real
 * path. */
#include <dirent.h>

struct file_name
{
  char *bytes;
  size_t length;
};

static _Thread_local struct file_name *file_names;
static _Thread_local size_t file_name_count;

static void file_names_clear(void)
{
  for (size_t at = 0; at < file_name_count; at++)
  {
    free(file_names[at].bytes);
  }
  free(file_names);
  file_names = NULL;
  file_name_count = 0;
}

/* Keeps `length` bytes of `bytes` as the next name; false when there is no
 * memory for it. */
static int file_names_add(const char *bytes, size_t length)
{
  struct file_name *grown = realloc(file_names, (file_name_count + 1) * sizeof *grown);
  if (grown == NULL)
  {
    return 0;
  }
  file_names = grown;
  char *copy = malloc(length + 1);
  if (copy == NULL)
  {
    return 0;
  }
  memcpy(copy, bytes, length);
  copy[length] = '\0';
  file_names[file_name_count].bytes = copy;
  file_names[file_name_count].length = length;
  file_name_count++;
  return 1;
}

static int file_names_compare(const void *left, const void *right)
{
  const struct file_name *a = left;
  const struct file_name *b = right;
  size_t shared = a->length < b->length ? a->length : b->length;
  int order = memcmp(a->bytes, b->bytes, shared);
  if (order != 0)
  {
    return order;
  }
  return a->length < b->length ? -1 : a->length > b->length;
}

int32_t struck_file_kind(const char *text, int64_t length, _Bool follow)
{
  char *path = file_path(text, length);
  struct stat facts;
  int found = path != NULL ? (follow ? stat(path, &facts) : lstat(path, &facts)) : -1;
  free(path);
  if (found != 0)
  {
    return file_fail();
  }
  if (S_ISREG(facts.st_mode))
  {
    return 1;
  }
  if (S_ISDIR(facts.st_mode))
  {
    return 2;
  }
  return S_ISLNK(facts.st_mode) ? 3 : 4;
}

int64_t struck_file_size(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  struct stat facts;
  int found = path != NULL ? stat(path, &facts) : -1;
  free(path);
  if (found != 0)
  {
    return file_fail();
  }
  if (S_ISDIR(facts.st_mode))
  {
    errno = EISDIR;
    return file_fail();
  }
  return (int64_t)facts.st_size;
}

int64_t struck_file_modified(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  struct stat facts;
  int found = path != NULL ? stat(path, &facts) : -1;
  free(path);
  if (found != 0)
  {
    file_fail();
    return INT64_MIN;
  }
  return (int64_t)facts.st_mtim.tv_sec * 1000000000 + (int64_t)facts.st_mtim.tv_nsec;
}

int32_t struck_file_make_folder(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  int made = path != NULL ? mkdir(path, 0777) : -1;
  free(path);
  return made == 0 ? 0 : file_fail();
}

int32_t struck_file_remove_folder(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  int removed = path != NULL ? rmdir(path) : -1;
  free(path);
  return removed == 0 ? 0 : file_fail();
}

int32_t struck_file_set_permissions(const char *text, int64_t length, uint32_t mode)
{
  char *path = file_path(text, length);
  int changed = path != NULL ? chmod(path, (mode_t)mode) : -1;
  free(path);
  return changed == 0 ? 0 : file_fail();
}

int64_t struck_file_list(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  DIR *folder = path != NULL ? opendir(path) : NULL;
  free(path);
  if (folder == NULL)
  {
    return file_fail();
  }
  file_names_clear();
  struct dirent *entry;
  int kept = 1;
  while (kept && (entry = readdir(folder)) != NULL)
  {
    if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0)
    {
      continue;
    }
    kept = file_names_add(entry->d_name, strlen(entry->d_name));
  }
  closedir(folder);
  if (!kept)
  {
    file_names_clear();
    errno = ENOMEM;
    return file_fail();
  }
  qsort(file_names, file_name_count, sizeof *file_names, file_names_compare);
  return (int64_t)file_name_count;
}

int64_t struck_file_current(void)
{
  char *folder = getcwd(NULL, 0);
  if (folder == NULL)
  {
    return file_fail();
  }
  file_names_clear();
  int kept = file_names_add(folder, strlen(folder));
  free(folder);
  if (!kept)
  {
    file_names_clear();
    errno = ENOMEM;
    return file_fail();
  }
  return 1;
}

int64_t struck_file_canonical(const char *text, int64_t length)
{
  char *path = file_path(text, length);
  char *real = path != NULL ? realpath(path, NULL) : NULL;
  free(path);
  if (real == NULL)
  {
    return file_fail();
  }
  file_names_clear();
  int kept = file_names_add(real, strlen(real));
  free(real);
  if (!kept)
  {
    file_names_clear();
    errno = ENOMEM;
    return file_fail();
  }
  return 1;
}

uint64_t struck_file_name_length(uint64_t index) { return file_names[index].length; }

uint8_t struck_file_name_byte(uint64_t index, uint64_t at)
{
  return (uint8_t)file_names[index].bytes[at];
}

/* The process (02 §07.06.10). The arguments are kept by a constructor,
 * which the C library calls with `main`'s, so a Struck object linked into a
 * C program has them too. */
static int process_argc;
static char **process_argv;

__attribute__((constructor)) static void keep_arguments(int argc, char **argv)
{
  process_argc = argc;
  process_argv = argv;
}

uint64_t struck_arg_count(void) { return (uint64_t)process_argc; }

uint64_t struck_arg_length(uint64_t index)
{
  return strlen(process_argv[index]);
}

uint8_t struck_arg_byte(uint64_t index, uint64_t at)
{
  return (uint8_t)process_argv[index][at];
}

/* The variable whose name is `length` bytes at `name`, or NULL. The test
 * harness's own variables (`STRUCK_BUDGET` and the others) are hidden
 * outside a standalone program. */
static const char *variable(const char *name, int64_t length)
{
  if (length < 0 || memchr(name, 0, (size_t)length) != NULL)
    return NULL;
#ifndef STRUCK_STANDALONE
  if (length >= 7 && memcmp(name, "STRUCK_", 7) == 0)
    return NULL;
#endif
  char *key = malloc((size_t)length + 1);
  if (key == NULL)
    return NULL;
  memcpy(key, name, (size_t)length);
  key[length] = 0;
  const char *value = getenv(key);
  free(key);
  return value;
}

int64_t struck_var_length(const char *name, int64_t length)
{
  const char *value = variable(name, length);
  return value == NULL ? -1 : (int64_t)strlen(value);
}

uint8_t struck_var_byte(const char *name, int64_t length, uint64_t at)
{
  return (uint8_t)variable(name, length)[at];
}

/* The next 64 bits of entropy (02 §07.06.13). A standalone program reads
 * the system's; a harness build gives the next SplitMix64 output from the
 * seed `STRUCK_ENTROPY` (0 when unset), as the interpreter does
 * (04 §11.01.06 "Run inputs"). */
uint64_t struck_entropy(void)
{
#ifdef STRUCK_STANDALONE
  uint64_t bits = 0;
  if (getentropy(&bits, sizeof bits) != 0)
  {
    fputs("no entropy from the system\n", stderr);
    abort();
  }
  return bits;
#else
  static uint64_t reads = 0;
  const char *given = getenv("STRUCK_ENTROPY");
  uint64_t seed = given == NULL ? 0 : strtoull(given, NULL, 10);
  uint64_t read = __atomic_add_fetch(&reads, 1, __ATOMIC_RELAXED);
  uint64_t z = seed + read * 0x9E3779B97F4A7C15ull;
  z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
  z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
  return z ^ (z >> 31);
#endif
}

/* The clocks (02 §07.06.20), in nanoseconds. A standalone program reads
 * the system's monotonic clock and its clock since 1970-01-01T00:00:00Z,
 * and sleeps. A harness build reads both from `STRUCK_CLOCK` (`start,step`;
 * 0 and 1000 when unset): each reading of either is `start` plus `step`
 * times the readings before it, as the interpreter counts them, and a
 * sleep returns at once (04 §11.01.06 "Run inputs"). */
#include <errno.h>
#include <time.h>

#ifdef STRUCK_STANDALONE
static int64_t clock_read(clockid_t clock)
{
  struct timespec now;
  clock_gettime(clock, &now);
  return (int64_t)now.tv_sec * 1000000000 + (int64_t)now.tv_nsec;
}
#else
static int64_t clock_read(void)
{
  static uint64_t reads = 0;
  uint64_t start = 0;
  uint64_t step = 1000;
  const char *given = getenv("STRUCK_CLOCK");
  if (given != NULL)
  {
    char *comma = NULL;
    start = strtoull(given, &comma, 10);
    if (comma != NULL && *comma == ',')
      step = strtoull(comma + 1, NULL, 10);
  }
  uint64_t read = __atomic_fetch_add(&reads, 1, __ATOMIC_RELAXED);
  return (int64_t)(start + step * read);
}
#endif

int64_t struck_clock_monotonic(void)
{
#ifdef STRUCK_STANDALONE
  return clock_read(CLOCK_MONOTONIC);
#else
  return clock_read();
#endif
}

int64_t struck_clock_system(void)
{
#ifdef STRUCK_STANDALONE
  return clock_read(CLOCK_REALTIME);
#else
  return clock_read();
#endif
}

void struck_sleep(int64_t nanos)
{
#ifdef STRUCK_STANDALONE
  if (nanos <= 0)
    return;
  struct timespec wait = {.tv_sec = nanos / 1000000000, .tv_nsec = nanos % 1000000000};
  while (nanosleep(&wait, &wait) != 0 && errno == EINTR)
  {
  }
#else
  (void)nanos;
#endif
}

/* The resolver (02 §07.06.19). `struck_net_lookup` gives 0 when it found
 * the host, 1 when it is not found, 2 when the resolver timed out, 3 when
 * it can't be reached, and minus the system's error number otherwise; the
 * thread keeps the addresses it found, at most `NET_MOST`, for the other
 * calls. A standalone program asks the system; a harness build reads the
 * run's `hosts` from `STRUCK_HOSTS`, a line a host: its name, then its
 * addresses, split by spaces (04 §11.01.06 "Run inputs"). */
#include <arpa/inet.h>
#include <errno.h>
#include <netdb.h>
#include <netinet/in.h>
#include <sys/socket.h>

#define NET_MOST 64

static _Thread_local struct
{
  uint8_t length;
  uint8_t bytes[16];
} net_found[NET_MOST];
static _Thread_local uint64_t net_count;

static void net_keep(uint8_t length, const void *bytes)
{
  if (net_count == NET_MOST)
    return;
  net_found[net_count].length = length;
  memcpy(net_found[net_count].bytes, bytes, length);
  net_count += 1;
}

#ifndef STRUCK_STANDALONE
/* Keeps the address `text` (of `length` bytes) names; a text that isn't an
 * address is left out, as the interpreter leaves it out. */
static void net_keep_text(const char *text, size_t length)
{
  char address[64];
  uint8_t bytes[16];
  if (length == 0 || length >= sizeof address)
    return;
  memcpy(address, text, length);
  address[length] = 0;
  if (inet_pton(AF_INET, address, bytes) == 1)
    net_keep(4, bytes);
  else if (inet_pton(AF_INET6, address, bytes) == 1)
    net_keep(16, bytes);
}
#endif

int32_t struck_net_lookup(const char *host, int64_t length)
{
  net_count = 0;
  if (length < 0 || memchr(host, 0, (size_t)length) != NULL)
    return 1;
#ifdef STRUCK_STANDALONE
  char *name = malloc((size_t)length + 1);
  if (name == NULL)
    return -ENOMEM;
  memcpy(name, host, (size_t)length);
  name[length] = 0;
  struct addrinfo hints;
  memset(&hints, 0, sizeof hints);
  hints.ai_family = AF_UNSPEC;
  hints.ai_socktype = SOCK_STREAM;
  struct addrinfo *list = NULL;
  int code = getaddrinfo(name, NULL, &hints, &list);
  free(name);
  switch (code)
  {
  case 0:
    break;
  case EAI_NONAME:
#ifdef EAI_NODATA
  case EAI_NODATA:
#endif
#ifdef EAI_ADDRFAMILY
  case EAI_ADDRFAMILY:
#endif
    return 1;
  case EAI_AGAIN:
    return 2;
  case EAI_SYSTEM:
    return errno == 0 ? 3 : -errno;
  case EAI_MEMORY:
    return -ENOMEM;
  default:
    return 3;
  }
  for (struct addrinfo *at = list; at != NULL; at = at->ai_next)
  {
    if (at->ai_family == AF_INET)
      net_keep(4, &((struct sockaddr_in *)at->ai_addr)->sin_addr);
    else if (at->ai_family == AF_INET6)
      net_keep(16, &((struct sockaddr_in6 *)at->ai_addr)->sin6_addr);
  }
  freeaddrinfo(list);
  return 0;
#else
  const char *line = getenv("STRUCK_HOSTS");
  while (line != NULL && *line != 0)
  {
    const char *end = strchr(line, '\n');
    if (end == NULL)
      end = line + strlen(line);
    const char *name_end = memchr(line, ' ', (size_t)(end - line));
    if (name_end == NULL)
      name_end = end;
    if ((int64_t)(name_end - line) == length && memcmp(line, host, (size_t)length) == 0)
    {
      const char *text = name_end;
      while (text < end)
      {
        text += 1;
        const char *stop = memchr(text, ' ', (size_t)(end - text));
        if (stop == NULL)
          stop = end;
        net_keep_text(text, (size_t)(stop - text));
        text = stop;
      }
      return 0;
    }
    line = *end == 0 ? end : end + 1;
  }
  return 1;
#endif
}

uint64_t struck_net_count(void)
{
  return net_count;
}

uint64_t struck_net_address_length(uint64_t index)
{
  return net_found[index].length;
}

uint8_t struck_net_address_byte(uint64_t index, uint64_t at)
{
  return net_found[index].bytes[at];
}

/* Child processes (02 §07.06.24). A command is kept for the thread, a call
 * each for its program, arguments, variables and folder, and `start` runs
 * it: the child's id (the address of a record) and, when piped, three pipe
 * ends, the parent's side of the child's standard input, output and
 * error. A pipe reads through a buffer; `drain` reads a child's output and
 * error to their ends at once, so neither fills while the other is read.
 * A failure gives -1 and keeps its kind for `struck_file_last_error`. A
 * standalone program starts real processes, with `posix_spawnp`, so a
 * start that fails reports why; a harness build starts none and answers
 * from the run's `processes`, in `STRUCK_PROCESSES`, a line an entry: the
 * program, the arguments (each `x` and its bytes), the standard output and
 * the standard error, all as hexadecimal text, then `e` and the exit code
 * or `s` and the signal (04 §11.01.06 "Run inputs"). */
#include <fcntl.h>
#include <poll.h>
#include <spawn.h>
#include <sys/wait.h>

extern char **environ;

struct pipe_end
{
  int fd;
  int writer;
  uint8_t *bytes;
  size_t length;
  size_t at;
  size_t capacity;
};

struct child
{
  pid_t pid;
  int scripted;
  int64_t code;
  struct pipe_end *ends[3];
};

struct text_item
{
  char *text;
  size_t length;
};

static _Thread_local struct
{
  struct text_item program;
  struct text_item *items;
  size_t count;
  size_t capacity;
  /* The arguments come first, `arguments` of them; then each variable's
   * name and value. */
  size_t arguments;
  char *folder;
  int failed;
} command;

static void command_clear(void)
{
  free(command.program.text);
  for (size_t i = 0; i < command.count; i++)
    free(command.items[i].text);
  free(command.items);
  free(command.folder);
  memset(&command, 0, sizeof command);
}

/* A copy of `length` bytes of `text`, ended by a zero. */
static char *command_copy(const char *text, int64_t length)
{
  char *copy = malloc((size_t)length + 1);
  if (copy == NULL)
  {
    command.failed = 1;
    return NULL;
  }
  memcpy(copy, text, (size_t)length);
  copy[length] = 0;
  return copy;
}

static void command_push(const char *text, int64_t length)
{
  if (command.count == command.capacity)
  {
    size_t capacity = command.capacity == 0 ? 8 : command.capacity * 2;
    struct text_item *grown = realloc(command.items, capacity * sizeof *grown);
    if (grown == NULL)
    {
      command.failed = 1;
      return;
    }
    command.items = grown;
    command.capacity = capacity;
  }
  char *copy = command_copy(text, length);
  if (copy == NULL)
    return;
  command.items[command.count].text = copy;
  command.items[command.count].length = (size_t)length;
  command.count += 1;
}

void struck_process_begin(const char *program, int64_t length)
{
  command_clear();
  command.program.text = command_copy(program, length);
  command.program.length = (size_t)length;
}

void struck_process_argument(const char *value, int64_t length)
{
  /* Arguments are all pushed before the first variable. */
  command_push(value, length);
  command.arguments = command.count;
}

void struck_process_variable(const char *name, int64_t name_length, const char *value,
                             int64_t value_length)
{
  command_push(name, name_length);
  command_push(value, value_length);
}

void struck_process_folder(const char *path, int64_t length)
{
  free(command.folder);
  command.folder = command_copy(path, length);
}

static struct pipe_end *pipe_new(int fd, int writer)
{
  struct pipe_end *end = calloc(1, sizeof *end);
  if (end == NULL)
    return NULL;
  end->fd = fd;
  end->writer = writer;
  return end;
}

static struct pipe_end *pipe_of(int64_t handle) { return (struct pipe_end *)(intptr_t)handle; }

static struct child *child_of(int64_t id) { return (struct child *)(intptr_t)id; }

/* Makes room for `more` bytes after the pipe's held ones. */
static int pipe_room(struct pipe_end *end, size_t more)
{
  if (end->length + more <= end->capacity)
    return 1;
  size_t capacity = end->capacity == 0 ? 4096 : end->capacity;
  while (capacity < end->length + more)
    capacity *= 2;
  uint8_t *grown = realloc(end->bytes, capacity);
  if (grown == NULL)
    return 0;
  end->bytes = grown;
  end->capacity = capacity;
  return 1;
}

#ifndef STRUCK_STANDALONE
static int hex_digit(char digit)
{
  if (digit >= '0' && digit <= '9')
    return digit - '0';
  if (digit >= 'a' && digit <= 'f')
    return digit - 'a' + 10;
  return -1;
}

/* Whether the hexadecimal text of `hex_length` digits spells the
 * `length` bytes at `text`. */
static int hex_equals(const char *hex, size_t hex_length, const char *text, size_t length)
{
  if (hex_length != 2 * length)
    return 0;
  for (size_t i = 0; i < length; i++)
  {
    if (hex_digit(hex[2 * i]) * 16 + hex_digit(hex[2 * i + 1]) != (uint8_t)text[i])
      return 0;
  }
  return 1;
}

/* The pipe end that holds the bytes of the hexadecimal text. */
static struct pipe_end *pipe_from_hex(const char *hex, size_t hex_length)
{
  struct pipe_end *end = pipe_new(-1, 0);
  if (end == NULL || !pipe_room(end, hex_length / 2 + 1))
  {
    free(end);
    return NULL;
  }
  for (size_t i = 0; i + 1 < hex_length; i += 2)
    end->bytes[end->length++] = (uint8_t)(hex_digit(hex[i]) * 16 + hex_digit(hex[i + 1]));
  return end;
}

static int script_arguments_equal(const char *field, size_t length)
{
  size_t at = 0;
  size_t index = 0;
  while (at < length)
  {
    if (field[at] != 'x' || index >= command.arguments)
      return 0;
    size_t end = at + 1;
    while (end < length && field[end] != 'x')
      end++;
    if (!hex_equals(field + at + 1, end - at - 1, command.items[index].text,
                    command.items[index].length))
      return 0;
    index++;
    at = end;
  }
  return index == command.arguments;
}

static uint8_t *script_used;
static size_t script_used_count;

static int64_t script_start(_Bool piped)
{
  const char *line = getenv("STRUCK_PROCESSES");
  size_t entry = 0;
  while (line != NULL && *line != 0)
  {
    const char *end = strchr(line, '\n');
    if (end == NULL)
      end = line + strlen(line);
    const char *fields[5];
    size_t lengths[5];
    const char *at = line;
    int found = 0;
    for (int i = 0; i < 5; i++)
    {
      const char *stop = memchr(at, ' ', (size_t)(end - at));
      if (stop == NULL)
        stop = end;
      fields[i] = at;
      lengths[i] = (size_t)(stop - at);
      found = i + 1;
      if (stop == end)
        break;
      at = stop + 1;
    }
    if (found == 5 && entry >= script_used_count)
    {
      uint8_t *grown = realloc(script_used, entry + 16);
      if (grown == NULL)
      {
        errno = ENOMEM;
        return file_fail();
      }
      memset(grown + script_used_count, 0, entry + 16 - script_used_count);
      script_used = grown;
      script_used_count = entry + 16;
    }
    if (found == 5 && !script_used[entry] &&
        hex_equals(fields[0], lengths[0], command.program.text, command.program.length) &&
        script_arguments_equal(fields[1], lengths[1]))
    {
      script_used[entry] = 1;
      struct child *child = calloc(1, sizeof *child);
      if (child == NULL)
      {
        errno = ENOMEM;
        return file_fail();
      }
      child->scripted = 1;
      long number = strtol(fields[4] + 1, NULL, 10);
      child->code = fields[4][0] == 's' ? -(int64_t)number - 1 : (int64_t)(number & 255);
      if (piped)
      {
        child->ends[0] = pipe_new(-1, 1);
        child->ends[1] = pipe_from_hex(fields[2], lengths[2]);
        child->ends[2] = pipe_from_hex(fields[3], lengths[3]);
      }
      return (int64_t)(intptr_t)child;
    }
    entry++;
    line = *end == 0 ? end : end + 1;
  }
  errno = ENOENT;
  return file_fail();
}
#else
/* A pipe whose two ends close when a program starts. */
static int pipe_make(int ends[2])
{
  if (pipe(ends) != 0)
    return -1;
  fcntl(ends[0], F_SETFD, FD_CLOEXEC);
  fcntl(ends[1], F_SETFD, FD_CLOEXEC);
  return 0;
}

/* The environment the child gets: the program's, with the command's
 * variables set. The entries made are `made` of the first `owned`. */
static char **child_environment(char ***owned, size_t *made)
{
  size_t inherited = 0;
  while (environ != NULL && environ[inherited] != NULL)
    inherited++;
  size_t variables = (command.count - command.arguments) / 2;
  char **list = calloc(inherited + variables + 1, sizeof *list);
  char **fresh = calloc(variables + 1, sizeof *fresh);
  if (list == NULL || fresh == NULL)
  {
    free(list);
    free(fresh);
    return NULL;
  }
  size_t length = 0;
  for (size_t i = 0; i < inherited; i++)
    list[length++] = environ[i];
  for (size_t v = 0; v < variables; v++)
  {
    struct text_item name = command.items[command.arguments + 2 * v];
    struct text_item value = command.items[command.arguments + 2 * v + 1];
    char *entry = malloc(name.length + value.length + 2);
    if (entry == NULL)
    {
      free(list);
      for (size_t i = 0; i < *made; i++)
        free(fresh[i]);
      free(fresh);
      return NULL;
    }
    memcpy(entry, name.text, name.length);
    entry[name.length] = '=';
    memcpy(entry + name.length + 1, value.text, value.length + 1);
    fresh[(*made)++] = entry;
    size_t found = length;
    for (size_t i = 0; i < length; i++)
    {
      if (strncmp(list[i], entry, name.length + 1) == 0)
      {
        found = i;
        break;
      }
    }
    list[found] = entry;
    if (found == length)
      length++;
  }
  *owned = fresh;
  return list;
}

static int64_t real_start(_Bool piped)
{
  if (command.program.text == NULL || command.program.length == 0 ||
      strlen(command.program.text) != command.program.length)
  {
    errno = ENOENT;
    return file_fail();
  }
  size_t arguments = command.arguments;
  char **argv = calloc(arguments + 2, sizeof *argv);
  char **fresh = NULL;
  size_t made = 0;
  char **envp = child_environment(&fresh, &made);
  if (argv == NULL || envp == NULL)
  {
    free(argv);
    free(envp);
    errno = ENOMEM;
    return file_fail();
  }
  argv[0] = command.program.text;
  for (size_t i = 0; i < arguments; i++)
    argv[i + 1] = command.items[i].text;
  int ends[3][2] = {{-1, -1}, {-1, -1}, {-1, -1}};
  int failure = 0;
  if (piped)
  {
    for (int i = 0; i < 3 && !failure; i++)
      failure = pipe_make(ends[i]) != 0;
    signal(SIGPIPE, SIG_IGN);
  }
  posix_spawn_file_actions_t actions;
  posix_spawnattr_t attributes;
  posix_spawn_file_actions_init(&actions);
  posix_spawnattr_init(&attributes);
  sigset_t reset;
  sigemptyset(&reset);
  sigaddset(&reset, SIGPIPE);
  posix_spawnattr_setsigdefault(&attributes, &reset);
  posix_spawnattr_setflags(&attributes, POSIX_SPAWN_SETSIGDEF);
  if (!failure && piped)
  {
    posix_spawn_file_actions_adddup2(&actions, ends[0][0], 0);
    posix_spawn_file_actions_adddup2(&actions, ends[1][1], 1);
    posix_spawn_file_actions_adddup2(&actions, ends[2][1], 2);
  }
  if (!failure && command.folder != NULL)
    posix_spawn_file_actions_addchdir_np(&actions, command.folder);
  pid_t pid = 0;
  int status = failure ? errno : 0;
  if (!failure)
  {
    fflush(NULL);
    status = posix_spawnp(&pid, command.program.text, &actions, &attributes, argv, envp);
  }
  posix_spawn_file_actions_destroy(&actions);
  posix_spawnattr_destroy(&attributes);
  free(argv);
  free(envp);
  for (size_t i = 0; i < made; i++)
    free(fresh[i]);
  free(fresh);
  struct child *child = status == 0 ? calloc(1, sizeof *child) : NULL;
  if (child != NULL && piped)
  {
    child->ends[0] = pipe_new(ends[0][1], 1);
    child->ends[1] = pipe_new(ends[1][0], 0);
    child->ends[2] = pipe_new(ends[2][0], 0);
  }
  if (status == 0 && child == NULL)
    status = ENOMEM;
  /* The child's own ends close here, and the parent's too when it failed. */
  if (piped)
  {
    close(ends[0][0]);
    close(ends[1][1]);
    close(ends[2][1]);
    if (status != 0)
    {
      close(ends[0][1]);
      close(ends[1][0]);
      close(ends[2][0]);
    }
  }
  if (status != 0)
  {
    free(child);
    errno = status;
    return file_fail();
  }
  child->pid = pid;
  return (int64_t)(intptr_t)child;
}
#endif

int64_t struck_process_start(_Bool piped)
{
  int failed = command.failed;
  int64_t id;
  if (failed)
  {
    errno = ENOMEM;
    id = file_fail();
  }
  else
  {
#ifdef STRUCK_STANDALONE
    id = real_start(piped);
#else
    id = script_start(piped);
#endif
  }
  command_clear();
  return id;
}

int64_t struck_process_pipe(int64_t id, uint32_t which)
{
  struct pipe_end *end = which < 3 ? child_of(id)->ends[which] : NULL;
  return end == NULL ? -1 : (int64_t)(intptr_t)end;
}

int32_t struck_process_pipe_read(int64_t handle)
{
  struct pipe_end *end = pipe_of(handle);
  if (end->writer)
  {
    errno = EBADF;
    file_fail();
    return -2;
  }
  if (end->at < end->length)
    return end->bytes[end->at++];
  if (end->fd < 0)
    return -1;
  end->at = end->length = 0;
  if (!pipe_room(end, 4096))
  {
    errno = ENOMEM;
    file_fail();
    return -2;
  }
  ssize_t count = read(end->fd, end->bytes, 4096);
  if (count < 0)
  {
    file_fail();
    return -2;
  }
  if (count == 0)
  {
    close(end->fd);
    end->fd = -1;
    return -1;
  }
  end->length = (size_t)count;
  end->at = 1;
  return end->bytes[0];
}

uint64_t struck_process_pipe_buffered(int64_t handle)
{
  struct pipe_end *end = pipe_of(handle);
  return end->length - end->at;
}

int32_t struck_process_pipe_write(int64_t handle, uint8_t byte)
{
  struct pipe_end *end = pipe_of(handle);
  if (!end->writer)
  {
    errno = EBADF;
    return file_fail();
  }
  /* A scripted child's input has no descriptor: what is written to it is
   * dropped. */
  if (end->fd < 0)
    return 0;
  ssize_t count;
  do
    count = write(end->fd, &byte, 1);
  while (count < 0 && errno == EINTR);
  return count == 1 ? 0 : file_fail();
}

int32_t struck_process_pipe_close(int64_t handle)
{
  struct pipe_end *end = pipe_of(handle);
  int closed = end->fd >= 0 ? close(end->fd) : 0;
  free(end->bytes);
  free(end);
  return closed == 0 ? 0 : file_fail();
}

/* Gives a new end what `handle` holds and leaves it empty. */
int64_t struck_process_pipe_move(int64_t handle)
{
  struct pipe_end *end = pipe_of(handle);
  struct pipe_end *moved = malloc(sizeof *moved);
  if (moved == NULL)
  {
    errno = ENOMEM;
    return file_fail();
  }
  *moved = *end;
  end->fd = -1;
  end->bytes = NULL;
  end->length = end->at = end->capacity = 0;
  return (int64_t)(intptr_t)moved;
}

int32_t struck_process_drain(int64_t id)
{
  struct child *child = child_of(id);
  for (;;)
  {
    struct pollfd watched[2];
    struct pipe_end *ends[2];
    int count = 0;
    for (int which = 1; which < 3; which++)
    {
      struct pipe_end *end = child->ends[which];
      if (end != NULL && end->fd >= 0)
      {
        watched[count].fd = end->fd;
        watched[count].events = POLLIN;
        ends[count] = end;
        count++;
      }
    }
    if (count == 0)
      return 0;
    if (poll(watched, (nfds_t)count, -1) < 0)
    {
      if (errno == EINTR)
        continue;
      return file_fail();
    }
    for (int i = 0; i < count; i++)
    {
      if (watched[i].revents == 0)
        continue;
      struct pipe_end *end = ends[i];
      if (!pipe_room(end, 4096))
      {
        errno = ENOMEM;
        return file_fail();
      }
      ssize_t got = read(end->fd, end->bytes + end->length, 4096);
      if (got < 0 && errno == EINTR)
        continue;
      if (got < 0)
        return file_fail();
      if (got == 0)
      {
        close(end->fd);
        end->fd = -1;
      }
      end->length += (size_t)got;
    }
  }
}

int64_t struck_process_wait(int64_t id)
{
  struct child *child = child_of(id);
  int64_t code = child->code;
  if (!child->scripted)
  {
    int status;
    while (waitpid(child->pid, &status, 0) < 0)
    {
      if (errno != EINTR)
        return file_fail();
    }
    code = WIFEXITED(status) ? WEXITSTATUS(status) : -(int64_t)WTERMSIG(status) - 1;
  }
  free(child);
  return code;
}

int32_t struck_process_kill(int64_t id)
{
  struct child *child = child_of(id);
  if (child->scripted)
    return 0;
  return kill(child->pid, SIGKILL) == 0 ? 0 : file_fail();
}

void struck_process_release(int64_t id) { free(child_of(id)); }

int64_t struck_process_executable(void)
{
  char *path = NULL;
#ifndef STRUCK_STANDALONE
  /* A harness build is at `/run/<name>` in the interpreter, whose name is
   * the program's first argument. */
  if (process_argc > 0)
  {
    path = malloc(strlen(process_argv[0]) + 6);
    if (path != NULL)
    {
      strcpy(path, "/run/");
      strcat(path, process_argv[0]);
    }
  }
#else
#ifdef __linux__
  path = realpath("/proc/self/exe", NULL);
#endif
  if (path == NULL && process_argc > 0)
    path = realpath(process_argv[0], NULL);
#endif
  if (path == NULL)
  {
    if (errno == 0)
      errno = ENOENT;
    return file_fail();
  }
  file_names_clear();
  int kept = file_names_add(path, strlen(path));
  free(path);
  if (!kept)
  {
    file_names_clear();
    errno = ENOMEM;
    return file_fail();
  }
  return 1;
}

/* `Process.exit(code)`: writes what is buffered and ends the process; no
 * destructor runs. */
_Noreturn void struck_exit(int32_t code)
{
  fflush(stdout);
  _exit(code);
}

/* Threads (03 §10.01). A thread's block starts with this header; the rest
 * holds its result, which the thread stores before it ends. */
typedef struct
{
  uint64_t handle;
  uint64_t entry;
  uint64_t job;
} struck_thread;

static void *thread_main(void *argument)
{
  struck_thread *thread = argument;
  void (*entry)(void *) = (void (*)(void *))(uintptr_t)thread->entry;
  void *signal_stack = signal_stack_begin();
  entry((void *)(uintptr_t)thread->job);
  signal_stack_end(signal_stack);
  return NULL;
}

/* Starts a thread that runs `entry(job)`, on a stack of at least `stack`
 * bytes, or the platform's default for 0; a size below the platform's
 * least is raised to it, and one above a page boundary rounded up to the
 * next (03 §10.01.04). A system that can't start one is out of memory. */
void struck_thread_start(struck_thread *thread, void (*entry)(void *), void *job, size_t stack)
{
  thread->entry = (uint64_t)(uintptr_t)entry;
  thread->job = (uint64_t)(uintptr_t)job;
  pthread_attr_t attributes;
  pthread_attr_t *given = NULL;
  if (stack != 0)
  {
    size_t least = PTHREAD_STACK_MIN;
    size_t page = (size_t)sysconf(_SC_PAGESIZE);
    if (stack < least)
      stack = least;
    if (page > 0 && stack % page != 0 && stack <= SIZE_MAX - page)
      stack += page - stack % page;
    if (pthread_attr_init(&attributes) == 0)
    {
      given = &attributes;
      pthread_attr_setstacksize(&attributes, stack);
    }
  }
  pthread_t id;
  int failed = pthread_create(&id, given, thread_main, thread);
  if (given != NULL)
    pthread_attr_destroy(given);
  if (failed != 0)
    struck_abort(5, struck_alloc_site ? struck_alloc_site : "?", NULL, 0, 0, 0);
  thread->handle = (uint64_t)(uintptr_t)id;
}

/* The cores the program may run threads on, at least 1. A harness build
 * counts 1, as the interpreter does (04 §11.01.06 "Run inputs"). */
size_t struck_thread_cores(void)
{
#ifdef STRUCK_STANDALONE
  long cores = sysconf(_SC_NPROCESSORS_ONLN);
  return cores > 0 ? (size_t)cores : 1;
#else
  return 1;
#endif
}

/* Waits for the thread to end. */
void struck_thread_join(struck_thread *thread)
{
  pthread_join((pthread_t)(uintptr_t)thread->handle, NULL);
}

/* The two calls a lock is written over (02 §06.04): `struck_wait` sleeps
   while the word at `address` is `expected` and may return early, and
   `struck_wake` wakes up to `count` threads sleeping on it. */
#if defined(__linux__)
#include <linux/futex.h>
#include <sys/syscall.h>
#include <limits.h>

void struck_wait(uint32_t *address, uint32_t expected)
{
  syscall(SYS_futex, address, FUTEX_WAIT_PRIVATE, expected, NULL, NULL, 0);
}

void struck_wake(uint32_t *address, uint32_t count)
{
  int n = count > INT_MAX ? INT_MAX : (int)count;
  syscall(SYS_futex, address, FUTEX_WAKE_PRIVATE, n, NULL, NULL, 0);
}
#elif defined(__APPLE__)
extern int __ulock_wait(uint32_t operation, void *address, uint64_t value, uint32_t timeout);
extern int __ulock_wake(uint32_t operation, void *address, uint64_t value);
#define STRUCK_ULOCK_COMPARE_AND_WAIT 1
#define STRUCK_ULF_WAKE_ALL 0x00000100

void struck_wait(uint32_t *address, uint32_t expected)
{
  __ulock_wait(STRUCK_ULOCK_COMPARE_AND_WAIT, address, expected, 0);
}

void struck_wake(uint32_t *address, uint32_t count)
{
  uint32_t operation = STRUCK_ULOCK_COMPARE_AND_WAIT;
  if (count > 1)
    operation |= STRUCK_ULF_WAKE_ALL;
  __ulock_wake(operation, address, 0);
}
#else
#include <sched.h>

/* Without a wait on an address, waiting is yielding: the caller checks
   the word again. */
void struck_wait(uint32_t *address, uint32_t expected)
{
  (void)address;
  (void)expected;
  sched_yield();
}

void struck_wake(uint32_t *address, uint32_t count)
{
  (void)address;
  (void)count;
}
#endif

/* `parallel for` (03 §10.02). One set of workers, started by the first
   loop of a run and sized by the core count (`STRUCK_WORKERS` sets it for
   tests). A loop splits `0..n` into one contiguous range for each worker
   and for the caller, which runs one too, and returns when all are done.
   A loop inside a loop's body, or one that starts while another runs,
   runs its whole range on its own thread. */
typedef void (*struck_parallel_body)(void *, size_t, size_t);

static pthread_mutex_t parallel_busy = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t parallel_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t parallel_start = PTHREAD_COND_INITIALIZER;
static pthread_cond_t parallel_done = PTHREAD_COND_INITIALIZER;
static size_t parallel_workers;
static int parallel_ready;
static uint64_t parallel_generation;
static struck_parallel_body parallel_job_body;
static void *parallel_job_env;
static size_t parallel_job_n;
static size_t parallel_job_parts;
static size_t parallel_next_part;
static size_t parallel_remaining;
static _Thread_local int in_parallel;

/* Runs the parts of the current loop no one has taken; the caller holds
   `parallel_lock` and gets it back. */
static void parallel_take_parts(void)
{
  while (parallel_next_part < parallel_job_parts)
  {
    size_t part = parallel_next_part++;
    struck_parallel_body body = parallel_job_body;
    void *env = parallel_job_env;
    size_t n = parallel_job_n, parts = parallel_job_parts;
    pthread_mutex_unlock(&parallel_lock);
    /* Part `p` starts at `n / parts * p` plus one for each earlier part
       that takes one of the `n % parts` left over. */
    body(env, n / parts * part + (part < n % parts ? part : n % parts),
         n / parts * (part + 1) + (part + 1 < n % parts ? part + 1 : n % parts));
    pthread_mutex_lock(&parallel_lock);
    if (--parallel_remaining == 0)
      pthread_cond_broadcast(&parallel_done);
  }
}

static void *parallel_worker(void *argument)
{
  (void)argument;
  in_parallel = 1;
  (void)signal_stack_begin();
  uint64_t seen = 0;
  pthread_mutex_lock(&parallel_lock);
  for (;;)
  {
    while (parallel_generation == seen)
      pthread_cond_wait(&parallel_start, &parallel_lock);
    seen = parallel_generation;
    parallel_take_parts();
  }
  return NULL;
}

/* Starts the workers once; 0 when there are none to start. */
static size_t parallel_pool(void)
{
  if (parallel_ready)
    return parallel_workers;
  parallel_ready = 1;
  long cores = sysconf(_SC_NPROCESSORS_ONLN);
  const char *set = getenv("STRUCK_WORKERS");
  if (set != NULL)
    cores = strtol(set, NULL, 10);
  size_t wanted = cores > 1 ? (size_t)cores - 1 : 0;
  for (size_t i = 0; i < wanted; i++)
  {
    pthread_t id;
    if (pthread_create(&id, NULL, parallel_worker, NULL) != 0)
      break;
    pthread_detach(id);
    parallel_workers++;
  }
  return parallel_workers;
}

void struck_parallel_for(struck_parallel_body body, void *env, size_t n)
{
  if (n == 0)
    return;
  if (n == 1 || in_parallel || pthread_mutex_trylock(&parallel_busy) != 0)
  {
    body(env, 0, n);
    return;
  }
  size_t workers = parallel_pool();
  if (workers == 0)
  {
    pthread_mutex_unlock(&parallel_busy);
    body(env, 0, n);
    return;
  }
  size_t parts = workers + 1 < n ? workers + 1 : n;
  in_parallel = 1;
  pthread_mutex_lock(&parallel_lock);
  parallel_job_body = body;
  parallel_job_env = env;
  parallel_job_n = n;
  parallel_job_parts = parts;
  parallel_next_part = 0;
  parallel_remaining = parts;
  parallel_generation++;
  pthread_cond_broadcast(&parallel_start);
  parallel_take_parts();
  while (parallel_remaining != 0)
    pthread_cond_wait(&parallel_done, &parallel_lock);
  pthread_mutex_unlock(&parallel_lock);
  in_parallel = 0;
  pthread_mutex_unlock(&parallel_busy);
}

/* The index of the test a test program runs (05 §13.08), from
   `STRUCK_TEST`; -1 when it isn't set. */
int64_t struck_test_index(void)
{
  const char *index = getenv("STRUCK_TEST");
  return index == NULL ? -1 : strtoll(index, NULL, 10);
}

/* An object file for a C program (`struck build --emit obj`) is built with
   `STRUCK_NO_MAIN`: the C program has its own `main`. */
#ifndef STRUCK_NO_MAIN
int main(void)
{
  const char *limit = getenv("STRUCK_BUDGET");
  if (limit != NULL)
    budget = strtoll(limit, NULL, 10);
  (void)signal_stack_begin();
  stack_fault_catch();
  int32_t status = struck_entry();
  fflush(stdout);
#ifdef STRUCK_STANDALONE
  /* `main`'s value, when it is an integer, is the exit status. */
  return status;
#else
  (void)status;
  return 0;
#endif
}
#endif
