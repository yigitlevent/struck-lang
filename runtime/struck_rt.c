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
  const char *what = kind >= 0 && kind < 7 ? abort_names[kind] : "abort";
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
/* Shared by all threads, so changed atomically. */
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
  if (!uncounted)
    __atomic_fetch_add(&live, 1, __ATOMIC_RELAXED);
}

static void uncount_one(void)
{
  if (!uncounted)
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

/* The character of the UTF-8 text at byte `*index`, moving the index past
 * it. The text is valid UTF-8 and `*index` on a boundary. */
uint32_t struck_char_next(const uint8_t *text, int64_t length, uint64_t *index)
{
  (void)length;
  uint64_t at = *index;
  uint32_t first = text[at];
  if (first < 0x80)
  {
    *index = at + 1;
    return first;
  }
  if (first < 0xE0)
  {
    *index = at + 2;
    return (first & 0x1F) << 6 | (text[at + 1] & 0x3F);
  }
  if (first < 0xF0)
  {
    *index = at + 3;
    return (first & 0x0F) << 12 | (text[at + 1] & 0x3F) << 6 | (text[at + 2] & 0x3F);
  }
  *index = at + 4;
  return (first & 0x07) << 18 | (text[at + 1] & 0x3F) << 12 | (text[at + 2] & 0x3F) << 6 |
         (text[at + 3] & 0x3F);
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

/* UTF-8 decoding as Rust's `String::from_utf8_lossy` does it, which the
 * interpreter uses: each maximal invalid prefix of a sequence becomes one
 * U+FFFD. Writes into `out` when it isn't NULL; gives the length and
 * whether every byte was valid. */
static uint64_t utf8_lossy(const uint8_t *bytes, uint64_t length, uint8_t *out, int *valid)
{
  uint64_t i = 0, written = 0;
  *valid = 1;
#define NEXT (i < length ? bytes[i] : 0)
  while (i < length)
  {
    uint64_t start = i;
    uint8_t first = bytes[i++];
    uint64_t bad = 0;
    if (first < 0x80)
    {
    }
    else if (first >= 0xC2 && first <= 0xDF)
    {
      if ((NEXT & 0xC0) != 0x80)
        bad = 1;
      else
        i++;
    }
    else if (first >= 0xE0 && first <= 0xEF)
    {
      uint8_t second = NEXT;
      int ok = (first == 0xE0 && second >= 0xA0 && second <= 0xBF) ||
               (first >= 0xE1 && first <= 0xEC && second >= 0x80 && second <= 0xBF) ||
               (first == 0xED && second >= 0x80 && second <= 0x9F) ||
               (first >= 0xEE && second >= 0x80 && second <= 0xBF);
      if (!ok)
        bad = 1;
      else if (i++, (NEXT & 0xC0) != 0x80)
        bad = 2;
      else
        i++;
    }
    else if (first >= 0xF0 && first <= 0xF4)
    {
      uint8_t second = NEXT;
      int ok = (first == 0xF0 && second >= 0x90 && second <= 0xBF) ||
               (first >= 0xF1 && first <= 0xF3 && second >= 0x80 && second <= 0xBF) ||
               (first == 0xF4 && second >= 0x80 && second <= 0x8F);
      if (!ok)
        bad = 1;
      else if (i++, (NEXT & 0xC0) != 0x80)
        bad = 2;
      else if (i++, (NEXT & 0xC0) != 0x80)
        bad = 3;
      else
        i++;
    }
    else
      bad = 1;
    if (bad != 0)
    {
      *valid = 0;
      i = start + bad;
      if (out != NULL)
      {
        out[written] = 0xEF;
        out[written + 1] = 0xBF;
        out[written + 2] = 0xBD;
      }
      written += 3;
      continue;
    }
    if (out != NULL)
      memcpy(out + written, bytes + start, i - start);
    written += i - start;
  }
#undef NEXT
  return written;
}

int8_t struck_utf8_valid(const uint8_t *bytes, uint64_t length)
{
  int valid;
  utf8_lossy(bytes, length, NULL, &valid);
  return (int8_t)valid;
}

uint64_t struck_utf8_lossy_len(const uint8_t *bytes, int64_t length)
{
  int valid;
  return utf8_lossy(bytes, (uint64_t)length, NULL, &valid);
}

void struck_utf8_lossy_write(const uint8_t *bytes, int64_t length, uint8_t *out)
{
  int valid;
  utf8_lossy(bytes, (uint64_t)length, out, &valid);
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

/* A `@handles` table's handles (02 §07.02), as the interpreter keeps them:
 * each slot has a generation, starting at 1, and its row while in use; a
 * freed slot goes on a stack and is reused last freed first, unless its
 * generation would overflow, which retires it. `rows` gives each row's
 * slot. Its memory is the runtime's and isn't counted against the budget.
 * Its layout is the prelude's `RawHandles` as lowering lays it out. */
#define NO_SLOT UINT32_MAX
typedef struct
{
  uint32_t generation;
  uint32_t row;  /* NO_SLOT when the slot isn't in use */
  uint32_t next; /* the next free slot + 1, while on the free stack */
} handle_slot;

typedef struct
{
  uint32_t *rows;
  handle_slot *slots;
  uint32_t used; /* slots made */
  uint32_t free; /* the top free slot + 1, 0 for none */
} struck_handles;

typedef struct
{
  uint32_t slot;
  uint32_t generation;
} struck_handle;

/* Room for `want` entries of `size` bytes in a list that holds `have`,
 * grown to a power of two. */
static void *grown(void *list, uint64_t have, uint64_t want, uint64_t size)
{
  uint64_t room = 4;
  while (room < have)
    room *= 2;
  if (have != 0 && want <= room)
    return list;
  while (room < want)
    room *= 2;
  void *moved = realloc(list, room * size);
  if (moved == NULL)
    struck_abort(5, NULL, NULL, 0, 0, 0);
  return moved;
}

static void handle_end(struck_handles *h, uint32_t slot)
{
  handle_slot *entry = &h->slots[slot];
  entry->row = NO_SLOT;
  if (entry->generation != UINT32_MAX)
  {
    entry->generation++;
    entry->next = h->free;
    h->free = slot + 1;
  }
}

static void handle_repoint(struck_handles *h, uint64_t from, uint64_t count)
{
  for (uint64_t row = from; row < count; row++)
    if (h->rows[row] != NO_SLOT)
      h->slots[h->rows[row]].row = (uint32_t)row;
}

void struck_handles_push(struck_handles *h, uint64_t at)
{
  h->rows = grown(h->rows, at, at + 1, sizeof(uint32_t));
  h->rows[at] = NO_SLOT;
}

/* Returns the handle packed as slot | generation << 32. */
uint64_t struck_handles_issue(struck_handles *h, uint64_t at)
{
  uint32_t slot;
  if (h->free != 0)
  {
    slot = h->free - 1;
    h->free = h->slots[slot].next;
  }
  else
  {
    h->slots = grown(h->slots, h->used, (uint64_t)h->used + 1, sizeof(handle_slot));
    slot = h->used++;
    h->slots[slot].generation = 1;
  }
  h->slots[slot].row = (uint32_t)at;
  h->rows = grown(h->rows, at, at + 1, sizeof(uint32_t));
  h->rows[at] = slot;
  return (uint64_t)slot | (uint64_t)h->slots[slot].generation << 32;
}

uint64_t struck_handles_find(const struck_handles *h, uint32_t slot, uint32_t generation)
{
  if (slot >= h->used || h->slots[slot].generation != generation || h->slots[slot].row == NO_SLOT)
    return UINT64_MAX;
  return h->slots[slot].row;
}

/* For C code that reads a table (04 §12.06): the row of `handle`, packed
 * as `slot | generation << 32`, or UINT64_MAX when it is stale, is 0
 * (`None`), or there are no handles (a row view's record). */
uint64_t struck_handle_row(const struck_handles *h, uint64_t handle)
{
  if (h == NULL)
    return UINT64_MAX;
  return struck_handles_find(h, (uint32_t)handle, (uint32_t)(handle >> 32));
}

void struck_handles_insert_at(struck_handles *h, uint64_t at, uint64_t count)
{
  h->rows = grown(h->rows, count, count + 1, sizeof(uint32_t));
  memmove(&h->rows[at + 1], &h->rows[at], (count - at) * sizeof(uint32_t));
  h->rows[at] = NO_SLOT;
  handle_repoint(h, at, count + 1);
}

void struck_handles_remove_at(struck_handles *h, uint64_t at, uint64_t count)
{
  if (h->rows[at] != NO_SLOT)
    handle_end(h, h->rows[at]);
  memmove(&h->rows[at], &h->rows[at + 1], (count - at - 1) * sizeof(uint32_t));
  handle_repoint(h, at, count - 1);
}

void struck_handles_swap_remove_at(struck_handles *h, uint64_t at, uint64_t count)
{
  if (h->rows[at] != NO_SLOT)
    handle_end(h, h->rows[at]);
  h->rows[at] = h->rows[count - 1];
  if (at < count - 1 && h->rows[at] != NO_SLOT)
    h->slots[h->rows[at]].row = (uint32_t)at;
}

void struck_handles_clear(struck_handles *h, uint64_t count)
{
  for (uint64_t row = 0; row < count; row++)
    if (h->rows[row] != NO_SLOT)
      handle_end(h, h->rows[row]);
}

/* `sortBy`: row `i` is now the one that was at `order[i]`. */
void struck_handles_permute(struck_handles *h, const uint64_t *order, uint64_t count)
{
  if (count == 0)
    return;
  uint32_t *rows = malloc(count * sizeof(uint32_t));
  if (rows == NULL)
    struck_abort(5, NULL, NULL, 0, 0, 0);
  for (uint64_t row = 0; row < count; row++)
    rows[row] = h->rows[order[row]];
  memcpy(h->rows, rows, count * sizeof(uint32_t));
  free(rows);
  handle_repoint(h, 0, count);
}

void struck_handles_free(struck_handles *h)
{
  free(h->rows);
  free(h->slots);
}

/* The writers. The program's output for the harness is a stream of
 * entries: 0x02, a kind byte ('R' a result, 'D' a value being destroyed,
 * 'P' a printed message),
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
